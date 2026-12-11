"""Probe: launch real apps via WMI SHOWNOACTIVATE, find windows by pid, observe, count foreground steals."""
import json, os, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
from cuaclient import Daemon, prog
def wmi(cmdline):
    ps = "$si = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ShowWindow=[uint16]%d}; (Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; ProcessStartupInformation=$si}).ProcessId" % (SW, cmdline.replace("'", "''"))
    rr = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60); return int(rr.stdout.strip().splitlines()[-1])
SW = int(os.environ.get("SW", "4"))
d = Daemon("m9p%d" % os.getpid(), fault=False)
app = sys.argv[1]
pid = wmi(app); fgguard.own(pid); time.sleep(3); d.allow(pid)
fg0 = len(fgguard.EV)
ws = d.windows(); print("pid", pid, [ (w["id"], w["pid"], w.get("title")) for w in ws if w["pid"] == pid or app.split(".")[0] in (w.get("title") or "").lower()][:6])
print("fg events", [(e["exe"], e["cls"], e["steal"]) for e in fgguard.EV])
w0=[w for w in ws if w["pid"]==pid][0]["id"]
r=d.observe(w0, 400); print(r.get("status"), [(n["role"],n["automation_id"],n["name"][:20]) for n in r["data"]["nodes"]][:40])
subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
