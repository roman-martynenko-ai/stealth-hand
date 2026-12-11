"""dev#18 item 4a: Op::Stroke gate. n>=20 physical strokes on Paint (foreground route, fgguard.require_physical_ok, CUA_ALLOW_PHYSICAL=1).
Oracle = independent PrintWindow (m16_paint_draw_lib.grab, exact pixel compare thr 0) of the canvas Afx hwnd, python side, NOT the runtime's own check.
PASS per stroke: runtime status verified_success AND independent diff bbox == runtime's changed_bbox (exact) AND independent bbox inside [pts bbox -8, pts bbox +8]
AND covers the pts bbox (+-3). Gate: all n strokes pass, 0 steals (fgguard monitor, CUA_FG_ABORT=0: owner-approved foreground, steals = Paint taking fg while we asked for it are logged, not counted as failures).
Usage: python bench/r18_stroke_gate.py --out reports/raw/r18_stroke_gate.jsonl [--idle 0]"""
import sys, os, json, time, math, random, re, subprocess, argparse
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard, cuaclient as C, m10_holdout_v2 as V
import m16_paint_draw_lib as L
import numpy as np
import ctypes, ctypes.wintypes as wt

def top_hwnd(pid):
    res = []
    P = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def cb(h, _):
        p = ctypes.c_ulong(0); ctypes.windll.user32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid and ctypes.windll.user32.IsWindowVisible(ctypes.c_void_p(h)) and not res: res.append(h)
        return True
    ctypes.windll.user32.EnumWindows(P(cb), 0); return res[0] if res else None

def bring_front(h):
    u = ctypes.windll.user32
    u.keybd_event(0x12, 0, 0, 0); u.keybd_event(0x12, 0, 2, 0)  # ALT tap lifts the foreground lock (owner-approved foreground route)
    u.ShowWindow(ctypes.c_void_p(h), 9); u.SetForegroundWindow(ctypes.c_void_p(h)); time.sleep(0.5)
    return u.GetForegroundWindow() == h

LAST_OWN = [None]   # GetTickCount right after OUR last SendInput activity (our own injection also resets GetLastInputInfo)
def _last_input_tick():
    class LII(ctypes.Structure): _fields_ = [("cbSize", wt.UINT), ("dwTime", wt.DWORD)]
    li = LII(); li.cbSize = ctypes.sizeof(LII); ctypes.windll.user32.GetLastInputInfo(ctypes.byref(li)); return li.dwTime
def human_quiet(need):
    """True when no HUMAN input: before our first injection = idle >= need s; afterwards = no input event newer than our own last injection (+600 ms)."""
    if LAST_OWN[0] is None: return fgguard.user_idle_s() >= need
    return ((_last_input_tick() - LAST_OWN[0]) & 0xFFFFFFFF) > 0x7FFFFFFF or (_last_input_tick() - LAST_OWN[0]) < 600
def mark_own(): LAST_OWN[0] = ctypes.windll.kernel32.GetTickCount()
def wait_user_idle(tag, need):
    """presence rule (owner's original instruction): act only when the human is idle >= need s (before our first injection) / has not touched input since our last injection; else pause, poll every 60 s, log."""
    t0 = time.time()
    while not human_quiet(need):
        open(os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "reports", "raw", "r7_pauses.jsonl"), "a", encoding="utf8").write(json.dumps(dict(unix=time.time(), tag=tag, idle_s=round(fgguard.user_idle_s(), 1), waited_s=round(time.time() - t0, 1))) + chr(10))
        time.sleep(60 if need >= 60 else 1)

def run_retry(d, prog_, need, tag, tries=6):
    """owner_consent_present_1012 (CLI --idle 3): a stroke aborted by human activity (nothing drawn, runtime refuses before the press) is logged and retried after the next quiet window."""
    for i in range(tries):
        r = d.run(prog_)
        if "human_activity" not in json.dumps(r, ensure_ascii=False): return r
        open(os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "reports", "raw", "r7_pauses.jsonl"), "a", encoding="utf8").write(json.dumps(dict(unix=time.time(), tag=tag, event="human_activity_abort_retry", attempt=i + 1)) + chr(10))
        wait_user_idle(tag + ":retry", need)
        time.sleep(0.5)
    return r

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--out", required=True); ap.add_argument("--idle", type=int, default=180); ap.add_argument("--n", type=int, default=24); a = ap.parse_args()
    os.environ["CUA_ALLOW_PHYSICAL"] = "1"; os.environ["CUA_FG_ABORT"] = "0"
    wait_user_idle("gate:start", a.idle); fgguard.require_physical_ok(min(a.idle, 120))
    d = C.Daemon("r18gate")
    pid = V.wmi_launch("mspaint.exe", 4); fgguard.own(pid); time.sleep(3); d.allow(pid)
    out = open(a.out, "w", encoding="utf8"); ok_all = 0
    try:
        win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
        wait_user_idle("gate:front", a.idle); th = top_hwnd(pid); print("front", bring_front(th)); mark_own()
        cv = L.canvas_hwnd(pid); ch = cv[0]; cw, chh = cv[3]
        sel = {"role": "Pane", "ancestor": {"automation_id": "59648"}}
        cols, rows = 6, 4; cwid, chei = (cw - 20) // cols, (chh - 20) // rows
        rng = random.Random(1800)
        for k in range(a.n):
            cx, cy = 10 + (k % cols) * cwid, 10 + (k // cols) * chei
            kind = k % 3; x0, y0 = cx + 15, cy + 15; x1, y1 = cx + cwid - 15, cy + chei - 15
            if kind == 0: pts = [[x0, y0], [x1, y1]]
            elif kind == 1: pts = [[x0, y1], [(x0 + x1) // 2, y0], [x1, y1]]
            else: pts = [[round((x0 + x1) / 2 + (x1 - x0) / 2 * math.cos(t / 10 * 2 * math.pi)), round((y0 + y1) / 2 + (y1 - y0) / 2 * math.sin(t / 10 * 2 * math.pi))] for t in range(11)]
            rec = dict(kind="stroke", k=k, shape=["line", "peak", "ellipse"][kind], pts=len(pts))
            try:
                wait_user_idle("gate:stroke%d" % k, a.idle); bring_front(th); mark_own()
                pt = wt.POINT(0, 0); ctypes.windll.user32.ClientToScreen(ch, ctypes.byref(pt))
                ctypes.windll.user32.SetCursorPos(pt.x + pts[0][0], pt.y + pts[0][0 + 1]); time.sleep(0.4)   # same pre-position as the runtime, so both before-images are post-settle
                before = L.grab(ch)
                t0 = time.perf_counter()
                r = run_retry(d, C.prog(win, [dict(id="s", op="stroke", target=sel, value=json.dumps(pts))], delivery="foreground"), a.idle, "gate:stroke%d" % k)
                wall = (time.perf_counter() - t0) * 1000; mark_own(); time.sleep(0.2); after = L.grab(ch)
                st = (r.get("steps") or [{}])[0]; ev = st.get("evidence", "")
                m = re.search(r"changed_bbox=\[(-?\d+),(-?\d+),(-?\d+),(-?\d+)\]", ev); rb = [int(v) for v in m.groups()] if m else None
                msk = np.any(before != after, axis=2); ys, xs = np.where(msk)
                ib = [int(xs.min()), int(ys.min()), int(xs.max()), int(ys.max())] if len(xs) else None
                px = [p[0] for p in pts]; py = [p[1] for p in pts]; eb = [min(px), min(py), max(px), max(py)]
                exact = bool(rb and ib and rb == ib)
                inside = bool(ib and ib[0] >= eb[0] - 8 and ib[1] >= eb[1] - 8 and ib[2] <= eb[2] + 8 and ib[3] <= eb[3] + 8)
                covers = bool(ib and ib[0] <= eb[0] + 3 and ib[1] <= eb[1] + 3 and ib[2] >= eb[2] - 3 and ib[3] >= eb[3] - 3)
                ok = bool(r.get("status") == "verified_success" and exact and inside and covers)
                rec.update(status=r.get("status"), reason=st.get("reason"), evidence=ev[:240], runtime_bbox=rb, indep_bbox=ib, expected_pts_bbox=eb, exact=exact, inside=inside, covers=covers, wall_ms=round(wall, 1), **{"pass": ok})
                ok_all += ok
            except SystemExit as e: rec.update(status="user_active_or_gate", reason=str(e)[:200], **{"pass": False}); out.write(json.dumps(rec) + "\n"); break
            except Exception as e: rec.update(status="harness_exception", reason=repr(e)[:200], **{"pass": False})
            out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush()
        print("strokes pass", ok_all, "of", a.n)
        # negative tests: strokes whose points touch the canvas border (resize handle / frame) must be REFUSED before any button press, 0 pixels changed, window size unchanged
        neg_ok = 0
        for nm, npts in (("left_edge", [[0, 100], [0, 200]]), ("right_edge", [[cw - 1, 100], [cw - 1, 200]]), ("bottom_edge", [[300, chh - 1], [400, chh - 1]]), ("top_edge", [[300, 0], [400, 0]])):
            rec = dict(kind="neg", name=nm, pts=npts)
            try:
                wait_user_idle("gate:neg_" + nm, a.idle); bring_front(th); mark_own()
                r0 = wt.RECT(); ctypes.windll.user32.GetWindowRect(th, ctypes.byref(r0)); before = L.grab(ch)
                r = run_retry(d, C.prog(win, [dict(id="s", op="stroke", target=sel, value=json.dumps(npts))], delivery="foreground"), a.idle, "gate:neg_" + nm)
                mark_own(); time.sleep(0.2); after = L.grab(ch); r1 = wt.RECT(); ctypes.windll.user32.GetWindowRect(th, ctypes.byref(r1))
                st = (r.get("steps") or [{}])[0]; changed = int(np.any(before != after, axis=2).sum()) if before.shape == after.shape else -1
                same_win = (r0.left, r0.top, r0.right, r0.bottom) == (r1.left, r1.top, r1.right, r1.bottom)
                ok = bool(r.get("status") != "verified_success" and changed == 0 and same_win)
                rec.update(status=r.get("status"), reason=st.get("reason"), error=st.get("error"), changed_px=changed, window_unchanged=same_win, **{"pass": ok}); neg_ok += ok
            except SystemExit as e: rec.update(status="user_active_or_gate", reason=str(e)[:200], **{"pass": False})
            except Exception as e: rec.update(status="harness_exception", reason=repr(e)[:200], **{"pass": False})
            out.write(json.dumps(rec, ensure_ascii=False) + chr(10)); out.flush()
        print("negative border strokes refused", neg_ok, "of 4")
    finally:
        out.close(); d.close(); subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)

if __name__ == "__main__": main()
