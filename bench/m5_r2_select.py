"""R2 probe: HTML <select> on layer A across seeds. Usage: m5_r2_select.py <seeds comma> <out.jsonl>"""
import json, sys
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m8_chrome as C, m2_browser as MB
orc = MB.Oracle(); inst = C.ChromeInstA(); L = C.ALayer(inst, inst.d); out = open(sys.argv[2], "a", encoding="utf8")
try:
    for seed in (int(x) for x in sys.argv[1].split(",")):
        orc.reset(); L.open(f"{C.FIX}/fixture.html?seed={seed}&oracle=http://127.0.0.1:{orc.port}", seed); man = C.wait_manifest(orc); import os, time as _t; _t.sleep(float(os.environ.get("PRE","0")))
        for t in [t for t in MB.build_tasks(man) if t["cls"] == "select"]:
            L.cur_task = t; r = L.act(t["sel"], t["op"], t.get("value")); import time; time.sleep(0.3)
            st = (L.last.get("steps") or [{}])[0]; last = orc.last()
            rec = dict(seed=seed, task=t["name"], status=r.get("status"), reason=r.get("reason"), evidence=st.get("evidence"), side=st.get("side_effect_state"),
                       total_ms=round((st.get("timings") or {}).get("total_us", 0) / 1000, 1), oracle_ok=bool(t["exp"](last.get("state", {"clicks": {}, "values": {}}))))
            out.write(json.dumps(rec) + "\n"); out.flush(); print(rec, flush=True)
        L.close_all()
finally:
    inst.close()
