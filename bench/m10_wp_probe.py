import json, os, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
from cuaclient import Daemon, prog
import m10_holdout_v2 as H
d = Daemon("m10wp%d" % os.getpid(), fault=False)
app = sys.argv[1]; sw = int(sys.argv[2]); pid = H.wmi_launch(app, sw); fgguard.own(pid); time.sleep(2.5); d.allow(pid)
win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
for st in json.loads(sys.argv[3]):
    r = d.run(prog(win, [st], delivery="background")); print(json.dumps(r, ensure_ascii=True)[:900])
subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
