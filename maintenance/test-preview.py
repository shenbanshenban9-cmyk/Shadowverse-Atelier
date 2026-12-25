"""Run against an EXE archive, without launching the UI or opening a game."""
from pathlib import Path
from tempfile import TemporaryDirectory
from PyInstaller.archive.readers import CArchiveReader
import io, os, sys, importlib.util

repo = Path(__file__).resolve().parents[1]
sys.path.insert(0,str(repo.parent/'desktop_app/lib'))
from PIL import Image
exe = repo.parent/'release-v1.2'/'影之工坊.exe'
work = repo.parent/'.work'/'v12'
work.mkdir(parents=True,exist_ok=True)
with TemporaryDirectory(dir=work,ignore_cleanup_errors=True) as folder:
    dll = Path(folder)/'atelier_preview.dll'
    dll.write_bytes(CArchiveReader(str(exe)).extract(dll.name))
    source = repo/'desktop_app'/'native_preview.py'
    scope = dict(__file__=str(dll.with_suffix('.py')))
    exec(compile(source.read_bytes(),str(source),'exec'),scope)
    native = scope['_run']
    assert native is not None
    def checked(*args):
        size = native(*args)
        assert size
        return size
    scope['_run']=checked
    original = Image.open(repo/'desktop_app/home_entry.webp').convert('RGBA')
    alpha = Image.linear_gradient('L').resize(original.size)
    for image in (original,Image.merge('RGBA',(*original.split()[:3],alpha))):
        for size in ((424,512),(848,1024)):
            expected = image.resize(size,Image.Resampling.LANCZOS)
            assert scope['resize'](image,size).tobytes()==expected.tobytes()
    for height in (3,8,19,44):
        image=Image.new('RGBA',(32,60),'white')
        image.paste('red',(4,5,27,5+height))
        buf=io.BytesIO()
        image.save(buf,'PNG')
        got=Image.open(io.BytesIO(scope['trim'](buf.getvalue())))
        expected=image.crop((0,5,32,5+height)) if height>=8 else image
        assert got.size==expected.size and got.tobytes()==expected.tobytes()
    if os.name=='nt':
        import _ctypes
        _ctypes.FreeLibrary(native._objects['0']._handle)
print('PASS packaged Rust previews and trim')
