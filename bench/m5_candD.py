"""M5 item 3 (candidate D, for the record): do UIA SelectionItem.Select, LegacyIAccessible DoDefaultAction/Select and
MSAA accSelect on a stock WinForms ListBox / DropDownList ComboBox item raise SelectedIndexChanged (fixture oracle:
events.jsonl) and land on the right index? Also fg/focus snapshots. Own fixtures only, no physical input.
Usage: python bench/m5_candD.py <out.jsonl> [trials_per_cell]"""
import ctypes, json, random, sys, time
from ctypes import wintypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import comtypes.client as cc
import m5_listprobe as P
import baseline as B

cc.GetModule("UIAutomationCore.dll")
from comtypes.gen import UIAutomationClient as UC
auto = cc.CreateObject("{ff48dba4-60ef-4201-aa87-54103eef594e}", interface=UC.IUIAutomation)
LEGACY = 10018; SELITEM = 10010

def find_item(h, name):
    root = auto.ElementFromHandle(h)
    cond = auto.CreatePropertyCondition(30005, name)  # Name
    return root.FindFirst(UC.TreeScope_Descendants, cond)

def act(cand, h, name, idx):
    el = find_item(h, name)
    if el is None: return "item_not_found"
    if cand == "D_uia_select":
        p = el.GetCurrentPattern(SELITEM).QueryInterface(UC.IUIAutomationSelectionItemPattern); p.Select(); return "ok"
    p = el.GetCurrentPattern(LEGACY).QueryInterface(UC.IUIAutomationLegacyIAccessiblePattern)
    if cand == "D_legacy_default": p.DoDefaultAction(); return "ok"
    if cand == "D_legacy_select": p.Select(2); return "ok"          # SELFLAG_TAKESELECTION
    raise ValueError(cand)

def acc_select(h, idx):
    oleacc = ctypes.windll.oleacc
    import comtypes.automation as ca
    from comtypes.gen import Accessibility as A
    p = ctypes.POINTER(A.IAccessible)()
    hr = oleacc.AccessibleObjectFromWindow(h, 0xFFFFFFFC, ctypes.byref(A.IAccessible._iid_), ctypes.byref(p))
    if hr != 0: return "accobj_hr_%x" % (hr & 0xffffffff)
    p.accSelect(2, idx + 1); return "ok"

def run_one(fx, cand, kind, target, init):
    items = fx.man[kind]["items"]; cls_ = "listbox" if kind == "list" else "combobox"
    h = [c for c in P.children(fx.hwnd) if cls_ in P.cls(c).lower()][0]
    GET, SET = (P.LB_GETCURSEL, P.LB_SETCURSEL) if kind == "list" else (P.CB_GETCURSEL, P.CB_SETCURSEL)
    P.u32.SendMessageW(h, SET, init if init is not None else -1, 0); time.sleep(0.05)
    ev0 = len([e for e in fx.events() if e["event"] == kind]); s0 = P.snap(fx); t0 = time.perf_counter()
    try:
        res = acc_select(h, target) if cand == "D_acc_select" else act(cand, h, items[target], target)
    except Exception as e:
        res = "exc:" + repr(e)[:120]
    time.sleep(0.5); s1 = P.snap(fx); got = P.u32.SendMessageW(h, GET, 0, 0)
    evs = [e["detail"] for e in fx.events() if e["event"] == kind][ev0:]
    return dict(cand=cand, kind=kind, target=target, init=init, call=res, final=got, ok_final=(got == target), events=evs, n_events=len(evs),
                exact_once=(len(evs) == 1 and evs[0] == items[target]), fg_changed=s0["fg"] != s1["fg"],
                focus_changed=s0["focus"] != s1["focus"] or s0["active"] != s1["active"], snap_before=s0, snap_after=s1,
                ms=round((time.perf_counter() - t0) * 1000, 1))

if __name__ == "__main__":
    # UIA Select takes the foreground / focus (observed 10.12 on trial 1) -> same gate as physical input
    import fgguard; fgguard.require_physical_ok(120)
    out = sys.argv[1]; ntr = int(sys.argv[2]) if len(sys.argv) > 2 else 12
    f = open(out, "a", encoding="utf8"); summ = {}
    for kind in ("list", "combo"):
        for cand in ("D_uia_select", "D_legacy_default", "D_legacy_select", "D_acc_select"):
            fx = B.Fixture(8100 + len(summ), "cd"); time.sleep(2.0)
            try:
                n = len(fx.man[kind]["items"]); rng = random.Random(8100 + len(summ)); rows = []
                for k in range(ntr):
                    t = rng.randrange(n); init = None if k == 0 else rng.choice([x for x in range(n) if x != t] + [None])
                    r = run_one(fx, cand, kind, t, init); r.update(seed=fx.seed); rows.append(r); f.write(json.dumps(r) + "\n"); f.flush()
                    if r["fg_changed"]: print("FG CHANGED, stopping", flush=True); raise SystemExit(2)
                summ[f"{kind}/{cand}"] = dict(n=len(rows), ok_final=sum(r["ok_final"] for r in rows), exact_once=sum(r["exact_once"] for r in rows),
                                              zero_events=sum(r["n_events"] == 0 for r in rows), multi_events=sum(r["n_events"] > 1 for r in rows),
                                              focus_changed=sum(r["focus_changed"] for r in rows), fg_changed=sum(r["fg_changed"] for r in rows),
                                              calls=sorted({r["call"] for r in rows}))
                print(kind, cand, summ[f"{kind}/{cand}"], flush=True)
            finally:
                fx.close()
    json.dump(summ, open(out + ".summary.json", "w"), indent=1)
