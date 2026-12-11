"""M5 item 2: where does the first-ListBox-scroll cost (~390 ms) come from, and can the runtime avoid it legitimately?
Each variant runs on its OWN fresh WinForms fixture (fresh = never scrolled). Messages go to the ListBox hwnd the same
way bgmsg::pick_item sends them (SendMessageTimeout). No system settings are touched, no focus/foreground calls.
Usage: python bench/m5_scroll_probe.py <out.jsonl> [repeats_per_variant]"""
import ctypes, json, sys, time
from ctypes import wintypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard
import baseline as B

U = ctypes.windll.user32
U.SendMessageTimeoutW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM, wintypes.UINT, wintypes.UINT, ctypes.POINTER(ctypes.c_size_t)]
U.SendMessageTimeoutW.restype = ctypes.c_ssize_t
SMTO_ABORTIFHUNG = 2

def smsg(h, m, w=0, l=0):
    r = ctypes.c_size_t(0)
    t = time.perf_counter()
    ok = U.SendMessageTimeoutW(h, m, w, l, SMTO_ABORTIFHUNG, 3000, ctypes.byref(r))
    ms = (time.perf_counter() - t) * 1000
    v = r.value if r.value < (1 << 63) else r.value - (1 << 64)
    return (v if ok else None), ms

def find_listbox(top):
    res = []
    EP = ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)
    def cb(h, _):
        buf = ctypes.create_unicode_buffer(256); U.GetClassNameW(h, buf, 256)
        if "LISTBOX" in buf.value.upper(): res.append(h)
        return True
    U.EnumChildWindows(top, EP(cb), 0)
    return res

LB_GETCOUNT, LB_GETTOPINDEX, LB_SETTOPINDEX, LB_SETCURSEL, LB_GETCURSEL, WM_SETREDRAW = 0x18B, 0x18E, 0x197, 0x186, 0x188, 0x0B

def variant(name, lb):
    """returns list of (step, ms) for one fresh fixture"""
    out = []
    def step(label, m, w=0, l=0):
        v, ms = smsg(lb, m, w, l); out.append((label, round(ms, 2), v))
    if name == "settop_x3":
        step("getcount", LB_GETCOUNT); step("settop_20", LB_SETTOPINDEX, 20); step("settop_5", LB_SETTOPINDEX, 5); step("settop_30", LB_SETTOPINDEX, 30)
    elif name == "settop_noredraw":
        step("getcount", LB_GETCOUNT); step("redraw_off", WM_SETREDRAW, 0); step("settop_20", LB_SETTOPINDEX, 20)
        step("redraw_on", WM_SETREDRAW, 1); step("settop_5", LB_SETTOPINDEX, 5); step("settop_30", LB_SETTOPINDEX, 30)
    elif name == "setcursel_x3":
        step("getcount", LB_GETCOUNT); step("setcursel_20", LB_SETCURSEL, 20); step("setcursel_5", LB_SETCURSEL, 5); step("setcursel_30", LB_SETCURSEL, 30)
    elif name == "settop0_then_20":
        step("getcount", LB_GETCOUNT); step("settop_0", LB_SETTOPINDEX, 0); step("settop_20", LB_SETTOPINDEX, 20); step("settop_5", LB_SETTOPINDEX, 5)
    elif name == "getonly_then_wait_then_settop":
        step("getcount", LB_GETCOUNT); time.sleep(3.0); step("settop_20", LB_SETTOPINDEX, 20); step("settop_5", LB_SETTOPINDEX, 5)
    elif name == "settop_small_step":
        step("getcount", LB_GETCOUNT); step("settop_1", LB_SETTOPINDEX, 1); step("settop_2", LB_SETTOPINDEX, 2); step("settop_25", LB_SETTOPINDEX, 25)
    elif name == "geom_setcursel_last":
        r = wintypes.RECT(); U.GetClientRect(lb, ctypes.byref(r))
        step("getcount", LB_GETCOUNT); step("itemheight", 0x1A1); out.append(("client_h", r.bottom - r.top, None))
        step("setcursel_7", LB_SETCURSEL, 7); step("gettop", LB_GETTOPINDEX); step("settop_0", LB_SETTOPINDEX, 0); step("settop_3", LB_SETTOPINDEX, 3)
    elif name == "vscroll_msg":
        step("getcount", LB_GETCOUNT); step("wm_vscroll_linedown", 0x115, 1, 0); step("wm_vscroll_lineup", 0x115, 0, 0); step("settop_4", LB_SETTOPINDEX, 4)
    return out

if __name__ == "__main__":
    outp = sys.argv[1]; reps = int(sys.argv[2]) if len(sys.argv) > 2 else 3
    names = ["geom_setcursel_last", "vscroll_msg", "settop_small_step", "geom_setcursel_last", "vscroll_msg"]
    with open(outp, "a", encoding="utf8") as o:
        for rep in range(reps):
            for name in names:
                fx = B.Fixture(7000 + rep * 10 + names.index(name), "scroll")
                try:
                    time.sleep(2.5)
                    lbs = find_listbox(fx.hwnd)
                    rec = dict(variant=name, rep=rep, listboxes=len(lbs), steps=variant(name, lbs[0]) if lbs else None)
                    o.write(json.dumps(rec) + "\n"); o.flush(); print(json.dumps(rec), flush=True)
                finally:
                    fx.close()
