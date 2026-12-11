# Probe: call UIA SelectionItemPattern.Select() on a ListItem (by name) inside OUR fixture window (hwnd arg),
# report UIA IsSelected afterwards. The caller compares with the fixture's independent oracle (state.json).
param([Int64]$Hwnd, [string]$ItemName)
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$Hwnd)
$cond = New-Object System.Windows.Automation.AndCondition(
  (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $ItemName)),
  (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::ListItem)))
$el = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
if (-not $el) {
  $c2 = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $ItemName)
  $el = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $c2)
}
if (-not $el) { '{"found":false}'; exit 0 }
$ct = $el.Current.ControlType.ProgrammaticName
if (-not $el.GetSupportedPatterns().Contains([System.Windows.Automation.SelectionItemPattern]::Pattern)) { "{`"found`":true,`"selectionitem_supported`":false,`"control_type`":`"$ct`"}"; exit 0 }
$p = $el.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
$p.Select()
Start-Sleep -Milliseconds 300
$sel = $p.Current.IsSelected
"{`"found`":true,`"uia_is_selected`":$($sel.ToString().ToLower())}"
