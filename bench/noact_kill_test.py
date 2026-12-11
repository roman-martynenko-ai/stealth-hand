"""Crash safety of the WS_EX_NOACTIVATE guard. Oracle: GetWindowLongPtr(GWL_EXSTYLE) of the fixture window (read-only).
A) worker killed mid-act (fault kill_after_send): style must be restored after the step.
B) daemon hard-killed while holding the style (slow step: unmet expect, 6 s): bit stays set (proves the hazard), a new
   daemon start restores it from the journal.
Usage: python bench/noact_kill_test.py --out reports/raw/noact_kill_test.jsonl"""
import sys, json, time, ctypes, subprocess, argparse, os
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m7_background as MB
import baseline as B
import m1_bench as M
from cuaclient import Daemon, prog
u32 = ctypes.windll.user32
u32.GetWindowLongPtrW.restype = ctypes.c_ssize_t; u32.GetWindowLongPtrW.argtypes = [ctypes.c_void_p, ctypes.c_int]
NOACT = 0x08000000
def ex(h): return u32.GetWindowLongPtrW(ctypes.c_void_p(h), -20)

ap = argparse.ArgumentParser(); ap.add_argument("--out", required=True); a = ap.parse_args()
out = open(a.out, "w", encoding="utf8"); res = []
def rec(**k): res.append(k); out.write(json.dumps(k) + "\n"); out.flush(); print(k)
B.FIXTURE = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\FixtureWpf.exe")
fx = MB.NPFixture(711, "wpf"); d = None
try:
    time.sleep(3.0)
    orig = ex(fx.hwnd); rec(case="baseline", exstyle=hex(orig), noact=bool(orig & NOACT))
    btn = fx.man["buttons"][2]
    # A: worker killed after send
    d = Daemon("noactkill", fault=True); d.allow(fx.pid); win = [w for w in d.windows() if w["pid"] == fx.pid][0]["id"]
    st = M.step("a", "invoke", M.sel_id(btn["id"], "Button"), expect=M.ex_status("ev=click;" + btn["label"]), debug_fault="kill_after_send")
    r = d.run(prog(win, [st], delivery="background")); time.sleep(0.3)
    e = ex(fx.hwnd)
    rec(case="A_worker_killed_mid_act", status=r.get("status"), after_noact=bool(e & NOACT), exstyle_equal_orig=(e == orig), pass_=(not e & NOACT and e == orig))
    # B: daemon killed while holding
    jp = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\target\release\noact_journal.json")
    st2 = M.step("a", "invoke", M.sel_id(btn["id"], "Button"), expect=M.ex_status("ev=never;zzz"), deadline_ms=8000)
    import threading
    t = threading.Thread(target=lambda: (lambda: d.run(prog(win, [st2], delivery="background")))(), daemon=True)
    try: t.start()
    except Exception: pass
    held = False
    for _ in range(40):
        time.sleep(0.1)
        if ex(fx.hwnd) & NOACT: held = True; break
    jtxt = open(jp).read() if os.path.exists(jp) else ""
    subprocess.run(["taskkill", "/PID", str(d.p.pid), "/F"], capture_output=True); time.sleep(0.5)
    stuck = bool(ex(fx.hwnd) & NOACT)
    rec(case="B_daemon_killed_holding", held_during_step=held, journal_written=bool(jtxt), hazard_bit_stuck_after_kill=stuck)
    d2 = Daemon("noactkill2", fault=False); time.sleep(0.8)
    e = ex(fx.hwnd)
    rec(case="B_restored_by_new_daemon", after_noact=bool(e & NOACT), exstyle_equal_orig=(e == orig), journal_gone=not os.path.exists(jp),
        pass_=(held and bool(jtxt) and not e & NOACT and e == orig and not os.path.exists(jp)))
    d2.close()
finally:
    fx.close()
print("ALL_PASS", all(r.get("pass_", True) for r in res))
