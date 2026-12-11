"""Probe: launch real apps via WMI SHOWNOACTIVATE, find windows by pid, observe, count foreground steals."""
import json, os, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
from cuaclient import Daemon, prog
def wmi(cmdline):
    ps = "$si = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ShowWindow=[uint16]%d}; (Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; ProcessStartupInformation=$si}).ProcessId" % (SW, cmdline.replace("'", "''"))
    rr = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60); return int(rr.stdout.strip().splitlines()[-1])
SW = int(os.environ.get("SW", "4"))
SW = int(os.environ.get("SW", "4")); d = Daemon("m10d%d" % os.getpid(), fault=False)
app = sys.argv[1]; pid = wmi(app); fgguard.own(pid); time.sleep(3); d.allow(pid)
ws = [w for w in d.windows() if w["pid"] == pid]; w0 = ws[0]["id"]
r = d.observe(w0, 600); out = []
for n in r["data"]["nodes"]:
    out.append({k: n.get(k) for k in ("role", "automation_id", "name", "class_name", "patterns", "enabled", "offscreen")})
json.dump(out, open(sys.argv[2], "w", encoding="utf8"), ensure_ascii=False, indent=0)
print(len(out), list(r["data"]["nodes"][0].keys()))
subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
