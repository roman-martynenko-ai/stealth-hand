"""Independent UIA oracle for ribbon apps: a SEPARATE client (Python comtypes -> IUIAutomation, own process) that is not
the runtime's Rust code. Read-only. API: find(pid, ctype, name) -> element, is_selected(pid, ctype, name), names(pid, ctype)."""
import comtypes, comtypes.client
comtypes.client.GetModule("UIAutomationCore.dll")
from comtypes.gen import UIAutomationClient as U

_auto = comtypes.CoCreateInstance(U.CUIAutomation._reg_clsid_, interface=U.IUIAutomation, clsctx=comtypes.CLSCTX_INPROC_SERVER)
CT = dict(TabItem=50019, ListItem=50007, Slider=50015, Button=50000, Text=50020, Pane=50033, Group=50026)


def _root_for(pid):
    cond = _auto.CreatePropertyCondition(30002, pid)  # ProcessId
    arr = _auto.GetRootElement().FindAll(2, cond)  # children
    return [arr.GetElement(i) for i in range(arr.Length)]


def find_all(pid, ctype, name=None):
    cond = _auto.CreatePropertyCondition(30003, CT[ctype])
    if name is not None:
        cond = _auto.CreateAndCondition(cond, _auto.CreatePropertyCondition(30005, name))
    out = []
    for w in _root_for(pid):
        arr = w.FindAll(4, cond)  # descendants
        out += [arr.GetElement(i) for i in range(arr.Length)]
    return out


def is_selected(pid, ctype, name):
    es = find_all(pid, ctype, name)
    if len(es) != 1: return None if not es else "ambiguous"
    p = es[0].GetCurrentPattern(10010).QueryInterface(U.IUIAutomationSelectionItemPattern)
    return bool(p.CurrentIsSelected)


def names(pid, ctype):
    return [e.CurrentName for e in find_all(pid, ctype)]
