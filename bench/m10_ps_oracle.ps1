# independent UIA client oracle (dev#10): prints True/False (SelectionItem.IsSelected) or MISSING for {ctype,name} in pid's top-level windows
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$q = $env:CUA_ORC | ConvertFrom-Json
$A = [System.Windows.Automation.AutomationElement]
$root = $A::RootElement
$cp = New-Object System.Windows.Automation.PropertyCondition($A::ProcessIdProperty, [int]$q.pid)
$ct = [System.Windows.Automation.ControlType]::$($q.ctype)
$cn = New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, [string]$q.name)
$ct2 = New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $ct)
$cond = New-Object System.Windows.Automation.AndCondition($cn, $ct2)
foreach ($w in $root.FindAll('Children', $cp)) {
  $e = $w.FindFirst('Descendants', $cond)
  if ($e) { $p = $e.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern); $p.Current.IsSelected; exit }
}
'MISSING'
