"""M5 R1: the SAME m1 task mix (m1_bench.build_tasks, same seeds/oracle), no harness foreground-taking.
Delivery selectable (foreground|background). Records per-step phase timings; fgguard counts steals (abort on first).
Usage: python bench/m5_mix.py --seeds 101-135 --delivery background --out reports/raw/m5_r1_mix_X.jsonl [--only invoke,set_value]"""
import argparse, json, os, random, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard
import baseline as B
from cuaclient import Daemon, prog
import m1_bench as M

ap = argparse.ArgumentParser()
ap.add_argument("--seeds", default="101-135"); ap.add_argument("--out", required=True)
ap.add_argument("--delivery", default="background"); ap.add_argument("--only", default="")
a = ap.parse_args()
lo, hi = (int(x) for x in a.seeds.split("-")); only = set(x for x in a.only.split(",") if x)
M.focus_fixture = lambda fx, tries=6: True            # no foreground-taking
M.prog = lambda win, steps, **kw: prog(win, steps, delivery=a.delivery, **kw)
out = open(a.out, "a", encoding="utf8")
d = Daemon("m5mix%d" % os.getpid(), fault=False)
out.write(json.dumps(dict(kind="meta", delivery=a.delivery, seeds=a.seeds, host_cpu=M.host_cpu(), unix_ms=M.unix_ms())) + "\n")
try:
    wf = B.Fixture(lo + 1000, "warm"); time.sleep(2.5); d.allow(wf.pid); ww = M.allowed_windows(d, wf.pid)[0]["id"]; d.observe(ww); d.observe(ww)
    d.call({"cmd": "policy_revoke", "pid": wf.pid}); wf.close()
    for seed in range(lo, hi + 1):
        fx = B.Fixture(seed, "m5"); rng = random.Random(seed)
        try:
            time.sleep(2.5)  # startup self-activation settles (launch is not a runtime action)
            d.allow(fx.pid); win = M.allowed_windows(d, fx.pid)[0]["id"]
            for task in M.build_tasks(fx.man, rng):
                if only and task["cls"] not in only: continue
                print("task", task["name"], flush=True)
                try: rec = M._run_task(d, fx, win, task, 0, False)
                except Exception as e: rec = dict(kind="action", seed=seed, task=task["name"], cls=task["cls"], status="harness_exception", reason=repr(e)[:300], **{"pass": False})
                rec["delivery"] = a.delivery; out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush()
            print("seed", seed, "done", flush=True)
        finally:
            try: d.call({"cmd": "policy_revoke", "pid": fx.pid})
            except Exception: pass
            fx.close()
finally:
    d.close(); out.close()
