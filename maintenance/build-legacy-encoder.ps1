param(
    [string]$Zig = $env:ZIG,
    [string]$Output = "$PSScriptRoot/../../.work/v12/target/release/legacy-bcn.dll"
)
$ErrorActionPreference = 'Stop'
$source = [IO.Path]::GetFullPath("$PSScriptRoot/../vendor/legacy-bcn")
if (-not $Zig) {
    $Zig = "$PSScriptRoot/../../.work/v12/cc/ziglang/zig.exe"
    if (-not (Test-Path -LiteralPath $Zig -PathType Leaf)) {
        $Zig = (Get-Command zig.exe -CommandType Application -ErrorAction Stop).Source
    }
}
$zigPath = (Resolve-Path -LiteralPath $Zig).Path
$outputPath = [IO.Path]::GetFullPath($Output)
New-Item -ItemType Directory -Path ([IO.Path]::GetDirectoryName($outputPath)) -Force | Out-Null
$arguments = @('c++', '-shared', '-O3', '-std=c++20', '-target', 'x86_64-windows-gnu',
    '-I', $source, "$source/bridge.cpp", "$source/ProcessDxtc.cpp",
    "$source/Dither.cpp", "$source/Tables.cpp", "$source/bc7enc.cpp", '-o', $outputPath)
& $zigPath @arguments
if ($LASTEXITCODE -ne 0) { throw "Legacy texture compiler failed with exit code $LASTEXITCODE" }
