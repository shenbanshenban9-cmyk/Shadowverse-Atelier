"""Build a private PC + Android archive from the owner's originals and matching mobile voices."""
import argparse
import hashlib
import json
import re
import struct
import tempfile
import zipfile
from pathlib import Path

PART = re.compile(r'(?:catalog\.json|[1-9][0-9]{0,5}(?:\.json|\.png|-[01]\.tex)|Extras/[1-9][0-9]{0,5}/(?:(?:class|vs|lines)\.json|(?:deck|portrait)\.png|excite\.txt|[1-9][0-9]?\.(?:acb|wem)))')

def export(source, mobile, destination):
    if destination.exists():
        raise FileExistsError(destination)
    destination.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(mobile) as voices, tempfile.TemporaryDirectory(dir=destination.parent) as stage:
        rows = json.loads((source/'catalog.json').read_bytes())
        by_id = {r['id']:r for r in rows}
        if not rows or len(rows)!=len(by_id) or by_id!={r['id']:r for r in json.loads(voices.read('catalog.json'))}:
            raise ValueError('两份资源目录不匹配')
        parts = {p.relative_to(source).as_posix():p for p in source.rglob('*') if p.is_file()}
        wem = {n for n in voices.namelist() if n.endswith('.wem')}
        if wem != {n[:-4]+'.wem' for n in parts if n.endswith('.acb')}:
            raise ValueError('语音配对不完整')
        path = Path(stage)/'library.zip'
        hashes = {}
        with zipfile.ZipFile(path,'w',compression=zipfile.ZIP_DEFLATED,compresslevel=3) as out:
            def add(name, data):
                if not PART.fullmatch(name) or name in hashes or not data or len(data)>96*1024**2:
                    raise ValueError(name)
                if name.endswith('.tex'):
                    w,h,fmt = struct.unpack_from('<III',data)
                    if min(w,h)<2048 or max(w,h)>4096 or fmt not in (4,34,48,49):
                        raise ValueError(name)
                if name.endswith('.wem') and not data.startswith(b'RIFF'):
                    raise ValueError(name)
                hashes[name] = hashlib.sha256(data).hexdigest()
                out.writestr(name,data)
            for i,name in enumerate(sorted(parts)):
                data=parts[name].read_bytes()
                if name!='catalog.json' and not name.endswith(('.txt','.acb')) and data!=voices.read(name):
                    raise ValueError('安卓配套文件与原件不一致 '+name)
                add(name,data)
                if name.endswith('.acb'):
                    mobile_name=name[:-4]+'.wem'
                    add(mobile_name,voices.read(mobile_name))
                if i%500==0: print(i,len(parts),name,flush=True)
            out.writestr('library.json',json.dumps({'format':'atelier-classic-v1','files':hashes},separators=(',',':')))
        with zipfile.ZipFile(path) as check:
            for name,digest in hashes.items():
                if hashlib.sha256(check.read(name)).hexdigest()!=digest:
                    raise ValueError(name)
        with path.open('rb') as f:
            digest = hashlib.file_digest(f,'sha256').hexdigest()
        path.rename(destination)
        destination.with_suffix('.sha256').write_text(digest+'  '+destination.name+'\n','utf8')
        print('OK',len(rows),len(hashes),destination.stat().st_size,digest)

if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('source',type=Path)
    parser.add_argument('mobile',type=Path,help='ZIP prepared by prepare-mobile-library.py')
    parser.add_argument('destination',type=Path)
    a=parser.parse_args()
    export(a.source,a.mobile,a.destination)
