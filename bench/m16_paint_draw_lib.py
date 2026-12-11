"""dev#16 item 2: Paint canvas helpers (DEV/probe + independent oracle). Oracle = PrintWindow capture of the canvas hwnd (GDI, independent of the runtime)."""
import ctypes, sys, time
ctypes.windll.user32.SetProcessDPIAware()  # physical pixels (Paint is per-monitor aware; system scale may be 125 %)
from ctypes import wintypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import numpy as np
import m10_holdout_v2 as H
import m15_paint_zoom_probe as P
u32 = ctypes.windll.user32; g32 = ctypes.windll.gdi32
u32.PrintWindow.argtypes = [wintypes.HWND, wintypes.HDC, wintypes.UINT]


class RECT(ctypes.Structure):
    _fields_ = [("l", ctypes.c_long), ("t", ctypes.c_long), ("r", ctypes.c_long), ("b", ctypes.c_long)]


def rect(h):
    r = RECT(); u32.GetClientRect(ctypes.c_void_p(h), ctypes.byref(r)); return r.r - r.l, r.b - r.t


def tree(pid):
    """[(hwnd, class, depth, (w,h) client, visible)] of all descendants of pid's top-level windows"""
    out = []

    def depth(c):
        d = 0
        while True:
            c = u32.GetParent(ctypes.c_void_p(c))
            if not c: return d
            d += 1

    def child(c, _):
        cl = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(c), cl, 64)
        out.append((c, cl.value, depth(c), rect(c), bool(u32.IsWindowVisible(ctypes.c_void_p(c))))); return True

    def top(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid:
            cl = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), cl, 64)
            out.append((h, cl.value, 0, rect(h), bool(u32.IsWindowVisible(ctypes.c_void_p(h))))); u32.EnumChildWindows(ctypes.c_void_p(h), H.EP(child), 0)
        return True
    u32.EnumWindows(H.EP(top), 0); return out


def canvas_hwnd(pid):
    """the biggest visible 'Afx:'/'MSPaintView' child = the drawing surface (leaf, deepest largest)"""
    t = [x for x in tree(pid) if x[4] and x[2] > 0]
    cands = [x for x in t if x[1].startswith("Afx:") and x[2] >= 2 and x[3][0] > 300 and x[3][1] > 200]
    if not cands: return None
    cands.sort(key=lambda x: -(x[3][0] * x[3][1]))
    return cands[0]


def grab(h):
    """PrintWindow(h) -> numpy (H,W,3) uint8 RGB; independent of the runtime"""
    w, hh = rect(h)
    if w <= 0 or hh <= 0: return None
    hdc = u32.GetDC(ctypes.c_void_p(h)); mdc = g32.CreateCompatibleDC(hdc); bmp = g32.CreateCompatibleBitmap(hdc, w, hh); old = g32.SelectObject(mdc, bmp)
    ok = u32.PrintWindow(h, mdc, 1)  # PW_CLIENTONLY
    class BIH(ctypes.Structure):
        _fields_ = [("biSize", wintypes.DWORD), ("biWidth", ctypes.c_long), ("biHeight", ctypes.c_long), ("biPlanes", wintypes.WORD), ("biBitCount", wintypes.WORD), ("biCompression", wintypes.DWORD),
                    ("biSizeImage", wintypes.DWORD), ("x", ctypes.c_long), ("y", ctypes.c_long), ("cu", wintypes.DWORD), ("ci", wintypes.DWORD)]
    bi = BIH(40, w, -hh, 1, 32, 0, 0, 0, 0, 0, 0); buf = ctypes.create_string_buffer(w * hh * 4)
    g32.GetDIBits(mdc, bmp, 0, hh, buf, ctypes.byref(bi), 0)
    g32.SelectObject(mdc, old); g32.DeleteObject(bmp); g32.DeleteDC(mdc); u32.ReleaseDC(ctypes.c_void_p(h), hdc)
    a = np.frombuffer(buf, dtype=np.uint8).reshape(hh, w, 4)[:, :, [2, 1, 0]].copy()
    return a if ok else None


def mk(x, y): return (y << 16) | (x & 0xFFFF)


def post_stroke(h, pts, steps_delay=0.004):
    """posted mouse messages to the canvas' OWN hwnd (client coords): LBUTTONDOWN, MOUSEMOVE(MK_LBUTTON)*, LBUTTONUP"""
    x, y = pts[0]
    u32.PostMessageW(ctypes.c_void_p(h), 0x0200, 0, mk(x, y))
    u32.PostMessageW(ctypes.c_void_p(h), 0x0201, 1, mk(x, y))
    for x, y in pts[1:]:
        u32.PostMessageW(ctypes.c_void_p(h), 0x0200, 1, mk(x, y)); time.sleep(steps_delay)
    x, y = pts[-1]
    u32.PostMessageW(ctypes.c_void_p(h), 0x0202, 0, mk(x, y))


def interp(p0, p1, step=6):
    n = max(2, int(max(abs(p1[0] - p0[0]), abs(p1[1] - p0[1])) / step)); return [(round(p0[0] + (p1[0] - p0[0]) * i / n), round(p0[1] + (p1[1] - p0[1]) * i / n)) for i in range(n + 1)]


def diff(a, b, thr=24):
    """changed-pixel mask and bbox between two grabs"""
    if a is None or b is None or a.shape != b.shape: return None, None
    m = (np.abs(a.astype(int) - b.astype(int)).sum(axis=2) > thr)
    if not m.any(): return m, None
    ys, xs = np.where(m); return m, (int(xs.min()), int(ys.min()), int(xs.max()), int(ys.max()))
