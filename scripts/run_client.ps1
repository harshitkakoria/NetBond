# Run NetBond with Administrator privileges
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)

if (-not $isAdmin) {
    Write-Host "[*] Requesting Administrator elevation for Wintun virtual adapter..." -ForegroundColor Cyan
    Start-Process powershell.exe -Verb RunAs -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    exit
}

Set-Location -Path "$PSScriptRoot\.."
Write-Host "============================================================" -ForegroundColor Green
Write-Host "  🌐 Launching NetBond Windows Desktop Client" -ForegroundColor Green
Write-Host "============================================================" -ForegroundColor Green

& "$HOME\.cargo\bin\cargo.exe" run --release --bin netbond
