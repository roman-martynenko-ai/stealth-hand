"""dev#12 DEV probe: Paint shape gallery routes (outside the runtime), independent comtypes oracle. Own-hwnd/app-provider only.
Usage: m12_paint_probe.py discover | try <route> <n>   routes: invoke, expand_select, scrollitem_select, select, legacy_default, legacy_select"""
import ctypes, json, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
import m10_holdout_v2 as H
import m11_uia_oracle as O
from comtypes.gen import UIAutomationClient as U
u32 = ctypes.windll.user32
mode = sys.argv[1]
pid = H.wmi_launch("mspaint.exe", 4); fgguard.own(pid); time.sleep(3.5)
SH = ["\u041e\u0432\u0430\u043b", "\u041f\u0440\u044f\u043c\u043e\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "\u0422\u0440\u0435\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "\u0420\u043e\u043c\u0431", "\u0421\u0435\u0440\u0434\u0446\u0435", "\u041b\u0438\u043d\u0438\u044f", "\u041c\u043e\u043b\u043d\u0438\u044f"]
PAT = dict(Invoke=10000, Selection=10001, Value=10002, ExpandCollapse=10005, ScrollItem=10017, SelectionItem=10010, Legacy=10018)
def pats(e):
    r = []
    for k, v in PAT.items():
        try:
            if e.GetCurrentPattern(v): r.append(k)
        except Exception: pass
    return r
def parent_chain(e, n=5):
    w = O._auto.ControlViewWalker; out = []; c = e
    for _ in range(n):
        try: c = w.GetParentElement(c)
        except Exception: break
        if not c: break
        out.append((c.CurrentControlType, c.CurrentClassName, c.CurrentName, pats(c)))
    return out
try:
    if mode == "discover":
        for nm in SH:
            es = O.find_all(pid, "ListItem", nm)
            for e in es[:1]:
                print(nm, "n=", len(es), "pats", pats(e), "sel", O.is_selected(pid, "ListItem", nm), "offscreen", e.CurrentIsOffscreen, "cls", e.CurrentClassName, "hwnd", e.CurrentNativeWindowHandle)
                print("   parents", parent_chain(e))
        print("all ListItem names", O.names(pid, "ListItem")[:80])
    else:
        route, n = sys.argv[2], int(sys.argv[3]); ok = 0
        out = open((__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\m12_paint_%s.jsonl") % route, "a")
        for i in range(n):
            nm = SH[i % len(SH)]
            es = O.find_all(pid, "ListItem", nm)
            if len(es) != 1: print("skip", nm, len(es)); continue
            e = es[0]; before = O.is_selected(pid, "ListItem", nm); fg0 = u32.GetForegroundWindow(); err = None
            try:
                if route == "invoke": e.GetCurrentPattern(10000).QueryInterface(U.IUIAutomationInvokePattern).Invoke()
                elif route == "select": e.GetCurrentPattern(10010).QueryInterface(U.IUIAutomationSelectionItemPattern).Select()
                elif route == "legacy_default": e.GetCurrentPattern(10018).QueryInterface(U.IUIAutomationLegacyIAccessiblePattern).DoDefaultAction()
                elif route == "legacy_select": e.GetCurrentPattern(10018).QueryInterface(U.IUIAutomationLegacyIAccessiblePattern).Select(2)
                elif route == "scrollitem_select":
                    e.GetCurrentPattern(10017).QueryInterface(U.IUIAutomationScrollItemPattern).ScrollIntoView(); e.GetCurrentPattern(10010).QueryInterface(U.IUIAutomationSelectionItemPattern).Select()
                elif route == "expand_select":
                    g = O._auto.ControlViewWalker.GetParentElement(e)
                    g.GetCurrentPattern(10005).QueryInterface(U.IUIAutomationExpandCollapsePattern).Expand(); time.sleep(0.4)
                    e = O.find_all(pid, "ListItem", nm)[0]; e.GetCurrentPattern(10010).QueryInterface(U.IUIAutomationSelectionItemPattern).Select()
            except Exception as ex: err = str(ex)[:120]
            time.sleep(0.4); after = O.is_selected(pid, "ListItem", nm)
            rec = dict(route=route, i=i, name=nm, before=before, after=after, err=err, fg_changed=u32.GetForegroundWindow() != fg0)
            ok += after is True; out.write(json.dumps(rec, ensure_ascii=True) + "\n"); print(rec, flush=True)
        print("route", route, "selected", ok, "of", n)
finally:
    subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
