"""Summary of R25: python bench/r25_sum.py [reports/raw/r25/results.jsonl]  -> set B (headline) then set A, per arm; CP95 = Clopper-Pearson 95 % two-sided; per-app and per-task matrix."""
import json, statistics, sys
from math import comb
def cp(k, n, a=0.05):
    def lower(k, n):
        if k == 0: return 0.0
        lo, hi = 0.0, 1.0
        for _ in range(60):
            m = (lo + hi) / 2
            if sum(comb(n, i) * m ** i * (1 - m) ** (n - i) for i in range(k, n + 1)) < a / 2: lo = m
            else: hi = m
        return lo
    return (lower(k, n), 1 - lower(n - k, n) if n else 1.0) if n else (0.0, 1.0)
def med(v): return statistics.median(v) if v else float("nan")
def tok(r): return sum((r.get("usage") or {}).get(x) or 0 for x in ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"))
def main(p):
    R = [json.loads(l) for l in open(p, encoding="utf8") if l.strip()]; arms = [a for a in ("ours", "cua", "ocu", "winmcp") if any(r["arm"] == a for r in R)]
    for st, title in (("C", "SET C (FRESH, frozen 12.12, unseen by devs) - HEADLINE"), ("B", "SET B (NEW, frozen before any run) - HEADLINE"), ("A", "SET A (the 30 R4 tasks; ours was tuned against them)")):
        S = [r for r in R if r["set"] == st]
        if not S: continue
        print("=" * 100); print(title); print("%-7s %3s %-26s %-17s %5s %9s %6s %6s %8s %8s %9s %7s %4s %4s" % ("arm", "n", "success (CP95)", "false claims", "steal", "tasks-w/", "calls", "wall", "wall sum", "tokens", "cost $", "toolerr", "err", "t/o"))
        for a in arms:
            X = [r for r in S if r["arm"] == a]; n = len(X); k = sum(1 for r in X if r.get("success")); lo, hi = cp(k, n); fc = sum(1 for r in X if r.get("false_claim"))
            print("%-7s %3d %2d (%5.1f%%) [%.2f-%.2f]  %2d (%4.1f%%)  %5d %9d %6.1f %6.1f %7.0fs %8d %9.2f %7d %4d %4d" % (a, n, k, 100 * k / max(n, 1), lo, hi, fc, 100 * fc / max(n, 1), sum(r.get("steals") or 0 for r in X), sum(1 for r in X if r.get("steals")),
                  med([r["tool_calls"] for r in X if r.get("tool_calls") is not None]), med([r["wall_s"] for r in X if r.get("wall_s") is not None]), sum(r.get("wall_s") or 0 for r in X), med([tok(r) for r in X if r.get("usage")]),
                  sum(r.get("cost_usd") or 0 for r in X), sum(r.get("tool_errors") or 0 for r in X), sum(1 for r in X if r.get("harness_error") or r.get("is_error")), sum(1 for r in X if r.get("timeout"))))
        print("  foreground marker (owner 11.12: allowed when needed, must be marked): fg-marked tasks / steal tasks WITHOUT a marker (undeclared = defect)")
        for a in arms:
            X = [r for r in S if r["arm"] == a]; fgm = [r for r in X if r.get("used_foreground")]; und = [r for r in X if r.get("steals") and not r.get("used_foreground")]
            print("   %-7s fg-marked %2d (ok %2d) | undeclared steal tasks %2d (%d steals)%s" % (a, len(fgm), sum(1 for r in fgm if r.get("success")), len(und), sum(r.get("steals") or 0 for r in und), "" if a == "ours" else "  [no marker protocol: every steal is undeclared]"))
        print("  per app (success/n, false claims):")
        for app in sorted({r["app"] for r in S}):
            print("   %-8s " % app + "  ".join("%s %d/%d fc%d" % (a, sum(1 for r in S if r["arm"] == a and r["app"] == app and r.get("success")), sum(1 for r in S if r["arm"] == a and r["app"] == app), sum(1 for r in S if r["arm"] == a and r["app"] == app and r.get("false_claim"))) for a in arms))
        ids = sorted({r["id"] for r in S}); print("  per task (. pass, X fail, F false claim, - missing):")
        for i in ids:
            row = {r["arm"]: r for r in S if r["id"] == i}; print("   %-9s " % i + " ".join("%s:%s" % (a, "-" if a not in row else "." if row[a].get("success") else "F" if row[a].get("false_claim") else "X") for a in arms))
    print("models:", sorted({m for r in R for m in (r.get("models") or [])}), "| runs", len(R))
if __name__ == "__main__": main(sys.argv[1] if len(sys.argv) > 1 else (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\reports\raw\r25\results.jsonl"))
