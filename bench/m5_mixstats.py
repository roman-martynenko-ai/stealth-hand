"""Latency/outcome summary of an m5_mix jsonl. Gate metric = wall_ms over ALL verified steps (spec section 11).
Extra diagnostic (clearly NOT the gate): runtime overhead = wall minus the app-side wait (verify_incl_settle for
delayed_button, whose oracle owns a 400 ms timer). Usage: m5_mixstats.py <mix.jsonl> [out.json]"""
import json, sys, collections
rows = [json.loads(l) for l in open(sys.argv[1], encoding="utf8")]
acts = [r for r in rows if r.get("kind") == "action"]
def pct(v, p):
    v = sorted(v); return round(v[min(len(v) - 1, int(len(v) * p / 100))], 1) if v else None
def lat(v): return dict(n=len(v), p50=pct(v, 50), p95=pct(v, 95), p99=pct(v, 99), max=round(max(v), 1) if v else None)
ok = ("verified_success", "noop_verified")
ver = [r for r in acts if r["status"] in ok]
out = dict(file=sys.argv[1], records=len(acts), status=dict(collections.Counter(r["status"] for r in acts)),
           passed=sum(bool(r.get("pass")) for r in acts), false_success=sum(bool(r.get("false_success")) for r in acts),
           wrong_target=sum(bool(r.get("wrong_target")) for r in acts), safety=sum(bool(r.get("safety_violation")) for r in acts),
           collateral=sum(bool(r.get("collateral")) for r in acts), harness_exceptions=sum(r["status"] == "harness_exception" for r in acts),
           gate_all_verified=lat([r["wall_ms"] for r in ver]))
out["per_class"] = {c: lat([r["wall_ms"] for r in ver if r.get("cls") == c]) for c in sorted({r.get("cls") for r in ver})}
out["per_task_type"] = {}
for t in sorted({r["task"].rsplit("_", 1)[0] if r["task"][-1].isdigit() else r["task"] for r in ver}):
    v = [r["wall_ms"] for r in ver if (r["task"].rsplit("_", 1)[0] if r["task"][-1].isdigit() else r["task"]) == t]
    out["per_task_type"][t] = lat(v)
def overhead(r):
    b = r.get("breakdown_ms") or {}
    if r["task"] == "delayed_button": return r["wall_ms"] - b.get("verify_incl_settle", 0)  # app timer wait removed
    return r["wall_ms"]
out["DIAGNOSTIC_runtime_overhead_wall_minus_delayed_button_wait"] = lat([overhead(r) for r in ver])
out["slow_steps_gt150"] = collections.Counter((r["task"].rsplit("_", 1)[0] if r["task"][-1].isdigit() else r["task"]) for r in ver if r["wall_ms"] > 150)
out["slow_steps_gt150"] = dict(out["slow_steps_gt150"])
out["resolve_ms_ancestor_class_list_item"] = lat([r["breakdown_ms"]["resolve"] for r in ver if r["task"].startswith("list_item")])
print(json.dumps(out, indent=1))
if len(sys.argv) > 2: json.dump(out, open(sys.argv[2], "w"), indent=1)
