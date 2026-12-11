"""dev#13 item 2/3 helpers: setup launch of a classic shell app (steal recorded as SETUP, excluded from the runtime steal count) + running-instance control."""
import os, sys, time, ctypes, json, subprocess
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
from ctypes import wintypes as W
u32 = ctypes.windll.user32; sh32 = ctypes.windll.shell32
class SEI(ctypes.Structure):
    _fields_ = [("cbSize", W.DWORD), ("fMask", ctypes.c_ulong), ("hwnd", ctypes.c_void_p), ("lpVerb", W.LPCWSTR), ("lpFile", W.LPCWSTR), ("lpParameters", W.LPCWSTR), ("lpDirectory", W.LPCWSTR),
                ("nShow", ctypes.c_int), ("hInstApp", ctypes.c_void_p), ("lpIDList", ctypes.c_void_p), ("lpClass", W.LPCWSTR), ("hkeyClass", ctypes.c_void_p), ("dwHotKey", W.DWORD), ("hIcon", ctypes.c_void_p), ("hProcess", ctypes.c_void_p)]
def shellexec(file, params=None, sw=4):
    s = SEI(); s.cbSize = ctypes.sizeof(s); s.fMask = 0x40; s.lpFile = file; s.lpParameters = params; s.nShow = sw
    return bool(sh32.ShellExecuteExW(ctypes.byref(s)))
def wins_of_class(cls):
    res = []; EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def top(h, _):
        c = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), c, 64)
        if c.value == cls:
            p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p)); t = ctypes.create_unicode_buffer(200); u32.GetWindowTextW(ctypes.c_void_p(h), t, 200)
            res.append((h, p.value, t.value))
        return True
    u32.EnumWindows(EP(top), 0); return res
def setup_launch(launch_fn, cls, timeout=10):
    """run launch_fn under fgguard with abort OFF; return (hwnd, pid, setup_fg_events). Afterwards abort is ON again."""
    os.environ["CUA_FG_ABORT"] = "0"; before = {x[0] for x in wins_of_class(cls)}; n0 = len(fgguard.EV); launch_fn(); t = time.time(); w = None
    while time.time() - t < timeout and not w:
        time.sleep(0.3); ws = [x for x in wins_of_class(cls) if x[0] not in before]; w = ws[-1] if ws else None
    time.sleep(1.5); evs = [(e["exe"], e["cls"], e["pid"]) for e in fgguard.EV[n0:]]
    os.environ["CUA_FG_ABORT"] = "1"; return w, evs

def fg_desc():
    h = u32.GetForegroundWindow(); c = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), c, 64); return (h, c.value)
def fg_pid():
    h = u32.GetForegroundWindow(); p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p)); return p.value
def demote(hwnd, pid, restore=False, tries=3):
    """SETUP step (excluded from the runtime steal count): the setup launch leaves the app in the foreground, which would make a later steal unobservable. Minimize it (own hwnd; Windows
    hands the foreground to the previous window; polled). restore=True additionally restores with SW_SHOWNOACTIVATE (observed to re-activate sometimes). No SetForegroundWindow/SetFocus.
    Returns (fg_pid_before_control, iconic)."""
    for k in range(tries):
        u32.ShowWindow(ctypes.c_void_p(hwnd), 6); t = time.time()
        while time.time() - t < 3 and fg_pid() == pid: time.sleep(0.2)
        time.sleep(0.5)
        if restore and fg_pid() != pid:
            u32.ShowWindow(ctypes.c_void_p(hwnd), 4); time.sleep(1.5)
        if fg_pid() != pid: break
    return fg_pid(), bool(u32.IsIconic(ctypes.c_void_p(hwnd)))

def park_fg_on_calc():
    """SETUP: launch a second classic calc (harness-owned, takes the foreground at launch) so the app under test is NOT foreground and a runtime steal would be observable."""
    w, evs = setup_launch(lambda: shellexec(r"C:\Windows\System32\win32calc.exe", None, 4), "CalcFrame")
    if w: fgguard.own(w[1])
    time.sleep(0.5); return w, evs, fg_pid()
def close_pid(pid): subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
