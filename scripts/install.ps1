<#
  LOCAL release packaging (nothing is published, nothing is registered).
  1. builds release binaries (scripts\cg.cmd build --release --workspace) unless -SkipBuild
  2. copies the runtime binaries + the skill + an MCP config snippet into <repo>\dist\
  3. writes dist\SHA256SUMS (sha256sum format: "<hash> *<relative path>")
  4. PRINTS the MCP snippet and the `claude mcp add` line. It does NOT touch any Claude config,
     registry, PATH, scheduled task or autostart.
  Idempotent: dist\ is deleted and rebuilt each run. Undo with scripts\uninstall.ps1 (add -Purge to drop target\ and build\).
#>
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$dist = Join-Path $root 'dist'
$rel  = Join-Path $root 'target\release'
# Release-zip mode: the zip ships bin\ next to scripts\, so there is nothing to build. Print the MCP snippet for this folder and stop.
if ((Test-Path (Join-Path $root 'bin\cua-mcp.exe')) -and -not (Test-Path (Join-Path $root 'Cargo.toml'))) {
  $z = $root.Replace([string][char]92, '/')
  $zs = @"
{
  "mcpServers": {
    "cua": {
      "command": "$z/bin/cua-mcp.exe",
      "args": [],
      "env": { "CUA_PIPE": "cua-runtime-v2", "CUA_SKILLS": "$z/skills" }
    }
  }
}
"@
  Write-Host 'Release-zip layout detected. NOTHING was registered. Paste this into a project .mcp.json:'
  Write-Host $zs
  Write-Host "or run:  claude mcp add cua --scope project -e CUA_PIPE=cua-runtime-v2 -e CUA_SKILLS=$z/skills -- $z/bin/cua-mcp.exe"
  Write-Host "Skill (optional): copy $root\skill\cua to <project>\.claude\skills\cua"
  Write-Host "Allow a target process (you, not the model):  $root\bin\cua.exe allow <pid>"
  return
}
if (-not $SkipBuild) {
  Push-Location $root
  try { & (Join-Path $PSScriptRoot 'cg.cmd') build --release --workspace; if ($LASTEXITCODE) { throw 'build failed' } } finally { Pop-Location }
}
$bins = 'cua.exe', 'cua-daemon.exe', 'cua-mcp.exe', 'cua-uia-worker.exe'
foreach ($b in $bins) { if (-not (Test-Path (Join-Path $rel $b))) { throw "missing $b in $rel (build first)" } }
# only ever delete a dist\ that really is <repo>\dist
if (Test-Path $dist) { if ((Resolve-Path $dist).Path -ne (Join-Path (Resolve-Path $root).Path 'dist')) { throw 'refusing to delete unexpected dist path' }; Remove-Item $dist -Recurse -Force }
New-Item -ItemType Directory -Force (Join-Path $dist 'bin'), (Join-Path $dist 'skill\cua'), (Join-Path $dist 'skills') | Out-Null
foreach ($b in $bins) { Copy-Item (Join-Path $rel $b) (Join-Path $dist "bin\$b") }
Copy-Item (Join-Path $root '.claude\skills\cua\SKILL.md') (Join-Path $dist 'skill\cua\SKILL.md')
Copy-Item (Join-Path $root 'docs\RELEASE_NOTES.md') (Join-Path $dist 'RELEASE_NOTES.md')

$d = $dist.Replace([string][char]92, '/')
$snippet = @"
{
  "mcpServers": {
    "cua": {
      "command": "$d/bin/cua-mcp.exe",
      "args": [],
      "env": { "CUA_PIPE": "cua-runtime-v2", "CUA_SKILLS": "$d/skills" }
    }
  }
}
"@
Set-Content (Join-Path $dist 'mcp-config.snippet.json') $snippet -Encoding utf8

# SHA256SUMS over every file in dist except itself
$lines = Get-ChildItem $dist -Recurse -File | Where-Object { $_.Name -ne 'SHA256SUMS' } | Sort-Object FullName | ForEach-Object {
  $h = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower()
  $r = $_.FullName.Substring($dist.Length + 1).Replace([string][char]92, '/')
  "$h *$r"
}
[System.IO.File]::WriteAllText((Join-Path $dist 'SHA256SUMS'), (($lines -join "`n") + "`n"), (New-Object System.Text.UTF8Encoding($false)))

Write-Host "dist ready: $dist"
Get-Content (Join-Path $dist 'SHA256SUMS') | ForEach-Object { Write-Host "  $_" }
Write-Host ''
Write-Host 'NOTHING was registered. To use it with Claude Code, either paste this into a project .mcp.json:'
Write-Host $snippet
Write-Host ''
Write-Host "or run:  claude mcp add cua --scope project -e CUA_PIPE=cua-runtime-v2 -e CUA_SKILLS=$d/skills -- $d/bin/cua-mcp.exe"
Write-Host "Skill (optional): copy $dist\skill\cua to <project>\.claude\skills\cua"
Write-Host "Allow a target process (you, not the model):  $dist\bin\cua.exe allow <pid>"
Write-Host 'Verify the package:  scripts\smoke_dist.ps1'
