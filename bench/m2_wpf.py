"""M2 second toolkit: the same runtime against the WPF fixture (native UIA providers), independent oracle = state.json.
Usage: python bench/m2_wpf.py --seeds 501-510 --out reports/raw/m2_wpf.jsonl"""
import argparse, json, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()  # fg monitor + no-activate launches in every run (dev#10)
import baseline as B
from cuaclient import Daemon, prog
import m1_bench as M
now = time.perf_counter
B.FIXTURE = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\FixtureWpf.exe")
# dev#10: same no-foreground policy as m5_mix (WMI SW_SHOWNOACTIVATE launch in B.Fixture; never take the foreground)
M.focus_fixture = lambda fx, tries=6: True
DELIVERY = "background"

def tasks(man, mode):
    b = man["buttons"]; tb = man["textbox"]; ck = man["checkboxes"]; cmb = man["combo"]; lst = man["list"]; sl = man["slider"]
    S = (lambda d, role: M.sel_id(d["id"], role)) if mode == "id" else (lambda d, role: M.sel_name(d["label"], role))
    T = []
    T.append(("invoke", "button", [M.step("a", "invoke", S(b[2], "Button"), expect=M.ex_status("ev=click;" + b[2]["label"]))], {}, {b[2]["id"]: 1}))
    T.append(("set_value", "text", [M.step("a", "set_value", S(tb, "Edit"), value="wpf text")], {"text": "wpf text"}, {}))
    T.append(("ensure_toggle", "check", [M.step("a", "ensure_toggle", S(ck[0], "CheckBox"), state=True)], {"check:" + ck[0]["id"]: "true"}, {}))
    it = lst["items"][3]
    T.append(("select", "list_item", [M.step("a", "select", M.sel_name(it, "ListItem", {"automation_id": lst["id"]}), expect=M.ex_status("ev=list;" + it), deadline_ms=3000)], {"list": it}, {}))
    ci = cmb["items"][2]
    T.append(("select", "combo_item", [M.step("a", "select", S(cmb, "ComboBox"), item=ci, expect=M.ex_status("ev=combo;" + ci), deadline_ms=3000)], {"combo": ci}, {}))
    T.append(("set_value", "slider", [M.step("a", "set_value", S(sl, "Slider"), value="63")], {"slider": "63"}, {}))
    return T

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--seeds", default="501-510"); ap.add_argument("--out", required=True); ap.add_argument("--selector", default="id")
    a = ap.parse_args(); lo, hi = (int(x) for x in a.seeds.split("-"))
    d = Daemon("m2wpf", fault=False); out = open(a.out, "w", encoding="utf8")
    for seed in range(lo, hi + 1):
        fx = B.Fixture(seed, "wpf")
        try:
            time.sleep(2.5)  # startup self-activation settles (launch is not a runtime action)
            d.allow(fx.pid); ws = [w for w in d.windows() if w["pid"] == fx.pid]; win = ws[0]["id"]
            for cls, name, steps, exp_v, exp_c in tasks(fx.man, a.selector):
                st0 = fx.state()
                ev = dict(st0.get("values", {})); ev.update(exp_v); ec = dict(st0.get("clicks", {}))
                for k, n in exp_c.items(): ec[k] = ec.get(k, 0) + n
                t = now(); r = d.run(prog(win, steps, delivery=DELIVERY)); wall = (now() - t) * 1000
                ok, st = M.oracle(fx, ev, ec)
                claimed = r["status"] in M.SUCCESS
                rec = dict(kind="action", toolkit="wpf", seed=seed, cls=cls, task=name, selector=a.selector, status=r["status"], reason=r.get("reason"), wall_ms=round(wall, 1),
                           oracle_ok=ok, false_success=bool(claimed and not ok), **{"pass": bool(claimed and ok)})
                out.write(json.dumps(rec) + "\n"); out.flush()
        finally:
            fx.close()
    d.close()

if __name__ == "__main__": main()
