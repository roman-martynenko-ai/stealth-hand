"""Tail attribution for the invoke class above p90 (review item 4c): the whole >p90 invoke tail in M1 is the
delayed_button task (fixture timer 400 ms). One fresh fixture per sample; per-phase timings + poll count, and the
app-side oracle time (events.jsonl unix_ms delayed_start -> delayed_done) so runtime excess = verify - app delay.
Usage: python bench/m2_tail_delayed.py --out reports/raw/m2d_tail_delayed.jsonl [--n 30]"""
import argparse, json, sys, time, os
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B
from cuaclient import Daemon, prog
import os as _os_fg; _os_fg.environ.setdefault("CUA_ALLOW_FOREGROUND", "1")  # dev#26: this harness uses the protocol default (foreground) delivery; owner opt-in is explicit
import m1_bench as M
from m2_tail import phases
now = time.perf_counter
def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--out", required=True); ap.add_argument("--n", type=int, default=30); a = ap.parse_args()
    out = open(a.out, "a", encoding="utf8"); d = Daemon("m2tdel", fault=False)
    for i in range(a.n):
        fx = B.Fixture(940 + i, "tdel")
        try:
            d.allow(fx.pid)
            win = [w for w in d.windows() if w.get("pid") == fx.pid][0]; win = win.get("window") or win.get("id")
            d.observe(win); man = fx.man
            t = now(); rr = d.run(prog(win, [M.step("a", "invoke", M.sel_id(man["delayed"]["id"], "Button"), expect={"exists": {"automation_id": "dly_status", "name": "done"}}, deadline_ms=3000)])); w = (now() - t) * 1000
            p = phases(rr["steps"][0], w); p["status"] = rr["status"]
            ev = []
            try:
                for l in open(os.path.join(fx.dir, "events.jsonl"), encoding="utf8"):
                    e = json.loads(l)
                    if e["event"] in ("delayed_start", "delayed_done"): ev.append(e)
            except Exception as ex: p["ev_err"] = str(ex)
            if len(ev) == 2: p["app_delay_ms"] = ev[1]["unix_ms"] - ev[0]["unix_ms"]
            out.write(json.dumps(dict(kind="sample", i=i, **p)) + "\n"); out.flush()
        finally:
            fx.close()
    d.close() if hasattr(d, "close") else None
main()
