"""dev#15 item 2 probe: Paint zoom trackbar behaviour (DEV, probing only).  modes: keys | mouse"""
import ctypes, json, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard
import m10_holdout_v2 as H
u32 = ctypes.windll.user32
def sm(h, m, w=0, l=0, to=2000):
    r = ctypes.c_ssize_t(0); u32.SendMessageTimeoutW(ctypes.c_void_p(h), m, ctypes.c_size_t(w), ctypes.c_ssize_t(l), 2, to, ctypes.byref(r)); return r.value
def pm(h, m, w, l): return u32.PostMessageW(ctypes.c_void_p(h), m, ctypes.c_size_t(w), ctypes.c_ssize_t(l))
def post_key(h, vk):
    sc = u32.MapVirtualKeyW(vk, 0); dn = 1 | (sc << 16); up = dn | 0xC0000000
    u32.PostMessageW(ctypes.c_void_p(h), 0x0100, vk, dn); u32.PostMessageW(ctypes.c_void_p(h), 0x0101, vk, up)
def kids(pid):
    out = []
    def child(h, _):
        cl = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), cl, 64); out.append((h, cl.value)); return True
    def top(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid: u32.EnumChildWindows(ctypes.c_void_p(h), H.EP(child), 0)
        return True
    u32.EnumWindows(H.EP(top), 0); return out
def text(h):
    n = sm(h, 0x000E) or 0; buf = ctypes.create_unicode_buffer(n + 2); r = ctypes.c_size_t(0)
    u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x000D, ctypes.c_size_t(n + 1), ctypes.cast(buf, ctypes.c_void_p), 2, 2000, ctypes.byref(r)); return buf.value
def ztxt(pid):
    return [text(h) for h, c in kids(pid) if c in ("Static", "msctls_statusbar32") and text(h)]
def main():
    fgguard.start()
    mode = sys.argv[1]
    pid = H.wmi_launch("mspaint.exe", 4); fgguard.own(pid); time.sleep(3)
    try:
        ks = kids(pid); tb = [h for h, c in ks if "trackbar" in c.lower()][0]
        g = lambda m, w=0, l=0: sm(tb, m, w, l)
        print("range", g(0x401), g(0x402), "pos", g(0x400), "txt", ztxt(pid), "fg", u32.GetForegroundWindow(), flush=True)
        if mode == "keys":
            for vk, nm, n in ((0x27, "RIGHT", 14), (0x25, "LEFT", 28), (0x27, "RIGHT", 14)):
                for i in range(n):
                    post_key(tb, vk); time.sleep(0.35); print(nm, i, g(0x400), ztxt(pid))
        else:
            rc = ctypes.wintypes.RECT() if False else None
            import ctypes.wintypes as wt
            r = wt.RECT(); u32.GetClientRect(ctypes.c_void_p(tb), ctypes.byref(r)); ch = wt.RECT()
            th = wt.RECT(); th.left, th.right, th.top, th.bottom = 0, 11, 2, 20; ch.left, ch.right = 0, r.right
            print("client", r.right, r.bottom, "channel", ch.left, ch.right, "thumb", th.left, th.right, th.top, th.bottom)
            cy = (th.top + th.bottom) // 2
            for want in (30, 70, 10, 90, 40):
                # x for pos assuming linear channel between thumb half widths
                half = (th.right - th.left) // 2; x0 = ch.left + half; x1 = ch.right - half
                x = int(x0 + (x1 - x0) * want / 100.0)
                cur = th.left + half
                p0 = g(0x400); sm(tb, 0x0405, 0, 0) if False else None
                lp = (cy << 16) | (x & 0xFFFF); lp0 = (cy << 16) | (cur & 0xFFFF)
                pm(tb, 0x0201, 1, lp0); time.sleep(0.05); pm(tb, 0x0200, 1, lp); time.sleep(0.15); pm(tb, 0x0202, 0, lp); time.sleep(0.6)
                print("mouse want", want, "x", x, "before", p0, "after", g(0x400), ztxt(pid), "fg", u32.GetForegroundWindow())
    finally:
        subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
if __name__ == "__main__":
    main()
