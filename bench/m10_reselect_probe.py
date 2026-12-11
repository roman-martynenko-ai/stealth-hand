"""dev#10: diagnose W-wpf-009/010 on DEV seeds: select the same list/combo item twice (event expectation on the 2nd = holdout sequence 003->009, 004->010)."""
import json, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
import baseline as B
from cuaclient import Daemon, prog
import m1_bench as M
TK = sys.argv[2] if len(sys.argv) > 2 else "wpf"
if TK == "wpf":
    B.FIXTURE = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\FixtureWpf.exe")
d = Daemon("m10rs", fault=False); out = open(sys.argv[1], "w", encoding="utf8")
for seed in (501, 502, 503):
    fx = B.Fixture(seed, "rs"); time.sleep(2.5)
    try:
        d.allow(fx.pid); win = M.allowed_windows(d, fx.pid)[0]["id"]; m = fx.man
        it = m["list"]["items"][3]; ci = m["combo"]["items"][2]
        for rep, expect_event in (("first", True), ("second_same_item", True), ("second_same_item_no_event_expect", False)):
            for kind in ("list", "combo"):
                if kind == "list":
                    st = dict(id="a", op="select", target=dict(role="ListItem", name=it, ancestor={"automation_id": m["list"]["id"]}), deadline_ms=3000)
                    if expect_event: st["expect"] = M.ex_status("ev=list;" + it)
                else:
                    st = dict(id="a", op="select", target=dict(role="ComboBox", name=m["combo"]["label"]), item=ci, deadline_ms=3000)
                    if expect_event: st["expect"] = M.ex_status("ev=combo;" + ci)
                t_=time.time(); r = d.run(prog(win, [st], delivery="background")); wall_ms = round((time.time()-t_)*1000); s = fx.state()
                rec = dict(wall_ms=wall_ms, seed=seed, rep=rep, kind=kind, status=r["status"], reason=(r.get("steps") or [{}])[0].get("reason"), act_us=(r.get("steps") or [{}])[0].get("act_us"), selected=s.get("control_state"), last_event=s.get("last_event"))
                out.write(json.dumps(rec) + "\n"); print(rec, flush=True)
    finally:
        try: d.call({"cmd": "policy_revoke", "pid": fx.pid})
        except Exception: pass
        fx.close()
