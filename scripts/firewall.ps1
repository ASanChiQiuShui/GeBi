# 为「隔壁」放行 Windows 防火墙（需要管理员）
# 用法： 右键"以管理员身份运行 PowerShell" → powershell -ExecutionPolicy Bypass -File scripts\firewall.ps1
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($root)) {
    $root = (Get-Location).Path
}
$exe = Join-Path $root 'target\release\gebi.exe'

if (-not (Test-Path $exe)) {
    Write-Host "找不到 $exe，请先运行 scripts\build.ps1 -Release" -ForegroundColor Yellow
    exit 1
}

Write-Host "==> 放行 TCP 入站（文件传输）" -ForegroundColor Cyan
New-NetFirewallRule -DisplayName "隔壁 (TCP 47822)" -Direction Inbound -Protocol TCP `
    -LocalPort 47822 -Action Allow -Profile Private -ErrorAction SilentlyContinue | Out-Null

Write-Host "==> 放行 UDP 入站（设备发现 47821）" -ForegroundColor Cyan
New-NetFirewallRule -DisplayName "隔壁 (UDP 47821)" -Direction Inbound -Protocol UDP `
    -LocalPort 47821 -Action Allow -Profile Private -ErrorAction SilentlyContinue | Out-Null

Write-Host "==> 放行程序本体" -ForegroundColor Cyan
New-NetFirewallRule -DisplayName "隔壁 (程序)" -Direction Inbound -Program $exe `
    -Action Allow -Profile Private -ErrorAction SilentlyContinue | Out-Null

Write-Host "完成。若仍互相发现不到，请确认两台机器在同一网段、且网络配置为「专用网络」。" -ForegroundColor Green
