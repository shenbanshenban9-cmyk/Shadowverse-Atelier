# Offline second stage. The running client supplies a private temporary directory,
# not a URL. Only signal readiness after validating the entire package.
param(
    [Parameter(Mandatory)][string]$AppDirectory,
    [Parameter(Mandatory)][int]$ParentId,
    [Parameter(Mandatory)][ValidatePattern('^[0-9]{1,9}\.[0-9]{1,9}\.[0-9]{1,9}(?:\.[0-9]{1,9})?$')][string]$Version,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$Sha256
)
$ErrorActionPreference='Stop'
$root=[IO.Path]::GetFullPath($PSScriptRoot).TrimEnd('\')
if ([IO.Path]::GetDirectoryName($root) -ne [IO.Path]::GetTempPath().TrimEnd('\') -or
    [IO.Path]::GetFileName($root) -cnotmatch '^AtelierUpdate-[A-Za-z0-9]{14}$') {
    throw '更新临时目录不正确。'
}

function Start-UpdatedAtelier([string]$Exe) {
    $start=[Diagnostics.ProcessStartInfo]::new()
    $start.FileName=$Exe
    $start.WorkingDirectory=[IO.Path]::GetDirectoryName($Exe)
    $start.UseShellExecute=$false
    $child=[Diagnostics.Process]::Start($start)
    if (-not $child) { throw '无法重新启动影之工坊。' }
    $child.Dispose()
}

# Install-AtelierPayload already rolls back replacement errors. If Windows
# refuses to start the installed executable, restore the files from that
# same transaction, without touching anything changed by a third party.
function Undo-AtelierLaunchFailure($Payload,$Destination,$Rollback) {
    foreach ($file in Get-ChildItem -LiteralPath $Payload -File -Recurse -Force) {
        $relative=$file.FullName.Substring($Payload.Length+1)
        $target=Join-Path $Destination $relative
        $backup=Join-Path $Rollback $relative
        Assert-InstallPlainPath $target
        Assert-InstallPlainPath $backup
        if ((Get-InstallFileHash $target) -ne (Get-InstallFileHash $file.FullName)) {
            throw ('安装后文件已变化，未覆盖 '+$target)
        }
        if ([IO.File]::Exists($backup)) { [IO.File]::Copy($backup,$target,$true) }
        else { [IO.File]::Delete($target) }
    }
}

function Show-AtelierUpdateError([string]$Message) {
    Add-Type -AssemblyName System.Windows.Forms
    $null=[Windows.Forms.MessageBox]::Show($Message,'影之工坊更新未完成','OK','Warning')
}

$owner=$null; $mutex=$null; $ownsMutex=$false
$ready=$false; $closed=$false; $scratch=$null; $state=$null
$failure=$null
try {
    . (Join-Path $root 'install-core.ps1')
    Assert-InstallPlainPath $root
    $archive=Join-Path $root 'package.zip'
    Assert-InstallPlainPath $archive
    $destination=Get-InstallDirectory $AppDirectory
    if ($destination -ne $AppDirectory.TrimEnd('\')) { throw '更新目录不匹配。' }
    $exe=Join-Path $destination $script:AtelierExe
    Assert-InstallPlainPath $exe
    $owner=[Diagnostics.Process]::GetProcessById($ParentId)
    # Pin the original process handle so Windows PowerShell 5.1 can still
    # read its exit code after the PID disappears.
    $null=$owner.Handle
    if ($owner.MainModule.FileName -ne $exe) { throw '当前进程与待更新程序不匹配。' }

    # Acquire the very same per-directory lock as the standalone installer.
    $sha=[Security.Cryptography.SHA256]::Create()
    try { $key=([BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($destination.ToLowerInvariant())))).Replace('-','') }
    finally { $sha.Dispose() }
    $mutex=[Threading.Mutex]::new($false,('Local\AtelierSetup-'+$key))
    try { $ownsMutex=$mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $ownsMutex=$true }
    if (-not $ownsMutex) { throw '另一个安装器正在处理此目录，请等待它完成后重试。' }
    $current=Get-InstalledVersion $destination
    $targetVersion=Convert-InstallVersion $Version
    if (-not $current -or $targetVersion -le $current -or $targetVersion -lt [version]'1.3.0') {
        throw '更新包须为比当前版本更高的 Windows 正式版。'
    }
    $state=New-InstallState
    $scratch=Join-Path $root ('stage-'+[Guid]::NewGuid().ToString('N'))
    $payload=Join-Path $scratch 'payload'
    $rollback=Join-Path $scratch 'rollback'
    $null=[IO.Directory]::CreateDirectory($payload)
    # Pin the verified ZIP against modification until extraction finishes.
    $pin=[IO.File]::OpenRead($archive)
    try {
        if ((Get-InstallFileHash $archive) -ne $Sha256) { throw '安装包的 SHA-256 已变化，请重新下载。' }
        $null=Expand-InstallArchive $archive $payload $state ('v'+$Version)
    } finally { $pin.Dispose() }
    $record=@{repository=$script:AtelierRepo;channel='release';version='v'+$Version
              asset='Shadowverse-Atelier-v'+$Version+'-Windows.zip';sha256=$Sha256;installedAt=[DateTimeOffset]::Now.ToString('o')}
    [IO.File]::WriteAllText((Join-Path $payload '.atelier-install.json'),($record|ConvertTo-Json),[Text.Encoding]::UTF8)
    if ($owner.HasExited) { throw '应用已退出，本次更新未开始。' }
    [IO.File]::Open((Join-Path $root 'ready'),[IO.FileMode]::CreateNew).Dispose()
    $ready=$true
    if (-not $owner.WaitForExit(30000)) { throw '工坊仍在运行，本次没有替换程序。请关闭编辑窗口后重试。' }
    $closed=$true
    if ($owner.ExitCode -ne 0) { throw '应用未正常退出，已取消本次更新。' }
    if ((Get-InstalledVersion $destination) -ne $current) { throw '安装目录内的版本已变化。' }
    Install-AtelierPayload $payload $destination $rollback $state
    try { Start-UpdatedAtelier $exe }
    catch {
        $state.KeepRecovery=$true
        Undo-AtelierLaunchFailure $payload $destination $rollback
        $state.KeepRecovery=$false
        throw '新版启动失败，已恢复更新前的程序。'
    }
    # Only after the new program starts. A locked desktop must never cause
    # rollback or launch the client a second time.
    try { New-InstallShortcut $destination -ExistingOnly }
    catch { Write-Warning ('程序已更新，桌面快捷方式名称未能同步。'+$_.Exception.Message) }
} catch {
    $failure=$_.Exception.Message
    if (-not $ready) {
        try { [IO.File]::WriteAllText((Join-Path $root 'error.txt'),$failure) } catch {}
    } elseif ($state.KeepRecovery) {
        $failure+=[Environment]::NewLine+'请保留恢复目录：'+$rollback
    } elseif ($closed) {
        try { Start-UpdatedAtelier $exe }
        catch { $failure+=[Environment]::NewLine+'请稍后手动打开原程序。' }
    }
} finally {
    if ($owner) { $owner.Dispose() }
    if ($ownsMutex) { $mutex.ReleaseMutex() }
    if ($mutex) { $mutex.Dispose() }
    # Until handoff the host owns the directory. Leave the rollback material
    # intact on recovery failure. Never recursively delete the host's directory.
    if ($scratch -and -not $state.KeepRecovery) {
        try {
            Assert-InstallPlainPath $scratch
            if ([IO.Directory]::Exists($scratch)) { [IO.Directory]::Delete($scratch,$true) }
            if ($closed) {
                foreach ($name in 'package.zip','ready','install-core.ps1','apply-in-app.ps1') {
                    $file=Join-Path $root $name
                    Assert-InstallPlainPath $file
                    [IO.File]::Delete($file)
                }
                [IO.Directory]::Delete($root,$false)
            }
        } catch { Write-Warning '部分临时文件未清理。' }
    }
}
if ($failure) {
    if ($ready) { Show-AtelierUpdateError $failure }
    exit 1
}
