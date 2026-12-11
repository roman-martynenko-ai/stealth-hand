"""dev#15 item 2 regression: WordPad zoom slider (arbitrary pos, TBM_GETPOS oracle) after the trackbar_key change. DEV seed 15003. Uses m14 run_real."""
import json, os, sys
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m14_holdout_v4 as H4, fgguard
fgguard.start()
from cuaclient import Daemon, prog
d = Daemon("m15w%d" % os.getpid(), fault=False); out = open(sys.argv[1], "w", encoding="utf8"); N = int(sys.argv[2]); R = []
try:
    for i in range(N):
        t = dict(id="WZ15-%03d" % i, app="wordpad", name="wp_zoom", cls="slider", kind="success", oracle="slider", steps=[dict(op="set_value", target={"role": "Slider"}, value=None)], expect=None)
        r = H4.run_real(d, prog, fgguard, t, None); R.append(r); out.write(json.dumps(r, ensure_ascii=False) + "\n"); out.flush()
finally:
    d.close(); out.close()
print("pass %d/%d false_success %d steals %d fg_changes %d" % (sum(1 for r in R if r.get("pass")), len(R), sum(1 for r in R if r.get("false_success")), sum(r.get("steals", 0) for r in R), sum(r.get("fg_changes", 0) for r in R)))
for r in R:
    if not r.get("pass"): print("FAIL", r["id"], r.get("status"), r.get("reasons"), r.get("before"), r.get("want"), r.get("after"))
