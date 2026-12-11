"""dev#15 item 3 dev gate: the call forms Claude used in R4 (select with item=own name, invoke on a tab / gallery item) vs plain select, on WordPad
tabs, Paint tabs and Paint shapes. DEV only (seed 15004). Oracle: separate native UIA client (m11_uia_oracle.is_selected). pass = status in
{verified_success, noop_verified} AND oracle True.  python bench/m15_guidance_forms.py reports/raw/m15_guidance_forms.jsonl [n_per_form]"""
import json, os, random, sys
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m14_holdout_v4 as H4, fgguard
fgguard.start()
from cuaclient import Daemon, prog
TAB_VIEW = H4.TABS[0]; SH = H4.SHAPES
N = int(sys.argv[2]) if len(sys.argv) > 2 else 6; rng = random.Random(15004)
def forms(role, name):
    tg = {"role": role, "name": name}
    return {"select": dict(op="select", target=tg), "select_item": dict(op="select", target={"name": name, "role": role}, item=name), "invoke": dict(op="invoke", target=tg)}
T = []
for app, role, pool, oracle, cls in (("wordpad", "TabItem", [TAB_VIEW], "ps_tab", "wp_tab"), ("paint", "TabItem", [TAB_VIEW], "ps_tab", "pt_tab"), ("paint", "ListItem", SH, "ps_item", "pt_shape")):
    for form in ("select", "select_item", "invoke"):
        for i in range(N):
            nm = rng.choice(pool); T.append(dict(id="G15-%s-%s-%02d" % (cls, form, i), app=app, name=cls + "_" + form, cls=cls + "_" + form, kind="success", oracle=oracle, steps=[forms(role, nm)[form]], expect=nm))
d = Daemon("m15g%d" % os.getpid(), fault=False); out = open(sys.argv[1], "w", encoding="utf8"); R = []
try:
    for t in T:
        if fgguard.free_gb() < 4: raise SystemExit("RAM gate")
        r = H4.run_real(d, prog, fgguard, t, None); R.append(r); out.write(json.dumps(r, ensure_ascii=False) + "\n"); out.flush(); print(r["id"], r.get("status"), r.get("reasons"), r.get("pass"), flush=True)
finally:
    d.close(); out.close()
for c in sorted({r["cls"] for r in R}):
    S = [r for r in R if r["cls"] == c]; print(c, "%d/%d" % (sum(1 for r in S if r.get("pass")), len(S)))
print("false_success", sum(1 for r in R if r.get("false_success")), "steals", sum(r.get("steals", 0) for r in R), "fg_changes", sum(r.get("fg_changes", 0) for r in R))
