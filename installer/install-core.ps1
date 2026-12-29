$ErrorActionPreference = 'Stop'
$script:AtelierRepo = 'shenbanshenban9-cmyk/Shadowverse-Atelier'
$script:AtelierInstallerVersion = '__ATELIER_INSTALLER_VERSION__'
$script:AtelierExe = '影之工坊.exe'
Add-Type -AssemblyName System.Net.Http
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function New-InstallState {
    return [hashtable]::Synchronized(@{ Percent=0; Message='等待开始'; Cancel=$false; Done=$false; Result=$null; Events=(New-Object 'System.Collections.Concurrent.ConcurrentQueue[string]') })
}
function Write-InstallStatus($State, [int]$Percent, [string]$Message) {
    $State.Percent=[Math]::Max(0,[Math]::Min(100,$Percent)); $State.Message=$Message
    $State.Events.Enqueue(('['+[DateTimeOffset]::Now.ToString('HH:mm:ss')+'] '+$Message))
}
function Test-InstallCancel($State) {
    if ($State.Cancel) { throw [OperationCanceledException]::new('已取消，未完成的安装将回滚。') }
}
function Wait-InstallTask($Task, $State, [int]$Seconds=60) {
    $deadline=[DateTime]::UtcNow.AddSeconds($Seconds)
    while (-not $Task.IsCompleted) {
        Test-InstallCancel $State
        if ([DateTime]::UtcNow -gt $deadline) { throw '网络等待超时，请切换下载线路后重试。' }
        $null=[Threading.Tasks.Task]::WaitAny([Threading.Tasks.Task[]]@($Task),100)
    }
    return $Task.GetAwaiter().GetResult()
}
function New-InstallClient {
    $handler=[Net.Http.HttpClientHandler]::new()
    $handler.AutomaticDecompression=[Net.DecompressionMethods]::GZip -bor [Net.DecompressionMethods]::Deflate
    $client=[Net.Http.HttpClient]::new($handler)
    $client.Timeout=[TimeSpan]::FromSeconds(25)
    $client.DefaultRequestHeaders.UserAgent.ParseAdd('Shadowverse-Atelier-Installer/'+$script:AtelierInstallerVersion)
    return $client
}
function Get-InstallText([string]$Url, $State,[int]$Seconds=20) {
    $client=New-InstallClient
    $client.Timeout=[TimeSpan]::FromSeconds($Seconds)
    try {
        $response=Wait-InstallTask ($client.GetAsync($Url)) $State ($Seconds+2)
        try {
            $null=$response.EnsureSuccessStatusCode()
            $text=Wait-InstallTask ($response.Content.ReadAsStringAsync()) $State 30
            return @{Text=$text; Url=$response.RequestMessage.RequestUri.AbsoluteUri}
        } finally { $response.Dispose() }
    } finally { $client.Dispose() }
}
function Get-MirrorPrefix([string]$Prefix) {
    $uri=$null
    if (-not [Uri]::TryCreate($Prefix.Trim(),[UriKind]::Absolute,[ref]$uri) -or $uri.Scheme -ne 'https' -or $uri.UserInfo -or $uri.Query -or $uri.Fragment) {
        throw '镜像地址应是 HTTPS 前缀，例如 https://gh-proxy.com/，不能包含账号、查询参数或片段。'
    }
    return $uri.AbsoluteUri.TrimEnd('/')+'/'
}
function Get-InstallUrl([string]$Url, $Options) {
    if ($Options.Route -eq 'mirror') { return (Get-MirrorPrefix $Options.Mirror)+$Url }
    return $Url
}
function Select-InstallAssets($Release) {
    if ($Release.draft -or $Release.prerelease -or $Release.tag_name -notmatch '^v?\d+\.\d+(?:\.\d+){0,2}$') { throw '未找到正式版本号。' }
    $version=Convert-InstallVersion $Release.tag_name
    $minimum=Convert-InstallVersion $script:AtelierInstallerVersion
    if ($minimum -and $version -lt $minimum) { throw ('最新正式版 '+$Release.tag_name+' 低于安装器版本，请检查发布状态或切换线路。') }
    $all=@($Release.assets | Where-Object { $_.name -and $_.browser_download_url })
    if ($version -ge [version]'1.3.0') {
        $expected='Shadowverse-Atelier-v'+$(if ($version.Revision -gt 0) { $version.ToString(4) } else { $version.ToString(3) })+'-Windows.zip'
        $zips=@($all | Where-Object { $_.name -ceq $expected })
    } else {
        # Earlier tags used several spellings of the Windows archive name.
        $zips=@($all | Where-Object { $_.name -match '\.zip$' -and $_.name -match '(Shadowverse[-_ ]?Atelier|影之工坊)' -and $_.name -notmatch '(android|source|源码|arm64|linux|macos|symbols|debug|cloud|test|delta|server|测试)' })
        $windows=@($zips | Where-Object { $_.name -match '(Windows|Win64|x64|PC)' })
        if ($windows.Count) { $zips=$windows }
    }
    if ($zips.Count -ne 1) { throw ('无法唯一确定 Windows 安装包。请在 Release 中保留一个 Windows 分发 ZIP；当前候选数：'+$zips.Count) }
    $asset=$zips[0]
    $downloadPath='/'+$script:AtelierRepo+'/releases/download/'+$Release.tag_name+'/'+$asset.name
    if ($version -ge [version]'1.3.0' -and ([uri]$asset.browser_download_url).AbsolutePath -cne $downloadPath) { throw '下载路径与正式版附件不一致。' }
    foreach ($entry in $all) {
        $uri=[Uri]$entry.browser_download_url
        $repoPrefix='/'+$script:AtelierRepo+'/releases/'
        if ($uri.Scheme -ne 'https' -or $uri.Host -ne 'github.com' -or -not ($uri.AbsolutePath.StartsWith($repoPrefix+'download/',[StringComparison]::Ordinal) -or $uri.AbsolutePath.StartsWith($repoPrefix+'latest/download/',[StringComparison]::Ordinal))) { throw 'Release 下载地址不属于影之工坊官方仓库。' }
    }
    $checks=@($all | Where-Object { $_.name -match '(?i)^(SHA256(?:SUMS)?(?:\.txt)?|checksums\.txt)$' })
    # Some API mirrors still have the withdrawn v1.2.0 ZIP in their cache.
    # Only repair missing metadata and that specific withdrawn revision.
    if ($Release.tag_name -match '^v?1\.2\.0$' -and $asset.name -eq 'Shadowverse-Atelier-v1.2.0-Windows.zip' -and
        (-not $asset.digest -or $asset.digest -eq 'sha256:f9aab37d532488e7c232046de24216cb154a0bee85c1e760fbb7a16c54fb3b6e')) {
        $asset=[pscustomobject]@{name=$asset.name;browser_download_url=$asset.browser_download_url;size=26962280;digest='sha256:1d3cbcf9229d1730e1c1ad26d027ccd8bbaef476871b4fa9204066d56d21ec76'}
    }
    return @{Tag=[string]$Release.tag_name; Asset=$asset; Checksum=($checks | Select-Object -First 1)}
}
function Get-LatestInstallRelease($Options,$State) {
    $api='https://api.github.com/repos/'+$script:AtelierRepo+'/releases/latest'
    $web='https://github.com/'+$script:AtelierRepo+'/releases/latest'
    $prefixes=@('')
    if ($Options.Route -eq 'mirror') { $prefixes+=,(Get-MirrorPrefix $Options.Mirror) }
    $errors=[Collections.Generic.List[string]]::new()
    foreach ($prefix in $prefixes) {
        Test-InstallCancel $State
        try {
            $r=(Get-InstallText ($prefix+$api) $State 8).Text | ConvertFrom-Json
            if ($r.draft -or $r.prerelease -or -not $r.tag_name) { throw '未找到最新正式版。' }
            return Select-InstallAssets $r
        } catch { Test-InstallCancel $State; $errors.Add($_.Exception.Message) }
        try {
            # The public website avoids anonymous API rate limits.
            $page=Get-InstallText ($prefix+$web) $State
            $base='https://github.com/'+$script:AtelierRepo
            $match=[regex]::Match($page.Url,[regex]::Escape($base)+'/releases/tag/([^/?#]+)')
            if (-not $match.Success) {
                $match=[regex]::Match($page.Text,'releases/expanded_assets/([^"?<>\s]+)')
            }
            if (-not $match.Success) { throw '最新版本页面缺少版本编号。' }
            $tag=$match.Groups[1].Value
            $html=(Get-InstallText ($prefix+$base+'/releases/expanded_assets/'+$tag) $State).Text
            $pattern='href="('+[regex]::Escape('/'+$script:AtelierRepo+'/releases/download/')+'[^"<>]+)"'
            $assets=@([regex]::Matches($html,$pattern) | ForEach-Object {
                $url='https://github.com'+[Net.WebUtility]::HtmlDecode($_.Groups[1].Value)
                [pscustomobject]@{name=[Uri]::UnescapeDataString(([Uri]$url).Segments[-1]);browser_download_url=$url;size=0;digest=$null}
            } | Sort-Object browser_download_url -Unique)
            return Select-InstallAssets ([pscustomobject]@{tag_name=[Uri]::UnescapeDataString($tag);assets=$assets})
        } catch { Test-InstallCancel $State; $errors.Add($_.Exception.Message) }
    }
    throw ('读取最新 Release 失败。请检查网络或更换镜像。'+[Environment]::NewLine+($errors -join [Environment]::NewLine))
}
function Save-InstallDownloadAttempt([string]$Url,[string]$Destination,$State,[long]$ExpectedSize=0) {
    $client=New-InstallClient
    try {
        $response=Wait-InstallTask ($client.GetAsync($Url,[Net.Http.HttpCompletionOption]::ResponseHeadersRead)) $State 30
        try {
            $null=$response.EnsureSuccessStatusCode()
            $total=$response.Content.Headers.ContentLength
            if (-not $total -or $total -le 0) { $total=$ExpectedSize }
            if ($total -gt 2GB) { throw '下载包超过 2GB，已停止。' }
            $input=Wait-InstallTask ($response.Content.ReadAsStreamAsync()) $State 30
            $output=[IO.File]::Create($Destination)
            try {
                $buffer=New-Object byte[] 131072; [long]$done=0; $clock=[Diagnostics.Stopwatch]::StartNew(); $last=-1
                while ($true) {
                    Test-InstallCancel $State
                    $count=Wait-InstallTask ($input.ReadAsync($buffer,0,$buffer.Length)) $State 60
                    if ($count -eq 0) { break }
                    $output.Write($buffer,0,$count);$done+=$count
                    $State.Downloaded=$done
                    if ($done -gt 2GB) { throw '下载包超过 2GB，已停止。' }
                    $percent=if ($total -gt 0) { 10+[int](55*[Math]::Min(1,$done/$total)) } else { 20 }
                    $State.Percent=$percent
                    $State.Message=('正在下载 {0:N1} MB{1} · {2:N1} MB/s' -f ($done/1MB),$(if($total -gt 0){' / '+[Math]::Round($total/1MB,1)+' MB'}else{''}),($done/1MB/[Math]::Max(.1,$clock.Elapsed.TotalSeconds)))
                }
                if ($ExpectedSize -gt 0 -and $done -ne $ExpectedSize) { throw '下载大小与 Release 清单不一致，请更换线路重试。' }
                if ($total -gt 0 -and $done -ne $total) { throw '下载连接提前结束，文件不完整，请更换线路重试。' }
            } finally { $output.Dispose();$input.Dispose() }
        } finally { $response.Dispose() }
    } finally { $client.Dispose() }
}
function Save-InstallDownload([string]$Url,[string]$Destination,$State,[long]$ExpectedSize=0) {
    for ($attempt=1;$attempt -le 2;$attempt++) {
        try { Save-InstallDownloadAttempt $Url $Destination $State $ExpectedSize;return }
        catch {
            Test-InstallCancel $State
            if ($_.Exception.Message -match '\b404\b') { throw }
            if ($attempt -eq 2) { throw }
            Write-InstallStatus $State 10 '下载连接中断，正在重新下载（第 2 次）…'
        }
    }
}
function Get-InstallFileHash([string]$Path) {
    $sha=[Security.Cryptography.SHA256]::Create();$file=[IO.File]::OpenRead($Path)
    try { return ([BitConverter]::ToString($sha.ComputeHash($file))).Replace('-','').ToLowerInvariant() }
    finally { $file.Dispose();$sha.Dispose() }
}
function Get-InstallExpectedHash($Release,$Options,$State) {
    if ($Release.Asset.digest -match '^sha256:([a-fA-F0-9]{64})$') { return $Matches[1].ToLowerInvariant() }
    if ($Release.Checksum) {
        $official=$Release.Checksum.browser_download_url
        try { $text=(Get-InstallText $official $State).Text }
        catch { Test-InstallCancel $State; $text=(Get-InstallText (Get-InstallUrl $official $Options) $State).Text }
        foreach ($line in ($text -split '\r?\n')) {
            if ($line -match '^\s*([a-fA-F0-9]{64})\s+\*?(.+?)\s*$' -and $Matches[2] -eq $Release.Asset.name) { return $Matches[1].ToLowerInvariant() }
        }
        throw 'Release 提供了校验文件，但其中找不到此 ZIP 的 SHA-256，已取消安装。'
    }
    return $null
}
function Save-VerifiedInstallPackage($Release,$Options,[string]$Destination,$State,$Expected) {
    $official = [string]$Release.Asset.browser_download_url
    $bytes = [long]$Release.Asset.size
    $sources = @()
    if ($Options.Route -eq 'mirror') {
        # Version the cache key so a republished asset at the same URL cannot reuse a stale mirror entry.
        $cached = Get-InstallUrl $official $Options
        if ($Expected) { $cached += '?rev='+$Expected.Substring(0,16) }
        $sources += @{Name='镜像';Url=$cached;Mirror=$true}
    }
    $sources += @{Name='GitHub 直连';Url=$official;Mirror=$false}
    foreach ($source in $sources) {
        Test-InstallCancel $State
        $State.Downloaded=0
        Write-InstallStatus $State 10 ('正在通过'+$source.Name+'下载…')
        try {
            if ($source.Mirror) { Save-InstallDownloadAttempt $source.Url $Destination $State $bytes }
            else { Save-InstallDownload $source.Url $Destination $State $bytes }
            Test-InstallCancel $State
            $actual = Get-InstallFileHash $Destination
            if ($Expected -and $actual -ne $Expected) { throw 'SHA-256 校验不一致，未安装。' }
            # A proxy can return a 200 HTML page, or a ZIP from the initial 1.2 release.
            $probe=[IO.Compression.ZipFile]::OpenRead($Destination)
            try {
                $hosts=@($probe.Entries | Where-Object Name -eq $script:AtelierExe)
                if ($hosts.Count -ne 1) { throw '压缩包中找不到唯一的影之工坊程序。' }
                if ($Release.Tag -match '^v?1\.2\.0$') {
                    $dir=$hosts[0].FullName.Substring(0,$hosts[0].FullName.Length-$script:AtelierExe.Length)
                    $loader=$probe.GetEntry($dir+'WebView2Loader.dll')
                    if (-not $loader -or $loader.Length -lt 1024) { throw '下载的是缺少 WebView2Loader.dll 的旧包。' }
                }
            } finally { $probe.Dispose() }
            return $actual
        } catch {
            Test-InstallCancel $State
            if (-not $source.Mirror) { throw }
            Write-InstallStatus $State 9 '镜像下载或校验失败，正在切换至 GitHub 直连…'
        }
    }
}
function Stop-TestChannelInstall {
    $problem=[InvalidOperationException]::new('所选目录属于测试版。请保留原目录和原始备份，先用旧版导出需要的本机配置。另选空目录，点击“一键安装”安装正式版后再按需导入。云测账号、作品和收藏不会迁移。')
    $problem.Data['AtelierTestChannel']=$true
    throw $problem
}
function Get-InstallDirectory([string]$Value) {
    if ([string]::IsNullOrWhiteSpace($Value)) { throw '请选择安装目录。' }
    $path=[IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($Value.Trim().Trim('"'))).TrimEnd('\')
    $root=[IO.Path]::GetPathRoot($path).TrimEnd('\')
    if ($path -eq $root -or $path -eq '') { throw '请选择独立文件夹，不能直接安装到磁盘根目录。' }
    if ($path -match '(^|[\\/])cloud-test([\\/]|$)') { Stop-TestChannelInstall }
    if ($path -match '(^|[\\/])(影之工坊数据|用户数据|创意工坊测试数据|备份|backups?)([\\/]|$)') { throw '请勿选择用户数据或备份目录。' }
    if ($env:windir -and ($path -eq $env:windir -or $path.StartsWith($env:windir+'\',[StringComparison]::OrdinalIgnoreCase))) { throw '不能安装到 Windows 系统目录。' }
    if ([IO.File]::Exists($path)) { throw '安装目录不能是一个文件。' }
    return $path
}
function Assert-InstallPlainPath([string]$Path) {
    $current=[IO.Path]::GetFullPath($Path)
    while ($current) {
        if (Test-Path -LiteralPath $current) {
            if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw ('安装路径包含符号链接或目录联接，请选择普通目录：'+$current) }
        }
        $parent=[IO.Path]::GetDirectoryName($current)
        if ($parent -eq $current) { break };$current=$parent
    }
}
function Assert-InstallManifest([string]$Folder,[version]$Version,$Files,$State) {
    $manifest='SOURCE-MANIFEST.json'
    foreach ($name in @($manifest,$script:AtelierExe,'atelier-web.exe','WebView2Loader.dll','legacy-bcn.dll','assets/index.html')) {
        if (-not $Files.ContainsKey($name)) { throw ('正式包缺少文件：'+$name) }
    }
    $info=Get-Content -LiteralPath (Join-Path $Folder $manifest) -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($info.version -cne $(if ($Version.Revision -gt 0) { $Version.ToString(4) } else { $Version.ToString(3) }) -or $info.channel -cne 'release' -or $info.runtime -cne 'Rust + WebView2') { throw '程序清单与 Windows 正式版不匹配。' }
    $remaining=$Files.Clone()
    $remaining.Remove($manifest)
    foreach ($row in $info.files.PSObject.Properties) {
        Test-InstallCancel $State
        $name=$row.Name.Replace('\','/')
        if (-not $remaining.ContainsKey($name)) { throw ('清单文件缺失或重复：'+$name) }
        if ($row.Value -notmatch '^[0-9a-f]{64}$' -or (Get-InstallFileHash (Join-Path $Folder $name)) -ne $row.Value) { throw ('程序文件校验失败：'+$name) }
        $remaining.Remove($name)
    }
    if ($remaining.Count) { throw '安装包包含清单以外的文件。' }
}
function Expand-InstallArchive([string]$Archive,[string]$Folder,$State,[string]$Tag) {
    $version=Convert-InstallVersion $Tag
    $modern=$version -ge [version]'1.3.0'
    $zip=[IO.Compression.ZipFile]::OpenRead($Archive)
    try {
        $entries=@($zip.Entries)
        if ($entries.Count -gt 10000) { throw '安装包文件数量异常。' }
        $executables=@($entries | Where-Object { $_.Name -eq $script:AtelierExe })
        if ($executables.Count -ne 1) { throw '安装包必须包含唯一的影之工坊.exe。请确认下载的是 Windows 分发包。' }
        $entryPath=$executables[0].FullName.Replace('\','/')
        $prefix=$entryPath.Substring(0,$entryPath.Length-$script:AtelierExe.Length)
        if ($modern -and $prefix) { throw '正式版主程序应位于压缩包根目录。' }
        $seen=@{};[long]$total=0;$count=0
        foreach ($entry in $entries) {
            Test-InstallCancel $State
            $name=$entry.FullName.Replace('\','/')
            if ($name -match '(^/|:|//|[. ](/|$))' -or (([long]$entry.ExternalAttributes -shr 16) -band 0xF000) -eq 0xA000) { throw ('ZIP 包含不安全的路径：'+$name) }
            if (-not $name.StartsWith($prefix,[StringComparison]::Ordinal)) { continue }
            $relative=$name.Substring($prefix.Length)
            if (-not $entry.Name -or -not $relative) { continue }
            $parts=$relative.Split('/')
            if ($relative -match '(^|/)(影之工坊数据|用户数据|创意工坊测试数据|备份|backups?|logs|cache|workshop_local|cloud-test)(/|$)' -or $entry.Name -in @('settings.json','server-mode.json','.atelier-install.json')) {
                if ($modern) { throw ('正式包包含数据或测试文件：'+$relative) }
                continue
            }
            if ($modern -and $relative -notin @($script:AtelierExe,'atelier-web.exe','legacy-bcn.dll','WebView2Loader.dll','SOURCE-MANIFEST.json') -and $relative -notmatch '^(assets|编码器许可证)/') { throw ('正式包包含未知文件：'+$relative) }
            if ($seen.ContainsKey($relative)) { throw ('ZIP 包含重复文件：'+$relative) };$seen[$relative]=$true
            $total+=$entry.Length
            if ($entry.Length -gt 1GB -or $total -gt 3GB) { throw '安装包解压大小异常。' }
            $target=[IO.Path]::GetFullPath((Join-Path $Folder $relative))
            if (-not $target.StartsWith($Folder.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase)) { throw 'ZIP 路径越界。' }
            $null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$target,$false);$count++
        }
        $exe=Join-Path $Folder $script:AtelierExe
        $stream=[IO.File]::OpenRead($exe)
        try { if ($stream.ReadByte() -ne 77 -or $stream.ReadByte() -ne 90) { throw '安装包中的 EXE 格式无效。' } } finally { $stream.Dispose() }
        if ($modern) { Assert-InstallManifest $Folder $version $seen $State }
        return $count
    } finally { $zip.Dispose() }
}
function Install-AtelierPayload([string]$Source,[string]$Destination,[string]$Rollback,$State) {
    $files=@(Get-ChildItem -LiteralPath $Source -File -Recurse -Force)
    # Check every file before writing the first one. Never stop or kill the app.
    foreach ($file in $files) {
        $relative=$file.FullName.Substring($Source.Length+1);$target=Join-Path $Destination $relative
        Assert-InstallPlainPath $target
        if ([IO.File]::Exists($target)) {
            try { $handle=[IO.File]::Open($target,[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None);$handle.Dispose() }
            catch { throw ('无法写入 '+$target+'。请关闭影之工坊后重试；如果目录不可写，请选择当前用户有权限的目录。') }
        }
    }
    $written=[Collections.Generic.List[object]]::new();$State.KeepRecovery=$false
    try {
        foreach ($file in $files) {
            Test-InstallCancel $State
            $relative=$file.FullName.Substring($Source.Length+1);$target=Join-Path $Destination $relative
            $backup=Join-Path $Rollback $relative;$exists=[IO.File]::Exists($target)
            if ($exists) { $null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($backup));[IO.File]::Copy($target,$backup,$true) }
            $null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
            $temp=Join-Path ([IO.Path]::GetDirectoryName($target)) ('.atelier-'+[Guid]::NewGuid().ToString('N')+'.tmp')
            try {
                [IO.File]::Copy($file.FullName,$temp,$false)
                if ($exists) { [IO.File]::Replace($temp,$target,[NullString]::Value) } else { [IO.File]::Move($temp,$target) }
                $written.Add(@{Target=$target;Backup=$backup;Existed=$exists})
            } finally { if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) } }
            $State.Percent=80+[int](18*$written.Count/[Math]::Max(1,$files.Count))
        }
    } catch {
        $failure=$_;Write-InstallStatus $State 80 '安装未完成，正在恢复更新前的程序文件…'
        for ($i=$written.Count-1;$i -ge 0;$i--) {
            $row=$written[$i]
            try { if ($row.Existed) { [IO.File]::Copy($row.Backup,$row.Target,$true) } else { [IO.File]::Delete($row.Target) } }
            catch { $State.KeepRecovery=$true }
        }
        if ($State.KeepRecovery) { throw ($failure.Exception.Message+[Environment]::NewLine+'部分文件恢复失败，请保留恢复目录：'+$Rollback) }
        throw $failure
    }
}
function New-InstallShortcut([string]$Directory,[string]$Desktop=([Environment]::GetFolderPath('DesktopDirectory')),[switch]$ExistingOnly) {
    # Use the installed release, never the version of the downloader or the old host.
    $exe=Join-Path $Directory $script:AtelierExe
    $version=Get-InstalledVersion $Directory
    if (-not $version -or -not [IO.File]::Exists($exe)) { throw '未找到已安装的影之工坊版本。' }
    $label=if ($version.Revision -gt 0) { $version.ToString(4) } else { $version.ToString(3) }
    $name='影之工坊 '+$label+'.lnk'
    $path=Join-Path $Desktop $name
    $shell=New-Object -ComObject WScript.Shell
    $previous=$null
    # Only migrate visible default names for this installation. Preserve custom
    # names, other installs, special launch arguments, hidden files and links.
    foreach ($item in Get-ChildItem -LiteralPath $Desktop -File -Filter '影之工坊*.lnk') {
        if ($item.Name -notmatch '^影之工坊(?: +v?[0-9]+(?:\.[0-9]+){1,3})?\.lnk$' -or
            ($item.Attributes -band ([IO.FileAttributes]::ReparsePoint -bor [IO.FileAttributes]::Hidden))) { continue }
        try { $link=$shell.CreateShortcut($item.FullName) } catch { continue }
        if ($link.TargetPath -ne $exe -or $link.Arguments) { continue }
        if ($item.Name -eq $name) { return }
        if (-not $previous) { $previous=$item }
    }
    if ($ExistingOnly -and -not $previous) { return }
    if (Test-Path -LiteralPath $path) { throw ('桌面已有同名文件，已保留原入口。'+$name) }
    if ($previous) {
        # Rename the .lnk itself so its icon, hotkey and working directory survive.
        Rename-Item -LiteralPath $previous.FullName -NewName $name -ErrorAction Stop
        return
    }
    $link=$shell.CreateShortcut($path)
    $link.TargetPath=$exe
    $link.WorkingDirectory=$Directory;$link.IconLocation=$exe+',0';$link.Description='影之工坊';$link.Save()
}
function Convert-InstallVersion([string]$Text) {
    $match=[regex]::Match($Text,'\d+\.\d+(?:\.\d+)?(?:\.\d+)?')
    if (-not $match.Success) { return $null }
    $version=[version]$match.Value
    return [version]::new($version.Major,$version.Minor,[Math]::Max(0,$version.Build),[Math]::Max(0,$version.Revision))
}
function Get-InstalledVersion([string]$Directory) {
    $exe=Join-Path $Directory $script:AtelierExe
    $version=$null
    if ([IO.File]::Exists($exe)) {
        Assert-InstallPlainPath $exe
        $version=Convert-InstallVersion ([Diagnostics.FileVersionInfo]::GetVersionInfo($exe).ProductVersion)
    }
    # The native launcher may not carry a Windows ProductVersion resource.
    foreach ($name in @('SOURCE-MANIFEST.json','.atelier-install.json')) {
        $path=Join-Path $Directory $name
        if (-not [IO.File]::Exists($path)) { continue }
        Assert-InstallPlainPath $path
        try { $info=Get-Content -LiteralPath $path -Raw -Encoding UTF8 | ConvertFrom-Json }
        catch { throw ('无法读取安装版本信息，请检查 '+$path) }
        if ($info.channel -and $info.channel -ne 'release') { Stop-TestChannelInstall }
        $recorded=Convert-InstallVersion $info.version
        if ($recorded -and (-not $version -or $recorded -gt $version)) { $version=$recorded }
    }
    return $version
}
function Invoke-AtelierInstall($Options,$State) {
    $scratch=$null;$mutex=$null;$ownsMutex=$false
    try {
        $destination=Get-InstallDirectory $Options.Directory;Assert-InstallPlainPath $destination
        $sha=[Security.Cryptography.SHA256]::Create()
        try { $key=([BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($destination.ToLowerInvariant())))).Replace('-','') } finally { $sha.Dispose() }
        $mutex=[Threading.Mutex]::new($false,('Local\AtelierSetup-'+$key))
        try { $ownsMutex=$mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $ownsMutex=$true }
        if (-not $ownsMutex) { throw '另一个安装器正在处理此目录，请等待它完成后重试。' }
        if ($Options.Action -ne 'check') { $localVersion=Get-InstalledVersion $destination }
        if ($Options.Action -eq 'update' -and -not [IO.File]::Exists((Join-Path $destination $script:AtelierExe))) { throw '所选目录中没有影之工坊.exe，请选择原安装目录，或点击“一键安装”。' }
        Write-InstallStatus $State 2 '正在查询 GitHub 最新正式版…'
        $release=Get-LatestInstallRelease $Options $State
        if ($Options.Action -eq 'check') {
            $State.Result=@{Success=$true;Checked=$true;Tag=$release.Tag;Asset=$release.Asset.name};return
        }
        Write-InstallStatus $State 5 ('最新正式版：'+$release.Tag+' · '+$release.Asset.name)
        $remoteVersion=Convert-InstallVersion $release.Tag
        if ($remoteVersion -and $localVersion -and $remoteVersion -lt $localVersion) { throw ('GitHub 最新正式版 '+$release.Tag+' 旧于已安装的 '+$localVersion+'，已阻止降级。请等待作者发布新版或选择新的安装目录。') }
        Test-InstallCancel $State
        $scratch=Join-Path ([IO.Path]::GetTempPath()) ('AtelierSetup-'+[Guid]::NewGuid().ToString('N'));$null=[IO.Directory]::CreateDirectory($scratch)
        $archive=Join-Path $scratch 'package.zip';$payload=Join-Path $scratch 'payload';$rollback=Join-Path $scratch 'rollback'
        $expected=Get-InstallExpectedHash $release $Options $State
        try { $hash=Save-VerifiedInstallPackage $release $Options $archive $State $expected }
        catch {
            Test-InstallCancel $State
            if ($_.Exception.Message -notmatch '\b404\b') { throw }
            Write-InstallStatus $State 6 '包体地址已失效，正在重新查询 Release 实际附件…'
            $release=Get-LatestInstallRelease $Options $State
            $remoteVersion=Convert-InstallVersion $release.Tag
            if ($remoteVersion -and $localVersion -and $remoteVersion -lt $localVersion) { throw 'Release 版本旧于已安装版本，已阻止降级。' }
            $expected=Get-InstallExpectedHash $release $Options $State
            $hash=Save-VerifiedInstallPackage $release $Options $archive $State $expected
        }
        Write-InstallStatus $State 66 '下载完成，正在校验与解压…'
        $null=[IO.Directory]::CreateDirectory($payload);$count=Expand-InstallArchive $archive $payload $State $release.Tag
        $record=@{repository=$script:AtelierRepo;channel='release';version=$release.Tag;asset=$release.Asset.name;sha256=$hash;installedAt=[DateTimeOffset]::Now.ToString('o')}
        [IO.File]::WriteAllText((Join-Path $payload '.atelier-install.json'),($record|ConvertTo-Json),[Text.Encoding]::UTF8)
        Write-InstallStatus $State 80 ('正在安装到 '+$destination+'，保留用户数据与备份…')
        Install-AtelierPayload $payload $destination $rollback $State
        $warnings=[Collections.Generic.List[string]]::new()
        if (-not $expected) { $warnings.Add('该 Release 未提供 SHA-256；已检查 ZIP 可解压性与 EXE 格式。') }
        if ($Options.Shortcut) {
            try {
                New-InstallShortcut $destination
            } catch { $warnings.Add('程序已安装，但桌面快捷方式创建失败：'+$_.Exception.Message) }
        }
        try { $null=[IO.Directory]::CreateDirectory($Options.StateRoot);[IO.File]::WriteAllText((Join-Path $Options.StateRoot 'installer.json'),(@{directory=$destination}|ConvertTo-Json),[Text.Encoding]::UTF8) } catch { $warnings.Add('安装目录记录保存失败，下次请手动选择目录。') }
        Write-InstallStatus $State 100 ('安装完成：'+$release.Tag)
        $State.Result=@{Success=$true;Checked=$false;Tag=$release.Tag;Directory=$destination;Warnings=($warnings -join [Environment]::NewLine);Files=$count}
    } catch {
        $State.Result=@{Success=$false;Error=$_.Exception.Message;Cancelled=($_.Exception -is [OperationCanceledException])}
        Write-InstallStatus $State $State.Percent ('操作未完成：'+$_.Exception.Message)
    } finally {
        if ($scratch -and [IO.Directory]::Exists($scratch) -and -not $State.KeepRecovery) {
            try {
                $absolute=[IO.Path]::GetFullPath($scratch)
                $tempRoot=[IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
                if ([IO.Path]::GetDirectoryName($absolute) -ne $tempRoot -or [IO.Path]::GetFileName($absolute) -notmatch '^AtelierSetup-[a-f0-9]{32}$') { throw '临时清理路径校验失败。' }
                Assert-InstallPlainPath $absolute
                [IO.Directory]::Delete($absolute,$true)
            } catch { $State.Events.Enqueue('临时文件未清理：'+$scratch) }
        }
        $State.Done=$true
        if ($ownsMutex) { $mutex.ReleaseMutex() }
        if ($mutex) { $mutex.Dispose() }
    }
}
