"""Read-only checks for the Windows Rust/WebView2 distribution."""
import argparse
import hashlib
import json
import re
import tomllib
import zipfile
from pathlib import Path, PurePosixPath


REPO = Path(__file__).resolve().parents[1]
MANIFEST = 'SOURCE-MANIFEST.json'
PROGRAMS = {'影之工坊.exe', 'atelier-web.exe', 'legacy-bcn.dll', 'WebView2Loader.dll'}
CHANNELS = ('release', 'cloud-test', 'test')
FRONTEND = [
    'index.html', 'leaders.js', 'mods.css', 'mods.js', 'workshop.js', 'workshop.css',
    'motion.js', 'motion.css', 'card_hover.js', 'server_profiles.js', 'background.js',
    'stage-preview.js', 'stage-preview.css', 'home_background.js', 'field-guide.js', 'field.js', 'voice.js',
    'foil.js', 'foil-studio.js', 'foil-studio.css', 'wallpaper.js', 'wallpaper.css',
    'candidate.bin', 'home_entry.webp', 'leader_entry.png', 'icon.ico',
]
LOCAL_HELPERS = {
    'workshop_local/' + name for name in (
        'sidecar.py', 'server.py', 'packages.py', 'accounts.py', 'moderation.py',
        'staff_catalog.py', 'verification.py', 'tencent_mail.py',
    )
}
LOCAL_GUIDE = '创意工坊测试说明.md'


def require(condition, message):
    if not condition:
        raise ValueError(message)


def active_install(folder):
    """Keep release builds out of a live client, including a portable test install."""
    if any((folder / name).exists() for name in ('影之工坊数据', '创意工坊测试数据')):
        return True
    manifest = folder / MANIFEST
    if manifest.is_file():
        return json.loads(manifest.read_bytes()).get('channel') != 'release'
    return (folder / '影之工坊.exe').exists()


def package_spec(channel='release'):
    """Shared with build-native-release.py. No build, environment or network access."""
    require(channel in CHANNELS, 'Invalid Windows package channel')
    with (REPO / 'Cargo.toml').open('rb') as f:
        version = tomllib.load(f)['workspace']['package']['version'].replace('+', '.')
    require(re.fullmatch(r'\d+\.\d+\.\d+(?:\.\d+)?', version), 'Expected a numeric Cargo release version')
    root = REPO.parent / ('release-v' + '.'.join(version.split('.')[:2]))
    suffix = ''
    if channel != 'release':
        root /= channel
        suffix = '-' + channel
    elif (root / f'candidate-v{version}').exists() or active_install(root):
        root /= f'candidate-v{version}'
    return version, root, f'Shadowverse-Atelier-v{version}-Windows{suffix}.zip'


def check_host(binary, version, channel):
    title = f'影之工坊 v{version}'.encode()
    cloud = channel == 'cloud-test'
    local = channel == 'test'
    require(title in binary, 'Host title does not match Cargo version')
    require(((title + ' 云端测试版'.encode()) in binary) == cloud and
            ((title + ' 测试版'.encode()) in binary) == local, 'Host title does not match channel')
    # The local host embeds the complete sidecar source to authenticate it
    # before launch. Only that exact copy may mention the server's header.
    if local and b'X-Atelier-Test' in binary:
        source = REPO / 'workshop_server' / 'server.py'
        require(source.is_file(), 'Missing local workshop source')
        binary = binary.replace(source.read_bytes(), b'', 1)
    require((b'X-Atelier-Test' in binary) == cloud, 'Unexpected workshop test header configuration')
    require((b'sidecar.py' in binary) == local, 'Unexpected local workshop transport')
    if cloud:
        require(b'-----BEGIN CERTIFICATE-----' in binary, 'Missing test CA')


def logical(name):
    name = name.replace('\\', '/')
    components = name.split('/')
    require(all(part not in ('', '.', '..') and ':' not in part for part in components), name)
    return name


def packed_cloud_test(root):
    """A distribution can keep the ZIP and both manifests without a second runnable client."""
    return ((root / MANIFEST).is_file() and (root / 'SHA256.txt').is_file() and
            not any((root / name).exists() for name in PROGRAMS | {'assets', '编码器许可证'}))


def verify(root=None, installed=None, *, channel='release'):
    """Check the ZIP, any extracted files and the optional installation without starting the app."""
    version, default, package = package_spec(channel)
    root = default if root is None else Path(root).resolve()
    installed = Path(installed).resolve() if installed is not None else None
    local = channel == 'test'
    packed = channel == 'cloud-test' and packed_cloud_test(root)
    checksums = {}
    for line in (root / 'SHA256.txt').read_text('utf-8-sig').splitlines():
        checksum, name = line.split('  ', 1)
        require(name not in checksums and re.fullmatch('[a-f0-9]{64}', checksum),
                f'Invalid or duplicate checksum for {name}')
        checksums[name] = checksum
    require(set(checksums) == PROGRAMS | {package}, 'Unexpected SHA256.txt entries')
    for name, checksum in checksums.items():
        if packed and name in PROGRAMS:
            continue  # Checked below against the actual program bytes inside the ZIP.
        require(hashlib.sha256((root / name).read_bytes()).hexdigest() == checksum, name)
    with zipfile.ZipFile(root / package) as archive:
        names = archive.namelist()
        require(len(names) == len({logical(n).casefold() for n in names}), 'Duplicate ZIP path')
        require(archive.testzip() is None, 'Damaged ZIP')
        raw = archive.read(MANIFEST)
        manifest = json.loads(raw)
        require(manifest['version'] == version, 'Wrong packaged version')
        require(manifest.get('channel') == channel, 'Wrong packaged channel')
        require(manifest.get('runtime') == 'Rust + WebView2', 'Wrong runtime')
        require(sorted(manifest['frontend']) == sorted(FRONTEND), 'Unexpected frontend inventory')
        files = {logical(n): value for n, value in manifest['files'].items()}
        sizes = {logical(n): value for n, value in manifest['sizes'].items()}
        require(len(files) == len(manifest['files']) and len(sizes) == len(manifest['sizes'])
                and files.keys() == sizes.keys() and MANIFEST not in files, 'Invalid manifest')
        require(set(names) == set(files) | {MANIFEST}, 'ZIP does not match manifest')
        required = PROGRAMS | {'assets/index.html', 'assets/candidate.bin', 'assets/icon.ico',
            'assets/audio/vgmstream-cli.exe', 'assets/audio/wav2wem.exe',
            'assets/hero1223/spine-player.min.js', 'assets/初次使用指南.md'}
        if local:
            required |= LOCAL_HELPERS | {LOCAL_GUIDE}
        require(required.issubset(files), 'Missing ' + str(required - files.keys()))
        guide = archive.read('assets/初次使用指南.md')
        require(guide == (REPO / '初次使用指南.md').read_bytes(),
                'Packaged Windows guide differs from source')
        require(guide.decode('utf-8-sig').partition('\n')[0].strip() ==
                f'# 影之工坊 {version} · Windows 使用指南', 'Wrong Windows guide version')
        for name in names:
            path = PurePosixPath(name)
            helper = local and name in LOCAL_HELPERS
            require(name in PROGRAMS | {MANIFEST} or helper or (local and name == LOCAL_GUIDE)
                    or path.parts[0] in ('assets', '编码器许可证'), f'Unexpected file: {name}')
            require(helper or (not {'影之工坊数据', '创意工坊测试数据', 'workshop_local',
                                    'backup', 'backups'}.intersection(p.casefold() for p in path.parts)
                    and path.suffix.lower() not in ('.py', '.pyc', '.pyd', '.jks', '.keystore',
                        '.db', '.sqlite', '.sqlite3', '.pem', '.key', '.env', '.dpapi')), name)
            content = archive.read(name)
            if name in PROGRAMS:
                require(hashlib.sha256(content).hexdigest() == checksums[name], f'Program checksum mismatch: {name}')
                offset = int.from_bytes(content[60:64], 'little')
                require(content[:2] == b'MZ' and content[offset:offset+6] == b'PE\0\0\x64\x86',
                        f'Missing or invalid x64 binary: {name}')
                if name == '影之工坊.exe':
                    check_host(content, version, channel)
                else:
                    require(b'X-Atelier-Test' not in content, f'Test transport in {name}')
            if name != MANIFEST:
                require(len(content) == sizes[name] and hashlib.sha256(content).hexdigest() == files[name], name)
            for folder in (root, installed):
                if folder is root and packed and name != MANIFEST:
                    continue
                if folder is not None:
                    file = (folder / name).resolve()
                    require(file.is_relative_to(folder.resolve()) and file.read_bytes() == content,
                            f'Extracted file differs: {file}')
        for name in manifest['frontend']:
            leaf = logical(name)
            require(archive.read('assets/' + leaf) == (REPO / 'desktop_app' / leaf).read_bytes(),
                    f'Frontend differs from source: {leaf}')
    return root / package


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--channel', choices=CHANNELS, default='release')
    parser.add_argument('--root', type=Path, help='Extracted package directory, defaults to the selected channel')
    parser.add_argument('--installed', type=Path, help='Also check files in this extracted copy')
    args = parser.parse_args()
    package = verify(args.root, args.installed, channel=args.channel)
    print(f'PASS Windows {args.channel} {package.name} {hashlib.sha256(package.read_bytes()).hexdigest()}')
