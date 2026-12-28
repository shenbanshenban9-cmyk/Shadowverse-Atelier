"""Build the Rust host and package the existing frontend. No Python runtime is distributed."""
import argparse
import hashlib
import json
import os
import re
import runpy
import ssl
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import zipfile

repo = Path(__file__).resolve().parents[1]
workspace = repo.parent
work = workspace / '.work' / 'v12'
checks = runpy.run_path(str(repo / 'maintenance' / 'verify-native-release.py'))
app = repo / 'desktop_app'
env = os.environ.copy()
env['CARGO_TARGET_DIR'] = str(Path(env.get('CARGO_TARGET_DIR', work / 'target')).resolve())
target = Path(env['CARGO_TARGET_DIR']) / 'release'
parser = argparse.ArgumentParser()
parser.add_argument('--package-only', action='store_true')
parser.add_argument('--cloud-test', action='store_true', help='Build a separate, private HTTPS workshop test client')
parser.add_argument('--output', type=Path, help='Stage a full build in an isolated directory')
args = parser.parse_args()
if not args.cloud_test and not (repo / 'workshop_server' / 'server.py').is_file():
    env.setdefault('ATELIER_WORKSHOP_URL', 'https://svatelier.hyw.mom')
code = env.get('ATELIER_TEST_CODE', '')
url = env.get('ATELIER_WORKSHOP_URL', '')
if 'ATELIER_WORKSHOP_URL' in env:
    endpoint = re.fullmatch(r'https://[A-Za-z0-9.-]+(?::(\d{1,5}))?/?', url)
    if not endpoint or not 1 <= int(endpoint[1] or 443) <= 65535:
        parser.error('Invalid HTTPS workshop URL')
    env['ATELIER_WORKSHOP_URL'] = url = url.rstrip('/')
if args.cloud_test:
    if args.package_only or not re.fullmatch('[0-9a-f]{64}', code):
        parser.error('The cloud test requires a full build and a test code')
    if not url:
        parser.error('Invalid HTTPS workshop URL')
    cert = Path(env.get('ATELIER_WORKSHOP_CA', ''))
    if not cert.is_absolute() or not cert.is_file():
        parser.error('Missing workshop CA')
    pem = cert.read_text('ascii').strip()
    if 'PRIVATE KEY' in pem or pem.count('-----BEGIN') != 1 or not ssl.PEM_cert_to_DER_cert(pem):
        parser.error('Expected one public CA certificate')
elif 'ATELIER_TEST_CODE' in env or 'ATELIER_WORKSHOP_CA' in env:
    parser.error('Test configuration is only allowed with --cloud-test')

channel = 'cloud-test' if args.cloud_test else 'release' if url else 'test'
local_test = channel == 'test'
version, default_out, package = checks['package_spec'](channel)
out = args.output.resolve() if args.output else default_out
# Test builds never publish into a stable release root, even with --output.
if channel != 'release':
    if out.parent == workspace and re.fullmatch(r'release-v\d+\.\d+', out.name, re.I):
        out /= channel
    if (out / 'SHA256.txt').exists() or (out / 'SOURCE-MANIFEST.json').exists():
        manifest = out / 'SOURCE-MANIFEST.json'
        if not manifest.is_file() or json.loads(manifest.read_bytes()).get('channel') != channel:
            parser.error('Refusing to replace another release channel with a test build')
elif checks['active_install'](out):
    parser.error('Refusing to replace a live installation or another channel with a release build')
if '影之工坊数据' in out.parts or '创意工坊测试数据' in out.parts or out.resolve() != out:
    parser.error('Invalid build output directory')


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
    for binary, feature in [('atelier-host', ['--features', 'native-host']), ('atelier-web', [])]:
        subprocess.run(['cargo', 'rustc', '--release', '--locked', '-p', 'atelier-web',
                        *feature, '--bin', binary, '--', '-C', 'linker=rust-lld',
                        '-C', 'linker-flavor=ld.lld'], cwd=repo, env=env, check=True)
    subprocess.run(['powershell.exe', '-NoProfile', '-ExecutionPolicy', 'Bypass',
                    '-File', str(repo / 'maintenance' / 'build-legacy-encoder.ps1'),
                    '-Output', str(target / 'legacy-bcn.dll')], cwd=workspace, env=env, check=True)

with tempfile.TemporaryDirectory(prefix='native-package-', dir=work) as folder:
    stage = Path(folder).resolve()
    assert stage.is_relative_to(work.resolve())
    assets = stage / 'assets'
    assets.mkdir()
    shutil.copyfile(target / 'atelier-host.exe', stage / '影之工坊.exe')
    shutil.copyfile(target / 'atelier-web.exe', stage / 'atelier-web.exe')
    shutil.copyfile(target / 'legacy-bcn.dll', stage / 'legacy-bcn.dll')
    copy_webview_loader(stage)
    front = checks['FRONTEND']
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
    # Only the WebView host contains the workshop transport. The helper never carries its code.
    binary = (stage / '影之工坊.exe').read_bytes()
    checks['check_host'](binary, version, channel)
    if url and url.encode() not in binary:
        raise RuntimeError('Client binary does not match requested workshop endpoint')
    if args.cloud_test and (code.encode() not in binary or code.encode() in (stage / 'atelier-web.exe').read_bytes()):
        raise RuntimeError('Unexpected workshop credentials in the client package')
    helpers = set()
    if local_test:
        shutil.copyfile(repo / 'workshop_server' / 'TESTING.md', stage / checks['LOCAL_GUIDE'])
        (stage / 'workshop_local').mkdir()
        for relative in checks['LOCAL_HELPERS']:
            helpers.add(relative)
            shutil.copyfile(repo / 'workshop_server' / Path(relative).name, stage / relative)
    for name in front:
        assert (assets / name).read_bytes() == (app / name).read_bytes()
    paths = sorted(path for path in stage.rglob('*') if path.is_file())
    assert {path.relative_to(stage).as_posix() for path in paths
            if path.suffix.lower() in {'.py', '.pyc', '.pyd'}} == helpers
    assert all('影之工坊数据' not in str(path.relative_to(stage)) for path in paths)
    sizes = {str(path.relative_to(stage)): path.stat().st_size for path in paths}
    checksums = {str(path.relative_to(stage)): hashlib.sha256(path.read_bytes()).hexdigest()
                 for path in paths}
    (stage / 'SOURCE-MANIFEST.json').write_text(json.dumps({
        'version': version, 'channel': channel, 'runtime': 'Rust + WebView2',
        'frontend': front, 'files': checksums, 'sizes': sizes,
    }, ensure_ascii=False, indent=2), 'utf8')
    paths.append(stage / 'SOURCE-MANIFEST.json')
    archive = stage / package
    with zipfile.ZipFile(archive, 'w', zipfile.ZIP_DEFLATED, compresslevel=4) as package:
        for path in paths:
            package.write(path, path.relative_to(stage))
    with zipfile.ZipFile(archive) as package:
        assert package.testzip() is None
        assert package.read('影之工坊.exe') == (target / 'atelier-host.exe').read_bytes()
        assert package.read('atelier-web.exe') == (target / 'atelier-web.exe').read_bytes()
        assert {name for name in package.namelist() if name.lower().endswith(('.py', '.pyc', '.pyd'))} == helpers
    hashed = ['影之工坊.exe', 'atelier-web.exe', 'legacy-bcn.dll', 'WebView2Loader.dll', archive.name]
    sha_file = stage / 'SHA256.txt'
    sha_file.write_text(''.join(
        hashlib.sha256((stage / name).read_bytes()).hexdigest() + '  ' + name + '\n'
        for name in hashed), 'utf8')
    checks['verify'](stage, channel=channel)
    # The launcher refers to the adjacent source checkout. Keep it outside the ZIP.
    if local_test and out == default_out:
        launcher = stage / '启动创意工坊测试版.cmd'
        cmd = (repo / 'workshop_server' / 'launch-local.cmd').read_bytes()
        launcher.write_bytes(cmd.replace(b'"..\\', b'"..\\..\\', 1))
        paths.append(launcher)
    # Preserve a compact cloud distribution after duplicate installations have been removed.
    if channel == 'cloud-test' and out == default_out and checks['packed_cloud_test'](out):
        paths = [stage / checks['MANIFEST']]
    out.mkdir(parents=True, exist_ok=True)
    for path in [*paths, archive, sha_file]:
        destination = out / path.relative_to(stage)
        if destination.parent.resolve() != destination.parent:
            raise RuntimeError('Unexpected link in package output')
        destination.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=destination.parent, suffix='.update', delete=False) as tmp:
            temporary = Path(tmp.name)
        try:
            shutil.copyfile(path, temporary)
            os.replace(temporary, destination)
        finally:
            temporary.unlink(missing_ok=True)
    print('PASS native Windows package', out / archive.name)
