param([string]$Pipe = 'cua-runtime-v2')
$bin = Join-Path (Split-Path $PSScriptRoot -Parent) 'target\release'
& (Join-Path $bin 'cua.exe') --pipe $Pipe shutdown
Start-Sleep -Milliseconds 300
Get-Process cua-daemon, cua-uia-worker -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$bin*" } | Stop-Process -Force
