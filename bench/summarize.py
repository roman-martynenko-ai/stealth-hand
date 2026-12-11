"""Summarise baseline JSONL into markdown tables. Every number comes from the raw file(s) given."""
import json, sys, math, collections
def pct(v, p):
    if not v: return None
    v = sorted(v); r = max(1, math.ceil(p / 100 * len(v))); return v[min(r, len(v)) - 1]
def cp_lower(k, n, alpha=0.05):
    if n == 0 or k == 0: return 0.0
    def sf(p):
        return sum(math.exp(math.lgamma(n + 1) - math.lgamma(i + 1) - math.lgamma(n - i + 1) + i * math.log(p) + (n - i) * math.log(1 - p)) for i in range(k, n + 1))
    lo, hi = 0.0, 1.0
    for _ in range(60):
        m = (lo + hi) / 2
        if sf(m) >= alpha: hi = m
        else: lo = m
    return hi
def f(x): return "-" if x is None else f"{x:.0f}"
rows = []; metas = []
for path in sys.argv[1:]:
    for l in open(path, encoding="utf8"):
        r = json.loads(l)
        (metas if r.get("kind") else rows).append(r)
by = collections.defaultdict(list)
for r in rows:
    if r["workflow"] == "disabled_button_noop" and r["status"] == "no_target" and r.get("oracle_ok"):
        r["status"] = "ok"; r["refused_correctly"] = True   # target not actionable -> correct refusal, state unchanged
    by[r["backend"]].append(r)
print("| backend | n | oracle-pass | rate | 95% CP lower | false-success | wrong-target* | backend_error | no_target | total_ms p50/p95/p99 (passing runs) | act_ms p50/p95 | observe_ms p50/p95 |")
print("|---|---|---|---|---|---|---|---|---|---|---|---|")
for b, rs in sorted(by.items()):
    n = len(rs); ok = sum(1 for r in rs if r.get("oracle_ok") and r["status"] == "ok")
    fs = sum(1 for r in rs if r.get("false_success"))
    wt = sum(1 for r in rs if r["status"] == "oracle_fail" and r.get("oracle_diff") and r["oracle_diff"].get("got_clicks") not in (None, r["oracle_diff"].get("expected_clicks")) and set((r["oracle_diff"].get("got_clicks") or {}).items()) - set((r["oracle_diff"].get("expected_clicks") or {}).items()))
    be = sum(1 for r in rs if r["status"] == "backend_error"); nt = sum(1 for r in rs if r["status"] == "no_target")
    tot = [r["total_ms"] for r in rs if r["status"] == "ok"]
    acts = [s["act_ms"] for r in rs for s in r.get("steps", []) if "act_ms" in s and r["status"] == "ok"]
    obs = [s["observe_ms"] for r in rs for s in r.get("steps", []) if "observe_ms" in s]
    print(f"| {b} | {n} | {ok} | {ok/n:.3f} | {cp_lower(ok, n):.3f} | {fs} | {wt} | {be} | {nt} | {f(pct(tot,50))}/{f(pct(tot,95))}/{f(pct(tot,99))} | {f(pct(acts,50))}/{f(pct(acts,95))} | {f(pct(obs,50))}/{f(pct(obs,95))} |")
print("\n*wrong-target = oracle shows a click counter that was not expected (mutation of another element).\n")
wfs = sorted({r["workflow"] for r in rows}, key=lambda w: [r["workflow"] for r in rows].index(w))
bs = sorted(by)
print("| workflow | " + " | ".join(bs) + " |"); print("|---|" + "---|" * len(bs))
for w in wfs:
    cells = []
    for b in bs:
        rs = [r for r in by[b] if r["workflow"] == w]
        ok = sum(1 for r in rs if r.get("oracle_ok") and r["status"] == "ok")
        st = collections.Counter(r["status"] for r in rs if r["status"] != "ok")
        cells.append(f"{ok}/{len(rs)}" + (" " + ",".join(f"{k}:{v}" for k, v in st.items()) if st else ""))
    print(f"| {w} | " + " | ".join(cells) + " |")
print("\nmeta:", json.dumps([{k: m.get(k) for k in ("kind", "host_cpu_pct_start", "host_cpu_pct_end", "integrity_sid", "perf_lock", "cua_version", "ocu_version")} for m in metas]))
