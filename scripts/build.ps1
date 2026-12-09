# 隔壁 构建脚本
# 用法： powershell -ExecutionPolicy Bypass -File scripts\build.ps1 [-Release]
param(
    [switch]$Release
)

$ErrorActionPreference = 'Stop'
# 优先用脚本所在目录。有的 PowerShell 配置会让自动变量是空的，这时退回当前目录（请在项目根目录运行）。
$scriptDir = $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($scriptDir)) {
    $scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
}
$root = $null
if (-not [string]::IsNullOrWhiteSpace($scriptDir)) {
    $root = Split-Path -Parent $scriptDir
}
$cargoToml = $null
if (-not [string]::IsNullOrWhiteSpace($root)) {
    $cargoToml = Join-Path $root 'Cargo.toml'
}
if ([string]::IsNullOrWhiteSpace($cargoToml) -or -not (Test-Path -LiteralPath $cargoToml)) {
    $root = (Get-Location).Path
}
Set-Location -LiteralPath $root

if ($Release) {
    Write-Host "==> cargo build --release" -ForegroundColor Cyan
    cargo build --release

    # 编译产物叫 gebi.exe，拷到 dist 时用软件名
    $distDir = Join-Path $root "dist"
    if ([string]::IsNullOrWhiteSpace($distDir)) { $distDir = "$root\dist" }
    New-Item -ItemType Directory -Force -Path $distDir | Out-Null
    $target = Join-Path $root "target\release\gebi.exe"
    if ([string]::IsNullOrWhiteSpace($target)) { $target = "$root\target\release\gebi.exe" }
    $outName = -join @([char]0x9694, [char]0x58C1, '.exe')
    $out = Join-Path $distDir $outName
    if ([string]::IsNullOrWhiteSpace($out)) { $out = "$distDir\$outName" }
    Copy-Item $target $out -Force

    $sizeMb = [math]::Round((Get-Item $out).Length / 1MB, 1)
    Write-Host ""
    Write-Host "产物: $target" -ForegroundColor Green
    Write-Host "分发: $out  ($sizeMb MB，单文件，静态 CRT)" -ForegroundColor Green
} else {
    Write-Host "==> cargo build" -ForegroundColor Cyan
    cargo build
    Write-Host ""
    Write-Host "产物: $root\target\debug\gebi.exe" -ForegroundColor Green
}
