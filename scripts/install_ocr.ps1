# Installs Windows OCR language capabilities (requires elevated process; no UAC bypass attempted).
param([string[]]$Names=@('Language.OCR~~~en-US~0.0.1.0','Language.OCR~~~ru-RU~0.0.1.0'))
foreach($n in $Names){
  try{ $r=Add-WindowsCapability -Online -Name $n -ErrorAction Stop; "$n -> RestartNeeded=$($r.RestartNeeded)" }
  catch{ "$n -> FAILED: $($_.Exception.Message)" }
  (Get-WindowsCapability -Online -Name $n).State
}
