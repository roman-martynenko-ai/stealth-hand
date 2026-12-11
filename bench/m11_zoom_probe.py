"""dev#11 item 2: WordPad zoom via the trackbar's OWN hwnd. Routes: tbm_setpos_only (silent), key (silent pre-position one step
away + ONE posted arrow key to the trackbar hwnd, the control notifies its parent itself), btn (BM_CLICK on the +/- button hwnds).
Oracles: EM_GETZOOM of the RichEdit (read via target-process memory), TBM_GETPOS, the 100% Static text (WM_GETTEXT)."""
import ctypes, json, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
import m10_holdout_v2 as H
import m11_ribbon_probe as P
u32 = ctypes.windll.user32; sm = P.sm


def stat_text(pid):
    for h in P.children(pid, "static"):
        n = sm(h, 0x000E) or 0
        buf = ctypes.create_unicode_buffer(n + 2)
        r = ctypes.c_size_t(0); u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x000D, ctypes.c_size_t(n + 1), ctypes.cast(buf, ctypes.c_void_p), 2, 2000, ctypes.byref(r))
        if buf.value.endswith("%"): return buf.value
    return None


def post_key(h, vk):
    sc = u32.MapVirtualKeyW(vk, 0); dn = 1 | (sc << 16); up = dn | 0xC0000000
    u32.PostMessageW(ctypes.c_void_p(h), 0x0100, vk, dn); u32.PostMessageW(ctypes.c_void_p(h), 0x0101, vk, up)


def state(pid, tb):
    return dict(zoom=P.zoom(pid), pos=sm(tb, 0x400), txt=stat_text(pid))


def main():
    out = open(sys.argv[1], "a", encoding="utf8"); route = sys.argv[2]
    pid = H.wmi_launch('"%s"' % H.WORDPAD, 7); fgguard.own(pid); time.sleep(3)
    tb = P.children(pid, "trackbar")[0]
    def rec(**k):
        k.update(route=route); out.write(json.dumps(k, ensure_ascii=True) + "\n"); out.flush(); print(k, flush=True)
    try:
        rec(kind="info", rmin=sm(tb, 0x401), rmax=sm(tb, 0x402), enabled=bool(u32.IsWindowEnabled(ctypes.c_void_p(tb))), iconic=bool(u32.IsIconic(ctypes.c_void_p(u32.GetAncestor(ctypes.c_void_p(tb), 2)))), **state(pid, tb))
        for i, want in enumerate([30, 70, 50, 90, 20, 60]):
            s0 = state(pid, tb); fg0 = u32.GetForegroundWindow()
            if route == "tbm_setpos_only":
                sm(tb, 0x405, 1, want)
            elif route == "key":
                cur = sm(tb, 0x400)
                if cur != want:
                    adj = abs(cur - want) == 1
                    if not adj: sm(tb, 0x405, 0, want - 1 if want > 0 else want + 1)
                    cur2 = sm(tb, 0x400)
                    post_key(tb, 0x27 if want > cur2 else 0x25)
            time.sleep(0.5)
            rec(kind="trial", i=i, want=want, before=s0, after=state(pid, tb), fg_changed=u32.GetForegroundWindow() != fg0)
    finally:
        subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)


if __name__ == "__main__":
    main()
