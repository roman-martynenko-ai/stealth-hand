"""PUSHKA round 1 live checks (view/marks/proof latency + mark offsets + capture_unavailable + fgguard steals + scenarios).
Every GUI stage first requires user idle >= 120 s (fgguard.user_idle_s); otherwise it is SKIPPED, not forced.
Usage: r1_live.py <out.json> [stages: view,proof,min,scen,apps]"""
import sys, os, json, time, ctypes, statistics, subprocess
from ctypes import wintypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
os.environ.setdefault("CUA_FG_ABORT", "0")
import fgguard, baseline as B
from cuaclient import Daemon, prog

OUT = sys.argv[1]
STAGES = (sys.argv[2] if len(sys.argv) > 2 else "view,proof,min,scen").split(",")
u32 = ctypes.windll.user32
R = {"stages": {}}
now = time.perf_counter


def idle_ok():
    return fgguard.user_idle_s() >= 120


def pct(v, q):
    v = sorted(v)
    return round(v[min(len(v) - 1, int(len(v) * q))], 1) if v else None


def frame_bounds(hwnd):
    r = wintypes.RECT()
    try:
        ctypes.windll.dwmapi.DwmGetWindowAttribute(ctypes.c_void_p(hwnd), 9, ctypes.byref(r), ctypes.sizeof(r))
    except Exception:
        pass
    w = wintypes.RECT(); u32.GetWindowRect(ctypes.c_void_p(hwnd), ctypes.byref(w))
    return [r.left, r.top, r.right - r.left, r.bottom - r.top], [w.left, w.top, w.right - w.left, w.bottom - w.top]


def steals():
    return len([e for e in fgguard.EV if e["steal"]])


def view_stage(d, fx, wid, label, n=20):
    if not idle_ok():
        return {"skipped": "user not idle >=120s"}
    lat = []
    last = None
    s0 = steals()
    for i in range(n):
        t = now()
        r = d.call({"cmd": "view", "session": "s", "window": wid, "marks": True})
        lat.append((now() - t) * 1000)
        last = r
        if r.get("status") not in (None, "ok") and "data" not in r:
            return {"error": str(r)[:300]}
    data = last["data"]
    fb, wr = frame_bounds(fx.hwnd)
    obs = d.observe(wid)
    nodes = {(n.get("automation_id") or "", n.get("name") or ""): n for n in obs.get("data", {}).get("nodes", [])}
    scale = data.get("scale", 1.0)
    crop = data.get("crop", [0, 0, 0, 0])
    offs = []
    for m in data.get("marks", []):
        nd = nodes.get((m.get("automation_id") or "", m.get("name") or ""))
        if not nd:
            continue
        rc = nd["rect"]
        # NodeInfo.rect is [x,y,w,h] or [l,t,r,b]: detect
        x, y, w_, h_ = rc[0], rc[1], rc[2], rc[3]
        if w_ > x + 10000 or (rc[2] > rc[0] and rc[3] > rc[1] and rc[2] > 2 * 0 and w_ > 0 and False):
            pass
        ex = (x - fb[0]) * scale - crop[0]
        ey = (y - fb[1]) * scale - crop[1]
        mr = m["rect"]
        offs.append([round(mr[0] - ex, 1), round(mr[1] - ey, 1)])
    return {
        "n": n, "view_ms_p50": pct(lat, .5), "view_ms_p95": pct(lat, .95),
        "backend": data.get("backend"), "window_rect_reported": data.get("window_rect"), "frame_bounds": fb, "get_window_rect": wr,
        "capture_size": data.get("capture_size"), "scale": scale, "marks": len(data.get("marks", [])),
        "mark_offset_px_max_abs": max([max(abs(a), abs(b)) for a, b in offs], default=None), "mark_offset_samples": offs[:6],
        "sample_node_rect": next(iter(nodes.values()))["rect"] if nodes else None,
        "changes_key": data.get("changes"), "steals": steals() - s0,
    }


def proof_stage(d, fx, wid, man, n=15):
    if not idle_ok():
        return {"skipped": "user not idle >=120s"}
    tb = man["textbox"]
    out = {}
    s0 = steals()
    for mode in ("off", "auto"):
        lat = []
        for i in range(n):
            if not idle_ok():
                out["aborted_idle"] = True
                break
            p = prog(wid, [{"id": "s1", "op": "set_value", "target": {"automation_id": tb["id"]}, "value": f"v{mode}{i}",
                            "expect": {"value_equals": f"v{mode}{i}"}}], proof=mode, delivery="background")
            t = now()
            r = d.run(p)
            lat.append((now() - t) * 1000)
            st = r["data"]["steps"][0]["status"] if "data" in r else str(r)[:100]
            if i == 0:
                out[f"{mode}_first_status"] = st
        out[mode] = {"p50": pct(lat, .5), "p95": pct(lat, .95)}
    out["proof_cost_p50_ms"] = round(out["auto"]["p50"] - out["off"]["p50"], 1) if out.get("auto") and out.get("off") else None
    out["steals"] = steals() - s0
    return out


def min_stage(d, fx, wid):
    if not idle_ok():
        return {"skipped": "user not idle >=120s"}
    s0 = steals()
    u32.ShowWindow(ctypes.c_void_p(fx.hwnd), 7)  # SW_SHOWMINNOACTIVE
    time.sleep(0.5)
    r = d.call({"cmd": "view", "session": "s", "window": wid, "marks": True})
    u32.ShowWindow(ctypes.c_void_p(fx.hwnd), 4)  # SW_SHOWNOACTIVATE (restore)
    time.sleep(0.5)
    return {"reply": str(r)[:240], "steals": steals() - s0}


def scen_stage(d, fx, wid, man):
    """wait_for/if/window predicates against the live fixture (no dialog is created by the fixture: negative + positive on main window)."""
    if not idle_ok():
        return {"skipped": "user not idle >=120s"}
    s0 = steals()
    title = man["title"]
    btn = man["buttons"][0]
    steps = [
        {"id": "w1", "op": "wait_for", "predicate": {"window_exists": {"title": title[:6]}}, "deadline_ms": 2000},
        {"id": "w2", "op": "wait_for", "predicate": {"window_absent": {"title": "NoSuchDialogXYZ"}}, "deadline_ms": 1000},
        {"id": "i1", "op": "if", "predicate": {"window_exists": {"title": "NoSuchDialogXYZ"}},
         "flow": {"then": [{"id": "t1", "op": "invoke", "target": {"automation_id": btn["id"]}}],
                  "else": [{"id": "e1", "op": "set_value", "target": {"automation_id": man["textbox"]["id"]}, "value": "else-ran",
                            "expect": {"value_equals": "else-ran"}}]}},
        {"id": "v1", "op": "wait_for", "target": {"automation_id": man["textbox"]["id"]}, "predicate": {"value_contains": "else"}, "deadline_ms": 1500},
        {"id": "f1", "op": "wait_for", "predicate": {"file_exists": os.path.join(fx.dir, "state.json")}, "deadline_ms": 1000},
        {"id": "f2", "op": "wait_for", "predicate": {"file_exists": os.path.join(fx.dir, "nope.txt")}, "deadline_ms": 200},
    ]
    r = d.run(prog(wid, steps, delivery="background", proof="off"))
    data = r.get("data", r)
    return {"status": data.get("status"), "steps": [(s["id"], s["status"], s.get("reason")) for s in data.get("steps", [])],
            "changes": data.get("changes"), "steals": steals() - s0}


def main():
    if not idle_ok():
        R["abort"] = "user not idle >=120s at start (%.0f s)" % fgguard.user_idle_s()
        json.dump(R, open(OUT, "w"), indent=1)
        print(R["abort"]); return
    d = Daemon("r1live" + str(os.getpid()), audit=(__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\r1_audit.jsonl"))
    try:
        for tk, exe in (("winforms", (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\Fixture.exe")), ("wpf", (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\FixtureWpf.exe"))):
            if not idle_ok():
                R["stages"][tk] = {"skipped": "idle"}; continue
            B.FIXTURE = exe
            fx = B.Fixture(7, "r1" + tk)
            try:
                d.allow(fx.pid)
                wid = "w%d" % fx.hwnd
                st = {}
                if "view" in STAGES: st["view"] = view_stage(d, fx, wid, tk)
                if "proof" in STAGES: st["proof"] = proof_stage(d, fx, wid, fx.man)
                if "scen" in STAGES: st["scen"] = scen_stage(d, fx, wid, fx.man)
                if "min" in STAGES: st["min"] = min_stage(d, fx, wid)
                R["stages"][tk] = st
            finally:
                fx.close()
        R["steals_total"] = steals()
    finally:
        d.close()
        json.dump(R, open(OUT, "w"), indent=1, default=str)
        print(json.dumps(R, default=str)[:3500])


main()
