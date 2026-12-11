"""R2 probe: layer A (runtime UIA on headed chrome-test): per-step breakdown for iframe/shadow ops and HTML select."""
import json, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m8_chrome as C, m2_browser as MB
orc = MB.Oracle(); inst = C.ChromeInstA(); L = C.ALayer(inst, inst.d)
try:
    for seed in (int(x) for x in sys.argv[1].split(",")):
        orc.reset(); L.open(f"{C.FIX}/chrome_extra.html?seed={seed}&oracle=http://127.0.0.1:{orc.port}&heavy={__import__("os").environ.get("HEAVY","6000")}", seed); man = C.wait_manifest(orc)
        for t in C.extra_tasks(man)[:4]:
            L.cur_task = t; r = L.act(t["sel"], t["op"], t.get("value")); s = (L.last.get("steps") or [{}])[0]
            tm = L.last["steps"][0].get("timings", {}); print(t["name"], r.get("status"), {k: round(tm.get(k, 0) / 1000, 1) for k in ("resolve_us", "act_us", "verify_us", "total_us")}, flush=True)
        L.close_all()
finally:
    inst.close()
