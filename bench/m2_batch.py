"""Reliability series: batch10 programs across seeds with FULL capture of every non-verified program.
Usage: python bench/m2_batch.py --out reports/raw/m2_batch10.jsonl --programs 3000 [--per-fixture 150] [--exe path]"""
import argparse, json, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B
from cuaclient import Daemon, prog
import os as _os_fg; _os_fg.environ.setdefault("CUA_ALLOW_FOREGROUND", "1")  # dev#26: this harness uses the protocol default (foreground) delivery; owner opt-in is explicit
import m1_bench as M
import m2_gate100 as G
now = time.perf_counter

def fg_info():
    import ctypes
    u = ctypes.windll.user32; h = u.GetForegroundWindow(); pid = ctypes.c_ulong(); u.GetWindowThreadProcessId(h, ctypes.byref(pid))
    buf = ctypes.create_unicode_buffer(200); u.GetWindowTextW(h, buf, 200)
    try:
        import psutil; name = psutil.Process(pid.value).name()
    except Exception: name = "?"
    return {"hwnd": h, "pid": pid.value, "proc": name, "title": buf.value}

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--out", required=True); ap.add_argument("--programs", type=int, default=3000)
    ap.add_argument("--per-fixture", type=int, default=150); ap.add_argument("--exe", default=None); ap.add_argument("--selector", default="id")
    ap.add_argument("--seed0", type=int, default=3000); a = ap.parse_args()
    out = open(a.out, "a", encoding="utf8")
    def emit(**k): out.write(json.dumps(k, default=str) + "\n"); out.flush()
    d = Daemon("m2batch", fault=False, exe=a.exe)
    done = 0; bad = 0; seed = a.seed0; lat = []
    emit(kind="meta", programs=a.programs, exe=a.exe, selector=a.selector, unix_ms=int(time.time() * 1000))
    try:
        while done < a.programs:
            fx = B.Fixture(seed, "batch"); d.allow(fx.pid)
            try:
                win = [w for w in d.windows() if w["pid"] == fx.pid][0]["id"]
                steps_all, _, _ = G.build(fx.man, a.selector, 10)
                for i in range(a.per_fixture):
                    if done >= a.programs: break
                    st = [dict(s, id=f"b{j}") for j, s in enumerate(steps_all)]
                    s0 = fx.state(); e0 = len(fx.events())
                    t = now(); rr = d.run(prog(win, st)); w = (now() - t) * 1000
                    lat.append(w); done += 1
                    if rr["status"] != "verified_success":
                        bad += 1; s1 = fx.state(); time.sleep(0.3); s2 = fx.state()
                        emit(kind="anomaly", seed=seed, i=i, n=done, wall_ms=w, status=rr["status"], reason=rr.get("reason"),
                             seq_before=s0.get("seq"), seq_after=s1.get("seq"), seq_settled=s2.get("seq"), events_before=e0, events_after=len(fx.events()),
                             state_before=s0, state_after=s2, foreground=fg_info(), fixture_pid=fx.pid, result=rr)
                        if bad >= 40: raise SystemExit("too many anomalies")
                    if done % 250 == 0: emit(kind="progress", done=done, anomalies=bad, p50=sorted(lat)[len(lat) // 2])
            finally:
                try: d.call({"cmd": "policy_revoke", "pid": fx.pid})
                except Exception: pass
                fx.close(); seed += 1
    finally:
        emit(kind="summary", programs=done, anomalies=bad)
        d.close()
    print("done", done, "anomalies", bad)

if __name__ == "__main__": main()
