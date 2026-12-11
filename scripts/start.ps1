param([string]$Pipe = 'cua-runtime-v2')
$bin = Join-Path (Split-Path $PSScriptRoot -Parent) 'target\release'
if (Get-Process cua-daemon -ErrorAction SilentlyContinue) { Write-Host 'daemon already running'; exit 0 }
Start-Process (Join-Path $bin 'cua-daemon.exe') -ArgumentList '--pipe', $Pipe, '--audit', (Join-Path (Split-Path $PSScriptRoot -Parent) 'build\audit.jsonl') -WindowStyle Hidden
Start-Sleep -Milliseconds 400
& (Join-Path $bin 'cua.exe') --pipe $Pipe doctor
