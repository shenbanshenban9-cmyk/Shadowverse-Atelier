"""Offline channel checks with synthetic, non-executable packages under .work."""
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile


HERE = Path(__file__).resolve().parent
WORK = HERE.parents[1] / '.work'


class NativeRelease(unittest.TestCase):
    def setUp(self):
        WORK.mkdir(exist_ok=True)
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory(dir=WORK, prefix='pc-channel-')))
        self.repo = self.root / 'fixture'
        maintenance = self.repo / 'maintenance'
        maintenance.mkdir(parents=True)
        for script in ('verify-native-release.py', 'build-native-release.py'):
            shutil.copyfile(HERE / script, maintenance / script)
        (self.repo / 'Cargo.toml').write_text('[workspace.package]\nversion = "8.17.6"\n', 'utf-8')
        self.checks = runpy.run_path(str(maintenance / 'verify-native-release.py'))
        self.verify = self.checks['verify']
        self.spec = self.checks['package_spec']
        self.front = self.repo / 'desktop_app'
        self.guide = self.repo / '初次使用指南.md'
        self.guide.write_text('# 影之工坊 8.17.6 · Windows 使用指南\n\n## 首次设置\n', 'utf-8')
        self.front.mkdir()
        for name in self.checks['FRONTEND']:
            (self.front / name).write_bytes(b'fixture')

    def test_release_isolates_live_install(self):
        version, root, package = self.spec()
        self.assertEqual(root, self.root / 'release-v8.17')
        root.mkdir()
        manifest = root / 'SOURCE-MANIFEST.json'
        manifest.write_text('{"channel":"cloud-test"}', 'utf-8')
        spec = (version, root / 'candidate-v8.17.6', package)
        self.assertEqual(self.spec(), spec)
        self.assertEqual(self.spec('cloud-test')[1], root / 'cloud-test')
        manifest.write_text('{"channel":"release"}', 'utf-8')
        (root / '影之工坊数据').mkdir()
        self.assertEqual(self.spec(), spec)

    def fixture(self, channel, *, binary=None, declared=None, extra=None):
        version, folder, package = self.spec(channel)
        folder.mkdir(parents=True, exist_ok=True)
        pe = b'MZ' + bytes(58) + (64).to_bytes(4, 'little') + b'PE\0\0\x64\x86'
        marker = {
            'release': b'',
            'test': ' 测试版'.encode() + b' sidecar.py',
            'cloud-test': ' 云端测试版'.encode() + b' X-Atelier-Test -----BEGIN CERTIFICATE-----',
        }[binary or channel]
        files = {name: pe for name in self.checks['PROGRAMS']}
        files['影之工坊.exe'] += f'影之工坊 v{version}'.encode() + marker
        for name in self.checks['FRONTEND'] + ['audio/vgmstream-cli.exe', 'audio/wav2wem.exe',
                'hero1223/spine-player.min.js']:
            files['assets/' + name] = b'fixture'
        files['assets/初次使用指南.md'] = self.guide.read_bytes()
        if channel == 'test':
            for name in self.checks['LOCAL_HELPERS'] | {self.checks['LOCAL_GUIDE']}:
                files[name] = b'fixture'
        if extra:
            files[extra] = b'fixture'
        manifest = dict(version=version, channel=declared or channel, runtime='Rust + WebView2',
                        frontend=self.checks['FRONTEND'],
                        files={k: hashlib.sha256(v).hexdigest() for k, v in files.items()},
                        sizes={k: len(v) for k, v in files.items()})
        files[self.checks['MANIFEST']] = json.dumps(manifest).encode()
        with zipfile.ZipFile(folder / package, 'w') as archive:
            for name, data in files.items():
                archive.writestr(name, data)
                (folder / name).parent.mkdir(exist_ok=True, parents=True)
                (folder / name).write_bytes(data)
        lines = [hashlib.sha256((folder / name).read_bytes()).hexdigest() + '  ' + name
                 for name in sorted(self.checks['PROGRAMS'] | {package})]
        (folder / 'SHA256.txt').write_text('\n'.join(lines), 'utf-8')
        return folder / package

    def test_channels_and_cargo_version(self):
        release = self.root / 'release-v8.17'
        for channel in ('release', 'test', 'cloud-test'):
            with self.subTest(channel=channel):
                zip_path = self.fixture(channel)
                suffix = '' if channel == 'release' else '-' + channel
                self.assertEqual(zip_path.parent, release if not suffix else release / channel)
                self.assertEqual(zip_path.name, 'Shadowverse-Atelier-v8.17.6-Windows' + suffix + '.zip')
                self.assertEqual(self.verify(channel=channel), zip_path)
        self.assertEqual(self.verify(), self.verify(release, release))

    def test_windows_guide_must_match_source_and_version(self):
        folder = self.fixture('release').parent
        self.verify(folder)
        self.guide.write_text(self.guide.read_text('utf-8') + '新增内容', 'utf-8')
        with self.assertRaisesRegex(ValueError, 'guide differs from source'):
            self.verify(folder)
        self.guide.write_text('# 影之工坊 8.17.5 · Windows 使用指南\n', 'utf-8')
        self.fixture('release')
        with self.assertRaisesRegex(ValueError, 'Wrong Windows guide version'):
            self.verify(folder)

    def test_mislabeled_and_private_files(self):
        for invalid in ({'declared': 'test'}, {'binary': 'cloud-test'}, {'binary': 'test'},
                        {'extra': 'assets/影之工坊数据/draft.json'}, {'extra': 'assets/test.pem'},
                        {'extra': 'workshop_local/server.py'}):
            with self.subTest(options=invalid):
                folder = self.fixture('release', **invalid).parent
                with self.assertRaises(ValueError):
                    self.verify(folder, folder)

    def test_local_server_header_never_enables_client_test_credentials(self):
        source = self.repo / 'workshop_server' / 'server.py'
        source.parent.mkdir()
        server = b'values = headers.get_all("X-Atelier-Test") or []'
        source.write_bytes(server)
        check = self.checks['check_host']
        host = '影之工坊 v8.17.6 测试版 sidecar.py '.encode()
        check(host + server, '8.17.6', 'test')
        for invalid in (server[1:], server + server, server + b' X-Atelier-Test: secret'):
            with self.assertRaisesRegex(ValueError, 'test header'):
                check(host + invalid, '8.17.6', 'test')

    def test_checksum_and_checkout(self):
        path = self.fixture('release')
        (self.front / 'workshop.js').write_bytes(b'changed')
        with self.assertRaisesRegex(ValueError, 'Frontend'):
            self.verify()
        (self.front / 'workshop.js').write_bytes(b'fixture')
        with path.open('ab') as stream:
            stream.write(b'unexpected')
        with self.assertRaisesRegex(ValueError, 'Windows.zip'):
            self.verify()

    def test_cloud_archive_without_second_installation(self):
        full = self.fixture('cloud-test').parent
        packed = self.root / 'archive'
        packed.mkdir()
        for leaf in (self.spec('cloud-test')[2], 'SHA256.txt', 'SOURCE-MANIFEST.json'):
            shutil.copyfile(full / leaf, packed / leaf)
        self.verify(packed, full, channel='cloud-test')
        sha = packed / 'SHA256.txt'
        lines = sha.read_text().splitlines()
        i = next(i for i, line in enumerate(lines) if line.endswith('atelier-web.exe'))
        lines[i] = '0' * 64 + lines[i][64:]
        sha.write_text('\n'.join(lines))
        with self.assertRaisesRegex(ValueError, 'Program checksum'):
            self.verify(packed, channel='cloud-test')
        shutil.copyfile(full / 'SHA256.txt', sha)
        (full / 'assets/index.html').write_bytes(b'changed')
        with self.assertRaisesRegex(ValueError, 'Extracted file'):
            self.verify(packed, full, channel='cloud-test')

    def test_test_build_cannot_overwrite_release(self):
        # An arbitrary custom staging path must not evade the channel guard.
        # A checkout without the local backend defaults to the HTTPS client.
        (self.repo / 'workshop_server').mkdir()
        (self.repo / 'workshop_server' / 'server.py').touch()
        out = self.root / 'custom'
        out.mkdir()
        (out / 'SOURCE-MANIFEST.json').write_text('{"channel":"release"}', 'utf-8')
        (out / 'SHA256.txt').write_bytes(b'keep')
        env = {k: v for k, v in os.environ.items() if not k.startswith('ATELIER_')}
        check = subprocess.run([sys.executable, '-B', str(self.repo / 'maintenance' / 'build-native-release.py'),
                                '--package-only', '--output', str(out)], env=env, capture_output=True)
        self.assertEqual(check.returncode, 2)
        self.assertIn(b'Refusing to replace another release channel', check.stderr)
        self.assertEqual((out / 'SHA256.txt').read_bytes(), b'keep')


if __name__ == '__main__':
    unittest.main()
