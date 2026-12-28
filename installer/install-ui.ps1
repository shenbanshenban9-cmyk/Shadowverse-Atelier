Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[Windows.Forms.Application]::EnableVisualStyles()
$script:CoreSource=($script:InstallerSource -split '(?m)^#==ATELIER_UI==\r?$',2)[0]
$script:StateRoot=Join-Path $env:LOCALAPPDATA 'ShadowverseAtelier-Installer'
if ($env:ATELIER_SETUP_STATE) { $script:StateRoot=$env:ATELIER_SETUP_STATE }
$default=Join-Path $env:LOCALAPPDATA 'Programs\影之工坊'
try {
    $saved=Get-Content -LiteralPath (Join-Path $script:StateRoot 'installer.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($saved.directory) { $default=[string]$saved.directory }
} catch {}
if ($env:ATELIER_INSTALLER_SELF) {
    $beside=[IO.Path]::GetDirectoryName($env:ATELIER_INSTALLER_SELF)
    if (Test-Path -LiteralPath (Join-Path $beside '影之工坊.exe')) { $default=$beside }
}
$script:Busy=$false;$script:Worker=$null;$script:Async=$null;$script:Shared=$null;$script:LastDirectory=$null
$script:LogFile=Join-Path $script:StateRoot ('安装日志-'+[DateTime]::Now.ToString('yyyyMMdd-HHmmss')+'.txt')
$form=[Windows.Forms.Form]::new();$form.Text='影之工坊安装器 v'+$script:AtelierInstallerVersion;$form.ClientSize=[Drawing.Size]::new(700,650)
$form.StartPosition='CenterScreen';$form.FormBorderStyle='FixedSingle';$form.MaximizeBox=$false
$form.AutoScaleMode='Dpi';$form.Font=[Drawing.Font]::new('Microsoft YaHei UI',10);$form.BackColor=[Drawing.Color]::White
function Add-SetupLabel([string]$Text,[int]$X,[int]$Y,[int]$W,[int]$H) {
    $label=[Windows.Forms.Label]::new();$label.Text=$Text;$label.SetBounds($X,$Y,$W,$H);$form.Controls.Add($label);return $label
}
$title=Add-SetupLabel '影之工坊' 28 22 430 48;$title.Font=[Drawing.Font]::new('Microsoft YaHei UI',25,[Drawing.FontStyle]::Bold)
$null=Add-SetupLabel '安装最新正式版。已安装同一版本也可以点“一键更新”修复缺失文件。' 30 76 630 28
$null=Add-SetupLabel '安装 / 更新目录' 30 122 300 24
$pathBox=[Windows.Forms.TextBox]::new();$pathBox.SetBounds(30,151,536,32);$pathBox.Text=$default;$form.Controls.Add($pathBox)
$browse=[Windows.Forms.Button]::new();$browse.Text='选择目录';$browse.SetBounds(580,149,90,34);$form.Controls.Add($browse)
$null=Add-SetupLabel '正式版在原目录更新，保留数据和备份。云测版请另选空目录，点击“一键安装”。' 30 191 640 26
$null=Add-SetupLabel '下载线路' 30 230 100 26
$route=[Windows.Forms.ComboBox]::new();$route.SetBounds(133,226,202,32);$route.DropDownStyle='DropDownList';$null=$route.Items.Add('GitHub 直连');$null=$route.Items.Add('GitHub 镜像');$route.SelectedIndex=0;$form.Controls.Add($route)
$check=[Windows.Forms.Button]::new();$check.Text='检查最新版';$check.SetBounds(522,224,148,35);$form.Controls.Add($check)
$mirrorLabel=Add-SetupLabel '镜像前缀' 30 276 100 26
$mirror=[Windows.Forms.TextBox]::new();$mirror.SetBounds(133,272,537,32);$mirror.Text='https://gh-proxy.com/';$mirror.Enabled=$false;$form.Controls.Add($mirror)
$hint=Add-SetupLabel '可修改镜像地址。镜像下载或校验失败时自动切换到 GitHub 直连。' 30 314 640 26;$hint.ForeColor=[Drawing.Color]::FromArgb(95,105,120)
$shortcut=[Windows.Forms.CheckBox]::new();$shortcut.Text='创建桌面快捷方式';$shortcut.SetBounds(30,353,290,28);$shortcut.Checked=$true;$form.Controls.Add($shortcut)
$install=[Windows.Forms.Button]::new();$install.Text='一键安装';$install.SetBounds(351,350,150,40);$install.BackColor=[Drawing.Color]::FromArgb(43,73,245);$install.ForeColor=[Drawing.Color]::White;$install.FlatStyle='Flat';$form.Controls.Add($install)
$update=[Windows.Forms.Button]::new();$update.Text='一键更新';$update.SetBounds(520,350,150,40);$form.Controls.Add($update)
$status=Add-SetupLabel '选择目录和下载线路后开始。无需安装 Python 或其他工具。' 30 409 640 28
$progress=[Windows.Forms.ProgressBar]::new();$progress.SetBounds(30,445,640,17);$form.Controls.Add($progress)
$logBox=[Windows.Forms.TextBox]::new();$logBox.Multiline=$true;$logBox.ReadOnly=$true;$logBox.ScrollBars='Vertical';$logBox.SetBounds(30,477,640,101);$logBox.BackColor=[Drawing.Color]::FromArgb(247,249,252);$form.Controls.Add($logBox)
$open=[Windows.Forms.Button]::new();$open.Text='打开安装目录';$open.SetBounds(30,597,145,32);$open.Enabled=$false;$form.Controls.Add($open)
$logs=[Windows.Forms.Button]::new();$logs.Text='查看安装日志';$logs.SetBounds(190,597,145,32);$logs.Enabled=$false;$form.Controls.Add($logs)
$cancel=[Windows.Forms.Button]::new();$cancel.Text='关闭';$cancel.SetBounds(560,597,110,32);$form.Controls.Add($cancel)
$tip=[Windows.Forms.ToolTip]::new();$tip.SetToolTip($mirror,'可使用支持 GitHub Release 下载的 HTTPS 镜像前缀。')
$browse.Add_Click({
    $dialog=[Windows.Forms.FolderBrowserDialog]::new();$dialog.Description='正式版更新请选择原目录。从云测版切换请另选空目录，保留原目录和备份。';$dialog.ShowNewFolderButton=$true
    if (Test-Path -LiteralPath $pathBox.Text -PathType Container) { $dialog.SelectedPath=$pathBox.Text }
    if ($dialog.ShowDialog($form) -eq 'OK') { $pathBox.Text=$dialog.SelectedPath };$dialog.Dispose()
})
$route.Add_SelectedIndexChanged({$mirror.Enabled=($route.SelectedIndex -eq 1 -and -not $script:Busy)})
function Save-SetupLog {
    try { $null=[IO.Directory]::CreateDirectory($script:StateRoot);[IO.File]::WriteAllText($script:LogFile,$logBox.Text,[Text.Encoding]::UTF8);$logs.Enabled=$true } catch {}
}
function Start-SetupAction([string]$Action) {
    if ($script:Busy) { return }
    try {
        $directory=Get-InstallDirectory $pathBox.Text
        if ($Action -ne 'check') { $null=Get-InstalledVersion $directory }
        if ($route.SelectedIndex -eq 1) { $null=Get-MirrorPrefix $mirror.Text }
        if ($Action -eq 'update' -and -not (Test-Path -LiteralPath (Join-Path $directory '影之工坊.exe') -PathType Leaf)) { throw '请先选择已有的影之工坊安装目录。' }
        $options=@{Action=$Action;Directory=$directory;Route=$(if($route.SelectedIndex -eq 1){'mirror'}else{'direct'});Mirror=$mirror.Text;Shortcut=$shortcut.Checked;StateRoot=$script:StateRoot}
        $script:Shared=New-InstallState;$script:Busy=$true;$open.Enabled=$false
        foreach ($control in @($pathBox,$browse,$route,$mirror,$shortcut,$install,$update,$check)) { $control.Enabled=$false }
        $cancel.Text='取消操作';$status.Text='正在连接…';$progress.Value=0
        $script:Worker=[PowerShell]::Create()
        $null=$script:Worker.AddScript("param(`$Options,`$State)`r`n"+$script:CoreSource+"`r`nInvoke-AtelierInstall `$Options `$State").AddArgument($options).AddArgument($script:Shared)
        $script:Async=$script:Worker.BeginInvoke()
        $timer.Start()
    } catch {
        $script:Busy=$false
        foreach($control in @($pathBox,$browse,$route,$shortcut,$install,$update,$check)){$control.Enabled=$true}
        $mirror.Enabled=($route.SelectedIndex -eq 1);$cancel.Text='关闭';$cancel.Enabled=$true
        if ($_.Exception.Data['AtelierTestChannel']) {
            $message=$_.Exception.Message+[Environment]::NewLine+[Environment]::NewLine+'现在选择正式版的新目录吗？选择后请确认路径，再点击“一键安装”。'
            if ([Windows.Forms.MessageBox]::Show($form,$message,'保留测试版，另装正式版','YesNo','Information') -eq 'Yes') {
                $browse.PerformClick()
            }
        } else {
            [Windows.Forms.MessageBox]::Show($form,$_.Exception.Message,'无法开始','OK','Information') | Out-Null
        }
    }
}
$install.Add_Click({Start-SetupAction 'install'});$update.Add_Click({Start-SetupAction 'update'});$check.Add_Click({Start-SetupAction 'check'})
$cancel.Add_Click({if($script:Busy){$script:Shared.Cancel=$true;$cancel.Enabled=$false;$status.Text='正在取消，请等待网络请求结束或文件回滚…'}else{$form.Close()}})
$form.Add_FormClosing({param($sender,$eventArgs) if($script:Busy){$eventArgs.Cancel=$true;$script:Shared.Cancel=$true;$status.Text='正在取消，请等待文件回滚完成后关闭。'}})
$open.Add_Click({if($script:LastDirectory){Start-Process -FilePath explorer.exe -ArgumentList ('"'+$script:LastDirectory+'"')}})
$logs.Add_Click({if(Test-Path -LiteralPath $script:LogFile){Start-Process -FilePath notepad.exe -ArgumentList ('"'+$script:LogFile+'"')}})
$timer=[Windows.Forms.Timer]::new();$timer.Interval=150
$timer.Add_Tick({
    if(-not $script:Shared){return}
    $entry=$null
    while($script:Shared.Events.TryDequeue([ref]$entry)){$logBox.AppendText($entry+[Environment]::NewLine)}
    $progress.Value=[int]$script:Shared.Percent;$status.Text=[string]$script:Shared.Message
    if(-not $script:Async.IsCompleted){return}
    $timer.Stop();$script:Busy=$false
    try{$null=$script:Worker.EndInvoke($script:Async)}catch{$script:Shared.Result=@{Success=$false;Error=$_.Exception.Message}}
    $script:Worker.Dispose();$result=$script:Shared.Result
    foreach($control in @($pathBox,$browse,$route,$shortcut,$install,$update,$check)){$control.Enabled=$true}
    $mirror.Enabled=($route.SelectedIndex -eq 1);$cancel.Text='关闭';$cancel.Enabled=$true
    if($result -and $result.Success){
        if($result.Checked){$status.Text='最新正式版：'+$result.Tag+' · '+$result.Asset;$logBox.AppendText($status.Text+[Environment]::NewLine)}
        else{
            $script:LastDirectory=$result.Directory;$open.Enabled=$true
            $status.Text='安装完成：'+$result.Tag+'。可从桌面快捷方式或安装目录启动。'
            if($result.Warnings){$logBox.AppendText($result.Warnings+[Environment]::NewLine)}
            [Windows.Forms.MessageBox]::Show($form,('安装完成：'+$result.Tag+[Environment]::NewLine+$result.Directory+$(if($result.Warnings){[Environment]::NewLine+[Environment]::NewLine+$result.Warnings}else{''})),'影之工坊安装器','OK','Information')|Out-Null
        }
    }else{
        $message=if($result){$result.Error}else{'后台任务未返回结果。'}
        $status.Text=if($result.Cancelled){'操作已取消。'}else{'操作未完成，可切换线路或目录后重试。'}
        [Windows.Forms.MessageBox]::Show($form,$message,'操作未完成','OK','Information')|Out-Null
    }
    Save-SetupLog
})
$form.Add_Shown({$pathBox.Select($pathBox.Text.Length,0)})
$null=$form.ShowDialog();$timer.Dispose();$form.Dispose()
