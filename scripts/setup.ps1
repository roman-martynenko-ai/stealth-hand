<# Idempotent setup. Builds release binaries, creates the skills dir, writes a ready .mcp.json.generated.
   Does NOT touch any Claude config: copy the generated file or run `claude mcp add` yourself. #>
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$bin  = Join-Path $root 'target\release'
if (-not $SkipBuild) {
  Push-Location $root
  try { & (Join-Path $PSScriptRoot 'cg.cmd') build --release --workspace; if ($LASTEXITCODE) { throw "build failed" } } finally { Pop-Location }
}
foreach ($b in 'cua-daemon.exe','cua-uia-worker.exe','cua.exe','cua-mcp.exe') {
  if (-not (Test-Path (Join-Path $bin $b))) { Write-Warning "missing $b in $bin (name may differ; check target\release)" }
}
New-Item -ItemType Directory -Force (Join-Path $root 'skills'), (Join-Path $root 'build\runs') | Out-Null
$rootFwd = $root.Replace([string][char]92,'/')
$cfg = @"
{
  "mcpServers": {
    "cua": {
      "command": "$rootFwd/target/release/cua-mcp.exe",
      "args": [],
      "env": { "CUA_PIPE": "cua-runtime-v2", "CUA_SKILLS": "$rootFwd/skills" }
    }
  }
}
"@
Set-Content (Join-Path $root '.mcp.json.generated') $cfg -Encoding utf8
Write-Host "OK. MCP config written to .mcp.json.generated (not registered)."
Write-Host "Register for this project only:  copy it to <project>\.mcp.json   (or: claude mcp add cua -- $bin\cua-mcp.exe)"
Write-Host "Allow a target process:           $bin\cua.exe allow <pid>"
