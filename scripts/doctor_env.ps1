<#
 Stealth Hand doctor: real, read-only environment probes. Writes JSON to reports/raw/doctor_<ts>.json and prints a table.
 Changes nothing on the system.
#>
param([string]$OutDir = (Join-Path $PSScriptRoot '..\reports\raw'))
$ErrorActionPreference = 'Continue'
$res = [ordered]@{}
function Add-Check($name, $value) { $script:res[$name] = $value }
function Try-Run($sb) { try { & $sb } catch { "ERROR: $($_.Exception.Message)" } }

# --- OS / identity
$os = Get-CimInstance Win32_OperatingSystem
Add-Check os ([ordered]@{ caption = $os.Caption; build = $os.BuildNumber; ubr = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').UBR; arch = $os.OSArchitecture })
$id = [Security.Principal.WindowsIdentity]::GetCurrent(); $pr = New-Object Security.Principal.WindowsPrincipal $id
$sid = [string]([regex]::Match((whoami /groups | Out-String), 'S-1-16-\d+').Value)
$il = switch ($sid) { 'S-1-16-4096' { 'Low' } 'S-1-16-8192' { 'Medium' } 'S-1-16-8448' { 'MediumPlus' } 'S-1-16-12288' { 'High' } 'S-1-16-16384' { 'System' } default { "unknown($sid)" } }
Add-Check session ([ordered]@{ user = $id.Name; is_admin_role = $pr.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator); integrity_level = $il; session_id = (Get-Process -Id $PID).SessionId; interactive = [Environment]::UserInteractive })
Add-Check power_scheme ((powercfg /getactivescheme) -join ' ')
Add-Check consent_prompt_behavior_admin ((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' -ErrorAction SilentlyContinue).ConsentPromptBehaviorAdmin)

# --- Displays / DPI
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class DpiProbe {
  [DllImport("user32.dll")] public static extern int GetDpiForSystem();
  [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
}
'@
$null = [DpiProbe]::SetThreadDpiAwarenessContext([IntPtr](-4))   # PerMonitorV2 for this thread only
$scr = [System.Windows.Forms.Screen]::AllScreens | ForEach-Object { [ordered]@{ name = $_.DeviceName; primary = $_.Primary; x = $_.Bounds.X; y = $_.Bounds.Y; w = $_.Bounds.Width; h = $_.Bounds.Height; bpp = $_.BitsPerPixel } }
Add-Check displays ([ordered]@{ monitors = @($scr); system_dpi = [DpiProbe]::GetDpiForSystem(); scale_pct = [math]::Round([DpiProbe]::GetDpiForSystem() / 96 * 100) })
Add-Check gpus (@(Get-CimInstance Win32_VideoController | ForEach-Object { [ordered]@{ name = $_.Name; driver = $_.DriverVersion } }))

# --- OCR languages (WinRT, proper async-free property) + capability state
$ocr = [ordered]@{}
try {
  $null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]
  $l = [Windows.Media.Ocr.OcrEngine]::AvailableRecognizerLanguages
  $ocr.available_languages = @($l | ForEach-Object { $_.LanguageTag })
  $ocr.user_profile_engine = ([Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages() -ne $null)
} catch { $ocr.winrt_error = $_.Exception.Message }
try { $ocr.capabilities = @(Get-WindowsCapability -Online -Name 'Language.OCR~~~*' | Where-Object { $_.State -eq 'Installed' } | ForEach-Object Name) } catch { $ocr.capability_error = $_.Exception.Message }
$ocr.user_languages = @((Get-WinUserLanguageList).LanguageTag)
Add-Check ocr $ocr

# --- UIA / WGC availability
$uia = [ordered]@{}
try {
  Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
  $root = [System.Windows.Automation.AutomationElement]::RootElement
  $uia.root_ok = ($root -ne $null); $uia.root_name = $root.Current.Name
  $uia.top_level_windows = ($root.FindAll([System.Windows.Automation.TreeScope]::Children, [System.Windows.Automation.Condition]::TrueCondition)).Count
} catch { $uia.error = $_.Exception.Message }
Add-Check uia $uia
$wgc = [ordered]@{}
try {
  $null = [Windows.Graphics.Capture.GraphicsCaptureSession, Windows.Graphics.Capture, ContentType = WindowsRuntime]
  $wgc.is_supported = [Windows.Graphics.Capture.GraphicsCaptureSession]::IsSupported()
} catch { $wgc.error = $_.Exception.Message }
Add-Check wgc $wgc

# --- Toolchains
function Ver($cmd, $argv) { $c = Get-Command $cmd -ErrorAction SilentlyContinue; if (-not $c) { return 'MISSING' }; try { (& $c.Source @argv 2>&1 | Select-Object -First 1) -join '' } catch { 'ERROR' } }
Add-Check toolchains ([ordered]@{
  rustc = (Ver rustc @('--version')); cargo = (Ver cargo @('--version')); node = (Ver node @('--version')); npm = (Ver npm.cmd @('--version'))
  python = (Ver python @('--version')); git = (Ver git @('--version')); uvx = (Ver uvx @('--version')); dotnet = (Ver dotnet @('--version'))
  csc = $(if (Test-Path 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe') { 'present' } else { 'MISSING' })
  claude = (Ver claude @('--version'))
})
$vs = @(); foreach ($p in 'C:\Program Files\Microsoft Visual Studio', 'C:\Program Files (x86)\Microsoft Visual Studio') { if (Test-Path $p) { $vs += Get-ChildItem $p -Directory | ForEach-Object Name } }
Add-Check visual_studio $vs

# --- Browsers (only versions; never launched, never touched)
$b = [ordered]@{}
foreach ($pair in @(@('edge', 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'), @('chrome_user_DO_NOT_USE', 'C:\Program Files\Google\Chrome\Application\chrome.exe'))) {
  if (Test-Path $pair[1]) { $b[$pair[0]] = (Get-Item $pair[1]).VersionInfo.ProductVersion } else { $b[$pair[0]] = 'not found at default path' }
}
$pw = Join-Path $env:LOCALAPPDATA 'ms-playwright'
$b.playwright_chromium_dirs = $(if (Test-Path $pw) { @(Get-ChildItem $pw -Directory | ForEach-Object Name) } else { @() })
Add-Check browsers $b

# --- Disk / locks
Add-Check disk_free_gb ([ordered]@{ C = [math]::Round((Get-PSDrive C).Free / 1GB, 1); E = [math]::Round((Get-PSDrive E).Free / 1GB, 1) })
Add-Check perf_lock_present ([bool]$env:CUA_PERF_LOCK -and (Test-Path $env:CUA_PERF_LOCK))
Add-Check host_cpu_load_pct ((Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average)
Add-Check baselines ([ordered]@{
  cua_driver = $(Try-Run { & "$env:LOCALAPPDATA\Programs\Cua\cua-driver\bin\cua-driver.exe" --version })
  open_computer_use_pkg = $(Try-Run { (Get-Content "$env:APPDATA\npm\node_modules\open-computer-use\package.json" -Raw | ConvertFrom-Json).version })
})
$res.timestamp = (Get-Date).ToString('o')

New-Item -ItemType Directory -Force $OutDir | Out-Null
$file = Join-Path $OutDir ("doctor_{0}.json" -f (Get-Date -Format 'yyyyMMdd_HHmmss'))
$res | ConvertTo-Json -Depth 6 | Set-Content $file -Encoding utf8
$res | ConvertTo-Json -Depth 6
Write-Host "doctor report: $file"
