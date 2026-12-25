"""Build the Rust host and package the existing frontend. No Python runtime is distributed."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
import zipfile

repo = Path(__file__).resolve().parents[1]
workspace = repo.parent
work = workspace / '.work' / 'v12'
out = workspace / 'release-v1.2'
app = repo / 'desktop_app'
env = os.environ.copy()
env['CARGO_TARGET_DIR'] = str(Path(env.get('CARGO_TARGET_DIR', work / 'target')).resolve())
target = Path(env['CARGO_TARGET_DIR']) / 'release'
parser = argparse.ArgumentParser()
parser.add_argument('--package-only', action='store_true')
parser.add_argument('--output', type=Path, default=out, help='Stage a full build in an isolated directory')
args = parser.parse_args()
out = args.output.resolve()


def copy_webview_loader(stage):
    # Use the SDK in the locked Cargo dependency, never an unrelated copy on PATH.
    lock = tomllib.loads((repo / 'Cargo.lock').read_text('utf8'))
    [version] = [p['version'] for p in lock['package'] if p['name'] == 'webview2-com-sys']
    name = 'WebView2Loader.dll'
    homes = [Path(env.get('CARGO_HOME', Path.home() / '.cargo')), work / 'cargo']
    candidates = [p for home in homes for p in (home / 'registry' / 'src').glob(
        f'*/webview2-com-sys-{version}/x64/{name}')]
    candidates.extend((target / 'build').glob(f'webview2-com-sys*/**/out/x64/{name}'))
    known = {'0.38.2': '8427b1fc58ec707813e5c0a51eb5d69397bb333250a7b891be4d3b123f1e0f1c'}
    for path in candidates:
        if hashlib.sha256(path.read_bytes()).hexdigest() == known.get(version):
            shutil.copyfile(path, stage / name)
            return
    raise RuntimeError(f'No verified x64 {name} for webview2-com-sys {version}')


work.mkdir(parents=True, exist_ok=True)
if not args.package_only:
    zig = env.get('ZIG') or shutil.which('zig') or str(work / 'cc' / 'ziglang' / 'zig.exe')
    if not Path(zig).is_file():
        raise SystemExit('Set ZIG to the full path of zig.exe or add Zig to PATH')
    for binary, feature in [('atelier-host', ['--features', 'native-host']), ('atelier-web', [])]:
        subprocess.run(['cargo', 'rustc', '--release', '--locked', '-p', 'atelier-web',
                        *feature, '--bin', binary, '--', '-C', 'linker=rust-lld',
                        '-C', 'linker-flavor=ld.lld'], cwd=repo, env=env, check=True)
    subprocess.run(['powershell.exe', '-NoProfile', '-ExecutionPolicy', 'Bypass',
                    '-File', str(repo / 'maintenance' / 'build-legacy-encoder.ps1'),
                    '-Zig', str(Path(zig).resolve()), '-Output', str(target / 'legacy-bcn.dll')], cwd=workspace, env=env, check=True)

with tempfile.TemporaryDirectory(prefix='native-package-', dir=work) as folder:
    stage = Path(folder).resolve()
    assert stage.is_relative_to(work.resolve())
    assets = stage / 'assets'
    assets.mkdir()
    shutil.copyfile(target / 'atelier-host.exe', stage / '影之工坊.exe')
    shutil.copyfile(target / 'atelier-web.exe', stage / 'atelier-web.exe')
    shutil.copyfile(target / 'legacy-bcn.dll', stage / 'legacy-bcn.dll')
    copy_webview_loader(stage)
    front = ['index.html', 'leaders.js', 'mods.css', 'mods.js', 'card_hover.js', 'server_profiles.js',
             'background.js', 'home_background.js', 'field.js', 'voice.js', 'foil.js', 'foil-studio.js', 'foil-studio.css','wallpaper.js','wallpaper.css',
             'candidate.bin', 'home_entry.webp', 'leader_entry.png', 'icon.ico']
    for name in front:
        shutil.copyfile(app / name, assets / name)
    spine = assets / 'hero1223'
    spine.mkdir()
    for name in ['LICENSE', 'spine-player.min.js', 'spine-player.min.css']:
        shutil.copyfile(app / 'hero1223' / name, spine / name)
    shutil.copytree(app / 'audio', assets / 'audio')
    shutil.copytree(app / '编码器许可证', stage / '编码器许可证')
    vendor = repo / 'vendor' / 'legacy-bcn'
    notices = stage / '编码器许可证' / 'legacy-bcn'
    notices.mkdir()
    shutil.copyfile(vendor / 'LICENSE', notices / 'LICENSE')
    shutil.copyfile(vendor / 'README.md', notices / 'README.md')
    # The upstream BC7 source embeds its additional licence notices.
    source = (vendor / 'bc7enc.cpp').read_text('utf8')
    marker = source.rfind('/*')
    if marker >= 0:
        (notices / 'bc7enc-NOTICES.txt').write_text(source[marker:], 'utf8')
    shutil.copyfile(repo / '初次使用指南.md', assets / '初次使用指南.md')
    shutil.copyfile(repo / 'V1.2.md', stage / 'V1.2.md')
    shutil.copyfile(repo / 'BUILD-1.2.md', stage / 'BUILD-1.2.md')
    for name in front:
        assert (assets / name).read_bytes() == (app / name).read_bytes()
    paths = sorted(path for path in stage.rglob('*') if path.is_file())
    assert all(path.suffix.lower() not in {'.py', '.pyc', '.pyd'} for path in paths)
    assert all('影之工坊数据' not in str(path.relative_to(stage)) for path in paths)
    sizes = {str(path.relative_to(stage)): path.stat().st_size for path in paths}
    checksums = {str(path.relative_to(stage)): hashlib.sha256(path.read_bytes()).hexdigest()
                 for path in paths}
    (stage / 'SOURCE-MANIFEST.json').write_text(json.dumps({
        'version': '1.2.1', 'runtime': 'Rust + WebView2',
        'frontend': front, 'files': checksums, 'sizes': sizes,
    }, ensure_ascii=False, indent=2), 'utf8')
    paths.append(stage / 'SOURCE-MANIFEST.json')
    archive = stage / 'Shadowverse-Atelier-v1.2.1-Windows.zip'
    with zipfile.ZipFile(archive, 'w', zipfile.ZIP_DEFLATED, compresslevel=4) as package:
        for path in paths:
            package.write(path, path.relative_to(stage))
    with zipfile.ZipFile(archive) as package:
        assert package.testzip() is None
        assert package.read('影之工坊.exe') == (target / 'atelier-host.exe').read_bytes()
        assert package.read('atelier-web.exe') == (target / 'atelier-web.exe').read_bytes()
        assert all(not name.endswith(('.py', '.pyc', '.pyd')) for name in package.namelist())
    out.mkdir(exist_ok=True)
    for path in paths:
        destination = out / path.relative_to(stage)
        destination.parent.mkdir(parents=True, exist_ok=True)
        temporary = destination.with_name(destination.name + '.update')
        shutil.copyfile(path, temporary)
        os.replace(temporary, destination)
    temporary = out / (archive.name + '.update')
    shutil.copyfile(archive, temporary)
    os.replace(temporary, out / archive.name)
    hashed = ['影之工坊.exe', 'atelier-web.exe', 'legacy-bcn.dll', 'WebView2Loader.dll', archive.name]
    (out / 'SHA256.txt').write_text(''.join(
        hashlib.sha256((out / name).read_bytes()).hexdigest() + '  ' + name + '\n'
        for name in hashed), 'utf8')
    print('PASS native Windows package', out / archive.name)
