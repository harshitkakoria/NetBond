# Build script for NetBond Client and Server binaries
Set-Location -Path "$PSScriptRoot\.."

Write-Host "============================================================" -ForegroundColor Cyan
Write-Host "  🔨 Building NetBond Release Binaries" -ForegroundColor Cyan
Write-Host "============================================================" -ForegroundColor Cyan

& "$HOME\.cargo\bin\cargo.exe" build --release

if ($LASTEXITCODE -eq 0) {
    Write-Host "`n[+] Build successful!" -ForegroundColor Green
    Write-Host "  Client Binary: target\release\netbond.exe" -ForegroundColor Green
    Write-Host "  Server Binary: target\release\netbond-server.exe" -ForegroundColor Green
} else {
    Write-Host "`n[-] Build failed!" -ForegroundColor Red
}
