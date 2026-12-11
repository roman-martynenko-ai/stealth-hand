"""dev#11 DEV task (not the frozen holdout): WordPad zoom slider set_value through the runtime, background, n trials per run.
Independent oracles: TBM_GETPOS, EM_GETZOOM (target-memory read), the status-bar percentage text. Usage: m11_wp_slider_dev.py out.jsonl n seed"""
import json, random, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
import m10_holdout_v2 as H
import m11_ribbon_probe as P
import m11_zoom_probe as Z
from cuaclient import Daemon, prog

out = open(sys.argv[1], "a", encoding="utf8"); n = int(sys.argv[2]); rng = random.Random(int(sys.argv[3]))
d = Daemon("m11sl", fault=False)
pid = H.wmi_launch('"%s"' % H.WORDPAD, 7); fgguard.own(pid); time.sleep(3); d.allow(pid)
win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
tb = P.children(pid, "trackbar")[0]
ok = bad = 0
try:
    for i in range(n):
        cur = P.sm(tb, 0x400); val = rng.choice([x for x in range(3, 98) if abs(x - cur) > 3])
        t0 = time.time(); r = d.run(prog(win, [{"id": "a", "op": "set_value", "target": {"role": "Slider"}, "value": str(val)}], delivery="background")); ms = round((time.time() - t0) * 1000)
        time.sleep(0.3)
        pos = P.sm(tb, 0x400); zm = P.zoom(pid); txt = Z.stat_text(pid)
        good = pos == val and zm is not None and txt is not None and txt.rstrip("%") == str(round(zm[0] * 100 / zm[1])) and r["status"] == "verified_success"
        ok += good; bad += not good
        rec = dict(i=i, want=val, status=r["status"], reason=(r["steps"][0].get("reason") if r.get("steps") else None), pos=pos, zoom=zm, txt=txt, wall_ms=ms, oracle_ok=good)
        out.write(json.dumps(rec) + "\n"); out.flush()
        if not good: print("FAIL", rec, flush=True)
finally:
    subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
print("ok", ok, "bad", bad)
