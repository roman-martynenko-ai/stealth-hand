import json, os, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
from cuaclient import Daemon, prog
from m9_realapp_probe_lib import wmi
d = Daemon("m9n%d" % os.getpid(), fault=False)
pid = wmi("notepad.exe"); fgguard.own(pid); time.sleep(2.5); d.allow(pid)
def wins(): return [w for w in d.windows() if w["pid"] == pid]
w0 = wins()[0]["id"]
def names(w, n=300): return [(x["role"], x["automation_id"], x["name"]) for x in d.observe(w, n)["data"]["nodes"]]
def run(w, steps): 
    r = d.run(prog(w, steps, delivery="background")); return r.get("status"), [(s["status"], s.get("reason"), s["evidence"][:60]) for s in r["steps"]]
for n in (4000, 4095, 4096, 4097, 5000):
    r = d.run(prog(w0, [dict(id="a", op="set_value", target={"role": "Edit", "automation_id": "15"}, value=("x" * n))], delivery="background"))
    print(n, r.get("status"), r.get("reason"), [(x["status"], x.get("reason"), len(x["evidence"]), x["timings"].get("total_us")) for x in r["steps"]])
subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
