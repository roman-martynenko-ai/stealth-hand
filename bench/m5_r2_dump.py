import json, sys, time, subprocess
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m8_chrome as C, m2_browser as MB
orc = MB.Oracle(); inst = C.ChromeInstA(); L = C.ALayer(inst, inst.d)
PS = r'''
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$pidv=%d; $aid='%s'
$root=[Windows.Automation.AutomationElement]::RootElement
$c=New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ProcessIdProperty,$pidv)
$ws=$root.FindAll('Children',$c)
foreach($w in $ws){ $e=$w.FindFirst('Descendants',(New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::AutomationIdProperty,$aid))); if($e){break} }
"found: $($e.Current.Name)"
$p=$e.GetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern)
"focus: $($e.Current.HasKeyboardFocus)"; for($r=0;$r -lt 2;$r++){ $sw=[Diagnostics.Stopwatch]::StartNew(); $p.Expand(); $tl=@(); for($k=0;$k -lt 25;$k++){ $tl+=[int]$p.Current.ExpandCollapseState; Start-Sleep -Milliseconds 20 }; "try $r : " + ($tl -join ''); try{$p.Collapse()}catch{}; Start-Sleep -Milliseconds 300 }
'''
try:
    seed = int(sys.argv[1]); orc.reset(); L.open(f"{C.FIX}/fixture.html?seed={seed}&oracle=http://127.0.0.1:{orc.port}", seed); man = C.wait_manifest(orc)
    t = [t for t in MB.build_tasks(man) if t["cls"] == "select"][0]
    L.cur_task = t; r0 = L.act(t["sel"], t["op"], t.get("value")); print("RUNTIME", r0.get("status"), r0.get("reason"), flush=True)
    r = subprocess.run(["powershell", "-MTA", "-NoProfile", "-Command", PS % (inst.pid, t["sel"]["id"])], capture_output=True, text=True, timeout=90)
    print(r.stdout[:2500], json.dumps(orc.last().get('state',{}).get('values',{}))[:300], r.stderr[:500])
finally:
    inst.close()
