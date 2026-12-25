"""Read-only checks for the Windows Rust/WebView2 distribution."""
import argparse
import hashlib
import json
import zipfile
from pathlib import Path, PurePosixPath


REPO = Path(__file__).resolve().parents[1]
DEFAULT = REPO.parent / 'release-v1.2'
MANIFEST = 'SOURCE-MANIFEST.json'
PROGRAMS = {'影之工坊.exe', 'atelier-web.exe', 'legacy-bcn.dll', 'WebView2Loader.dll'}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def logical(name):
    name = name.replace('\\', '/')
    components = name.split('/')
    require(all(part not in ('', '.', '..') and ':' not in part for part in components), name)
    return name


def verify(root, installed=None):
    version = '1.2.1'
    package = f'Shadowverse-Atelier-v{version}-Windows.zip'
    checksums = {}
    for line in (root / 'SHA256.txt').read_text('utf-8-sig').splitlines():
        checksum, name = line.split('  ', 1)
        require(name not in checksums, f'Duplicate checksum for {name}')
        checksums[name] = checksum
    require(set(checksums) == PROGRAMS | {package}, 'Unexpected SHA256.txt entries')
    for name, checksum in checksums.items():
        require(hashlib.sha256((root / name).read_bytes()).hexdigest() == checksum, name)
    with zipfile.ZipFile(root / package) as archive:
        names = archive.namelist()
        require(len(names) == len({logical(n).casefold() for n in names}), 'Duplicate ZIP path')
        require(archive.testzip() is None, 'Damaged ZIP')
        raw = archive.read(MANIFEST)
        manifest = json.loads(raw)
        require(manifest['version'] == version, 'Wrong packaged version')
        files = {logical(n): value for n, value in manifest['files'].items()}
        sizes = {logical(n): value for n, value in manifest['sizes'].items()}
        require(len(files) == len(manifest['files']) and files.keys() == sizes.keys(), 'Invalid manifest')
        require(set(names) == set(files) | {MANIFEST}, 'ZIP does not match manifest')
        required = PROGRAMS | {'assets/index.html', 'assets/candidate.bin', 'assets/icon.ico',
            'assets/audio/vgmstream-cli.exe', 'assets/audio/wav2wem.exe',
            'assets/hero1223/spine-player.min.js', 'assets/初次使用指南.md'}
        require(required.issubset(files), 'Missing ' + str(required - files.keys()))
        for name in names:
            path = PurePosixPath(name)
            require(name in PROGRAMS | {MANIFEST, 'BUILD-1.2.md', 'V1.2.md'}
                    or path.parts[0] in ('assets', '编码器许可证'), f'Unexpected file: {name}')
            require('影之工坊数据' not in path.parts and path.suffix.lower() not in
                    ('.py', '.pyc', '.pyd', '.jks', '.keystore', '.db', '.sqlite'), name)
            content = archive.read(name)
            if name != MANIFEST:
                require(len(content) == sizes[name] and hashlib.sha256(content).hexdigest() == files[name], name)
            for folder in (root, installed):
                if folder is not None:
                    file = (folder / name).resolve()
                    require(file.is_relative_to(folder.resolve()) and file.read_bytes() == content,
                            f'Extracted file differs: {file}')
        for name in manifest['frontend']:
            leaf = logical(name)
            require(archive.read('assets/' + leaf) == (REPO / 'desktop_app' / leaf).read_bytes(),
                    f'Frontend differs from source: {leaf}')
    print(f'PASS Windows {version}, {len(names)} entries, {checksums[package]}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--root', type=Path, default=DEFAULT)
    parser.add_argument('--installed', type=Path, help='Also check files in this extracted copy')
    args = parser.parse_args()
    verify(args.root, args.installed)
