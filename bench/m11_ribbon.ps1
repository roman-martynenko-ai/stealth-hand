# dev#11 ribbon route probe: ONE UIA route on one element of pid's top-level window; prints JSON {ok,err,fg_before,fg_after,found}
# env CUA_RB = {"pid":N,"ctype":"TabItem","name":"..","route":"select|invoke|legacy_default|legacy_select|value_set|legacy_value|expand","value":"..","nth":0}
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Runtime.InteropServices;
public class FG { [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); }
"@
$q = $env:CUA_RB | ConvertFrom-Json
$A = [System.Windows.Automation.AutomationElement]
$res = [ordered]@{ ok = $false; err = $null; found = $false; fg_before = [int64][FG]::GetForegroundWindow(); fg_after = 0 }
try {
  $cp = New-Object System.Windows.Automation.PropertyCondition($A::ProcessIdProperty, [int]$q.pid)
  $ct = [System.Windows.Automation.ControlType]::$($q.ctype)
  $c2 = New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $ct)
  if ($q.name) { $cn = New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, [string]$q.name); $cond = New-Object System.Windows.Automation.AndCondition($cn, $c2) } else { $cond = $c2 }
  $e = $null
  for ($try = 0; $try -lt 8 -and -not $e; $try++) {
    foreach ($w in $A::RootElement.FindAll('Children', $cp)) {
      $all = $w.FindAll('Descendants', $cond)
      if ($all.Count -gt [int]$q.nth) { $e = $all[[int]$q.nth]; break }
    }
    if (-not $e) { Start-Sleep -Milliseconds 400 }
  }
  if ($e) {
    $res.found = $true
    switch ($q.route) {
      'select' { $e.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select() }
      'invoke' { $e.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }
      'expand' { $e.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand() }
      'value_set' { $e.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue([string]$q.value) }
      'range_set' { $e.GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).SetValue([double]$q.value) }
      'legacy_default' { $e.GetCurrentPattern([System.Windows.Automation.LegacyIAccessiblePattern]::Pattern).DoDefaultAction() }
      'legacy_select' { $e.GetCurrentPattern([System.Windows.Automation.LegacyIAccessiblePattern]::Pattern).Select(8) }  # SELFLAG_TAKESELECTION only (no TAKEFOCUS)
      'legacy_value' { $e.GetCurrentPattern([System.Windows.Automation.LegacyIAccessiblePattern]::Pattern).SetValue([string]$q.value) }
      'read' { $p = @(); foreach ($pp in $e.GetSupportedPatterns()) { $p += $pp.ProgrammaticName }; $res.patterns = $p; $res.legacy_default = try { $e.GetCurrentPattern([System.Windows.Automation.LegacyIAccessiblePattern]::Pattern).Current.DefaultAction } catch { $null }; $res.legacy_state = try { $e.GetCurrentPattern([System.Windows.Automation.LegacyIAccessiblePattern]::Pattern).Current.State } catch { $null }; $res.hwnd = $e.Current.NativeWindowHandle }
      'is_selected' { $res.selected = $e.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected }
      'value_read' { $res.value = $e.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value }
    }
    $res.ok = $true
  }
} catch { $res.err = $_.Exception.Message }
$res.fg_after = [int64][FG]::GetForegroundWindow()
$res | ConvertTo-Json -Compress
