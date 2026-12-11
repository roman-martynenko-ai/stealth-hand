<# Removes everything setup created. Touches no Claude config. -Purge also deletes build\ and target\. #>
param([switch]$Purge)
$root = Split-Path $PSScriptRoot -Parent
& (Join-Path $PSScriptRoot 'stop.ps1') 2>$null
Remove-Item (Join-Path $root '.mcp.json.generated') -ErrorAction SilentlyContinue
Remove-Item (Join-Path $root 'dist') -Recurse -Force -ErrorAction SilentlyContinue   # scripts\install.ps1 output
if ($Purge) { Remove-Item (Join-Path $root 'build'), (Join-Path $root 'target') -Recurse -Force -ErrorAction SilentlyContinue }
Write-Host 'uninstalled (skills\ kept; delete manually if wanted). If you registered cua-mcp in a Claude config (claude mcp remove cua, or delete the entry from .mcp.json), remove it there; install.ps1 never does that for you.'
