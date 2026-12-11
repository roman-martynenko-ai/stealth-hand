"""Summary of the R4 runs: python bench/m14_r4_sum.py reports/raw/m14_r4_ours.jsonl reports/raw/m14_r4_base.jsonl"""
import json, statistics, sys
from math import comb
def cp_lower(k, n, a=0.05):
    if n == 0 or k == 0: return 0.0
    lo, hi = 0.0, 1.0
    for _ in range(60):
        mid = (lo + hi) / 2; tail = sum(comb(n, i) * mid ** i * (1 - mid) ** (n - i) for i in range(k, n + 1))
        if tail < a / 2: lo = mid
        else: hi = mid
    return lo
def pct(v, p):
    v = sorted(v); return v[min(len(v) - 1, int(round(p * (len(v) - 1))))] if v else None
def load(p): return [json.loads(l) for l in open(p, encoding="utf8") if l.strip()]
def summ(name, R):
    n = len(R); k = sum(1 for r in R if r.get("success")); fc = sum(1 for r in R if r.get("false_claim")); st = sum(r.get("steals", 0) for r in R)
    turns = [r["num_turns"] for r in R if r.get("num_turns") is not None]; calls = [r["tool_calls"] for r in R if r.get("tool_calls") is not None]; wall = [r["wall_s"] for r in R if r.get("wall_s") is not None]
    tok = [sum((r.get("usage") or {}).get(x) or 0 for x in ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")) for r in R if r.get("usage")]
    outt = [(r.get("usage") or {}).get("output_tokens") or 0 for r in R if r.get("usage")]; cost = sum(r.get("cost_usd") or 0 for r in R)
    print("%s: n=%d success=%d (%.1f%%, CP95 lower %.3f) false_claims=%d steals=%d (tasks with a steal=%d) timeouts=%d errors=%d" % (name, n, k, 100 * k / max(n, 1), cp_lower(k, n), fc, st, sum(1 for r in R if r.get("steals")), sum(1 for r in R if r.get("timeout")), sum(1 for r in R if r.get("harness_error") or r.get("is_error"))))
    if turns: print("   turns median %.1f p95 %s | tool calls median %.1f p95 %s | wall s median %.1f p95 %s | total tokens median %d | output tokens median %d | cost sum $%.2f" % (statistics.median(turns), pct(turns, .95), statistics.median(calls), pct(calls, .95), statistics.median(wall), pct(wall, .95), statistics.median(tok), statistics.median(outt), cost))
    print("   models:", sorted({m for r in R for m in (r.get("models") or [])}))
    for app in sorted({r["app"] for r in R}):
        s = [r for r in R if r["app"] == app]; print("   %-8s n=%2d success=%2d false_claims=%d steals=%d" % (app, len(s), sum(1 for r in s if r.get("success")), sum(1 for r in s if r.get("false_claim")), sum(r.get("steals", 0) for r in s)))
    for r in R:
        if not r.get("success"): print("   FAIL", r["id"], "verdict", r.get("verdict"), "oracle_ok", r.get("oracle_ok"), "false_claim", r.get("false_claim"), "detail", str(r.get("detail"))[:60], str(r.get("harness_error") or "")[:80])
for p in sys.argv[1:]: summ(p.split("_")[-1].split(".")[0], load(p))
