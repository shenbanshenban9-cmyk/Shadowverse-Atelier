"""Offline Windows 5.1 handoff checks. The dummy application has no GUI or network."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest
import zipfile


SOURCE = Path(__file__).resolve().parent
WORK = SOURCE.parent / '.work'
EXE = '影之工坊.exe'
RUNNER = '''
using System;
using System.IO;
using System.Threading;
class Stub {
    static int Main(string[] args) {
        if (args.Length == 0) {
            File.WriteAllText("restarted", "yes");
            return 0;
        }
        for (int i=0; i<800; ++i) {
            if (File.Exists("exit-now")) return 0;
            Thread.Sleep(25);
        }
        return 2;
    }
}
'''


def sha(blob):
    return hashlib.sha256(blob).hexdigest()


@unittest.skipUnless(os.name == 'nt', 'Windows integration')
class UpdateHelperTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        WORK.mkdir(exist_ok=True)
        scratch = tempfile.TemporaryDirectory(dir=WORK, prefix='helper-stub-')
        cls.addClassCleanup(scratch.cleanup)
        work = Path(scratch.name)
        (work/'stub.cs').write_text(RUNNER, 'utf8')
        compiler = Path(os.environ['WINDIR']) / 'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
        subprocess.run([compiler, '/nologo', '/target:exe', 'stub.cs'], cwd=work, timeout=30, check=True,
                       env=dict(os.environ, TEMP=str(work), TMP=str(work)))
        cls.old = (work/'stub.exe').read_bytes()

    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=WORK, prefix='helper-stage-')
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.app = self.root/'test space 工坊'
        self.app.mkdir()
        self.desktop = self.root/'desktop'
        self.desktop.mkdir()
        self.stage = self.root/'AtelierUpdate-RtH5DfQh3uM18A'
        self.stage.mkdir()
        for name in ('install-core.ps1', 'apply-in-app.ps1'):
            code = (SOURCE/name).read_text('utf-8-sig').replace('__ATELIER_INSTALLER_VERSION__', '1.3.1')
            if name == 'install-core.ps1':
                lookup = "[Environment]::GetFolderPath('DesktopDirectory')"
                self.assertIn(lookup, code)
                code = code.replace(lookup, "[IO.Path]::Combine([IO.Path]::GetTempPath(),'desktop')")
            # Keep tests headless even if the worker reports an unexpected error.
            if name == 'apply-in-app.ps1':
                code = code.replace('Show-AtelierUpdateError $failure',
                                    '[IO.File]::WriteAllText((Join-Path $destination "failure"),$failure)')
            (self.stage/name).write_text(code, 'utf-8-sig')
        self.data = ['影之工坊数据/profiles/save', '备份/slot', 'unrelated.txt',
                     '影之工坊数据/settings.json', '影之工坊数据/mod-favorites.json']
        for name in self.data:
            (self.app/name).parent.mkdir(parents=True, exist_ok=True)
            (self.app/name).write_text(name, 'utf8')
        (self.app/EXE).write_bytes(self.old)
        (self.app/'SOURCE-MANIFEST.json').write_text('{"version":"1.2.1"}', 'utf8')
        self.pkg = self.stage/'package.zip'

    def package(self, version='1.3.1', channel='release', binary=None, extra=None):
        files = {EXE: self.old+b'new' if binary is None else binary, 'atelier-web.exe': b'web',
                 'WebView2Loader.dll': b'loader', 'legacy-bcn.dll': b'bcn', 'assets/index.html': b'new'}
        files.update(extra or {})
        info = dict(version=version, channel=channel, runtime='Rust + WebView2',
                    files={name: sha(blob) for name, blob in files.items()})
        with zipfile.ZipFile(self.pkg, 'w') as archive:
            for name, blob in files.items():
                archive.writestr(name, blob)
            archive.writestr('SOURCE-MANIFEST.json', json.dumps(info))
        return sha(self.pkg.read_bytes())

    def launch(self, checksum, *, ready=True, success=True, version='1.3.1'):
        with subprocess.Popen([self.app/EXE, 'parent'], cwd=self.app,
                              creationflags=subprocess.CREATE_NO_WINDOW) as owner:
            try:
                cmd = ['powershell.exe', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'RemoteSigned', '-File',
                       self.stage/'apply-in-app.ps1', '-AppDirectory', self.app,
                       '-ParentId', str(owner.pid), '-Version', version, '-Sha256', checksum]
                with subprocess.Popen(cmd, cwd=self.root, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                      env=dict(os.environ, TEMP=str(self.root), TMP=str(self.root)),
                                      creationflags=subprocess.CREATE_NO_WINDOW) as worker:
                    try:
                        deadline = time.monotonic()+12
                        while not (self.stage/'ready').is_file() and worker.poll() is None:
                            if time.monotonic() >= deadline:
                                self.fail('ready timeout')
                            time.sleep(.04)
                        handoff = (self.stage/'ready').is_file()
                        self.assertIsNone(owner.poll())
                        self.assertEqual((self.app/EXE).read_bytes(), self.old)
                        self.assertFalse((self.app/'restarted').exists())
                    finally:
                        (self.app/'exit-now').touch()
                    log, _ = worker.communicate(timeout=12)
                    reason = self.stage/'error.txt'
                    if (self.app/'failure').is_file():
                        reason = self.app/'failure'
                    msg = reason.read_text('utf8') if reason.exists() else repr(log[:500])
                    self.assertEqual(handoff, ready, msg)
                    self.assertEqual(worker.returncode, 0 if success else 1, msg)
                    if not ready:
                        self.assertTrue(reason.is_file(), msg)
                        self.assertFalse((self.app/'restarted').exists())
            finally:
                (self.app/'exit-now').touch()
        if ready:
            deadline = time.monotonic()+4
            while not (self.app/'restarted').exists() and time.monotonic() < deadline:
                time.sleep(.04)
            self.assertTrue((self.app/'restarted').is_file())
            self.assertEqual((self.app/'failure').is_file(), not success)
        for name in self.data:
            self.assertEqual((self.app/name).read_text('utf8'), name)
        if not success:
            self.assertEqual((self.app/EXE).read_bytes(), self.old)
            self.assertFalse((self.app/'.atelier-install.json').exists())

    def old_link(self):
        old = self.desktop/'影之工坊 1.2.1.lnk'
        cmd = ("$ErrorActionPreference='Stop';$shell=New-Object -ComObject WScript.Shell;"
               "$link=$shell.CreateShortcut($env:LINK_FILE);$link.TargetPath=$env:APP_FILE;"
               "$link.IconLocation=$env:APP_FILE+',0';$link.WorkingDirectory=$env:APP_DIR;$link.Save()")
        subprocess.run(['powershell.exe', '-NoProfile', '-NonInteractive', '-Command', cmd],
                       env=dict(os.environ, LINK_FILE=str(old), APP_FILE=str(self.app/EXE), APP_DIR=str(self.app)),
                       cwd=self.root, creationflags=subprocess.CREATE_NO_WINDOW, check=True, timeout=15)
        return old

    def test_shortcut_collision_does_not_rollback_update(self):
        old = self.old_link()
        occupied = self.desktop/'影之工坊 1.3.1.lnk'
        occupied.write_bytes(b'keep')
        self.launch(self.package())
        self.assertTrue(old.exists())
        self.assertEqual(occupied.read_bytes(), b'keep')
        self.assertEqual((self.app/EXE).read_bytes(), self.old+b'new')

    def test_migrate_shortcut(self):
        old = self.old_link()
        original = old.read_bytes()
        self.launch(self.package())
        new = self.desktop/'影之工坊 1.3.1.lnk'
        self.assertEqual(list(self.desktop.iterdir()), [new])
        self.assertEqual(new.read_bytes(), original)

    def test_upgrade(self):
        digest = self.package()
        self.launch(digest)
        self.assertEqual(list(self.desktop.iterdir()), [])
        self.assertEqual((self.app/EXE).read_bytes(), self.old+b'new')
        self.assertFalse(self.stage.exists())
        record = json.loads((self.app/'.atelier-install.json').read_text('utf-8-sig'))
        self.assertEqual((record['version'], record['sha256']), ('v1.3.1', digest))

    def test_foreign_file_untouched(self):
        foreign = self.stage/'unknown'
        foreign.write_bytes(b'keep')
        self.launch(self.package())
        self.assertEqual(foreign.read_bytes(), b'keep')
        self.assertFalse(self.pkg.exists())

    def test_bad_digest(self):
        self.package()
        self.launch('0'*64, ready=False, success=False)

    def test_four_part_upgrade(self):
        old = self.old_link()
        original = old.read_bytes()
        (self.app/'SOURCE-MANIFEST.json').write_text('{"version":"1.3.3"}', 'utf8')
        self.launch(self.package(version='1.3.3.1'), version='1.3.3.1')
        new = self.desktop/'影之工坊 1.3.3.1.lnk'
        self.assertEqual(list(self.desktop.iterdir()), [new])
        self.assertEqual(new.read_bytes(), original)

    def test_wrong_version(self):
        self.launch(self.package(version='1.3.0'), ready=False, success=False)

    def test_bad_channel(self):
        self.launch(self.package(channel='cloud-test'), ready=False, success=False)

    def test_data_in_archive(self):
        self.launch(self.package(extra={'影之工坊数据/save': b'x'}), ready=False, success=False)

    def test_newer_installed(self):
        (self.app/'SOURCE-MANIFEST.json').write_text('{"version":"1.4.0"}', 'utf8')
        self.launch(self.package(), ready=False, success=False)

    def test_locked_file_reopens_original(self):
        lock = self.app/'legacy-bcn.dll'
        lock.write_bytes(b'original')
        with lock.open('rb'):
            self.launch(self.package(), success=False)
        self.assertEqual(lock.read_bytes(), b'original')

    def test_cannot_launch_new_version_restores_original(self):
        old = self.old_link()
        original = old.read_bytes()
        self.launch(self.package(binary=b'MZ invalid EXE'), success=False)
        self.assertEqual(list(self.desktop.iterdir()), [old])
        self.assertEqual(old.read_bytes(), original)
        self.assertFalse((self.app/'atelier-web.exe').exists())


if __name__ == '__main__':
    unittest.main()
