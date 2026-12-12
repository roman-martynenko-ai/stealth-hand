<#
  Stealth Hand uninstaller: reverses exactly what install.ps1 recorded in <Prefix>\.cua-install.json.
      powershell -ExecutionPolicy Bypass -File uninstall.ps1 [-Prefix <dir>] [-WhatIf]
  - stops cua-daemon / cua-uia-worker / cua-mcp that run from <Prefix>\bin (no other process)
  - removes the Claude Code MCP entry "cua" (user scope) ONLY if the installer added it and the claude CLI exists
  - removes the skill copy the installer made (only with -InstallSkill at install time)
  - deletes <Prefix> (refuses unless the manifest exists there)
  It never touches claude_desktop_config.json: remove the "cua" entry yourself if you pasted the snippet.
  -Dev: legacy repo cleanup (stop.ps1, drop <repo>\dist and .mcp.json.generated; -Purge also build\ and target\).
#>
[CmdletBinding(SupportsShouldProcess)]
param(
  [string]$Prefix = (Join-Path $env:LOCALAPPDATA 'cua-runtime'),
  [switch]$NoClaudeCode,
  [switch]$Dev,
  [switch]$Purge
)
$ErrorActionPreference = 'Stop'
$dry = [bool]$WhatIfPreference; $WhatIfPreference = $false   # we print our own plan; keep built-in cmdlets (Resolve-Path, Get-Content...) working in dry-run
function Act($text, [scriptblock]$do) { if ($dry) { Write-Host "[WhatIf] $text" } else { Write-Host "[do]     $text"; & $do } }

if ($Dev) {
  $root = Split-Path $PSScriptRoot -Parent
  Act 'stop dev daemon (scripts\stop.ps1)' { & (Join-Path $PSScriptRoot 'stop.ps1') 2>$null }
  Act "remove $root\.mcp.json.generated and $root\dist" {
    Remove-Item (Join-Path $root '.mcp.json.generated') -ErrorAction SilentlyContinue
    Remove-Item (Join-Path $root 'dist') -Recurse -Force -ErrorAction SilentlyContinue
  }
  if ($Purge) { Act "remove $root\build and $root\target" { Remove-Item (Join-Path $root 'build'), (Join-Path $root 'target') -Recurse -Force -ErrorAction SilentlyContinue } }
  return
}

$Prefix = [IO.Path]::GetFullPath($Prefix)
$manifestPath = Join-Path $Prefix '.cua-install.json'
if (-not (Test-Path $manifestPath)) {
  Write-Host "nothing to uninstall: $manifestPath not found (not installed by install.ps1, or already removed)."
  return
}
$m = Get-Content $manifestPath -Raw | ConvertFrom-Json
if ($m.product -ne 'cua-runtime') { throw "refusing: $manifestPath is not a cua-runtime manifest" }
$bin = Join-Path $Prefix 'bin'

# 1. processes that run from the install folder
if ($dry) { Write-Host "[WhatIf] stop cua-daemon/cua-uia-worker/cua-mcp running from $bin" }
else {
  Get-Process cua-daemon, cua-uia-worker, cua-mcp -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($bin, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object {
    Write-Host "[do]     stopping $($_.Name) pid $($_.Id)"; Stop-Process -Id $_.Id -Force
  }
}

# 2. Claude Code registration (only what we added)
if ($m.claude_code_registered -and -not $NoClaudeCode) {
  # claude.exe/.cmd, not the npm claude.ps1 shim; EAP=Continue so a stderr line does not abort the uninstall (PS 5.1)
  $claude = Get-Command claude -CommandType Application -All -ErrorAction SilentlyContinue | Where-Object { $_.Extension -in '.exe', '.cmd', '.bat' } | Select-Object -First 1
  if (-not $claude) { Write-Host "[claude] CLI not found; remove the entry later with:  claude mcp remove cua --scope user" }
  elseif ($dry) { Write-Host "[WhatIf] claude mcp remove cua --scope user" }
  else {
    Write-Host '[do]     claude mcp remove cua --scope user'
    $ErrorActionPreference = 'Continue'
    & $claude.Source mcp remove cua --scope user 2>&1 | ForEach-Object { Write-Host "$_" }
    $ErrorActionPreference = 'Stop'
  }
} else { Write-Host '[claude] nothing to remove (installer did not register it, or -NoClaudeCode)' }

# 3. skill copy
if ($m.skill_dir) {
  $sd = [string]$m.skill_dir
  if ((Split-Path $sd -Leaf) -eq 'cua') { Act "remove skill copy $sd" { Remove-Item $sd -Recurse -Force -ErrorAction SilentlyContinue } }
  else { Write-Host "[skip]   skill dir $sd does not end in \cua; not deleting" }
}

# 4. the install folder itself
Act "remove $Prefix" {
  Remove-Item $Prefix -Recurse -Force -ErrorAction SilentlyContinue
  if (Test-Path $Prefix) { Write-Warning "$Prefix could not be fully removed (a file is in use, possibly this script); delete it by hand." }
}
Write-Host ''
if ($dry) { Write-Host 'DRY RUN - nothing was changed.' } else { Write-Host 'uninstalled. If you pasted the snippet into claude_desktop_config.json, remove the "cua" entry there yourself.' }
