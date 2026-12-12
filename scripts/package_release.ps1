<#
  Stealth Hand release packager. BUILDS NOTHING, runs no GUI.
  Takes the already-built target\release binaries + skills\apps + .claude\skills\cua + docs and produces

    <OutDir>\stealth-hand-<Version>-win-x64\        staged package folder (what the zip contains)
    <OutDir>\stealth-hand-<Version>-win-x64.zip     the release zip (entries use '/' separators)
    <OutDir>\SHA256SUMS                            sha256sum format, covers the zip
    (inside the package) SHA256SUMS, RELEASE_NOTES.md (with results)

  Usage:  powershell -ExecutionPolicy Bypass -File scripts\package_release.ps1 [-Version 1.0.3] [-OutDir dist]
          -AllowVersionMismatch   package even if the exes do not report -Version (rc builds); notes say so
          -RequireResults         FAIL while the TBD-SET-D placeholder is still in README/RELEASE_NOTES (use for the final build)
  The previous behaviour of scripts\install.ps1 (build + dist\) is replaced by this script; install.ps1 is now the end-user installer.
#>
[CmdletBinding()]
param(
  [string]$Version = '1.0.3',
  [string]$OutDir,
  [string]$ReleaseDir,
  [switch]$AllowVersionMismatch,
  [switch]$RequireResults
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (-not $OutDir)     { $OutDir     = Join-Path $root 'dist' }
if (-not $ReleaseDir) { $ReleaseDir = Join-Path $root 'target\release' }
$name  = "stealth-hand-$Version-win-x64"
$stage = Join-Path $OutDir $name
$zip   = Join-Path $OutDir "$name.zip"

function Fail($m) { throw "package_release: $m" }
function Rel($base, $full) { $full.Substring($base.Length).TrimStart([char]92, '/').Replace([string][char]92, '/') }

# ---- 1. inputs
$bins = 'cua.exe', 'cua-daemon.exe', 'cua-mcp.exe', 'cua-uia-worker.exe', 'cua-skill.exe'
foreach ($b in $bins) { if (-not (Test-Path (Join-Path $ReleaseDir $b))) { Fail "missing $b in $ReleaseDir (build first; this script builds nothing)" } }
$skillSrc  = Join-Path $root '.claude\skills\cua\SKILL.md'
$appsDir   = Join-Path $root 'skills\apps'
if (-not (Test-Path $skillSrc)) { Fail "missing $skillSrc" }
$appJson = @(Get-ChildItem $appsDir -Filter *.json -File -ErrorAction SilentlyContinue)
if ($appJson.Count -eq 0) { Fail "no *.json in $appsDir" }
foreach ($j in $appJson) { try { $null = Get-Content $j.FullName -Raw | ConvertFrom-Json } catch { Fail "invalid JSON: $($j.FullName)" } }
$docNames = 'architecture.md', 'dependencies.md', 'RESULTS.md'
foreach ($d in $docNames) { if (-not (Test-Path (Join-Path $root "docs\$d"))) { Fail "missing docs\$d" } }
$scriptNames = 'install.ps1', 'uninstall.ps1', 'doctor.ps1', 'install_ocr.ps1'
foreach ($s in $scriptNames) { if (-not (Test-Path (Join-Path $PSScriptRoot $s))) { Fail "missing scripts\$s" } }

# ---- 2. version check of the exes (read-only, --version prints and exits)
$verNotes = @()
foreach ($e in 'cua', 'cua-daemon', 'cua-mcp') {
  $o = ((& (Join-Path $ReleaseDir "$e.exe") --version) -join '').Trim()
  if ($o -ne "$e $Version") {
    if ($AllowVersionMismatch) { $verNotes += "$e reports '$o' (package version $Version)"; Write-Warning "$e reports '$o', expected '$e $Version'" }
    else { Fail "$e.exe reports '$o', expected '$e $Version'. Bump Cargo.toml + rebuild, or pass -AllowVersionMismatch for a candidate build." }
  }
}
$skillVer = (Get-Content $skillSrc -TotalCount 5 | Where-Object { $_ -like 'version:*' } | Select-Object -First 1)
if ($skillVer -and $skillVer.Trim() -ne "version: $Version") {
  if ($AllowVersionMismatch) { $verNotes += "SKILL.md says '$($skillVer.Trim())'"; Write-Warning "SKILL.md: $skillVer" } else { Fail "SKILL.md '$skillVer' != $Version" }
}

# ---- 3. stage (only ever deletes <OutDir>\<name>)
New-Item -ItemType Directory -Force $OutDir | Out-Null
$outFull = (Resolve-Path $OutDir).Path
if (Test-Path $stage) {
  if ((Resolve-Path $stage).Path -ne (Join-Path $outFull $name)) { Fail 'refusing to delete unexpected stage path' }
  Remove-Item $stage -Recurse -Force
}
foreach ($d in 'bin', 'skills\apps', 'skill\cua', 'docs') { New-Item -ItemType Directory -Force (Join-Path $stage $d) | Out-Null }
foreach ($b in $bins) { Copy-Item (Join-Path $ReleaseDir $b) (Join-Path $stage "bin\$b") }
foreach ($j in $appJson) { Copy-Item $j.FullName (Join-Path $stage "skills\apps\$($j.Name)") }
Copy-Item $skillSrc (Join-Path $stage 'skill\cua\SKILL.md')
foreach ($d in $docNames) { Copy-Item (Join-Path $root "docs\$d") (Join-Path $stage "docs\$d") }
Copy-Item (Join-Path $root 'README.md') (Join-Path $stage 'README.md')
foreach ($s in $scriptNames) { Copy-Item (Join-Path $PSScriptRoot $s) (Join-Path $stage $s) }   # installer entry points sit at the package root
if (Test-Path (Join-Path $root 'LICENSE')) { Copy-Item (Join-Path $root 'LICENSE') (Join-Path $stage 'LICENSE') }

# ---- 4. RELEASE_NOTES.md (generated; results are a placeholder until the final set-D run)
$verLine = if ($verNotes.Count) { "`n> CANDIDATE BUILD. Version check was waived: " + ($verNotes -join '; ') + "`n" } else { '' }
$notes = @"
# Stealth Hand $Version - release notes

Package: $name.zip   Built: $((Get-Date).ToString('yyyy-MM-dd HH:mm'))   Platform: Windows x64
$verLine
## What is in the zip
- bin\cua.exe (CLI), cua-daemon.exe, cua-mcp.exe (stdio MCP server), cua-uia-worker.exe, cua-skill.exe (learn status|wipe, skill check)
- skills\apps\*.json (app skills used by the cua_skill tool), skill\cua\SKILL.md (Claude usage guide)
- install.ps1 / uninstall.ps1 / doctor.ps1, README.md, docs\

## Install in one command
    powershell -ExecutionPolicy Bypass -File .\install.ps1
No admin. Copies to %LOCALAPPDATA%\cua-runtime, registers the MCP server for Claude Code (user scope) if the claude CLI exists,
and prints the JSON snippet for Claude Desktop. -WhatIf shows the actions without doing them.

## Verify the download
    Get-FileHash .\$name.zip -Algorithm SHA256     # compare with SHA256SUMS next to the zip
The binaries are NOT code-signed: Windows SmartScreen may warn. Use "Unblock" on the zip (file properties) or Unblock-File before extracting.

## Known limits (honest list; details in README.md)
- Tested on Windows 10 only. Windows 11 is NOT tested.
- Background-first: actions go through UI Automation / window messages. Where an app cannot be driven in the background the runtime
  answers needs_foreground; the step can then be re-sent in the foreground (allowed by default, always marked as foreground;
  the owner turns it off with CUA_ALLOW_FOREGROUND=0).
- OCR needs a Windows OCR language pack for the language of the text on screen.
- Canvas-style drawing (Paint-like strokes) is foreground-only.
- Excel grid cells cannot be filled in the background (Excel does not store a UI Automation cell write): the runtime refuses
  that write (needs_foreground_typing) and the cell is typed in the foreground (marked).
- A new app must be allowed once by the user: cua.exe allow --app <program.exe> (Explorer, terminals, UAC are always denied).
- Unknown apps work through the generic layer and learn locally; expect more calls and time there than in known apps.

## Results (measured 12.12.2026, Windows 10, Claude Sonnet, hidden checks)
- Fresh set D, 31 tasks (11 in apps the developers never saw): 31/31 by task wording (30/31 by the strict hidden check),
  unseen apps 11/11, false "done" 0 after the 1.0.0 fixes, 0 tasks where the screen was taken without saying so.
- Same set, other tools: cua-driver 29/31 (17 tasks with unannounced screen takeover), Windows-MCP 27/31 (27 tasks, 1 false "done").
- Full table, soak, recovery and latency: README.md, section Results.
"@
[System.IO.File]::WriteAllText((Join-Path $stage 'RELEASE_NOTES.md'), $notes, (New-Object System.Text.UTF8Encoding($false)))

if ($RequireResults) {
  $left = @('README.md', 'RELEASE_NOTES.md') | Where-Object { (Get-Content (Join-Path $stage $_) -Raw) -match 'TBD-SET-D' }
  if ($left) { Remove-Item $stage -Recurse -Force; Fail "placeholder TBD-SET-D still present in: $($left -join ', ')" }
}

# ---- 5. inner SHA256SUMS (every file except itself)
$utf8 = New-Object System.Text.UTF8Encoding($false)
$lines = Get-ChildItem $stage -Recurse -File | Where-Object { $_.Name -ne 'SHA256SUMS' } | Sort-Object FullName | ForEach-Object {
  "{0} *{1}" -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), (Rel $stage $_.FullName)
}
[System.IO.File]::WriteAllText((Join-Path $stage 'SHA256SUMS'), (($lines -join "`n") + "`n"), $utf8)

# ---- 6. zip with '/' entry names, files under <name>/
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
if (Test-Path $zip) { Remove-Item $zip -Force }
$za = [System.IO.Compression.ZipFile]::Open($zip, 'Create')
try {
  foreach ($f in Get-ChildItem $stage -Recurse -File | Sort-Object FullName) {
    $entry = "$name/" + (Rel $stage $f.FullName)
    $null = [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($za, $f.FullName, $entry, [System.IO.Compression.CompressionLevel]::Optimal)
  }
} finally { $za.Dispose() }

# ---- 7. outer SHA256SUMS for the zip
$zh = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
[System.IO.File]::WriteAllText((Join-Path $OutDir 'SHA256SUMS'), "$zh *$name.zip`n", $utf8)

Write-Host "package: $zip  ($([math]::Round((Get-Item $zip).Length / 1MB, 1)) MB)"
Write-Host "sha256 : $zh"
Write-Host "stage  : $stage  ($($lines.Count) files)"
if ($verNotes.Count) { Write-Host "NOTE   : version check waived: $($verNotes -join '; ')" }
Write-Host 'NOT done here: signing (binaries are unsigned), smoke test (run scripts\smoke_dist.ps1 -Package <zip>).'
