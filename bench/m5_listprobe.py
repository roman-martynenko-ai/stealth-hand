"""M5 priority probe: background selection of stock ListBox/ComboBox items with input sent ONLY to the control's own
hwnd (no WM_COMMAND to parent, no SetFocus, no physical input). Oracle = fixture events.jsonl (SelectedIndexChanged
events) + final selection; fg/active/focus snapshots before/after. Usage: python bench/m5_listprobe.py <cand> <out.jsonl> [seeds] [cond]
cand: A_lb_key | B_cb_key | C_lb_char | D_uia_select | D_legacy_default | D_acc_select"""
import ctypes, json, os, sys, time
from ctypes import wintypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard
import baseline as B

u32 = ctypes.windll.user32
u32.SendMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]; u32.SendMessageW.restype = ctypes.c_ssize_t
u32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
u32.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
LB_GETCURSEL, LB_SETCURSEL, LB_GETCOUNT, LB_GETCARETINDEX = 0x188, 0x186, 0x18B, 0x19F
CB_GETCURSEL, CB_SETCURSEL = 0x147, 0x14E
WM_KEYDOWN, WM_KEYUP, WM_CHAR = 0x100, 0x101, 0x102
VK_UP, VK_DOWN = 0x26, 0x28


class GTI(ctypes.Structure):
    _fields_ = [("cbSize", wintypes.DWORD), ("flags", wintypes.DWORD), ("hwndActive", wintypes.HWND), ("hwndFocus", wintypes.HWND),
                ("hwndCapture", wintypes.HWND), ("hwndMenuOwner", wintypes.HWND), ("hwndMoveSize", wintypes.HWND), ("hwndCaret", wintypes.HWND),
                ("rc", wintypes.RECT)]


def cls(h):
    b = ctypes.create_unicode_buffer(256); u32.GetClassNameW(h, b, 256); return b.value


def children(root):
    res = []
    EP = ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)
    def cb(h, _): res.append(h); return True
    u32.EnumChildWindows(root, EP(cb), 0); return res


def snap(fx):
    tid = u32.GetWindowThreadProcessId(fx.hwnd, None)
    g = GTI(); g.cbSize = ctypes.sizeof(g); u32.GetGUIThreadInfo(tid, ctypes.byref(g))
    return dict(fg=u32.GetForegroundWindow() or 0, active=g.hwndActive or 0, focus=g.hwndFocus or 0, capture=g.hwndCapture or 0)


def post_key(h, vk):
    sc = u32.MapVirtualKeyW(vk, 0)
    u32.PostMessageW(h, WM_KEYDOWN, vk, 1 | (sc << 16)); u32.PostMessageW(h, WM_KEYUP, vk, 1 | (sc << 16) | 0xC0000000)


def run_one(fx, cand, kind, target, init):
    man = fx.man[kind]; items = man["items"]
    cls_ = "listbox" if kind == "list" else "combobox"
    h = [c for c in children(fx.hwnd) if cls_ in cls(c).lower()][0]
    GET, SET = (LB_GETCURSEL, LB_SETCURSEL) if kind == "list" else (CB_GETCURSEL, CB_SETCURSEL)
    n_before = len(fx.events())
    u32.SendMessageW(h, SET, init if init is not None else -1, 0)   # silent, notification-free initial state
    time.sleep(0.05)
    cur = u32.SendMessageW(h, GET, 0, 0)
    ev0 = len([e for e in fx.events() if e["event"] == kind])
    s0 = snap(fx); t0 = time.perf_counter(); note = ""
    if cand in ("A_lb_key", "B_cb_key"):
        if cur == target: note = "already"
        else:
            if cur < 0 or abs(cur - target) != 1:
                nb = target - 1 if target > 0 else target + 1
                u32.SendMessageW(h, SET, nb, 0); cur = nb
            post_key(h, VK_DOWN if target > cur else VK_UP)
    elif cand == "C_lb_char":
        for ch in items[target]: u32.PostMessageW(h, WM_CHAR, ord(ch), 1)
    time.sleep(0.5)
    s1 = snap(fx); got = u32.SendMessageW(h, GET, 0, 0)
    evs = [e["detail"] for e in fx.events() if e["event"] == kind][ev0:]
    return dict(cand=cand, kind=kind, target=target, init=init, note=note, final=got, ok_final=(got == target), events=evs,
                n_events=len(evs), exact_once=(len(evs) == 1 and evs[0] == items[target]), snap_before=s0, snap_after=s1,
                fg_changed=s0["fg"] != s1["fg"], focus_changed=s0["focus"] != s1["focus"] or s0["active"] != s1["active"],
                ms=round((time.perf_counter() - t0) * 1000, 1))


if __name__ == "__main__":
    import random
    cand, out = sys.argv[1], sys.argv[2]
    seeds = [int(x) for x in (sys.argv[3] if len(sys.argv) > 3 else "801").split(",")]
    cond = sys.argv[4] if len(sys.argv) > 4 else "visible"
    ntr = int(sys.argv[5]) if len(sys.argv) > 5 else 36
    kind = "combo" if cand.startswith("B_") else "list"
    f = open(out, "a", encoding="utf8")
    bad = 0; tot = 0
    for seed in seeds:
        fx = B.Fixture(seed, "lp"); time.sleep(2.0); cover = None
        try:
            if cond == "minimized": u32.ShowWindow(fx.hwnd, 7); time.sleep(0.5)
            if cond == "occluded":
                cover = B.Fixture(seed + 1000, "lpc"); time.sleep(2.0)
                r = wintypes.RECT(); u32.GetWindowRect(fx.hwnd, ctypes.byref(r))
                # SWP_NOACTIVATE|SWP_NOSIZE: cover sits above the target, never activated
                u32.SetWindowPos(cover.hwnd, wintypes.HWND(0), r.left, r.top, 0, 0, 0x0010 | 0x0001); time.sleep(0.5)
            n = len(fx.man[kind]["items"]); rng = random.Random(seed)
            cur = None
            for k in range(ntr):
                target = rng.randrange(n)
                init = None if (k == 0) else rng.choice([x for x in range(n) if x != target] + [None])
                r = run_one(fx, cand, kind, target, init); r.update(seed=seed, cond=cond)
                ok = r["ok_final"] and r["exact_once"] and not r["fg_changed"] and not r["focus_changed"]
                tot += 1; bad += (not ok)
                f.write(json.dumps(r) + chr(10)); f.flush()
                if not ok: print("BAD", json.dumps(r)[:400], flush=True)
        finally:
            if cover: cover.close()
            fx.close()
    print(cand, cond, "trials", tot, "bad", bad, flush=True)
