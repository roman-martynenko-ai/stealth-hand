"""Summarise a m2_paired jsonl: per backend status counts, oracle ok, false success, latency p50/p95 (ms)."""
import json, sys, collections
rows = [json.loads(l) for l in open(sys.argv[1]) if '"workflow"' in l]
def pct(v, p):
    v = sorted(v); i = (len(v) - 1) * p / 100; f = int(i); c = min(f + 1, len(v) - 1); return v[f] + (v[c] - v[f]) * (i - f)
by = collections.defaultdict(list)
for r in rows: by[r["backend"]].append(r)
for b, rs in by.items():
    st = collections.Counter(r["status"] for r in rs)
    tot = [r["total_ms"] for r in rs if r.get("total_ms") is not None]
    print(b, "n", len(rs), dict(st), "correct", sum(bool(r.get("correct") or r.get("correct_refusal")) for r in rs), "oracle_ok", sum(bool(r.get("oracle_ok")) for r in rs),
          "false_success", sum(bool(r.get("false_success")) for r in rs), "p50/p95 %.0f/%.0f" % (pct(tot, 50), pct(tot, 95)))
    bad = collections.Counter((r["workflow"].rsplit("_", 1)[0], r["status"]) for r in rs if r["status"] not in ("ok",))
    print("   non-ok:", dict(bad))
