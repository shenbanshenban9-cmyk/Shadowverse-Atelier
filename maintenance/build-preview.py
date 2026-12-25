"""Build an isolated 1.2 portable package. Never package the data directory."""
import hashlib, os, shutil, subprocess, sys, zipfile
from pathlib import Path

repo = Path(__file__).resolve().parents[1]
workspace = repo.parent
app = repo / 'desktop_app'
out = workspace / 'release-v1.2'
work = workspace / '.work' / 'v12'
env = os.environ.copy()
env.setdefault('ATELIER_LIB', str(workspace / 'desktop_app' / 'lib'))
env.setdefault('CARGO_TARGET_DIR', str(work / 'target'))
out.mkdir(exist_ok=True)
if '--package-only' not in sys.argv:
    subprocess.run(['cargo','build','--release','--locked','-p','atelier-preview'], cwd=repo, env=env, check=True)
    subprocess.run(['cargo','rustc','--release','--locked','-p','atelier-web','--','-C','linker=rust-lld','-C','linker-flavor=ld.lld'],cwd=repo,env=env,check=True)
    subprocess.run([sys.executable,'-m','PyInstaller','--noconfirm','--distpath',out,
                    '--workpath',work/'build',app/'Craft.spec'],cwd=repo,env=env,check=True)

from PyInstaller.archive.readers import CArchiveReader
exe = out/'影之工坊.exe'
archive = CArchiveReader(str(exe))
for asset in [*app.glob('*.js'),app/'mods.css',app/'index.html',Path(env['CARGO_TARGET_DIR'])/'release'/'atelier-web.exe',Path(env['CARGO_TARGET_DIR'])/'release'/'atelier_preview.dll']:
    if archive.extract(asset.name) != asset.read_bytes():
        raise RuntimeError('Stale asset: '+asset.name)
for source in [repo/'初次使用指南.md',repo/'V1.2.md']:
    shutil.copyfile(source,out/source.name)
licenses = out/'编码器许可证'
shutil.copytree(app/licenses.name,licenses,dirs_exist_ok=True)
files = [exe,out/'初次使用指南.md',out/'V1.2.md']
files.extend(licenses/f.relative_to(app/licenses.name) for f in (app/licenses.name).rglob('*') if f.is_file())
package = out/'Shadowverse-Atelier-v1.2.0-Windows.zip'
tmp = package.with_suffix('.zip.update')
with zipfile.ZipFile(tmp,'w',zipfile.ZIP_DEFLATED,compresslevel=4) as z:
    for f in files:
        z.write(f,f.relative_to(out))
with zipfile.ZipFile(tmp) as z:
    assert z.testzip() is None and z.read(exe.name)==exe.read_bytes()
    assert all('影之工坊数据' not in name for name in z.namelist())
os.replace(tmp,package)
(out/'SHA256.txt').write_text(''.join(hashlib.sha256(p.read_bytes()).hexdigest()+'  '+p.name+'\n' for p in [exe,package]),'utf8')
print('PASS',package)
