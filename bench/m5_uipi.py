"""UIPI fault cases (review item 5): runtime and fixture at different integrity levels, from a High dev session.
  A: runtime Medium  -> fixture High   (UIPI must stop it: status blocked, oracle shows NO action)
  B: runtime High    -> fixture Medium (allowed; control: must succeed)
  C: runtime Medium  -> fixture Medium (control)
Per case: windows(), observe, invoke button, set_value on textbox. Oracle = the fixture's own events.jsonl.
Usage: python bench/m5_uipi.py --out reports/raw/m5_uipi.jsonl"""
import argparse, json, sys, time, types, subprocess
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B, cuaclient as C, m1_bench as M, medium
import os as _os_fg; _os_fg.environ.setdefault("CUA_ALLOW_FOREGROUND", "1")  # dev#26: this harness uses the protocol default (foreground) delivery; owner opt-in is explicit
from cuaclient import prog

def popen_at(level):
    def P(args, **kw):
        return medium.MediumProc(args) if level == "medium" else subprocess.Popen(args, **kw)
    return P
def run_case(case, rt, fx, out):
    real = subprocess.Popen
    B.subprocess = types.SimpleNamespace(Popen=popen_at(fx), **{k: getattr(subprocess, k) for k in ("DEVNULL", "PIPE")})
    f = B.Fixture(700 + len(case), "uipi")
    B.subprocess = subprocess
    C.subprocess = types.SimpleNamespace(Popen=popen_at(rt), DEVNULL=subprocess.DEVNULL, PIPE=subprocess.PIPE)
    try:
        d = C.Daemon("m5uipi" + case, fault=False)
    finally:
        C.subprocess = subprocess
    try:
        d.allow(f.pid)
        wins = [w for w in d.windows() if w.get("pid") == f.pid]
        rec = dict(kind="case", case=case, runtime=rt, fixture=fx, fixture_pid=f.pid, windows_seen=len(wins), il_fixture=medium.integrity_of(f.pid), il_daemon=medium.integrity_of(d.p.pid), il_client=medium.integrity_of(__import__("os").getpid()))
        if wins:
            win = wins[0].get("window") or wins[0].get("id")
            rec["observe"] = (lambda r: dict(status=r.get("status"), n=len((r.get("data") or {}).get("nodes", []) or []), reason=r.get("reason")))(d.observe(win))
            man = f.man; ev0 = len(f.events())
            for name, st in (("invoke", M.step("a", "invoke", M.sel_id(man["buttons"][0]["id"], "Button"), expect={"exists": {"automation_id": man["status_id"], "name": man["buttons"][0]["label"]}}, deadline_ms=2500)),
                             ("set_value", M.step("a", "set_value", M.sel_id(man["textbox"]["id"], "Edit"), value="uipi-test", deadline_ms=2500)),
                             ("type_physical", M.step("a", "type", M.sel_id(man["textbox"]["id"], "Edit"), value="uipi-phys", expect={"value_equals": "uipi-phys"}, deadline_ms=1500))):
                r = d.run(prog(win, [st])); s = (r.get("steps") or [{}])[0]
                rec[name] = dict(status=r.get("status"), step_status=s.get("status"), reason=s.get("reason") or r.get("reason"), error=str(s.get("error") or "")[:120])
            ev = f.events()[ev0:]
            rec["oracle_new_events"] = [e["event"] for e in ev if e["event"] not in ("start",)]
            rec["physical_text_landed"] = f.state().get("values", {}).get("text") == "uipi-phys"
            rec["oracle_acted"] = any(e["event"] in ("click", "set_value", "text", "type") for e in ev)
        out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush(); print(json.dumps(rec, ensure_ascii=False)[:600], flush=True)
    finally:
        try: d.close()
        except Exception: pass
        f.close()
ap = argparse.ArgumentParser(); ap.add_argument("--out", required=True); a = ap.parse_args()
with open(a.out, "a", encoding="utf8") as o:
    for case, rt, fx in (("A", "medium", "high"), ("B", "high", "medium"), ("C", "medium", "medium")):
        run_case(case, rt, fx, o)
