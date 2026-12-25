"""Prepare an offline library from the user's own ClassicLeaders folder. Never part of a release."""
import argparse, concurrent.futures, hashlib, json, os, struct, subprocess, tempfile, wave, zipfile
from pathlib import Path

workspace = Path(__file__).resolve().parents[2]
parser = argparse.ArgumentParser()
parser.add_argument("--source",type=Path,default=workspace/"release-v1.2/ClassicLeaders")
parser.add_argument("--output",type=Path,default=workspace/".work/v12/android-check/classic-mobile.zip")
parser.add_argument("--ids",nargs="*",type=int)
args=parser.parse_args()
base=args.source.resolve()
dst=args.output.resolve()
cache=workspace/".work/v12/android-check/voices"
cache.mkdir(exist_ok=True,parents=True)
audio=workspace/"release-v1.2/assets/audio"
decoder=audio/"vgmstream-cli.exe"
encoder=audio/"wav2wem.exe"
if not decoder.is_file() or not encoder.is_file(): raise SystemExit("请先构建 PC 版本")
if dst.exists(): raise SystemExit("输出文件已存在，请选择新文件")
rows=json.loads((base/"catalog.json").read_text("utf8"))
if args.ids:rows=[r for r in rows if r["id"] in args.ids]
rows.sort(key=lambda r:(r['id']!=1803,r['id']))
assert rows
def run(args):
    subprocess.run(args,check=True,timeout=60,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0))
def convert(src):
    target=cache/(hashlib.sha256(src.read_bytes()).hexdigest()+".wem")
    if not target.is_file():
        with tempfile.TemporaryDirectory(dir=cache) as tmp:
            wav=Path(tmp)/"clip.wav";wem=Path(tmp)/"clip.wem"
            run([decoder,"-o",wav,src])
            with wave.open(str(wav),'rb') as f:
                flags=[] if f.getframerate()==48000 else ["-resample","48000"]
                if f.getnchannels()==2: flags+=["-downmix"]
            run([encoder,wav,"-o",wem,"-q","4",*flags])
            data=wem.read_bytes()
            assert data.startswith(b"RIFF") and struct.unpack_from("<HI",data,22)==(1,48000)
            run([decoder,"-o",Path(tmp)/'test.wav',wem])
            wem.replace(target)
    return src,target
def inputs(row):
    ident=str(int(row["id"]))
    assert row.get('classic') and row.get("resolution",0)>=2048
    extra=base/'Extras'/ident
    parts=[base/(ident+'.json'),base/(ident+'.png')]
    model=json.loads(parts[0].read_text('utf8'))
    for n in range(len(model['pages'])):
        tex=base/f"{ident}-{n}.tex"
        with tex.open("rb") as f:w,h=struct.unpack("<II",f.read(8))
        assert min(w,h)>=2048
        parts.append(tex)
    parts.extend(f for f in (extra/"class.json",extra/"vs.json",extra/"lines.json",extra/"deck.png",extra/"portrait.png") if f.is_file())
    return parts,sorted(extra.glob("*.acb"))
dst.parent.mkdir(parents=True,exist_ok=True)
with tempfile.TemporaryDirectory(dir=dst.parent) as work, concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
    tmp=Path(work)/"private.zip"
    with zipfile.ZipFile(tmp,"w",zipfile.ZIP_STORED,allowZip64=True) as out:
        out.writestr("catalog.json",json.dumps(rows,ensure_ascii=False))
        for index,row in enumerate(rows):
            files,voices=inputs(row)
            for f in files:out.write(f,f.relative_to(base).as_posix())
            for src,converted in pool.map(convert,voices):
                out.write(converted,src.relative_to(base).with_suffix(".wem").as_posix())
            if index%10==0:print(index+1,len(rows),row["id"],len(voices),flush=True)
    with zipfile.ZipFile(tmp) as z:assert z.testzip() is None
    assert not dst.exists()
    tmp.rename(dst)
print(dst,len(rows),dst.stat().st_size)
