<#
  No-GUI smoke test of a PACKAGED release (never target\release, never the user's apps).
      scripts\smoke_dist.ps1 [-Package <zip | unzipped folder>] [-Gates] [-SkipInstallTest]
  Default -Package: newest dist\stealth-hand-*-win-x64.zip (or legacy cua-runtime-*), else the legacy flat dist\ folder.
  Checks: zip hash vs dist\SHA256SUMS, inner SHA256SUMS, --version of every exe (== version in the package name),
  daemon health via a private named pipe (cua-smoke-<pid>), bogus-request rejection, MCP protocol validation (bench\r6_smoke_mcp.py),
  then a real tools/call cua_skill list over stdio (apps must be non-empty), then (G7) install into a TEMP prefix with -NoClaudeCode, doctor.ps1 on it, uninstall, and verify the prefix is gone (install time reported).
  -Gates adds fmt --check, clippy -D warnings, cargo test --release --workspace (G8; slow, uses target\).
  A zip is expanded into a fresh empty temp folder and removed afterwards. Starts one hidden daemon and always shuts it down.
  Writes reports\raw\r22_smoke.json. Needs python for the MCP validation step.
#>
param([string]$Package, [switch]$Gates, [switch]$SkipInstallTest)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$dist = Join-Path $root 'dist'
$results = [ordered]@{}
$fail = 0
function Rec($name, $ok, $detail = '') { $script:results[$name] = @{ pass = [bool]$ok; detail = "$detail" }; if (-not $ok) { $script:fail++ }; Write-Host ('{0} {1} {2}' -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $name, $detail) }
function Cut($s, $n = 200) { $s = "$s"; $s.Substring(0, [Math]::Min($n, $s.Length)) }

# ---- resolve the package
if (-not $Package) {
  $z = Get-ChildItem $dist -Filter '*-win-x64.zip' -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
  $Package = if ($z) { $z.FullName } else { $dist }
}
$tmp = $null; $pkg = $Package; $want = $null
if ((Test-Path $Package -PathType Leaf) -and $Package -like '*.zip') {
  $zipName = [IO.Path]::GetFileNameWithoutExtension($Package)
  if ($zipName -match '^(?:stealth-hand|cua-runtime)-(.+)-win-x64$') { $want = $Matches[1] }
  $sums = Join-Path (Split-Path $Package -Parent) 'SHA256SUMS'
  if (Test-Path $sums) {
    $line = Get-Content $sums | Where-Object { $_ -like "* *$zipName.zip" } | Select-Object -First 1
    $h = if ($line) { ($line -split ' \*', 2)[0] } else { '' }
    Rec 'zip_sha256' ($h -and ((Get-FileHash $Package -Algorithm SHA256).Hash.ToLower() -eq $h)) $zipName
  } else { Rec 'zip_sha256' $false "no SHA256SUMS next to $Package" }
  $tmp = Join-Path ([IO.Path]::GetTempPath()) "cua_smoke_$PID"
  if (Test-Path $tmp) { Remove-Item $tmp -Recurse -Force }
  New-Item -ItemType Directory $tmp | Out-Null
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  [IO.Compression.ZipFile]::ExtractToDirectory($Package, $tmp)
  $pkg = (Get-ChildItem $tmp -Directory | Select-Object -First 1).FullName
} elseif (-not (Test-Path $pkg -PathType Container)) { throw "package not found: $Package" }
if (-not $want) { $want = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value }
$results['expected_version'] = $want
$results['package'] = $Package
$bin = Join-Path $pkg 'bin'
Write-Host "package: $pkg  (expected version $want)"

try {
  # ---- 1. inner checksums
  $bad = @()
  foreach ($l in Get-Content (Join-Path $pkg 'SHA256SUMS')) {
    if (-not $l.Trim()) { continue }
    $h, $f = $l -split ' \*', 2
    $p = Join-Path $pkg $f
    if (-not (Test-Path $p) -or (Get-FileHash $p -Algorithm SHA256).Hash.ToLower() -ne $h) { $bad += $f }
  }
  Rec 'sha256sums_verify' ($bad.Count -eq 0) ($bad -join ',')
  foreach ($need in 'install.ps1', 'uninstall.ps1', 'doctor.ps1', 'README.md', 'RELEASE_NOTES.md', 'skill\cua\SKILL.md') {
    if ($pkg -ne $dist) { Rec "has_$need" (Test-Path (Join-Path $pkg $need)) }
  }
  $left = @('README.md', 'RELEASE_NOTES.md') | Where-Object { (Test-Path (Join-Path $pkg $_)) -and ((Get-Content (Join-Path $pkg $_) -Raw) -match 'TBD-SET-D') }
  Write-Host ("INFO results placeholder TBD-SET-D still present in: {0}" -f $(if ($left) { $left -join ', ' } else { 'none' }))
  $results['placeholder_left_in'] = @($left)

  # ---- 2. versions
  foreach ($e in 'cua', 'cua-daemon', 'cua-mcp') {
    $o = (& (Join-Path $bin "$e.exe") --version) -join ''
    Rec "version_$e" ($o.Trim() -eq "$e $want") $o
  }
  $sk = Join-Path $pkg 'skill\cua\SKILL.md'
  if (Test-Path $sk) { Rec 'skill_version' ((Get-Content $sk -TotalCount 5) -contains "version: $want") }

  # skills must sit in skills\apps\ (1.0.0-1.0.2 shipped them flat, so cua_skill list was empty)
  $nApps = @(Get-ChildItem (Join-Path $pkg 'skills\apps') -Filter *.json -File -ErrorAction SilentlyContinue).Count
  Rec 'skills_apps_dir' ($nApps -ge 4) "skills\apps\*.json = $nApps"

  # ---- 3. daemon health on a private pipe
  $pipe = "cua-smoke-$PID"
  $audit = Join-Path $root 'build\r6_smoke_audit.jsonl'
  New-Item -ItemType Directory -Force (Split-Path $audit) | Out-Null
  $d = Start-Process (Join-Path $bin 'cua-daemon.exe') -ArgumentList '--pipe', $pipe, '--audit', $audit -WindowStyle Hidden -PassThru
  try {
    # wait for the pipe instead of a fixed sleep: the first start of a freshly built unsigned exe can take >1 s (AV scan)
    $t0 = Get-Date; while (-not (Test-Path "\\.\pipe\$pipe") -and ((Get-Date) - $t0).TotalSeconds -lt 15 -and -not $d.HasExited) { Start-Sleep -Milliseconds 100 }
    $doc = (& (Join-Path $bin 'cua.exe') --pipe $pipe doctor) -join ''
    Rec 'daemon_doctor_exit0' ($LASTEXITCODE -eq 0) (Cut $doc)
    $st = (& (Join-Path $bin 'cua.exe') --pipe $pipe status) -join ''
    Rec 'daemon_status_exit0' ($LASTEXITCODE -eq 0) (Cut $st)
    $bogus = (& (Join-Path $bin 'cua.exe') --pipe $pipe send '{"kind":"definitely_not_a_request"}') -join ''
    Rec 'daemon_rejects_bogus_request' ($LASTEXITCODE -ne 0) $bogus
    $mcpOut = Join-Path $root 'reports\raw\r22_smoke_mcp.json'
    & python (Join-Path $root 'bench\r6_smoke_mcp.py') (Join-Path $bin 'cua-mcp.exe') $pipe $want $mcpOut
    Rec 'mcp_protocol_validation' ($LASTEXITCODE -eq 0) $mcpOut
  } finally {
    & (Join-Path $bin 'cua.exe') --pipe $pipe shutdown | Out-Null
    Start-Sleep -Milliseconds 400
    Get-Process cua-daemon, cua-uia-worker -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$bin*" } | Stop-Process -Force
  }

  # ---- 4. G7 install / doctor / uninstall round trip in a temp prefix (never the real Claude config)
  if (-not $SkipInstallTest -and (Test-Path (Join-Path $pkg 'install.ps1'))) {
    $pre = Join-Path ([IO.Path]::GetTempPath()) "cua_smoke_prefix_$PID"
    $sw = [Diagnostics.Stopwatch]::StartNew()
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $pkg 'install.ps1') -Prefix $pre -NoClaudeCode | Out-Null
    $instCode = $LASTEXITCODE; $sec = [math]::Round($sw.Elapsed.TotalSeconds, 1)
    Rec 'install_temp_prefix' ($instCode -eq 0 -and (Test-Path (Join-Path $pre 'bin\cua-mcp.exe')) -and (Test-Path (Join-Path $pre '.cua-install.json'))) "exit $instCode, $sec s (G7 budget 120 s incl. first call)"
    $dj = (& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $pre 'doctor.ps1') -Prefix $pre -Json) -join "`n"
    $dc = $LASTEXITCODE
    $dobj = $null; try { $dobj = $dj | ConvertFrom-Json } catch { }
    Rec 'doctor_no_fail' ($dc -eq 0 -and $dobj -and $dobj.fail -eq 0) $(if ($dobj) { "fail=$($dobj.fail) warn=$($dobj.warn)" } else { 'unparsable output' })
    if ($dobj) { $results['doctor_warnings'] = @($dobj.checks | Where-Object status -eq 'WARN' | ForEach-Object { "$($_.check): $($_.detail)" }) }
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $pre 'uninstall.ps1') -Prefix $pre -NoClaudeCode | Out-Null
    Rec 'uninstall_removes_prefix' (-not (Test-Path $pre)) $pre
  }
} finally {
  if ($tmp -and (Test-Path $tmp) -and ($tmp -like '*cua_smoke_*')) { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }
}

# ---- 5. quality gates (G8)
if ($Gates) {
  $cg = Join-Path $PSScriptRoot 'cg.cmd'
  Push-Location $root
  try {
    & $cg fmt --all -- --check; Rec 'fmt_check' ($LASTEXITCODE -eq 0)
    & $cg clippy --release --workspace --all-targets -- -D warnings; Rec 'clippy_D_warnings' ($LASTEXITCODE -eq 0)
    & $cg test --release --workspace; Rec 'cargo_test_release_workspace' ($LASTEXITCODE -eq 0)
  } finally { Pop-Location }
}

$results['failures'] = $fail
New-Item -ItemType Directory -Force (Join-Path $root 'reports\raw') | Out-Null
$results | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $root 'reports\raw\r22_smoke.json') -Encoding utf8
Write-Host "smoke failures: $fail"
exit $(if ($fail) { 1 } else { 0 })
