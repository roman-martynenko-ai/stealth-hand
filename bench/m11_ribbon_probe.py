"""dev#11 item 2: honest ribbon route probe on WordPad / Paint (DEV tasks only, never the frozen holdout list).
Each route = one UIA pattern call from an independent PowerShell UIA client on the control's own element; judged by an
independent oracle (SelectionItem.IsSelected read in a separate process, TBM_GETPOS / EM_GETZOOM via SendMessage reads),
foreground window checked before/after every call. Usage: m11_ribbon_probe.py <out.jsonl> <app wordpad|paint> <n>"""
import ctypes, json, os, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
import m10_holdout_v2 as H
PS1 = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\bench\m11_ribbon.ps1")
u32 = ctypes.windll.user32


def ps(q):
    env = dict(os.environ, CUA_RB=json.dumps(q, ensure_ascii=True))
    r = subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", PS1], capture_output=True, text=True, env=env, timeout=60, encoding="utf-8", errors="replace")
    try:
        return json.loads(r.stdout.strip().splitlines()[-1])
    except Exception:
        return dict(ok=False, err="ps_parse:" + (r.stdout + r.stderr)[-200:])


def children(pid, cls_sub):
    out = []
    def child(h, _):
        cl = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), cl, 64)
        if cls_sub in cl.value.lower(): out.append(h)
        return True
    def top(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid: u32.EnumChildWindows(ctypes.c_void_p(h), H.EP(child), 0)
        return True
    u32.EnumWindows(H.EP(top), 0)
    return out


def sm(h, m, w=0, l=0):
    r = ctypes.c_size_t(0)
    ok = u32.SendMessageTimeoutW(ctypes.c_void_p(h), m, ctypes.c_size_t(w), ctypes.c_ssize_t(l), 2, 2000, ctypes.byref(r))
    return r.value if ok else None


def zoom(pid):
    """EM_GETZOOM of the largest RichEdit; the two ints are written into memory allocated in the target (read-only oracle)."""
    best = None
    for h in children(pid, "richedit"):
        n = sm(h, 0x000E)
        if best is None or (n or 0) >= (best[1] or 0): best = (h, n)
    if not best: return None
    k = ctypes.windll.kernel32
    k.OpenProcess.restype = ctypes.c_void_p; k.VirtualAllocEx.restype = ctypes.c_void_p
    k.VirtualAllocEx.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_ulong, ctypes.c_ulong]
    k.ReadProcessMemory.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p]
    k.VirtualFreeEx.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_ulong]
    hp = k.OpenProcess(0x0008 | 0x0010 | 0x0020 | 0x0400, False, pid)
    if not hp: return None
    try:
        mem = k.VirtualAllocEx(hp, None, 16, 0x3000, 0x04)
        r = ctypes.c_size_t(0)
        ok = u32.SendMessageTimeoutW(ctypes.c_void_p(best[0]), 0x04E0, ctypes.c_size_t(mem), ctypes.c_ssize_t(mem + 4), 2, 2000, ctypes.byref(r))
        buf = (ctypes.c_int * 2)(); got = ctypes.c_size_t(0)
        k.ReadProcessMemory(hp, ctypes.c_void_p(mem), buf, 8, ctypes.byref(got))
        k.VirtualFreeEx(hp, ctypes.c_void_p(mem), 0, 0x8000)
        return (buf[0], buf[1]) if ok else None
    finally:
        k.CloseHandle(ctypes.c_void_p(hp))


def trackpos(pid):
    hs = children(pid, "trackbar")
    return sm(hs[0], 0x400) if hs else None


def main():
    out = open(sys.argv[1], "a", encoding="utf8"); app = sys.argv[2]; n = int(sys.argv[3])
    exe = {"wordpad": '"%s"' % H.WORDPAD, "paint": "mspaint.exe"}[app]; sw = 7 if app == "wordpad" else 4
    pid = H.wmi_launch(exe, sw); fgguard.own(pid); time.sleep(3.0)
    def rec(**k):
        k.update(app=app, t=round(time.time(), 2)); out.write(json.dumps(k, ensure_ascii=True) + "\n"); out.flush(); print(k, flush=True)
    try:
        tabs = [("TabItem", "\u0412\u0438\u0434"), ("TabItem", "\u0413\u043b\u0430\u0432\u043d\u0430\u044f")]  # Вид, Главная
        for route in ("select", "legacy_select", "legacy_default"):
            for i in range(n):
                tgt = tabs[i % 2]
                rd0 = ps(dict(pid=pid, ctype=tgt[0], name=tgt[1], route="is_selected"))
                r = ps(dict(pid=pid, ctype=tgt[0], name=tgt[1], route=route))
                time.sleep(0.25)
                rd = ps(dict(pid=pid, ctype=tgt[0], name=tgt[1], route="is_selected"))
                rec(kind="tab", route=route, i=i, tab=tgt[1], before=rd0.get("selected"), after=rd.get("selected"), ok=r.get("ok"), err=r.get("err"), found=r.get("found"), fg_changed=r.get("fg_before") != r.get("fg_after"), fg_before=r.get("fg_before"), fg_after=r.get("fg_after"))
                # return to initial state silently for next trial only through the same route (counts as a trial of its own)
        if app == "wordpad":
            # switch to the View tab, read slider
            sl = ps(dict(pid=pid, ctype="Slider", name="", route="read")); rec(kind="slider_read", **{k: v for k, v in sl.items()})
            for route in ("value_set", "legacy_value", "range_set"):
                for i in range(n):
                    want = [60, 140, 200, 80][i % 4]
                    z0 = zoom(pid); tp0 = trackpos(pid)
                    r = ps(dict(pid=pid, ctype="Slider", name="", route=route, value=str(want)))
                    time.sleep(0.4)
                    rec(kind="zoom", route=route, i=i, want=want, zoom_before=z0, zoom_after=zoom(pid), tbpos_before=tp0, tbpos_after=trackpos(pid), ok=r.get("ok"), err=r.get("err"), fg_changed=r.get("fg_before") != r.get("fg_after"))
    finally:
        subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
        rec(kind="fg_monitor", rep=str(fgguard._report()) if hasattr(fgguard, "_report") else None)


if __name__ == "__main__":
    main()
