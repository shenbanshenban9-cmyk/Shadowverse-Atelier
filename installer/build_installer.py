"""Build a standalone UTF-8 BAT with an embedded Windows PowerShell GUI."""
import argparse
import hashlib
from pathlib import Path
import runpy
import zipfile

ROOT = Path(__file__).resolve().parent
VERIFIER = ROOT.parent / 'maintenance' / 'verify-native-release.py'
VERSION_TOKEN = '__ATELIER_INSTALLER_VERSION__'
NAMES = ('Shadowverse-Atelier-Installer.bat', '影之工坊安装器.bat')
header=r'''@echo off
setlocal DisableDelayedExpansion
set "ATELIER_INSTALLER_SELF=%~f0"
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -STA -WindowStyle Hidden -Command "$ErrorActionPreference='Stop';try{$t=[IO.File]::ReadAllText($env:ATELIER_INSTALLER_SELF,[Text.Encoding]::UTF8);$script:InstallerSource=($t -split '(?m)^:__ATELIER_POWERSHELL__\r?$',2)[1];if(-not $script:InstallerSource){throw 'Installer payload missing'};& ([scriptblock]::Create($script:InstallerSource))}catch{Add-Type -AssemblyName System.Windows.Forms;[Windows.Forms.MessageBox]::Show($_.Exception.Message,'Shadowverse Atelier Setup')|Out-Null;exit 1}"
if errorlevel 1 echo Installer could not start. Windows PowerShell 5.1 is required.
exit /b
:__ATELIER_POWERSHELL__
'''


def render(version):
    core = (ROOT / 'install-core.ps1').read_text('utf8')
    ui = (ROOT / 'install-ui.ps1').read_text('utf8')
    if core.count(VERSION_TOKEN) != 1:
        raise ValueError('Expected exactly one installer version placeholder')
    text = header + core.replace(VERSION_TOKEN, version) + '\n#==ATELIER_UI==\n' + ui
    return text.replace('\n', '\r\n').encode('utf8')


def build(standalone=None, *, check=False):
    # Use exactly the Cargo version, release layout and checks used by the native builder.
    checks = runpy.run_path(str(VERIFIER))
    version, release, package = checks['package_spec']('release')
    folder = (standalone or release).resolve()
    protected = {'cloud-test', 'test', '影之工坊数据', '用户数据', '创意工坊测试数据', '备份', 'backup', 'backups'}
    if protected.intersection(part.casefold() for part in folder.parts):
        raise ValueError(f'不能输出到测试或用户数据目录 {folder}')
    if standalone is not None and any(part.casefold().startswith('release-v') for part in folder.parts):
        raise ValueError('--standalone 请指定分发目录以外的独立文件夹')
    if standalone is None:
        if not (release / package).is_file():
            raise FileNotFoundError(f'缺少 Windows 正式包 {release / package}')
        checks['verify'](channel='release')
    payload = render(version)
    digest = hashlib.sha256(payload).hexdigest()
    outputs = {name: payload for name in NAMES}
    outputs['SHA256-Installer.txt'] = ''.join(f'{digest}  {name}\n' for name in NAMES).encode('utf8')
    if check:
        built = any((folder / name).exists() for name in outputs)
        if built:
            for name, expected in outputs.items():
                path = folder / name
                if path.resolve() != path or path.read_bytes() != expected:
                    raise ValueError(f'安装器文件与当前模板或版本不一致 {path}')
        print(f'PASS installer v{version} / {package} / {"built" if built else "template only"}')
        return
    for name in outputs:
        if (folder / name).exists():
            raise FileExistsError(f'已存在，未覆盖 {folder / name}')
    folder.mkdir(parents=True, exist_ok=True)
    for name, content in outputs.items():
        with (folder / name).open('xb') as f:
            f.write(content)
    print(folder / NAMES[0])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--standalone', type=Path, metavar='DIR',
                      help='Build just the downloader in a separate directory without a local ZIP')
    mode.add_argument('--check', action='store_true', help='Check release, template and any built BATs without writing')
    args = parser.parse_args()
    try:
        build(args.standalone, check=args.check)
    except (OSError, ValueError, KeyError, zipfile.BadZipFile) as exc:
        parser.error(str(exc))
