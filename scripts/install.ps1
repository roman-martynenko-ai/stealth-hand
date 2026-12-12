<#
  Stealth Hand installer. Run from the UNZIPPED release folder (or from <repo>\dist\<package>):

      powershell -ExecutionPolicy Bypass -File .\install.ps1

  What it does (no admin, nothing outside the folders listed here):
    1. copies the package to  -Prefix  (default %LOCALAPPDATA%\cua-runtime)   and writes <Prefix>\.cua-install.json (what we added)
    2. Claude Code: if the `claude` CLI exists, registers MCP server "cua" at USER scope (`claude mcp add`), only if not already ours
    3. prints the JSON snippet for Claude Desktop (it does NOT edit claude_desktop_config.json)
    4. optional -InstallSkill: copies the usage skill to -SkillDir (default ~\.claude\skills\cua)
  Never touched: PATH, registry, scheduled tasks, autostart, services.
  Idempotent: running it again upgrades in place. A foreign "cua" MCP entry that points somewhere else is left alone unless -Force.
  -WhatIf prints every action and changes nothing (it does not even call the claude CLI). Use -Prefix/-SkillDir to test in a temp folder
  and -NoClaudeCode to skip the Claude Code step.  Undo everything with uninstall.ps1.
#>
[CmdletBinding(SupportsShouldProcess)]
param(
  [string]$Prefix = (Join-Path $env:LOCALAPPDATA 'cua-runtime'),
  [string]$SkillDir = (Join-Path $HOME '.claude\skills\cua'),
  [switch]$InstallSkill,
  [switch]$NoClaudeCode,
  [switch]$Force,
  [switch]$SkipVerify
)
$ErrorActionPreference = 'Stop'
$dry = [bool]$WhatIfPreference; $WhatIfPreference = $false   # we print our own plan; keep built-in cmdlets (Resolve-Path, Get-Content...) working in dry-run
$sw = [Diagnostics.Stopwatch]::StartNew()
function Act($text, [scriptblock]$do) { if ($dry) { Write-Host "[WhatIf] $text" } else { Write-Host "[do]     $text"; & $do } }
function Slash($p) { $p.Replace([string][char]92, '/') }

# ---- locate the package root (zip root: bin\cua-mcp.exe next to this script; repo: <repo>\dist\...)
$src = $null
foreach ($c in @($PSScriptRoot, (Join-Path (Split-Path $PSScriptRoot -Parent) 'dist'))) {
  if (Test-Path (Join-Path $c 'bin\cua-mcp.exe')) { $src = (Resolve-Path $c).Path; break }
}
if (-not $src) { throw "package not found: expected bin\cua-mcp.exe next to install.ps1. Run it from the unzipped release folder." }
foreach ($b in 'cua.exe', 'cua-daemon.exe', 'cua-mcp.exe', 'cua-uia-worker.exe') { if (-not (Test-Path (Join-Path $src "bin\$b"))) { throw "package incomplete: bin\$b missing" } }
if (-not (Test-Path (Join-Path $src 'skills'))) { throw 'package incomplete: skills\ missing' }

# ---- verify checksums of the package before copying
if (-not $SkipVerify -and (Test-Path (Join-Path $src 'SHA256SUMS'))) {
  $bad = @()
  foreach ($l in Get-Content (Join-Path $src 'SHA256SUMS')) {
    if (-not $l.Trim()) { continue }
    $h, $f = $l -split ' \*', 2
    $p = Join-Path $src $f
    if (-not (Test-Path $p) -or (Get-FileHash $p -Algorithm SHA256).Hash.ToLower() -ne $h) { $bad += $f }
  }
  if ($bad) { throw "checksum mismatch in package: $($bad -join ', ') (re-download, or -SkipVerify if you edited files on purpose)" }
  Write-Host "checksums OK ($src)"
}

$Prefix = [IO.Path]::GetFullPath($Prefix)
$bin = Join-Path $Prefix 'bin'
$manifestPath = Join-Path $Prefix '.cua-install.json'
$mcpExe = Slash (Join-Path $bin 'cua-mcp.exe')
$skillsPath = Slash (Join-Path $Prefix 'skills')
if ($src.TrimEnd([char]92) -ieq $Prefix.TrimEnd([char]92)) { throw 'source and -Prefix are the same folder; run install.ps1 from the unzipped package, not from the installed copy' }

$prev = $null
if (Test-Path $manifestPath) { $prev = Get-Content $manifestPath -Raw | ConvertFrom-Json }
elseif ((Test-Path $Prefix) -and (Get-ChildItem $Prefix -Force | Select-Object -First 1)) {
  if (-not $Force) { throw "$Prefix exists, is not empty and was not created by this installer (no .cua-install.json). Choose another -Prefix or use -Force." }
}

# ---- 1. stop a daemon that runs from the install folder (only ours; a locked exe cannot be replaced)
if ($dry) { Write-Host "[WhatIf] stop any cua-daemon/cua-uia-worker/cua-mcp running from $bin" }
elseif (Test-Path $bin) {
  Get-Process cua-daemon, cua-uia-worker, cua-mcp -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($bin, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object {
    Write-Host "[do]     stopping $($_.Name) pid $($_.Id) (runs from $bin)"; Stop-Process -Id $_.Id -Force
  }
}

# ---- 2. copy
$items = @(Get-ChildItem $src -Recurse -File)
Act "copy $($items.Count) files $src -> $Prefix" {
  New-Item -ItemType Directory -Force $Prefix | Out-Null
  foreach ($f in $items) {
    $rel = $f.FullName.Substring($src.Length).TrimStart([char]92)
    $dst = Join-Path $Prefix $rel
    New-Item -ItemType Directory -Force (Split-Path $dst -Parent) | Out-Null
    Copy-Item $f.FullName $dst -Force
  }
}
$snippet = @"
{
  "mcpServers": {
    "cua": {
      "command": "$mcpExe",
      "args": [],
      "env": { "CUA_PIPE": "cua-runtime-v2", "CUA_SKILLS": "$skillsPath" }
    }
  }
}
"@
Act "write $Prefix\mcp-config.snippet.json" { [IO.File]::WriteAllText((Join-Path $Prefix 'mcp-config.snippet.json'), $snippet, (New-Object Text.UTF8Encoding($false))) }

# ---- 3. Claude Code (user scope)
$claude = $null
if (-not $NoClaudeCode) { $claude = Get-Command claude -ErrorAction SilentlyContinue }
$registered = $false; $regNote = ''
if ($NoClaudeCode) { $regNote = 'skipped (-NoClaudeCode)'; Write-Host "[claude] $regNote" }
elseif (-not $claude) { $regNote = 'claude CLI not found - use the Claude Desktop snippet below or register later'; Write-Host "[claude] $regNote" }
elseif ($dry) {
  Write-Host "[WhatIf] claude CLI found. Would check `claude mcp get cua`, then run: claude mcp add cua --scope user -e CUA_PIPE=cua-runtime-v2 -e CUA_SKILLS=$skillsPath -- $mcpExe"
} else {
  $cur = ((& $claude.Source mcp get cua 2>&1) | Out-String)
  $exists = ($LASTEXITCODE -eq 0) -and ($cur -match 'cua')
  if ($exists -and $cur.ToLower().Replace('\', '/').Contains($mcpExe.ToLower())) { $registered = $true; $regNote = 'already registered (points here)' }
  elseif ($exists -and -not $Force) { $regNote = "an MCP server 'cua' already exists and points elsewhere; left unchanged (re-run with -Force to replace it)" }
  else {
    if ($exists) { & $claude.Source mcp remove cua --scope user 2>&1 | Out-Null }
    & $claude.Source mcp add cua --scope user -e CUA_PIPE=cua-runtime-v2 -e "CUA_SKILLS=$skillsPath" -- $mcpExe 2>&1 | Out-Host
    if ($LASTEXITCODE -ne 0) { $regNote = "claude mcp add failed (exit $LASTEXITCODE); register by hand" } else { $registered = $true; $regNote = 'registered (user scope)' }
  }
  Write-Host "[claude] $regNote"
}

# ---- 4. optional skill copy
$skillCopied = $false
if ($InstallSkill) {
  $skillSrc = Join-Path $src 'skill\cua'
  if ($dry) { Write-Host "[WhatIf] copy skill $skillSrc -> $SkillDir" }
  else {
    New-Item -ItemType Directory -Force $SkillDir | Out-Null
    Copy-Item (Join-Path $skillSrc '*') $SkillDir -Recurse -Force; $skillCopied = $true; Write-Host "[do]     skill copied to $SkillDir"
  }
}

# ---- 5. manifest (what uninstall.ps1 reverses)
$ver = (((& (Join-Path $src 'bin\cua.exe') --version) -join '').Trim() -split ' ')[-1]
$manifest = [ordered]@{
  product = 'cua-runtime'; version = $ver; installed_at = (Get-Date).ToString('o'); prefix = $Prefix
  claude_code_registered = $registered; claude_mcp_name = 'cua'; claude_mcp_scope = 'user'
  skill_dir = $(if ($skillCopied) { $SkillDir } else { $null })
}
if ($prev -and -not $dry) { # re-install must not forget what an earlier run added
  if ($prev.claude_code_registered -and -not $NoClaudeCode -and $regNote -notlike 'claude mcp add failed*') { $manifest.claude_code_registered = $true }
  if ($prev.skill_dir -and -not $manifest.skill_dir) { $manifest.skill_dir = [string]$prev.skill_dir }
}
Act "write $manifestPath" { ($manifest | ConvertTo-Json) | Set-Content $manifestPath -Encoding ascii }

# ---- 6. report
Write-Host ''
if ($dry) { Write-Host 'DRY RUN - nothing was changed.' } else { Write-Host "installed $ver to $Prefix in $([math]::Round($sw.Elapsed.TotalSeconds,1)) s" }
Write-Host ''
Write-Host 'Claude Desktop: merge this into %APPDATA%\Claude\claude_desktop_config.json (installer does not edit it), then restart Claude Desktop:'
Write-Host $snippet
Write-Host ''
Write-Host 'Next:'
Write-Host "  1. check the install:   powershell -ExecutionPolicy Bypass -File `"$Prefix\doctor.ps1`""
Write-Host "  2. allow an app (YOU, not the model):   `"$bin\cua.exe`" allow <pid>"
Write-Host '  3. in Claude Code: start a new session, then ask e.g. "Open Notepad in the background and type hello".'
Write-Host "  Uninstall:   powershell -ExecutionPolicy Bypass -File `"$Prefix\uninstall.ps1`""
