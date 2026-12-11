"""dev#12 DEV probe: HTML <select> on a chrome-test fixture page (layer A, headed off-screen chrome-test, own profile). comtypes UIA client =
the app's own provider only. Prints combobox patterns/children, tries ExpandCollapse.Expand + option listing + selection routes."""
import json, sys, time, ctypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m8_chrome as C, m2_browser as MB, m11_uia_oracle as O
from comtypes.gen import UIAutomationClient as U
u32 = ctypes.windll.user32
orc = MB.Oracle(); inst = C.ChromeInstA(); L = C.ALayer(inst, inst.d)
def pats(e):
    r = []
    for k, v in dict(Invoke=10000, Value=10002, ExpandCollapse=10005, Selection=10001, SelectionItem=10010, Legacy=10018, Scroll=10004).items():
        try:
            if e.GetCurrentPattern(v): r.append(k)
        except Exception: pass
    return r
def dump(e, depth=0, maxd=4):
    if depth > maxd: return
    try:
        print("  " * depth, e.CurrentControlType, repr(e.CurrentName[:30]), e.CurrentClassName, pats(e), flush=True)
        ch = O._auto.ControlViewWalker
        c = ch.GetFirstChildElement(e)
        while c:
            dump(c, depth + 1, maxd); c = ch.GetNextSiblingElement(c)
    except Exception as ex: print("  " * depth, "err", ex)
try:
    seed = int(sys.argv[1]); orc.reset(); L.open(f"{C.FIX}/fixture.html?seed={seed}&oracle=http://127.0.0.1:{orc.port}", seed); man = C.wait_manifest(orc); time.sleep(1.0)
    ts = [t for t in MB.build_tasks(man) if t["cls"] == "select"]; print("tasks", [(t["name"], t["sel"], t["op"], t.get("value")) for t in ts])
    cbs = O.find_all(inst.pid, "ComboBox") if "ComboBox" in O.CT else None
finally:
    pass
O.CT["ComboBox"] = 50003
cbs = O.find_all(inst.pid, "ComboBox"); print("combos", len(cbs))
for e in cbs: dump(e, 0, 3)
def fginfo():
    h = u32.GetForegroundWindow(); p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p)); c = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), c, 64); return (h, p.value, c.value)
print("chrome pid", inst.pid, "fg start", fginfo())
e = cbs[0]; vp = e.GetCurrentPattern(10002).QueryInterface(U.IUIAutomationValuePattern); print("value", vp.CurrentValue, "ro", vp.CurrentIsReadOnly)
mode = sys.argv[2]
if mode == "setvalue":
    try: vp.SetValue("Garnet86"); print("SetValue ok")
    except Exception as ex: print("SetValue err", ex)
elif mode == "legacy_default":
    e.GetCurrentPattern(10018).QueryInterface(U.IUIAutomationLegacyIAccessiblePattern).DoDefaultAction(); time.sleep(0.6)
elif mode == "expand":
    e.GetCurrentPattern(10005).QueryInterface(U.IUIAutomationExpandCollapsePattern).Expand(); time.sleep(0.6)
print("fg after open", fginfo())
for li in O.find_all(inst.pid, "ListItem")[:12]: print("LI", repr(li.CurrentName))
want = [t for t in ts][0]["value"] if ts else None
lis = [x for x in O.find_all(inst.pid, "ListItem") if x.CurrentName == want]
if lis and mode != "setvalue":
    lis[0].GetCurrentPattern(10000).QueryInterface(U.IUIAutomationInvokePattern).Invoke(); time.sleep(0.6); print("fg after invoke", fginfo())
time.sleep(0.3); print("oracle", orc.last().get("state", {}).get("values"), "want", want, "value now", vp.CurrentValue)
inst.close()
