<#
  Stealth Hand doctor: read-only checks of an INSTALLED (or unzipped) package. Opens no windows, changes nothing.
      powershell -ExecutionPolicy Bypass -File doctor.ps1 [-Prefix <dir>] [-Json] [-Strict]
  Each line is PASS / WARN / FAIL with a fix hint. Exit code: 0 = no FAIL, 1 = at least one FAIL
  (-Strict: 2 when there are only WARNs). The old developer-environment probe is scripts\doctor_env.ps1.
#>
param(
  [string]$Prefix,
  [switch]$Json,
  [switch]$Strict
)
$ErrorActionPreference = 'Continue'
$rows = New-Object System.Collections.ArrayList
function Row($status, $name, $detail, $fix = '') { [void]$rows.Add([pscustomobject]@{ status = $status; check = $name; detail = $detail; fix = $fix }) }

# ---- locate the package: -Prefix, else this script's folder (installed copy / unzipped zip), else the default prefix, else <repo>\dist
$cands = @()
if ($Prefix) { $cands += $Prefix }
$cands += $PSScriptRoot, (Join-Path $env:LOCALAPPDATA 'cua-runtime'), (Join-Path (Split-Path $PSScriptRoot -Parent) 'dist')
$base = $cands | Where-Object { $_ -and (Test-Path (Join-Path $_ 'bin\cua.exe')) } | Select-Object -First 1
if (-not $base) { $base = if ($Prefix) { $Prefix } else { Join-Path $env:LOCALAPPDATA 'cua-runtime' } }
$bin = Join-Path $base 'bin'
$pipe = if ($env:CUA_PIPE) { $env:CUA_PIPE } else { 'cua-runtime-v2' }

# ---- 1. Windows
try {
  $os = Get-CimInstance Win32_OperatingSystem
  $b = [int]$os.BuildNumber
  if ($os.OSArchitecture -notlike '*64*') { Row FAIL 'windows' "$($os.Caption) $($os.OSArchitecture)" 'Only x64 Windows is supported.' }
  elseif ($b -lt 17763) { Row FAIL 'windows' "$($os.Caption) build $b" 'Windows 10 1809 (build 17763) or newer is required (UI Automation + capture APIs).' }
  elseif ($b -ge 22000) { Row WARN 'windows' "$($os.Caption) build $b" 'Windows 11 is NOT tested for this release; expect surprises and report them.' }
  elseif ($b -lt 19041) { Row WARN 'windows' "$($os.Caption) build $b" 'Tested on Windows 10 build 19045; older builds are untested. Update Windows if you can.' }
  else { Row PASS 'windows' "$($os.Caption) build $b $($os.OSArchitecture)" }
} catch { Row WARN 'windows' "could not read OS info: $($_.Exception.Message)" }

# ---- 2. binaries + versions
$vers = @{}
foreach ($e in 'cua', 'cua-daemon', 'cua-mcp', 'cua-uia-worker') {
  $p = Join-Path $bin "$e.exe"
  if (-not (Test-Path $p)) { Row FAIL "binary $e.exe" "missing in $bin" 'Re-run install.ps1 from the unzipped release folder.'; continue }
  if ($e -eq 'cua-uia-worker') { Row PASS "binary $e.exe" 'present'; continue }
  try { $v = ((& $p --version) -join '').Trim(); $vers[$e] = $v; Row PASS "binary $e.exe" $v }
  catch { Row FAIL "binary $e.exe" "does not run: $($_.Exception.Message)" 'Antivirus/SmartScreen may have blocked it: right-click the zip > Properties > Unblock, then re-extract and re-install.' }
}
if ($vers.Count -ge 2) {
  $nums = $vers.GetEnumerator() | ForEach-Object { ($_.Value -split ' ', 2)[1] } | Sort-Object -Unique
  if (@($nums).Count -eq 1) { Row PASS 'version consistency' "all binaries $($nums | Select-Object -First 1)" }
  else { $vl = ($vers.GetEnumerator() | ForEach-Object { $_.Value }) -join '; '; Row FAIL 'version consistency' $vl 'Mixed versions: re-install from one release zip.' }
}
# unsigned / mark-of-the-web
try {
  $exe = Join-Path $bin 'cua-mcp.exe'
  if (Test-Path $exe) {
    $sig = Get-AuthenticodeSignature $exe
    $motw = $null -ne (Get-Item $exe -Stream Zone.Identifier -ErrorAction SilentlyContinue)
    if ($sig.Status -eq 'Valid') { Row PASS 'signature' "signed by $($sig.SignerCertificate.Subject)" }
    elseif ($motw) { Row WARN 'signature' 'unsigned and downloaded (mark-of-the-web present)' 'SmartScreen may block it. Run:  Get-ChildItem -Recurse <folder> | Unblock-File' }
    else { Row WARN 'signature' 'binaries are unsigned (expected for this release)' 'SmartScreen may warn on first run of a downloaded copy; see README.' }
  }
} catch { Row WARN 'signature' "check failed: $($_.Exception.Message)" }

# ---- 3. daemon pipe (a pipe name listing, nothing is connected to)
try {
  $pipes = [System.IO.Directory]::GetFiles('\\.\pipe\')
  $up = $pipes -contains "\\.\pipe\$pipe"
  if ($up) {
    $cli = Join-Path $bin 'cua.exe'
    $out = ''; $code = -1
    if (Test-Path $cli) { $out = ((& $cli --pipe $pipe doctor 2>&1) -join ' '); $code = $LASTEXITCODE }
    if ($code -eq 0) { Row PASS 'daemon' "pipe $pipe reachable; cua doctor exit 0" }
    else { Row WARN 'daemon' "pipe $pipe exists but cua doctor exit $code" "Stop the other daemon (cua shutdown) or set CUA_PIPE; then retry. Output: $($out.Substring(0, [Math]::Min(160, $out.Length)))" }
  } else { Row WARN 'daemon' "not running (pipe $pipe absent)" 'Normal before first use: cua-mcp starts the daemon on the first call. To start by hand run cua-daemon.exe.' }
} catch { Row WARN 'daemon' "pipe check failed: $($_.Exception.Message)" }

# ---- 4. UI Automation (root element only, no window enumeration)
try {
  Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
  $r = [System.Windows.Automation.AutomationElement]::RootElement
  if ($r) { Row PASS 'ui automation' 'root element available' } else { Row FAIL 'ui automation' 'root element is null' 'Run in an interactive desktop session (not a service / Session 0).' }
} catch { Row FAIL 'ui automation' $_.Exception.Message 'UIAutomationClient could not load; repair .NET Framework / run in an interactive desktop session.' }

# ---- 5. Windows Graphics Capture (API check only, no capture)
try {
  $null = [Windows.Graphics.Capture.GraphicsCaptureSession, Windows.Graphics.Capture, ContentType = WindowsRuntime]
  if ([Windows.Graphics.Capture.GraphicsCaptureSession]::IsSupported()) { Row PASS 'wgc capture' 'GraphicsCaptureSession supported' }
  else { Row WARN 'wgc capture' 'IsSupported() = false' 'Screenshots/vision features need Windows 10 1903+ and a GPU driver with WGC; UIA actions still work.' }
} catch { Row WARN 'wgc capture' "API not available from this shell: $($_.Exception.Message)" 'Informational: capture is only needed for screenshot/vision features.' }

# ---- 6. OCR language packs
try {
  $null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]
  $langs = @([Windows.Media.Ocr.OcrEngine]::AvailableRecognizerLanguages | ForEach-Object { $_.LanguageTag })
  if ($langs.Count) { Row PASS 'ocr languages' ($langs -join ', ') }
  else { Row WARN 'ocr languages' 'no Windows OCR language installed' 'OCR only reads text in installed languages. As admin: scripts\install_ocr.ps1 (or Settings > Time & language > Language > add a language with OCR).' }
} catch { Row WARN 'ocr languages' "WinRT OCR not reachable: $($_.Exception.Message)" 'Informational; OCR is optional.' }

# ---- 7. skills (the runtime reads <base>\skills\apps\*.json; releases 1.0.0-1.0.2 shipped them flat in <base>\skills and the loader falls back to that)
$sk = Join-Path $base 'skills'
$skApps = Join-Path $sk 'apps'
$jsons = @(Get-ChildItem $skApps -Filter *.json -File -ErrorAction SilentlyContinue)
$flat = $false
if (-not $jsons.Count) { $jsons = @(Get-ChildItem $sk -Filter *.json -File -ErrorAction SilentlyContinue); $flat = ($jsons.Count -gt 0) }
if (-not $jsons.Count) { Row FAIL 'app skills' "0 found: no *.json in $skApps" 'Re-run install.ps1 from the unzipped release folder.' }
else {
  $badj = @($jsons | Where-Object { try { $null = Get-Content $_.FullName -Raw | ConvertFrom-Json; $false } catch { $true } })
  if ($badj.Count) { Row FAIL 'app skills' "invalid JSON: $($badj.Name -join ', ')" 'Re-install; do not hand-edit the shipped skills.' }
  else {
    $d = "$($jsons.Count) found: $(($jsons | ForEach-Object { $_.BaseName }) -join ', ')"
    if ($flat) { Row WARN 'app skills' "$d (old flat layout in $sk; binaries accept it)" 'Re-run install.ps1 from a 1.0.3+ package to move them to skills\apps.' } else { Row PASS 'app skills' $d }
  }
}
if (Test-Path (Join-Path $base 'skill\cua\SKILL.md')) {
  $us = Join-Path $HOME '.claude\skills\cua\SKILL.md'
  if (Test-Path $us) { Row PASS 'claude usage skill' "installed at $us" } else { Row WARN 'claude usage skill' 'packaged but not copied to ~\.claude\skills\cua' 'Optional: re-run install.ps1 -InstallSkill. Without it Claude still sees the MCP tool descriptions.' }
} else { Row WARN 'claude usage skill' 'skill\cua\SKILL.md missing in package' 'Re-install.' }

# ---- 8. MCP registration
$reg = @()
# claude.exe/.cmd, not the npm claude.ps1 shim
$claudeCmd = Get-Command claude -CommandType Application -All -ErrorAction SilentlyContinue | Where-Object { $_.Extension -in '.exe', '.cmd', '.bat' } | Select-Object -First 1
$mcpPath = (Join-Path $bin 'cua-mcp.exe').Replace([string][char]92, '/').ToLower()
if ($claudeCmd) {
  try {
    $o = ((& $claudeCmd.Source mcp get cua 2>&1) | ForEach-Object { "$_" }) -join "`n"
    if ($LASTEXITCODE -eq 0 -and $o.ToLower().Replace('\', '/').Contains($mcpPath)) { $reg += 'Claude Code' }
    elseif ($LASTEXITCODE -eq 0) { Row WARN 'mcp: claude code' "entry 'cua' exists but does not point to $bin" 'Re-run install.ps1 -Force to replace it.' }
  } catch { }
}
$desk = Join-Path $env:APPDATA 'Claude\claude_desktop_config.json'
if ((Test-Path $desk) -and ((Get-Content $desk -Raw) -match 'cua-mcp')) { $reg += 'Claude Desktop' }
if ($reg.Count) { Row PASS 'mcp registration' ($reg -join ' + ') }
elseif (-not $claudeCmd) { Row WARN 'mcp registration' 'claude CLI not found and no cua-mcp entry in Claude Desktop config' "Paste $base\mcp-config.snippet.json into $desk and restart Claude Desktop." }
else { Row WARN 'mcp registration' 'not registered in Claude Code or Claude Desktop' "Re-run install.ps1, or (in PowerShell type claude.cmd, not claude: the npm claude.ps1 drops the --):  claude mcp add cua --scope user -e CUA_PIPE=cua-runtime-v2 -e CUA_SKILLS=$($base.Replace([string][char]92,'/'))/skills -- $mcpPath" }

# ---- 9. foreground policy (owner switches; same parsing as crates\cua-daemon\src\main.rs and cua-vision)
function EnvVal($n) { $v = [Environment]::GetEnvironmentVariable($n, 'Process'); if (-not $v) { $v = [Environment]::GetEnvironmentVariable($n, 'User') }; if ($v) { $v.Trim() } else { '' } }
$fgv = EnvVal 'CUA_ALLOW_FOREGROUND'; $phv = EnvVal 'CUA_ALLOW_PHYSICAL'
if ($phv -ceq '1') { Row WARN 'foreground policy' 'physical input (SendInput) enabled (CUA_ALLOW_PHYSICAL=1)' 'Unset CUA_ALLOW_PHYSICAL to keep real mouse/keyboard input off (default).' }
elseif ($fgv -cin '0', 'false', 'FALSE', 'False', 'off') { Row PASS 'foreground policy' 'background-only (owner set CUA_ALLOW_FOREGROUND=0)' }
else { Row PASS 'foreground policy' 'foreground allowed by default (marked per step; CUA_ALLOW_FOREGROUND=0 turns it off); physical input off' }

# ---- output
$fail = @($rows | Where-Object status -eq 'FAIL').Count; $warn = @($rows | Where-Object status -eq 'WARN').Count
$exit = if ($fail) { 1 } elseif ($Strict -and $warn) { 2 } else { 0 }
if ($Json) { [ordered]@{ base = $base; pipe = $pipe; fail = $fail; warn = $warn; exit = $exit; checks = $rows } | ConvertTo-Json -Depth 4 }
else {
  Write-Host "Stealth Hand doctor - package: $base"
  foreach ($r in $rows) {
    $col = switch ($r.status) { 'PASS' { 'Green' } 'WARN' { 'Yellow' } default { 'Red' } }
    Write-Host ('[{0}] {1}: {2}' -f $r.status, $r.check, $r.detail) -ForegroundColor $col
    if ($r.status -ne 'PASS' -and $r.fix) { Write-Host "       fix: $($r.fix)" }
  }
  Write-Host ("{0} PASS, {1} WARN, {2} FAIL" -f @($rows | Where-Object status -eq 'PASS').Count, $warn, $fail)
}
exit $exit
