import json, sys, collections
def cp_upper(k, n, a=0.05):
    from math import comb
    lo, hi = 0.0, 1.0
    for _ in range(60):
        m = (lo + hi) / 2
        cdf = sum(comb(n, i) * m**i * (1 - m)**(n - i) for i in range(k + 1))
        if cdf > a / 2: lo = m
        else: hi = m
    return hi
rows = [json.loads(l) for l in open(sys.argv[1], encoding="utf8") if l.strip()]
rows = [r for r in rows if r.get("kind") == "action"]
S = collections.Counter((r["toolkit"], r["cond"], r["class"]) for r in rows)
n = len(rows); fs = sum(r["class"] == "false_success" for r in rows); wt = sum(r["class"] == "wrong_target" for r in rows)
viol = sum(r["fg_violation"] for r in rows); foreign = sum(r["fg_foreign_changes"] for r in rows); cur = sum(r["cursor_moved"] for r in rows)
sup = [r for r in rows if r["class"] == "supported"]
ops = collections.defaultdict(lambda: collections.Counter())
for r in rows: ops[(r["task"], r["toolkit"], r["cond"])][r["class"]] += 1
summ = dict(n=n, false_success=fs, wrong_target=wt, fg_violations=viol, foreign_fg_changes=foreign, cursor_moved=cur, cursor_by_runtime=sum(r.get('cursor_moved_by')=='runtime' for r in rows), cursor_by_user=sum(r.get('cursor_moved_by')=='user' for r in rows), input_during_step=sum(bool(r.get('input_during_step')) for r in rows), anchor_not_foreground_informational=sum(not r.get("anchor_fg", True) for r in rows),
            cp95_upper_false_success=cp_upper(fs, n), cp95_upper_wrong_target=cp_upper(wt, n), cp95_upper_fg=cp_upper(viol, n),
            classes={f"{a}|{b}|{c}": v for (a, b, c), v in sorted(S.items())},
            matrix={f"{t}|{tk}|{c}": dict(v) for (t, tk, c), v in sorted(ops.items())})
open(sys.argv[1] + ".summary.json", "w").write(json.dumps(summ, indent=1))
print({k: summ[k] for k in ("n", "false_success", "wrong_target", "fg_violations", "foreign_fg_changes", "cursor_moved", "cursor_by_runtime", "cursor_by_user", "input_during_step", "anchor_not_foreground_informational")})
bad = [r for r in rows if r["fg_violation"] or r["class"] in ("false_success", "wrong_target", "failed_with_effect")]
for r in bad[:12]: print(r["toolkit"], r["cond"], r["task"], r["class"], r["status"], r["reason"], "viol", r["fg_violation"])
by = collections.Counter((r["toolkit"], r["cond"], r["class"]) for r in rows)
print("; ".join(f"{a[:2]}/{b[:3]}/{c[:6]}={v}" for (a, b, c), v in sorted(by.items())))
