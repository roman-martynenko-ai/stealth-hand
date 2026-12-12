"""M2 live check of drag + branch + foreach on the WinForms fixture. Oracle = fixture state.json/events.jsonl.
Usage: python bench/m2_drag.py --out reports/raw/m2_drag.jsonl [--seeds 801,802,803,804,805]"""
import argparse, json, sys, time, ctypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B
from cuaclient import Daemon, prog
import os as _os_fg; _os_fg.environ.setdefault("CUA_ALLOW_FOREGROUND", "1")  # dev#26: this harness uses the protocol default (foreground) delivery; owner opt-in is explicit
import m1_bench as M
user32 = ctypes.windll.user32

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--out", required=True); ap.add_argument("--seeds", default="801,802,803,804,805"); a = ap.parse_args()
    d = Daemon("m2drag", fault=False); out = open(a.out, "w", encoding="utf8"); rows = []
    def rec(**k): rows.append(k); out.write(json.dumps(k) + "\n"); out.flush(); print(k, flush=True)
    for seed in [int(x) for x in a.seeds.split(",")]:
        fx = B.Fixture(seed, "drag")
        try:
            d.allow(fx.pid)
            win = [w for w in d.windows() if w.get("pid") == fx.pid][0]; win = win.get("window") or win.get("id")
            dg = fx.man["drag"]; tb = fx.man["textbox"]
            src = M.sel_name(dg["src"]["label"], "Text"); dst = M.sel_name(dg["dst"]["label"], "Text")
            srcid = M.sel_id("drag_src", "Text"); dstid = M.sel_id("drag_dst", "Text")
            def focus():
                M.focus_fixture(fx)
            # 1 positive drag (by id and by name), verified by status line + oracle
            for mode, s_, d_ in (("id", srcid, dstid), ("name", src, dst)):
                focus(); ev0 = len(fx.events())
                r = d.run(prog(win, [M.step("d", "drag", s_, to=d_, expect=M.ex_status("ev=drag_drop;drag_dst"), deadline_ms=4000)]))
                time.sleep(0.3); st = fx.state(); ok = st.get("values", {}).get("drag") == "dst"
                rec(kind="drag_positive", seed=seed, mode=mode, status=r["status"], oracle_ok=ok, false_success=bool(r["status"] == "verified_success" and not ok))
            # 2 negative: wrong destination (victim button) => fixture sees drag_miss; runtime must NOT claim success
            focus()
            vic = M.sel_id("victim_btn", "Button"); kv0 = fx.state().get("values", {}).get("drag")
            fx_ev = len(fx.events())
            r = d.run(prog(win, [M.step("d", "drag", srcid, to=vic, expect=M.ex_status("ev=drag_drop;drag_dst"), deadline_ms=4000)]))
            time.sleep(0.3); st = fx.state(); dropped = st.get("last_event") == "drag_drop" and len(fx.events()) > fx_ev
            rec(kind="drag_wrong_dest", seed=seed, status=r["status"], oracle_event=st.get("last_event"), false_success=bool(r["status"] == "verified_success"), wrong_drop=dropped)
            # 3 none/ambiguous destination => refused with no input event
            fx_ev = len(fx.events())
            r = d.run(prog(win, [M.step("d", "drag", srcid, to=M.sel_id("no_such_id", "Text"), deadline_ms=3000)]))
            rec(kind="drag_no_dest", seed=seed, status=r["status"], reason=r.get("reason"), events_added=len(fx.events()) - fx_ev, false_success=bool(r["status"] in ("verified_success", "noop_verified")))
            # 4 foreach items, one guarded program: set_value text {item}, verified each pass
            items = ["it1", "it2", "it3"]
            body = [M.step("sv", "set_value", M.sel_id(tb["id"], "Edit"), value="{item}", expect={"value_equals": "{item}"})]
            fe = M.step("fe", "foreach", flow={"body": body, "items": items})
            r = d.run(prog(win, [fe])); time.sleep(0.2); st = fx.state()
            rec(kind="foreach", seed=seed, status=r["status"], steps=len(r["steps"]), oracle_ok=st.get("values", {}).get("text") == "it3", false_success=bool(r["status"] == "verified_success" and st.get("values", {}).get("text") != "it3"))
            # 5 branch on a locally verifiable predicate (text value) taking then/else
            for want, branch in (("it3", "then"), ("zzz", "else")):
                br = M.step("br", "branch", M.sel_id(tb["id"], "Edit"), predicate={"value_equals": want},
                            flow={"then": [M.step("t", "set_value", M.sel_id(tb["id"], "Edit"), value="THEN", expect={"value_equals": "THEN"})],
                                  "else": [M.step("e", "set_value", M.sel_id(tb["id"], "Edit"), value="ELSE", expect={"value_equals": "ELSE"})]})
                r = d.run(prog(win, [br])); time.sleep(0.2); st = fx.state()
                exp = "THEN" if branch == "then" else "ELSE"
                rec(kind="branch", seed=seed, branch=branch, status=r["status"], oracle_ok=st.get("values", {}).get("text") == exp)
                # restore the text so the else test sees the intended value
                if branch == "then": d.run(prog(win, [M.step("r", "set_value", M.sel_id(tb["id"], "Edit"), value="it3")]))
        finally:
            d.call({"cmd": "policy_revoke", "pid": fx.pid}); fx.close()
    d.close()
    bad = [r for r in rows if r.get("false_success") or r.get("wrong_drop") or (r["kind"] in ("drag_positive", "foreach", "branch") and not r.get("oracle_ok"))]
    summ = dict(total=len(rows), failures=len(bad), by_kind={k: sum(1 for r in rows if r["kind"] == k) for k in sorted({r["kind"] for r in rows})})
    json.dump(summ, open(a.out + ".summary.json", "w")); print(summ)

if __name__ == "__main__": main()
