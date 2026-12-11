"""dev#12 DEV probe: open an Explorer window on a temp dir under the fg monitor (a steal aborts the run = recorded result)."""
import ctypes, os, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
import m10_holdout_v2 as H
u32 = ctypes.windll.user32
pid = H.wmi_launch("explorer.exe " + chr(34) + os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "build", "m12_exp") + chr(34), 7); print("launch pid", pid, flush=True); time.sleep(3)
print("survived: no steal during launch", len(fgguard.EV), "events", flush=True)
print([ (e["exe"], e["cls"], e["steal"], e.get("pid"), e["title"]) for e in fgguard.EV])
import ctypes.wintypes as W
res = []
EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
def top(h, _):
    c = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), c, 64)
    if c.value == "CabinetWClass":
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p)); t = ctypes.create_unicode_buffer(128); u32.GetWindowTextW(ctypes.c_void_p(h), t, 128); res.append((h, p.value, t.value, bool(u32.IsWindowVisible(ctypes.c_void_p(h)))))
    return True
u32.EnumWindows(EP(top), 0); print("CabinetWClass windows", res)
sh = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(u32.FindWindowW("Shell_TrayWnd", None)), ctypes.byref(sh)); print("taskbar pid", sh.value)
