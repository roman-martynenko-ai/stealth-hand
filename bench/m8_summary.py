"""Paired summary of m8 jsonl: per layer success / false-success / wrong-target, Clopper-Pearson upper bounds, p50/p95/p99 wall_ms."""
import json, sys, collections
def cp_upper0(n): return 1 - 0.025 ** (1 / n) if n else 1.0
def pct(v, q):
    v = sorted(v); return v[min(len(v) - 1, int(q * len(v)))] if v else None
rows = [json.loads(l) for f in sys.argv[1:] for l in open(f, encoding="utf8")]
rows = [r for r in rows if r.get("kind") == "action"]
by = collections.defaultdict(list)
for r in rows: by[r["layer"]].append(r)
for L, rs in sorted(by.items()):
    n = len(rs); ok = sum(r["pass"] for r in rs); fs = sum(bool(r.get("false_success")) for r in rs); wt = sum(bool(r.get("wrong_target")) for r in rs)
    w = [r["wall_ms"] for r in rs if r["cls"] != "refuse"]; a = [r["act_ms"] for r in rs if r["cls"] != "refuse"]
    print(f"{L}: n={n} pass={ok} false_success={fs} wrong_target={wt} CP95_upper(fs)={cp_upper0(n)*100:.2f}%  wall p50/p95/p99={pct(w,.5)}/{pct(w,.95)}/{pct(w,.99)} ms  act p50/p95/p99={pct(a,.5)}/{pct(a,.95)}/{pct(a,.99)} ms")
    c = collections.defaultdict(lambda: [0, 0])
    for r in rs: c[r["cls"]][0] += 1; c[r["cls"]][1] += r["pass"]
    print("   per class pass/n:", ", ".join(f"{k}={v[1]}/{v[0]}" for k, v in sorted(c.items())))
    bad = [(r["seed"], r["task"], r["status"]) for r in rs if not r["pass"]][:8]
    if bad: print("   fails:", bad)
