<#
  No-GUI smoke test of the PACKAGED dist\ binaries (never the target\release ones, never the user's apps).
  Checks: SHA256SUMS, --version of every exe, daemon health via a private named pipe, MCP protocol
  validation (bench\r6_smoke_mcp.py), then optionally the quality gates (-Gates): cargo test --release --workspace,
  clippy -D warnings, fmt --check. Writes reports\raw\r22_smoke.json. Starts one hidden daemon on pipe
  cua-smoke-<pid> and always shuts it down.
#>
param([switch]$Gates)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$dist = Join-Path $root 'dist'
$bin  = Join-Path $dist 'bin'
$want = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$results = [ordered]@{ expected_version = $want }
$fail = 0
function Rec($name, $ok, $detail = '') { $script:results[$name] = @{ pass = [bool]$ok; detail = "$detail" }; if (-not $ok) { $script:fail++ }; Write-Host ('{0} {1} {2}' -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $name, $detail) }

# 1. checksums
$bad = @()
foreach ($l in Get-Content (Join-Path $dist 'SHA256SUMS')) {
  $h, $f = $l -split ' \*', 2
  $p = Join-Path $dist $f
  if (-not (Test-Path $p) -or (Get-FileHash $p -Algorithm SHA256).Hash.ToLower() -ne $h) { $bad += $f }
}
Rec 'sha256sums_verify' ($bad.Count -eq 0) ($bad -join ',')

# 2. versions
foreach ($e in 'cua', 'cua-daemon', 'cua-mcp') {
  $o = (& (Join-Path $bin "$e.exe") --version) -join ''
  Rec "version_$e" ($o -eq "$e $want") $o
}
Rec 'skill_version' ((Get-Content (Join-Path $dist 'skill\cua\SKILL.md') -TotalCount 3) -contains "version: $want")

# 3. daemon health on a private pipe
$pipe = "cua-smoke-$PID"
$audit = Join-Path $root 'build\r6_smoke_audit.jsonl'
New-Item -ItemType Directory -Force (Split-Path $audit) | Out-Null
$d = Start-Process (Join-Path $bin 'cua-daemon.exe') -ArgumentList '--pipe', $pipe, '--audit', $audit -WindowStyle Hidden -PassThru
try {
  Start-Sleep -Milliseconds 800
  $doc = (& (Join-Path $bin 'cua.exe') --pipe $pipe doctor) -join ''
  Rec 'daemon_doctor_exit0' ($LASTEXITCODE -eq 0) ($doc.Substring(0, [Math]::Min(200, $doc.Length)))
  $st = (& (Join-Path $bin 'cua.exe') --pipe $pipe status) -join ''
  Rec 'daemon_status_exit0' ($LASTEXITCODE -eq 0) ($st.Substring(0, [Math]::Min(200, $st.Length)))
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

# 4. quality gates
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
$results | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $root 'reports\raw\r22_smoke.json') -Encoding utf8
Write-Host "smoke failures: $fail"
exit $(if ($fail) { 1 } else { 0 })
