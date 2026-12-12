import sys, os, time, json, subprocess
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__))); os.environ["CUA_FG_ABORT"]="0"
import fgguard
from cuaclient import Daemon
if fgguard.user_idle_s()<120: print("idle"); sys.exit()
APPS={"notepad":"notepad.exe","wordpad":r"C:\Program Files\Windows NT\Accessories\wordpad.exe","paint":"mspaint.exe"}
d=Daemon("r1apps%d"%os.getpid()); out={}
def launch(cmd):
    ps="$si = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ShowWindow=[uint16]4}; (Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; ProcessStartupInformation=$si}).ProcessId"%cmd
    return int(subprocess.check_output(["powershell","-NoProfile","-Command",ps],text=True).strip())
pids=[]
try:
    for name,cmd in APPS.items():
        if fgguard.user_idle_s()<120: out[name]="aborted idle"; break
        pid=launch(cmd); pids.append(pid); time.sleep(4)
        d.allow(pid); ws=[w for w in d.windows() if w.get("pid")==pid]
        if not ws: out[name]="no window for pid %d"%pid; continue
        w=ws[0]; wid=w.get("id") or "w%d"%w["hwnd"]
        ts=[]
        for _ in range(8):
            t=time.perf_counter(); r=d.call({"cmd":"view","session":"s","window":wid,"marks":True}); ts.append((time.perf_counter()-t)*1000)
        dat=r.get("data",{}); out[name]={"kind":r.get("kind"),"backend":dat.get("backend"),"cap":dat.get("capture_size"),"marks":len(dat.get("marks") or []),"origin_approx":dat.get("origin_approx"),"p50":round(sorted(ts)[4],1),"keys":sorted(dat.keys())[:12],"msg":str(r.get("message"))[:100]}
finally:
    for p in pids: subprocess.run(["taskkill","/PID",str(p),"/T","/F"],capture_output=True)
    d.close()
print(json.dumps(out)[:1500]); print("steals",sum(1 for e in fgguard.EV if e.get("steal")))
