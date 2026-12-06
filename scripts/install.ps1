$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Push-Location $root
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
} finally { Pop-Location }

$dest = Join-Path $env:LOCALAPPDATA 'Programs\Popit'
New-Item -ItemType Directory -Force $dest | Out-Null

Get-Process popit -ErrorAction SilentlyContinue | Stop-Process -Force -PassThru | Wait-Process

# The exe stays locked for a moment after the process exits (scanner, handle release): retry.
for ($i = 1; ; $i++) {
    try { Copy-Item (Join-Path $root 'target\release\popit.exe') $dest -Force -ErrorAction Stop; break }
    catch { if ($i -ge 20) { throw }; Start-Sleep -Milliseconds 250 }
}
Start-Process (Join-Path $dest 'popit.exe') -ArgumentList '--background'
Write-Host "Installed and started: $dest\popit.exe"
