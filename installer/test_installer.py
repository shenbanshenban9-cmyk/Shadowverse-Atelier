"""Offline checks using only synthetic packages in an isolated .work tree."""
import base64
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


SOURCE = Path(__file__).resolve().parent
WORK = SOURCE.parent / '.work'
BAT = 'Shadowverse-Atelier-Installer.bat'
PACKAGE = 'Shadowverse-Atelier-v1.7.9-Windows.zip'


def digest(data):
    return hashlib.sha256(data).hexdigest()


class InstallerTest(unittest.TestCase):
    def setUp(self):
        WORK.mkdir(exist_ok=True)
        tmp = tempfile.TemporaryDirectory(prefix='installer-version-', dir=WORK)
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.native = self.root / 'rewrite-v1.2'
        self.release = self.root / 'release-v1.7'
        self.release.mkdir()
        (self.native / 'installer').mkdir(parents=True)
        for name in ('build_installer.py', 'install-core.ps1', 'install-ui.ps1'):
            shutil.copyfile(SOURCE / name, self.native / 'installer' / name)
        verifier = Path('rewrite-v1.2/maintenance/verify-native-release.py')
        (self.root / verifier).parent.mkdir(parents=True)
        shutil.copyfile(SOURCE.parent / 'maintenance' / verifier.name, self.root / verifier)
        (self.native / 'Cargo.toml').write_text('[workspace.package]\nversion = "1.7.9"\n', 'utf8')
        self.checks = runpy.run_path(str(self.root / verifier))

    def cli(self, *args, ok=True):
        result = subprocess.run(
            [sys.executable, '-B', '-X', 'utf8', self.native / 'installer/build_installer.py', *args],
            cwd=self.root, capture_output=True, encoding='utf8', timeout=20)
        self.assertEqual(result.returncode, 0 if ok else 2, result.stdout + result.stderr)
        return result.stdout + result.stderr

    def fixture(self, channel='release', extra=None):
        # Inert byte strings with the headers the native verifier expects.
        header = b'MZ'.ljust(60, b'\0') + (64).to_bytes(4, 'little') + b'PE\0\0\x64\x86'
        files = {name: header for name in self.checks['PROGRAMS']}
        files['影之工坊.exe'] += '影之工坊 v1.7.9'.encode()
        (self.native / 'desktop_app').mkdir(exist_ok=True)
        for name in self.checks['FRONTEND']:
            (self.native / 'desktop_app' / name).write_bytes(b'asset')
            files['assets/' + name] = b'asset'
        guide = '# 影之工坊 1.7.9 · Windows 使用指南\n'.encode()
        (self.native / '初次使用指南.md').write_bytes(guide)
        files['assets/初次使用指南.md'] = guide
        for name in ('audio/vgmstream-cli.exe', 'audio/wav2wem.exe',
                     'hero1223/spine-player.min.js'):
            files['assets/' + name] = b'test'
        files.update(extra or {})
        manifest = dict(version='1.7.9', channel=channel, runtime='Rust + WebView2',
                        frontend=self.checks['FRONTEND'],
                        files={k.replace('/', '\\'): digest(v) for k, v in files.items()},
                        sizes={k.replace('/', '\\'): len(v) for k, v in files.items()})
        files['SOURCE-MANIFEST.json'] = json.dumps(manifest, ensure_ascii=False).encode()
        with zipfile.ZipFile(self.release / PACKAGE, 'w') as archive:
            for name, data in files.items():
                (self.release / name).parent.mkdir(parents=True, exist_ok=True)
                (self.release / name).write_bytes(data)
                archive.writestr(name, data)
        names = self.checks['PROGRAMS'] | {PACKAGE}
        (self.release / 'SHA256.txt').write_text(''.join(
            f'{digest((self.release / name).read_bytes())}  {name}\n' for name in names), 'utf8')

    def test_default_and_readonly(self):
        self.fixture()
        before = {file: file.read_bytes() for file in self.release.rglob('*') if file.is_file()}
        self.assertIn('PASS installer v1.7.9', self.cli('--check'))
        self.assertFalse((self.release / BAT).exists())
        self.cli()
        blob = (self.release / BAT).read_bytes()
        self.assertEqual(blob, (self.release / '影之工坊安装器.bat').read_bytes())
        self.assertIn("AtelierInstallerVersion = '1.7.9'", blob.decode())
        self.assertIn(digest(blob), (self.release / 'SHA256-Installer.txt').read_text('utf8'))
        self.cli(ok=False)
        self.assertIn('built', self.cli('--check'))
        (self.release / BAT).write_bytes(b'changed')
        self.assertIn(BAT, self.cli('--check', ok=False))
        for file, data in before.items():
            self.assertEqual(file.read_bytes(), data)

    def test_no_fallback_to_tests_or_data(self):
        (self.release / PACKAGE.replace('.zip', '-test.zip')).write_bytes(b'test')
        self.assertIn(PACKAGE, self.cli(ok=False))
        self.fixture('cloud-test')
        # The live test client owns the root. Neither its ZIP nor a renamed
        # test package in the official candidate folder may be used.
        live = self.release
        self.release = live / 'candidate-v1.7.9'
        self.assertIn(str(self.release / PACKAGE), self.cli(ok=False))
        self.assertFalse(self.release.exists())
        self.release.mkdir()
        self.fixture('cloud-test')
        self.assertIn('Wrong packaged channel', self.cli(ok=False))
        self.fixture(extra={'影之工坊数据/settings.json': b'unrelated'})
        self.assertIn('影之工坊数据', self.cli(ok=False))
        self.assertFalse((self.release / BAT).exists())
        self.assertFalse((live / BAT).exists())

    def test_valid_candidate_leaves_live_test_client_alone(self):
        self.fixture('cloud-test')
        live = self.release
        (live / BAT).write_bytes(b'keep')
        before = {p:p.read_bytes() for p in live.rglob('*') if p.is_file()}
        self.release = live / 'candidate-v1.7.9'
        self.release.mkdir()
        self.fixture()
        self.cli()
        self.assertTrue((self.release / BAT).is_file())
        self.assertIn('built', self.cli('--check'))
        for path, data in before.items():
            self.assertEqual(path.read_bytes(), data)

    def test_standalone_and_collision(self):
        self.cli('--standalone', 'cloud-test', ok=False)
        self.cli('--standalone', '影之工坊数据', ok=False)
        self.cli('--standalone', str(self.release), ok=False)
        (self.root / '影之工坊安装器.bat').write_bytes(b'old')
        self.cli('--standalone', '.', ok=False)
        self.assertEqual((self.root / '影之工坊安装器.bat').read_bytes(), b'old')
        self.assertFalse((self.root / BAT).exists())
        self.cli('--standalone', 'separate')
        self.assertTrue((self.root / 'separate' / BAT).is_file())

    @unittest.skipUnless(shutil.which('powershell.exe'), 'Requires Windows PowerShell')
    def test_powershell_helpers_only(self):
        self.fixture()
        self.cli()
        for name in ('ok', 'bad', 'unsafe'):
            (self.root / name).mkdir()
        (self.release / PACKAGE).rename(self.root / 'ok.zip')
        self.fixture('cloud-test')
        (self.release / PACKAGE).rename(self.root / 'bad.zip')
        self.fixture(extra={'影之工坊数据/settings.json': b'cannot install'})
        (self.release / PACKAGE).rename(self.root / 'unsafe.zip')
        # Only load functions. No installation, network, UI or launch of the generated BAT.
        code = r"""
$ErrorActionPreference='Stop'
$source=[IO.File]::ReadAllText((Join-Path $pwd 'release-v1.7\Shadowverse-Atelier-Installer.bat'))
$payload=($source -split '(?m)^:__ATELIER_POWERSHELL__\r?$',2)[1]
$null=[scriptblock]::Create($payload)
. ([scriptblock]::Create(($payload -split '(?m)^#==ATELIER_UI==\r?$',2)[0]))
function Reject([scriptblock]$check) { try { & $check } catch { return }; throw 'Expected refusal' }
function Asset($tag,$name) {
    $url='https://github.com/'+$script:AtelierRepo+'/releases/download/'+$tag+'/'+$name
    return @{name=$name;browser_download_url=$url}
}
$tag='v1.7.9'
$zip='Shadowverse-Atelier-v1.7.9-Windows.zip'
$test=Asset $tag 'Shadowverse-Atelier-v1.7.9-Windows-cloud-test.zip'
$server=Asset $tag 'Shadowverse-Atelier-v1.7.9-workshop-delta-server.zip'
$chosen=Select-InstallAssets @{tag_name=$tag;assets=@($test,$server,(Asset $tag $zip))}
if ($chosen.Asset.name -ne $zip) { throw 'Wrong release selected' }
Reject { Select-InstallAssets @{tag_name=$tag;assets=@($test,$server)} }
Reject { Select-InstallAssets @{tag_name=$tag;assets=@((Asset 'v1.7.8' $zip))} }
Reject { Select-InstallAssets @{tag_name='v1.2.0';assets=@((Asset 'v1.2.0' 'Shadowverse-Atelier-v1.2.0-Windows.zip'))} }
Reject { Get-InstallDirectory (Join-Path $pwd '影之工坊数据\foo') }
Reject { Get-InstallDirectory (Join-Path $pwd 'cloud-test\custom') }
$testDir=Join-Path $pwd 'old-beta'
$null=[IO.Directory]::CreateDirectory($testDir)
[IO.File]::WriteAllText((Join-Path $testDir 'SOURCE-MANIFEST.json'),'{"channel":"cloud-test","version":"1.3.0"}')
function Get-LatestInstallRelease { throw 'Unexpected network call' }
foreach ($action in @('install','update')) {
    if ($action -eq 'update') { [IO.File]::WriteAllText((Join-Path $testDir '影之工坊.exe'),'MZ') }
    $guard=New-InstallState
    Invoke-AtelierInstall @{Directory=$testDir;Action=$action} $guard
    if ($guard.Result.Success -or $guard.Result.Error -notmatch '另选空目录') { throw "Channel guard failed: $($guard.Result.Error)" }
    try { $null=Get-InstalledVersion $testDir; throw 'Missing protection' }
    catch { if (-not $_.Exception.Data['AtelierTestChannel']) { throw } }
}
$state=New-InstallState
$null=Expand-InstallArchive (Join-Path $pwd 'ok.zip') (Join-Path $pwd 'ok') $state $tag
if ((Get-InstalledVersion (Join-Path $pwd 'ok')).ToString(3) -ne '1.7.9') { throw 'No manifest version' }
$desk=(New-Item -ItemType Directory -Path (Join-Path $pwd 'desktop')).FullName
# WScript.Shell inspects the icon target. Use a real inert PE, not the partial
# header used in the ZIP extraction tests. The executable is never launched.
$app=(New-Item -ItemType Directory -Path (Join-Path $pwd 'shortcut app')).FullName
Copy-Item -LiteralPath (Join-Path $pwd 'ok\SOURCE-MANIFEST.json') -Destination $app
Add-Type -TypeDefinition 'class LinkTest { public static void Main() {} }' -OutputAssembly (Join-Path $app '影之工坊.exe') -OutputType ConsoleApplication
$entry=Join-Path $desk '影之工坊 1.7.9.lnk'
New-InstallShortcut $app $desk
$shell=New-Object -ComObject WScript.Shell
if ($shell.CreateShortcut($entry).TargetPath -ne (Join-Path $app '影之工坊.exe')) { throw 'Wrong shortcut target' }
$before=Get-InstallFileHash $entry
Rename-Item -LiteralPath $entry -NewName '影之工坊.lnk'
New-InstallShortcut $app $desk
New-InstallShortcut $app $desk
if ((Get-InstallFileHash $entry) -ne $before -or @(Get-ChildItem -LiteralPath $desk).Count -ne 1) { throw 'Not idempotent' }
Rename-Item -LiteralPath $entry -NewName '我的工坊.lnk'
foreach ($version in '1.0.1','1.0.2','1.0.3') {
    $file=Join-Path $desk ('影之工坊 '+$version+'.lnk')
    $link=$shell.CreateShortcut($file)
    $link.TargetPath=Join-Path $app '影之工坊.exe'
    if ($version -eq '1.0.1') { $link.Arguments='--custom' }
    if ($version -eq '1.0.2') { $link.TargetPath=Join-Path $pwd 'other.exe' }
    $link.Save()
    if ($version -eq '1.0.3') { [IO.File]::SetAttributes($file,[IO.FileAttributes]::Hidden) }
}
New-InstallShortcut $app $desk -ExistingOnly
if (Test-Path -LiteralPath $entry) { throw 'Custom, hidden or unrelated shortcuts must stay unchanged' }
New-InstallShortcut $app $desk
if (@(Get-ChildItem -LiteralPath $desk -Force).Count -ne 5) { throw 'An unrelated shortcut was overwritten' }
Reject { Expand-InstallArchive (Join-Path $pwd 'bad.zip') (Join-Path $pwd 'bad') $state $tag }
Reject { Expand-InstallArchive (Join-Path $pwd 'unsafe.zip') (Join-Path $pwd 'unsafe') $state $tag }
if (Test-Path -LiteralPath (Join-Path $pwd 'unsafe\影之工坊数据')) { throw 'Unexpected user data' }
Write-Output 'PASS'
"""
        result = subprocess.run(
            ['powershell.exe', '-NoProfile', '-NonInteractive', '-EncodedCommand',
             base64.b64encode(code.encode('utf-16le')).decode()],
            cwd=self.root, env=dict(os.environ, TEMP=str(self.root), TMP=str(self.root)),
            capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr.decode(errors='replace'))
        self.assertIn(b'PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
