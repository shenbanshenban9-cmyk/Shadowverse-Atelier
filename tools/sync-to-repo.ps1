param([Parameter(Mandatory=$true)][string]$Repository)
$ErrorActionPreference='Stop'
$sourceRoot=[IO.Path]::GetFullPath((Split-Path $PSScriptRoot))
$target=[IO.Path]::GetFullPath((Resolve-Path -LiteralPath $Repository).Path).TrimEnd('\')
$gitRoot=(& git -C $target rev-parse --show-toplevel)
if($LASTEXITCODE -ne 0){throw '目标不是 Git 仓库。请先 git clone。'}
if([IO.Path]::GetFullPath($gitRoot).TrimEnd('\') -ne $target){throw '请传入仓库根目录，而不是子目录。'}
$changes=@(& git -C $target status --porcelain)
if($LASTEXITCODE -ne 0){throw '无法检查 Git 工作区。'}
if($changes.Count){throw '目标仓库有未提交更改。请先提交或使用 git stash -u 保存，再复制源码。'}
$manifest=Get-Content -LiteralPath (Join-Path $sourceRoot 'SOURCE-MANIFEST.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$names=@($manifest.files | ForEach-Object {$_.path})+@('SOURCE-MANIFEST.json')
foreach($name in $names){
 $sourceFile=[IO.Path]::GetFullPath((Join-Path $sourceRoot $name))
 $targetFile=[IO.Path]::GetFullPath((Join-Path $target $name))
 if(!$sourceFile.StartsWith($sourceRoot+'\',[StringComparison]::OrdinalIgnoreCase) -or !$targetFile.StartsWith($target+'\',[StringComparison]::OrdinalIgnoreCase)){throw '清单路径越界。'}
 if(!(Test-Path -LiteralPath $sourceFile -PathType Leaf)){throw ('源码文件缺失：'+$name)}
 $null=New-Item -ItemType Directory -Force -Path (Split-Path $targetFile)
 Copy-Item -LiteralPath $sourceFile -Destination $targetFile -Force
}
Write-Host '源码已复制。未删除仓库原有文件，未提交或推送。请检查 git status 和 git diff。'
