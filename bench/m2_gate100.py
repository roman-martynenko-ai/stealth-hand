"""M2 100-action gate: one program of 100 state-changing, separately verified GUI mutations on the WinForms
fixture. Independent oracle = fixture state.json (final values/clicks) + events.jsonl count (>= 100 saves).
Usage: python bench/m2_gate100.py --selector id|name --repeats 5 --out reports/raw/m2_gate100_id.jsonl"""
import argparse, json, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B
from cuaclient import Daemon, prog
import os as _os_fg; _os_fg.environ.setdefault("CUA_ALLOW_FOREGROUND", "1")  # dev#26: this harness uses the protocol default (foreground) delivery; owner opt-in is explicit
import m1_bench as M
now = time.perf_counter

def build(man, mode, n=100):
    b = man["buttons"]; tb = man["textbox"]; ck = man["checkboxes"]; rd = man["radios"]["items"]; sl = man["slider"]
    def S(d, role):
        return M.sel_id(d["id"], role) if mode == "id" else M.sel_name(d["label"], role)
    steps = []; exp_v = {}; exp_c = {}
    for k in ck: exp_v["check:" + k["id"]] = "false"
    chk = {k["id"]: False for k in ck}
    for i in range(n):
        kind = i % 5
        sid = f"s{i:03d}"
        if kind == 0:
            v = f"val{i}"; steps.append(M.step(sid, "set_value", S(tb, "Edit"), value=v)); exp_v["text"] = v
        elif kind == 1:
            c = ck[(i // 5) % 3]; chk[c["id"]] = not chk[c["id"]]
            steps.append(M.step(sid, "ensure_toggle", S(c, "CheckBox"), state=chk[c["id"]])); exp_v["check:" + c["id"]] = "true" if chk[c["id"]] else "false"
        elif kind == 2:
            r = rd[(i // 5) % 3]; steps.append(M.step(sid, "select", S(r, "RadioButton"))); exp_v["radio"] = r["label"]
        elif kind == 3:
            v = 10 + i % 80; steps.append(M.step(sid, "set_value", S(sl, "Slider"), value=str(v))); exp_v["slider"] = str(v)
        else:
            bt = b[(i // 5) % 6]; steps.append(M.step(sid, "invoke", S(bt, "Button"), expect=M.ex_status("ev=click;" + bt["label"]))); exp_c[bt["id"]] = exp_c.get(bt["id"], 0) + 1
    return steps, exp_v, exp_c

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--selector", default="id"); ap.add_argument("--repeats", type=int, default=5)
    ap.add_argument("--out", required=True); a = ap.parse_args()
    d = Daemon("m2g100", fault=False)
    out = open(a.out, "w", encoding="utf8")
    for rep in range(a.repeats):
        fx = B.Fixture(300 + rep, "g100")
        try:
            d.allow(fx.pid)
            wins = [w for w in d.windows() if w.get("pid") == fx.pid]
            win = wins[0].get("window") or wins[0].get("id")
            steps, exp_v, exp_c = build(fx.man, a.selector)
            ev0 = len(fx.events())
            # 100 SEPARATE one-step programs (each its own resolve + act + independent verify), sequential
            rs = []; per = []; t = now()
            for stp in steps:
                t1 = now(); rr = d.run(prog(win, [stp])); per.append((now() - t1) * 1000); rs.append(rr)
            wall = (now() - t) * 1000
            time.sleep(0.3); st = fx.state(); evn = len(fx.events()) - ev0
            vals_ok = st.get("values") == exp_v and st.get("clicks") == exp_c
            sts = [x["status"] for x in rs]
            per.sort()
            rec = dict(kind="gate100", rep=rep, selector=a.selector, n_actions=len(steps), statuses={s: sts.count(s) for s in set(sts)}, wall_ms=round(wall, 1),
                       actions_per_s=round(100 / (wall / 1000), 2), oracle_final_ok=vals_ok, oracle_events=evn,
                       per_action_ms_p50=round(per[49], 1), per_action_ms_p95=round(per[94], 1), per_action_ms_p99=round(per[98], 1))
            out.write(json.dumps(rec) + "\n"); out.flush(); print(rep, rec["statuses"], rec["wall_ms"], rec["actions_per_s"], vals_ok, evn, flush=True)
        finally:
            fx.close()
    d.close()

if __name__ == "__main__": main()
