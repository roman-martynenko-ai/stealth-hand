import sys, json; sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
from r3_lib import *
app, title = sys.argv[1], sys.argv[2]
wait_idle()
d = Daemon("r3x%d" % os.getpid(), fault=False); pids = []
try:
    exe = APPS.get(app) or app
    pid = launch(exe); pids.append(pid); time.sleep(3); d.allow(pid)
    t = time.perf_counter()
    p = subprocess.run([ROOT + r"\target\release\cua-explore.exe", "--app-title", title, "--app-id", app, "--pipe", d.pipe.split("\\")[-1], "--budget", sys.argv[3] if len(sys.argv) > 3 else "40", "--out", ROOT + r"\skills\candidates"], capture_output=True, text=True, encoding="utf-8")
    print(p.stdout[-1500:], p.stderr[-600:], "wall_s", round(time.perf_counter() - t, 1), "fg_steals", sum(1 for e in fgguard.EV if e["steal"] and e["pid"] == pid))
finally:
    for q in pids: subprocess.run(["taskkill", "/PID", str(q), "/T", "/F"], capture_output=True)
    d.close()
