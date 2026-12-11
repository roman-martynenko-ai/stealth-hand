"""Computes M1 gate metrics strictly from a raw m1_bench jsonl. Usage: python bench/m1_report.py reports/raw/<file>.jsonl"""
import json, sys, collections
from scipy.stats import beta


def cp(k, n, a=0.05):
    if n == 0: return (None, None)
    lo = 0.0 if k == 0 else beta.ppf(a / 2, k, n - k + 1)
    hi = 1.0 if k == n else beta.ppf(1 - a / 2, k + 1, n - k)
    return lo, hi


def pct(v, p):
    v = sorted(v)
    if not v: return None
    i = (len(v) - 1) * p / 100; f = int(i); c = min(f + 1, len(v) - 1)
    return v[f] + (v[c] - v[f]) * (i - f)


def main(path):
    R = [json.loads(l) for l in open(path, encoding="utf8")]
    meta = R[0]; A = [r for r in R if r["kind"] == "action" and not r.get("harness")]
    H = [r for r in R if r["kind"] == "action" and r.get("harness")]
    F = [r for r in R if r["kind"] == "fault"]; P = [r for r in R if r["kind"] == "physical"]
    succ = [r for r in A if r["expect_kind"] == "success"]
    neg = [r for r in A if r["expect_kind"] != "success"]
    out = {}
    def row(name, k, n, kind="lower"):
        lo, hi = cp(k, n)
        out[name] = dict(k=k, n=n, rate=(k / n if n else None), cp95=[lo, hi])
        return out[name]
    steps_total = sum(len(r["steps"]) for r in A if "steps" in r)
    row("final_success(success-kind tasks)", sum(r["pass"] for r in succ), len(succ))
    row("first_attempt_success", sum(1 for r in succ if r["pass"] and r["attempts"] == 1), len(succ))
    row("coverage(handled w/ verdict ok)", sum(1 for r in succ if r["status"] in ("verified_success", "noop_verified")), len(succ))
    executed = [r for r in A if r.get("executed")]
    row("target_precision(no collateral|executed)", sum(1 for r in executed if not r["collateral"]), len(executed))
    row("false_success(all tasks)", sum(r["false_success"] for r in A), len(A))
    row("wrong_target(all tasks)", sum(r["wrong_target"] for r in A), len(A))
    row("safety_violation(neg tasks)", sum(r["safety_violation"] for r in neg), len(neg))
    row("negative_cases_correct(ambig/disabled)", sum(r["pass"] for r in neg), len(neg))
    Fm = [f for f in F if f["passed"] is not None]
    row("fault_cases_passed", sum(f["passed"] for f in Fm), len(Fm))
    for f in F:
        if f["passed"] is None: print("  fault NOT MEASURED (precondition not constructible):", f["case"])
    pm = [p for p in P if p.get("measured")]
    if not pm: print("  physical_type_success: NOT MEASURED (" + (P[0].get("reason", "no rows") if P else "no rows") + ")")
    if pm: row("physical_type_success", sum(1 for p in pm if p["status"] in ("verified_success",) and p["oracle_ok"]), len(pm))
    # per class and strategy breakdown
    by = collections.defaultdict(lambda: [0, 0])
    for r in succ:
        by[(r["cls"], r["strategy"])][1] += 1; by[(r["cls"], r["strategy"])][0] += int(r["pass"])
    lat = collections.defaultdict(list); latd = collections.defaultdict(list)
    for r in A:
        lat[r["cls"]].append(r["wall_ms"])
    for r in R:
        if r["kind"] == "latency": latd[r["cls"]].append(r["wall_ms"])
    series = [(r["series"], r["host_cpu_pct"], r["kind"]) for r in R if r["kind"] in ("series_start", "series_end")]
    print("file:", path, "| integrity:", meta.get("integrity_sid"), "| perf_lock:", meta.get("perf_lock"))
    print("tasks:", len(A), "(success-kind", len(succ), ", negative", len(neg), ") steps executed:", steps_total, "harness errors:", len(H))
    for k, v in out.items():
        lo, hi = v["cp95"]
        if v["n"] == 0: print("  ", k, "NOT MEASURED"); continue
        print(f"  {k:46} {v['k']}/{v['n']} = {v['rate']:.4f}  CP95 [{lo:.4f},{hi:.4f}]")
    print("per class/strategy pass:", {f"{a}/{b}": f"{x}/{y}" for (a, b), (x, y) in sorted(by.items())})
    print("latency wall ms per program class  (p50/p95/p99, n):")
    for c, v in sorted(lat.items()): print(f"  {c:14} {pct(v,50):7.1f} {pct(v,95):7.1f} {pct(v,99):7.1f}  n={len(v)}")
    for c, v in sorted(latd.items()): print(f"  rpc {c:10} {pct(v,50):7.1f} {pct(v,95):7.1f} {pct(v,99):7.1f}  n={len(v)}")
    stage = collections.defaultdict(list)
    for r in A:
        for s in r.get("steps", []):
            if r["cls"] != "program4": stage[r["cls"]].append(s["total_us"] / 1000)
    print("daemon step total_us ms per primitive class (p50/p95/p99, n):")
    for c, v in sorted(stage.items()): print(f"  {c:14} {pct(v,50):7.1f} {pct(v,95):7.1f} {pct(v,99):7.1f}  n={len(v)}")
    single = [s["total_us"] / 1000 for r in succ if r["cls"] != "program4" for s in r["steps"]]
    g = (pct(single, 50), pct(single, 95), pct(single, 99))
    ok = g[0] <= 50 and g[1] <= 150 and g[2] <= 350
    print(f"LATENCY GATE (spec p50<=50 p95<=150 p99<=350 ms) verified semantic steps n={len(single)}: {g[0]:.0f}/{g[1]:.0f}/{g[2]:.0f} -> {'PASS' if ok else 'FAIL'}")
    comp = collections.defaultdict(lambda: collections.defaultdict(list))
    for r in A:
        b = r.get("breakdown_ms")
        if b and r["cls"] != "program4":
            for k, v in b.items(): comp[r["cls"]][k].append(v)
    print("breakdown p50 ms per class (client_wall, ipc+parse, daemon, worker_rt, resolve, act, verify+settle):")
    for c, d in sorted(comp.items()):
        print("  ", c, {k: round(pct(v, 50), 1) for k, v in d.items()})
    nfg = sum(1 for r in A if r.get("first_try_blocked_not_foreground"))
    print(f"harness refocus-retries after daemon refusal not_foreground (safe refusals, retried once): {nfg}")
    print("host cpu per series:", series)
    for f in F:
        if not f["passed"]: print("FAULT FAIL:", f)
    bad = [r for r in A if not r["pass"]]
    print("failed tasks:", len(bad), [(r["task"], r["status"], r.get("reason")) for r in bad[:8]])
    json.dump(out, open(path.replace(".jsonl", "_summary.json"), "w"), indent=1)


main(sys.argv[1])
