<# Runs the reproducible benches against a fresh fixture. Usage: bench.ps1 [-Suite m1|equiv|latency|vision|uipi|all] #>
param([ValidateSet('m1','equiv','latency','vision','uipi','all')][string]$Suite = 'all')
$root = Split-Path $PSScriptRoot -Parent; Set-Location $root
$ts = Get-Date -f yyyyMMdd_HHmmss; $o = "reports\raw\bench_$ts"
New-Item -ItemType Directory -Force $o | Out-Null
if ($Suite -in 'm1','all')      { python bench\m1_bench.py --seeds 101-135 --out "$o\m1.jsonl"; python bench\m1_report.py "$o\m1.jsonl" }
if ($Suite -in 'equiv','all')   { python bench\m2_equiv.py "$o\equiv.jsonl" 150 }
if ($Suite -in 'latency','all') { python bench\m2_latency.py --out "$o\latency.jsonl" }
if ($Suite -in 'vision','all')  { python bench\m3_vision.py --seeds 10 --out "$o\vision.jsonl" }
if ($Suite -in 'uipi','all')    { python bench\m5_uipi.py --out "$o\uipi.jsonl" }
Write-Host "raw results in $o"
