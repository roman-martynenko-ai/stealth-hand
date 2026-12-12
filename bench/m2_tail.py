"""Tail attribution (review item C): per-phase timings for every sample above p90 in the verified-action
(set_value + value_equals) and notify_select (list select + status-line expect, name selector) series.
Phases (ms, from the step timings): pre (policy/lease), resolve, act, verify (incl. stab = stability wait inside it),
other = step total - sum; ipc = client wall - total.  Dominant phase = largest of those per sample, then counted.
Usage: python bench/m2_tail.py --out reports/raw/m2_tail.jsonl [--n 500]"""
import argparse, json, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B
from cuaclient import Daemon, prog
import os as _os_fg; _os_fg.environ.setdefault("CUA_ALLOW_FOREGROUND", "1")  # dev#26: this harness uses the protocol default (foreground) delivery; owner opt-in is explicit
import m1_bench as M
now = time.perf_counter

def phases(st, wall_ms):
    t = st["timings"]; g = lambda k: t.get(k, 0) / 1000.0
    p = dict(pre=g("pre_us"), resolve=g("resolve_us"), act=g("act_us"), verify_poll=max(0.0, g("verify_us") - g("stab_us")), stab=g("stab_us"))
    tot = g("total_us"); p["other"] = max(0.0, tot - sum(p.values())); p["ipc"] = max(0.0, wall_ms - tot)
    p["polls"] = t.get("verify_polls", 0); p["total"] = tot; p["wall"] = wall_ms
    return p

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--out", required=True); ap.add_argument("--n", type=int, default=500); a = ap.parse_args()
    out = open(a.out, "a", encoding="utf8"); d = Daemon("m2tail", fault=False)
    fx = B.Fixture(920, "tail")
    try:
        d.allow(fx.pid)
        win = [w for w in d.windows() if w.get("pid") == fx.pid][0]; win = win.get("window") or win.get("id")
        man = fx.man; tb = man["textbox"]; lst = man["list"]; N = a.n
        d.observe(win)
        def series(name, mk):
            rows = []
            for i in range(N):
                t = now(); rr = d.run(prog(win, [mk(i)])); w = (now() - t) * 1000
                st = rr["steps"][0]; p = phases(st, w); p["status"] = rr["status"]; rows.append(p)
            walls = sorted(r["wall"] for r in rows); p90 = walls[int(.9 * len(walls))]
            keys = ["pre", "resolve", "act", "verify_poll", "stab", "other", "ipc"]
            tail = [r for r in rows if r["wall"] > p90]
            dom = {}
            for r in tail:
                k = max(keys, key=lambda k: r[k]); dom[k] = dom.get(k, 0) + 1
            def med(rs, k): s = sorted(x[k] for x in rs); return round(s[len(s) // 2], 2) if s else None
            body = [r for r in rows if r["wall"] <= p90]
            rec = dict(kind="tail", series=name, n=len(rows), p50=round(walls[len(walls) // 2], 2), p90=round(p90, 2), p99=round(walls[int(.99 * len(walls))], 2), max=round(walls[-1], 2),
                       tail_n=len(tail), dominant_phase_counts=dom, tail_median_ms={k: med(tail, k) for k in keys}, body_median_ms={k: med(body, k) for k in keys},
                       not_ok=sum(1 for r in rows if r["status"] != "verified_success"))
            out.write(json.dumps(rec) + "\n"); out.write(json.dumps(dict(kind="tail_samples", series=name, samples=tail)) + "\n"); out.flush(); print(rec, flush=True)
        series("verified_semantic_action", lambda i: M.step("s", "set_value", M.sel_id(tb["id"], "Edit"), value=f"t{i}", expect={"value_equals": f"t{i}"}, deadline_ms=3000))
        items = lst["items"]
        series("notify_select", lambda i: M.step("a", "select", M.sel_name(items[i % len(items)], "ListItem", {"automation_id": lst["id"]}), expect=M.ex_status("ev=list;" + items[i % len(items)]), deadline_ms=3000))
    finally:
        fx.close(); d.close() if hasattr(d, "close") else None

if __name__ == "__main__":
    main()
