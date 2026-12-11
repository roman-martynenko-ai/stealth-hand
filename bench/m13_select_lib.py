"""dev#13 HTML <select> probes: comtypes client (the app's own Chrome provider only), page oracle = fixture server. Harness only."""
import sys, time, ctypes, json, os
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m8_chrome as C, m2_browser as MB, m11_uia_oracle as O
from comtypes.gen import UIAutomationClient as U
import fgguard; fgguard.start()
u32 = ctypes.windll.user32
O.CT["ComboBox"] = 50003
P = dict(Invoke=10000, Selection=10001, Value=10002, Scroll=10004, ExpandCollapse=10005, SelectionItem=10010, Legacy=10018)


def fginfo():
    h = u32.GetForegroundWindow(); p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
    c = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), c, 64); return (h, p.value, c.value)


def pats(e):
    r = []
    for k, v in P.items():
        try:
            if e.GetCurrentPattern(v): r.append(k)
        except Exception: pass
    return r


class Env:
    def __init__(self, seed):
        self.orc = MB.Oracle(); self.inst = C.ChromeInstA(); self.L = C.ALayer(self.inst, self.inst.d); self.seed = seed
        self.reopen()

    def reopen(self):
        try: self.L.close_all()
        except Exception: pass
        time.sleep(0.3); self.orc.reset(); self.L.open(f"{C.FIX}/fixture.html?seed={self.seed}&oracle=http://127.0.0.1:{self.orc.port}", self.seed)
        self.man = C.wait_manifest(self.orc); time.sleep(1.0)
        self.items = self.man["combo"]["items"]

    def combo(self):
        cbs = O.find_all(self.inst.pid, "ComboBox"); assert len(cbs) == 1, len(cbs); return cbs[0]

    def oracle_val(self):
        return self.orc.last().get("state", {}).get("values", {}).get("combo")

    def close(self): self.inst.close()


def gp(e, name, iface):
    return e.GetCurrentPattern(P[name]).QueryInterface(iface)


def raw_children(e):
    w = O._auto.RawViewWalker; out = []; c = w.GetFirstChildElement(e)
    while c: out.append(c); c = w.GetNextSiblingElement(c)
    return out


# ---------------- MSAA / IA2 ----------------
import comtypes, comtypes.client
comtypes.client.GetModule("oleacc.dll")
from comtypes.gen import Accessibility as A
oleacc = ctypes.oledll.oleacc
OBJID_CLIENT = 0xFFFFFFFC
IID_IA2 = comtypes.GUID("{E89F726E-C4F4-4c19-BB19-B647D7FA8478}")
SELFLAG_TAKESELECTION = 2


def enum_hwnds(pid):
    out = []
    CB = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def child(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        c = ctypes.create_unicode_buffer(80); u32.GetClassNameW(ctypes.c_void_p(h), c, 80); out.append((h, c.value)); return True
    def top(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid:
            c = ctypes.create_unicode_buffer(80); u32.GetClassNameW(ctypes.c_void_p(h), c, 80); out.append((h, c.value))
            u32.EnumChildWindows(ctypes.c_void_p(h), CB(child), 0)
        return True
    u32.EnumWindows(CB(top), 0); return out


def render_hwnd(pid):
    for h, c in enum_hwnds(pid):
        if c == "Chrome_RenderWidgetHostHWND": return h


def acc_root(hwnd):
    p = ctypes.POINTER(A.IAccessible)()
    oleacc.AccessibleObjectFromWindow(ctypes.c_void_p(hwnd), OBJID_CLIENT, ctypes.byref(A.IAccessible._iid_), ctypes.byref(p))
    return p


def acc_children(a):
    n = a.accChildCount; out = []
    arr = (comtypes.automation.VARIANT * n)(); got = ctypes.c_long()
    oleacc.AccessibleChildren(a, 0, n, arr, ctypes.byref(got))
    for i in range(got.value):
        v = arr[i].value
        if isinstance(v, int): out.append((a, v))
        elif v is not None: out.append((v.QueryInterface(A.IAccessible), 0))
    return out


def acc_walk(a, cid=0, depth=0, maxd=12):
    yield a, cid, depth
    if cid != 0 or depth >= maxd: return
    try: kids = acc_children(a)
    except Exception: return
    for k, kid in kids:
        yield from acc_walk(k, kid, depth + 1, maxd)


def acc_find_combo(hwnd):
    for a, cid, d in acc_walk(acc_root(hwnd)):
        try:
            if a.accRole(cid) == 46: return a, cid
        except Exception: pass


def fgn(): return len(fgguard.EV)
def fgev(n0): return [(e["exe"], e["cls"], e["pid"]) for e in fgguard.EV[n0:]]

# ---- IA2 IAccessibleAction / IAccessibleValue (manual comtypes defs)
from comtypes import IUnknown, COMMETHOD, GUID, HRESULT, BSTR
from ctypes import c_long, POINTER
class IAccessibleAction(IUnknown):
    _iid_ = GUID("{B70D9F59-3B5A-4dba-AB9E-22012F607DF5}")
    _methods_ = [COMMETHOD([], HRESULT, "nActions", (["out"], POINTER(c_long), "n")),
                 COMMETHOD([], HRESULT, "doAction", (["in"], c_long, "i")),
                 COMMETHOD([], HRESULT, "get_description", (["in"], c_long, "i"), (["out"], POINTER(BSTR), "d")),
                 COMMETHOD([], HRESULT, "get_keyBinding", (["in"], c_long, "i"), (["in"], c_long, "n"), (["out"], POINTER(POINTER(BSTR)), "kb"), (["out"], POINTER(c_long), "nb")),
                 COMMETHOD([], HRESULT, "get_name", (["in"], c_long, "i"), (["out"], POINTER(BSTR), "n")),
                 COMMETHOD([], HRESULT, "get_localizedName", (["in"], c_long, "i"), (["out"], POINTER(BSTR), "n"))]
def ia2_action(a):
    sp = a.QueryInterface(comtypes.IServiceProvider)
    return sp.QueryService(IAccessibleAction._iid_, IAccessibleAction)
