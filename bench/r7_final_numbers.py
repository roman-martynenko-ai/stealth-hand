"""R7 final: recompute every number of reports/COMPARISON_FINAL.md from raw. usage: python bench/r7_final_numbers.py > build/r7/final_numbers.txt"""
import json, math, os, statistics as st
RAW = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "reports", "raw")
def cp(k, n, a=0.05):
    from math import comb
    if n == 0: return (0, 0)
    def cdf(x, p): return sum(comb(n, i) * p**i * (1 - p)**(n - i) for i in range(x + 1))
    lo = 0.0 if k == 0 else None
    if lo is None:
        a_, b_ = 0.0, 1.0
        for _ in range(60):
            m = (a_ + b_) / 2
            if 1 - cdf(k - 1, m) < a / 2: a_ = m
            else: b_ = m
        lo = (a_ + b_) / 2
    hi = 1.0 if k == n else None
    if hi is None:
        a_, b_ = 0.0, 1.0
        for _ in range(60):
            m = (a_ + b_) / 2
            if cdf(k, m) > a / 2: a_ = m
            else: b_ = m
        hi = (a_ + b_) / 2
    return lo, hi
def pct(x): return "%.3f" % x
print("== R7 LLM-free (frozen list, first run) ==")
for b in ("ours", "cua", "ocu", "winmcp"):
    p = os.path.join(RAW, "r7_%s.jsonl" % b)
    if not os.path.exists(p): print(b, "NOT RUN"); continue
    A = [r for r in map(json.loads, open(p, encoding="utf8")) if r.get("kind") == "action"]; n = len(A); k = sum(1 for r in A if r["pass"])
    if n == 0: print(b, "EMPTY"); continue
    lo, hi = cp(k, n); w = sorted(r["wall_ms"] for r in A if r["pass"] and r.get("wall_ms") is not None)
    wa = sorted(r["wall_ms"] for r in A if r.get("wall_ms"))
    sk = sum(1 for r in A if "skipped_by_guard" in str(r.get("prog_reason")))
    print("%s n=%d pass=%d (%.1f%%) CP95=[%s,%s] false_success=%d wrong_target=%d steals=%d fg_changes=%d oracle_missing=%d harness_exc=%d guard_skips=%d refusal_tasks_pass=%d/%d" % (
        b, n, k, 100 * k / n, pct(lo), pct(hi), sum(1 for r in A if r.get("false_success")), sum(1 for r in A if r.get("wrong_target")), sum(r.get("steals", 0) or 0 for r in A),
        sum(r.get("fg_changes", 0) or 0 for r in A), sum(1 for r in A if r.get("oracle_missing")), sum(1 for r in A if r.get("status") == "harness_exception"), sk,
        sum(1 for r in A if r["tkind"] == "refusal" and r["pass"]), sum(1 for r in A if r["tkind"] == "refusal")))
    if w: print("   latency passed median=%.0f p95=%.0f ms (n=%d); all-calls median=%.0f ms (n=%d)" % (st.median(w), w[min(len(w) - 1, int(.95 * len(w)))], len(w), st.median(wa) if wa else -1, len(wa)))
    byc = {}
    for r in A: byc.setdefault(r["app"], [0, 0]); byc[r["app"]][1] += 1; byc[r["app"]][0] += int(r["pass"])
    print("   per app:", {k_: "%d/%d" % tuple(v) for k_, v in byc.items()})
    byc = {}
    for r in A: byc.setdefault(r["cls"], [0, 0]); byc[r["cls"]][1] += 1; byc[r["cls"]][0] += int(r["pass"])
    print("   per class:", {k_: "%d/%d" % tuple(v) for k_, v in byc.items()})
    fr = {}
    for r in A:
        if not r["pass"]: fr[(r["status"], str(r.get("prog_reason"))[:50])] = fr.get((r["status"], str(r.get("prog_reason"))[:50]), 0) + 1
    print("   fail reasons:", fr)
print("== R4 with Claude (30 tasks/arm, m14_r4_*.jsonl) ==")
for f in ("ours", "base"):
    R = [json.loads(l) for l in open(os.path.join(RAW, "m14_r4_%s.jsonl" % f), encoding="utf8")]; n = len(R); k = sum(1 for r in R if r["success"]); lo, hi = cp(k, n)
    def tot(r):
        u = r.get("usage") or {}; return sum(v for kk, v in u.items() if isinstance(v, (int, float)) and kk in ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"))
    T = sorted(tot(r) for r in R); outt = sorted((r.get("usage") or {}).get("output_tokens", 0) for r in R)
    print("%s n=%d success=%d (%.1f%%) CP95=[%s,%s] false_claims=%d steals=%d tasks_with_steals=%d turns_median=%s tokens_total_median=%d tokens_total_sum=%d output_tokens_median=%d cost_sum=$%.3f cost_median=$%.4f wall_median=%.1f s" % (
        f, n, k, 100 * k / n, pct(lo), pct(hi), sum(1 for r in R if r["false_claim"]), sum(int(r.get("steals", 0) or 0) for r in R), sum(1 for r in R if int(r.get("steals", 0) or 0) > 0),
        st.median(r["num_turns"] for r in R), st.median(T), sum(T), st.median(outt), sum(r["cost_usd"] for r in R), st.median(r["cost_usd"] for r in R), st.median(r["wall_s"] for r in R)))
