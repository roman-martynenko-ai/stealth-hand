"""M2 paired comparison: Stealth Hand vs cua-driver (CLI) on the SAME workflows (bench/baseline.py build_workflows),
same seeds, interleaved per workflow, same oracle (fixture state.json/events.jsonl).
Usage: python bench/m2_paired.py --seeds 11,12,13 --out reports/raw/m2_paired.jsonl"""
import argparse, json, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B
from baseline import Fixture, build_workflows, oracle_check, CuaBackend, run_workflow, now, unix_ms
from cuaclient import Daemon, prog
import os as _os_fg; _os_fg.environ.setdefault("CUA_ALLOW_FOREGROUND", "1")  # dev#26: this harness uses the protocol default (foreground) delivery; owner opt-in is explicit
import m1_bench as M

def to_steps(wf, man):
    """Translate a baseline workflow (label-based, same information the other tools get) into program steps."""
    steps = []; chk = {}
    for i, (op, role, name, arg) in enumerate(wf["steps"]):
        sid = f"s{i}"
        if op == "click" and role == "button":
            tgt = M.sel_name(name, "Button", {"role": "Group", "name": arg} if arg else None)
            if name == man["delayed"]["label"]:
                ex = {"exists": {"automation_id": "dly_status", "name": "done"}}  # the delayed label flips to "done" (400 ms app timer)
            else:
                ex = M.ex_status("ev=" + ("dupclick;" + arg if arg else "click;" + name))
            steps.append(M.step(sid, "invoke", tgt, expect=ex, guard={"unique": True, "enabled": True}, deadline_ms=3000))
        elif op == "click" and role == "check":
            chk[name] = not chk.get(name, False); steps.append(M.step(sid, "ensure_toggle", M.sel_name(name, "CheckBox"), state=chk[name]))
        elif op == "click" and role == "radio":
            steps.append(M.step(sid, "select", M.sel_name(name, "RadioButton")))
        elif op == "click" and role == "listitem":
            steps.append(M.step(sid, "select", M.sel_name(name, "ListItem")))
        elif op == "click" and role == "edit":
            if i + 1 < len(wf["steps"]) and wf["steps"][i + 1][0] == "type":
                continue  # the type step focuses its own target and verifies value_equals; a bare focus has no checkable postcondition
            steps.append(M.step(sid, "focus", M.sel_name(name, "Edit")))
        elif op == "type":
            steps.append(M.step(sid, "type", M.sel_name(man["textbox"]["label"], "Edit"), value=arg, expect={"value_equals": arg}, deadline_ms=3000))
        elif op == "set" and role == "edit":
            steps.append(M.step(sid, "set_value", M.sel_name(name, "Edit"), value=arg))
        elif op == "set" and role == "slider":
            steps.append(M.step(sid, "set_value", M.sel_name(name, "Slider"), value=arg))
        elif op == "set" and role == "combo":
            steps.append(M.step(sid, "select", M.sel_name(name, "ComboBox"), item=arg, expect=M.ex_status("ev=combo;" + arg), deadline_ms=3000))
        else:
            raise ValueError((op, role))
    return steps

def run_runtime(d, fx, wf):
    rec = dict(workflow=wf["name"], backend="cua_runtime", seed=fx.seed, steps=[], status="ok", reason=None)
    d.allow(fx.pid); win = [w for w in d.windows() if w["pid"] == fx.pid][0]["id"]
    st0 = fx.state(); ev0 = len(fx.events())
    if wf["name"] in ("list_select_3", "list_select_6", "combo_select_2", "combo_select_4", "radio_1", "radio_2") or wf["name"] == "type_text_keys":
        M.focus_fixture(fx)
    t = now(); rec["start_unix_ms"] = unix_ms()
    r = d.run(prog(win, to_steps(wf, fx.man)))
    claimed_ok = r["status"] in M.SUCCESS
    refused_ok = wf["mode"] == "noop" and not claimed_ok  # correct refusal of a disabled control is a pass
    rec["status"] = "ok" if claimed_ok else r["status"]; rec["reason"] = r.get("reason")
    ok, lag, st, why = oracle_check(fx, wf, st0)
    rec.update(oracle_ok=ok, oracle_wait_ms=lag, claimed_ok=claimed_ok, false_success=bool(claimed_ok and not ok), total_ms=(now() - t) * 1000,
               runtime_status=r["status"], runtime_total_ms=r["total_us"] / 1000, new_events=len(fx.events()) - ev0)
    rec["correct"] = bool(ok and (claimed_ok or refused_ok)); rec["correct_refusal"] = bool(ok and refused_ok)
    if refused_ok and ok: rec["status"] = "ok_refused"
    elif not ok and rec["status"] == "ok": rec["status"] = "oracle_fail"
    if not ok: rec["oracle_diff"] = why if isinstance(why, dict) else {"reason": why}
    return rec

PERSIST = {}

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--seeds", default="11,12,13"); ap.add_argument("--out", required=True)
    a = ap.parse_args()
    d = Daemon("m2paired", fault=False)
    out = open(a.out, "w", encoding="utf8")
    out.write(json.dumps(dict(kind="meta", start_unix_ms=unix_ms(), host_cpu_pct_start=B.host_cpu(), integrity_sid=B.integrity(), args=vars(a))) + "\n")
    CuaBackend.FG_LIST = False
    for seed in [int(x) for x in a.seeds.split(",")]:
        probe = Fixture(seed, "probe"); wfs = build_workflows(probe.man); probe.close()
        for wf in wfs:
            for bname in ("cua_runtime", "cua_mcp_persistent", "cua_cli"):
                fx = Fixture(seed, bname)
                try:
                    wf2 = [x for x in build_workflows(fx.man) if x["name"] == wf["name"]][0]
                    try:
                        if bname == "cua_runtime": rec = run_runtime(d, fx, wf2)
                        elif bname == "cua_mcp_persistent":
                            # ONE persistent MCP session for the whole run (no per-workflow cold start); warm it first
                            if PERSIST.get("be") is None:
                                PERSIST["be"] = CuaBackend(fx, "mcp"); PERSIST["be"].setup(); PERSIST["be"].observe()
                            be = PERSIST["be"]; be.fx = fx; be.name = "cua_mcp_persistent"; be.setup(); rec = run_workflow(be, fx, wf2)
                        else:
                            be = CuaBackend(fx, "cli"); be.setup(); rec = run_workflow(be, fx, wf2); be.close()
                    except Exception as e:
                        rec = dict(workflow=wf["name"], backend=bname, seed=seed, status="harness_exception", reason=repr(e)[:300], oracle_ok=False, claimed_ok=False, false_success=False)
                finally:
                    fx.close()
                out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush()
                print(f"{bname:12} s{seed} {wf['name']:22} {rec['status']:14} oracle={rec.get('oracle_ok')} total={rec.get('total_ms',0):.0f}ms", flush=True)
    d.close()
    if PERSIST.get('be'): PERSIST['be'].close()

if __name__ == "__main__": main()
