"""dev#13 item 2: launch routes that might honour no-activate, for classic calc (win32calc.exe). Each route = one launch under the fgguard hook with CUA_FG_ABORT=0 (so the steal is
RECORDED, not fatal); result row = foreground changes caused (owned/steal flag), then the window is closed by pid. Usage: m13_launch_routes.py out.jsonl"""
import os, sys, json, time, ctypes, subprocess
os.environ["CUA_FG_ABORT"] = "0"; sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
from ctypes import wintypes as W
u32 = ctypes.windll.user32; k32 = ctypes.windll.kernel32; sh32 = ctypes.windll.shell32
EXE = r"C:\Windows\System32\win32calc.exe"
def wins(cls):
    res = []; EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def top(h, _):
        c = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), c, 64)
        if c.value == cls:
            p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p)); res.append((h, p.value))
        return True
    u32.EnumWindows(EP(top), 0); return res
assert not wins("CalcFrame"), "calc already running"
class SEI(ctypes.Structure):
    _fields_ = [("cbSize", W.DWORD), ("fMask", ctypes.c_ulong), ("hwnd", ctypes.c_void_p), ("lpVerb", W.LPCWSTR), ("lpFile", W.LPCWSTR), ("lpParameters", W.LPCWSTR), ("lpDirectory", W.LPCWSTR),
                ("nShow", ctypes.c_int), ("hInstApp", ctypes.c_void_p), ("lpIDList", ctypes.c_void_p), ("lpClass", W.LPCWSTR), ("hkeyClass", ctypes.c_void_p), ("dwHotKey", W.DWORD), ("hIcon", ctypes.c_void_p), ("hProcess", ctypes.c_void_p)]
def r_shellexec(sw):
    s = SEI(); s.cbSize = ctypes.sizeof(s); s.fMask = 0x40; s.lpFile = EXE; s.nShow = sw; ok = sh32.ShellExecuteExW(ctypes.byref(s)); return bool(ok)
class SI(ctypes.Structure):
    _fields_ = [("cb", W.DWORD), ("r1", W.LPWSTR), ("desk", W.LPWSTR), ("title", W.LPWSTR), ("x", W.DWORD), ("y", W.DWORD), ("xs", W.DWORD), ("ys", W.DWORD), ("xc", W.DWORD), ("yc", W.DWORD), ("fill", W.DWORD),
                ("flags", W.DWORD), ("show", W.WORD), ("r2", W.WORD), ("r3", ctypes.c_void_p), ("hin", ctypes.c_void_p), ("hout", ctypes.c_void_p), ("herr", ctypes.c_void_p)]
class PI(ctypes.Structure): _fields_ = [("hp", ctypes.c_void_p), ("ht", ctypes.c_void_p), ("pid", W.DWORD), ("tid", W.DWORD)]
def r_createproc(sw, extra_flags=0, pos=False):
    si = SI(); si.cb = ctypes.sizeof(si); si.flags = 1; si.show = sw
    if pos: si.flags |= 4; si.x = 3000; si.y = 100  # STARTF_USEPOSITION (off the visible area)
    pi = PI(); ok = k32.CreateProcessW(EXE, None, None, None, False, extra_flags, None, None, ctypes.byref(si), ctypes.byref(pi)); return bool(ok)
routes = [("ShellExecuteEx SW_SHOWMINNOACTIVATE(7)", lambda: r_shellexec(7)), ("ShellExecuteEx SW_SHOWNOACTIVATE(4)", lambda: r_shellexec(4)), ("ShellExecuteEx SW_SHOWMINIMIZED(2)", lambda: r_shellexec(2)),
          ("CreateProcess STARTF_USESHOWWINDOW SW_SHOWMINNOACTIVATE(7)", lambda: r_createproc(7)), ("CreateProcess STARTF_USESHOWWINDOW SW_SHOWNOACTIVATE(4)", lambda: r_createproc(4)),
          ("CreateProcess SW_SHOWMINNOACTIVATE + USEPOSITION off-screen", lambda: r_createproc(7, 0, True)), ("CreateProcess SW_HIDE(0)", lambda: r_createproc(0))]
out = open(sys.argv[1], "w")
for name, fn in routes:
    n0 = len(fgguard.EV); t = time.time(); ok = fn(); seen = []
    while time.time() - t < 5.0: 
        time.sleep(0.25)
        ws = wins("CalcFrame")
        if ws and not seen: seen = ws
    fg = u32.GetForegroundWindow(); evs = [(e["exe"], e["cls"], e["steal"]) for e in fgguard.EV[n0:]]
    row = dict(route=name, launched=ok, calc_windows=[(h, p) for h, p in wins("CalcFrame")], fg_events=evs, fg_changes=len(evs), fg_moved_to_launched_app=any(e[0]=='win32calc.exe' for e in evs), fgguard_steal_flag=any(e[2] for e in evs)); out.write(json.dumps(row) + "\n"); out.flush(); print(row, flush=True)
    for h, p in wins("CalcFrame"): subprocess.run(["taskkill", "/PID", str(p), "/T", "/F"], capture_output=True)
    time.sleep(1.0)
