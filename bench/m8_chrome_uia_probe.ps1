# Read-only UIA probe of the user's live Chrome (no input, no activation): node count, kinds, latency.
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$AE=[System.Windows.Automation.AutomationElement]
$root=$AE::RootElement
$c=New-Object System.Windows.Automation.PropertyCondition($AE::ClassNameProperty,'Chrome_WidgetWin_1')
foreach($w in $root.FindAll([System.Windows.Automation.TreeScope]::Children,$c)){
  if($w.Current.Name -notmatch 'Chrome'){continue}
  $sw=[Diagnostics.Stopwatch]::StartNew()
  $all=$w.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)
  $ms=$sw.ElapsedMilliseconds
  $k=@{}; foreach($e in $all){$t=$e.Current.ControlType.ProgrammaticName; if($t){$k[$t]++}}
  "title=$($w.Current.Name) nodes=$($all.Count) walk_ms=$ms"
  ($k.GetEnumerator()|sort Value -desc|select -first 8|%{"$($_.Key)=$($_.Value)"}) -join ', '
  $ed=@($all|?{$_.Current.ControlType.ProgrammaticName -eq 'ControlType.Edit'}|select -first 3|%{$_.Current.Name})
  "edits: $($ed -join ' | ')"
}
