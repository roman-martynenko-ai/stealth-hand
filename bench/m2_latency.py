"""M2 spec section 11 latency table. Raw samples per primitive class (>=1000), host CPU recorded per series.
Usage: python bench/m2_latency.py --out reports/raw/m2_latency.jsonl [--n 1000] [--only a,b]"""
import argparse, json, sys, threading, time, random
import psutil
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B
from cuaclient import Daemon, prog
import os as _os_fg; _os_fg.environ.setdefault("CUA_ALLOW_FOREGROUND", "1")  # dev#26: this harness uses the protocol default (foreground) delivery; owner opt-in is explicit
import m1_bench as M
import m2_gate100 as G
now = time.perf_counter

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--out", required=True); ap.add_argument("--n", type=int, default=1000)
    ap.add_argument("--only", default=""); a = ap.parse_args()
    only = set(x for x in a.only.split(",") if x)
    d = Daemon("m2lat", fault=False); out = open(a.out, "a", encoding="utf8")
    dp = psutil.Process(d.p.pid)
    def emit(**k): out.write(json.dumps(k) + "\n"); out.flush()
    def series(name, fn):
        if only and name not in only: return
        psutil.cpu_percent(None); t0 = now(); c0 = sum(p.cpu_times().user + p.cpu_times().system for p in [dp] + dp.children(recursive=True))
        samples = fn()
        wall = now() - t0; cpu = psutil.cpu_percent(None)
        c1 = sum(p.cpu_times().user + p.cpu_times().system for p in [dp] + dp.children(recursive=True))
        s = sorted(x for x in samples if x is not None)
        pct = lambda q: s[min(len(s) - 1, int(q * len(s)))]
        rec = dict(kind="series", series=name, n=len(s), p50=round(pct(.5), 3), p95=round(pct(.95), 3), p99=round(pct(.99), 3), max=round(s[-1], 3),
                   host_cpu_pct=cpu, runtime_cpu_s=round(c1 - c0, 2), wall_s=round(wall, 1), unit="ms")
        emit(**rec); emit(kind="raw", series=name, samples=[round(x, 3) for x in samples]); print(rec, flush=True)
    fx = B.Fixture(900, "lat")
    try:
        d.allow(fx.pid)
        win = [w for w in d.windows() if w.get("pid") == fx.pid][0]; win = win.get("window") or win.get("id")
        man = fx.man; tb = man["textbox"]; b = man["buttons"]; N = a.n
        d.observe(win); d.call({"cmd": "resolve", "session": "s", "window": win, "selector": M.sel_id(tb["id"], "Edit")})  # warm
        def timed(fn):
            r = []
            for _ in range(N):
                t = now(); fn(); r.append((now() - t) * 1000)
            return r
        series("ipc_noop", lambda: timed(lambda: d.call({"cmd": "status"})))
        series("worker_ping", lambda: timed(lambda: d.call({"cmd": "doctor"})))
        series("cached_selector_id", lambda: timed(lambda: d.call({"cmd": "resolve", "session": "s", "window": win, "selector": M.sel_id(tb["id"], "Edit")})))
        series("cached_selector_name", lambda: timed(lambda: d.call({"cmd": "resolve", "session": "s", "window": win, "selector": M.sel_name(b[0]["label"], "Button")})))
        series("uia_targeted_refresh", lambda: timed(lambda: d.call({"cmd": "verify", "session": "s", "window": win, "selector": M.sel_id(tb["id"], "Edit"), "predicate": {"exists": {"automation_id": tb["id"]}}})))
        # dispatch / Invoke return and verified semantic action (breakdown from the step timings)
        disp = []; ver = []; ver_wall = []; k = 0
        def invoke_series():
            r = []
            for i in range(N):
                bt = b[i % 6]
                t = now(); rr = d.run(prog(win, [M.step("i", "invoke", M.sel_id(bt["id"], "Button"), deadline_ms=3000)])); w = (now() - t) * 1000
                st = rr["steps"][0]; r.append(st["timings"]["act_us"] / 1000)
            return r
        series("dispatch_invoke_act", invoke_series)
        def verified_series():
            r = []
            for i in range(N):
                v = f"v{i}"; t = now()
                rr = d.run(prog(win, [M.step("s", "set_value", M.sel_id(tb["id"], "Edit"), value=v, expect={"value_equals": v}, deadline_ms=3000)]))
                r.append((now() - t) * 1000)
                if rr["status"] != "verified_success": emit(kind="anomaly", series="verified_semantic_action", i=i, status=rr["status"])
            return r
        series("verified_semantic_action", verified_series)
        def batch10():
            steps_all, _, _ = G.build(man, "id", 10); r = []
            for i in range(N):
                st = [dict(s, id=f"b{j}") for j, s in enumerate(steps_all)]
                t = now(); rr = d.run(prog(win, st)); r.append((now() - t) * 1000)
                if rr["status"] != "verified_success": emit(kind="anomaly", series="batch10", i=i, status=rr["status"], reason=rr.get("reason"), steps=[(s.get("id"), s.get("status"), s.get("reason") or s.get("error")) for s in rr.get("steps", []) if s.get("status") != "verified_success"])
            return r
        series("batch10", batch10)
        def stop_series():
            r = []; anomalies = 0
            steps = [M.step(f"s{j}", "set_value", M.sel_id(tb["id"], "Edit"), value=f"x{j}") for j in range(30)]
            for i in range(N):
                box = {}
                def runit():
                    f2 = d.new_conn(); box["r"] = d.run(prog(win, steps, session=f"st{i}"), f2); box["t"] = now(); f2.close()
                th = threading.Thread(target=runit); th.start(); time.sleep(random.uniform(0.02, 0.2))
                ts = now(); d.call({"cmd": "stop", "session": f"st{i}"}); th.join()
                seq_end = fx.state().get("seq"); time.sleep(0.12); seq_later = fx.state().get("seq")
                r.append((box["t"] - ts) * 1000)
                if seq_later != seq_end: anomalies += 1; emit(kind="anomaly", series="stop", i=i, seq_end=seq_end, seq_later=seq_later)
            emit(kind="stop_summary", samples=N, events_after_stop=anomalies)
            return r
        series("stop_to_no_new_input", stop_series)
        # workflows: 30 (one program) and 100 (chunks of the 32-step default limit, one persistent connection)
        def wf(n, reps):
            r = []
            for rep in range(reps):
                f3 = B.Fixture(910 + rep, "wf"); d.allow(f3.pid)
                try:
                    w3 = [w for w in d.windows() if w.get("pid") == f3.pid][0]; w3 = w3.get("window") or w3.get("id")
                    steps, exp_v, exp_c = G.build(f3.man, "id", n)
                    t = now(); sts = []
                    for c in range(0, n, 32):
                        sub = [dict(s, id=f"w{c + j}") for j, s in enumerate(steps[c:c + 32])]
                        sts.append(d.run(prog(w3, sub))["status"])
                    w = now() - t; time.sleep(0.3); st = f3.state()
                    ok = st.get("values") == exp_v and st.get("clicks") == exp_c
                    emit(kind="workflow", n_steps=n, rep=rep, wall_s=round(w, 3), statuses=sts, oracle_final_ok=ok, gate_s=15 if n == 30 else 45)
                    r.append(w * 1000)
                finally:
                    f3.close()
            return r
        series("workflow_30", lambda: wf(30, 20))
        series("workflow_100", lambda: wf(100, 10))
        # idle CPU over 60 s and working set (daemon + workers)
        if not only or "idle" in only:
            ps = [dp] + dp.children(recursive=True)
            c0 = [p.cpu_times().user + p.cpu_times().system for p in ps]; t0 = now(); time.sleep(60); el = now() - t0
            c1 = [p.cpu_times().user + p.cpu_times().system for p in ps]
            ws = {p.name() + ":" + str(p.pid): p.memory_info().rss // 1024 // 1024 for p in ps}
            emit(kind="idle", seconds=round(el, 1), cpu_s=round(sum(c1) - sum(c0), 3), cpu_pct_one_core=round(100 * (sum(c1) - sum(c0)) / el, 3), working_set_mb=ws, host_cpu_pct=psutil.cpu_percent(None))
            print("idle", ws, round(sum(c1) - sum(c0), 3), flush=True)
    finally:
        d.call({"cmd": "policy_revoke", "pid": fx.pid}); fx.close(); d.close()

if __name__ == "__main__": main()
