"""Headed chrome-test launch WITHOUT taking foreground (harness-only helper; never used by the runtime).
Methods (env CHROME_METHOD or arg): a = --no-startup-window + CDP Target.createTarget(newWindow, background)
  amin = a + --start-minimized ; b = --start-minimized + off-screen position + SW_SHOWNOACTIVATE restore ; c = LockSetForegroundWindow (last resort).
launch(prof, method, extra) -> (pid, port, path). The caller owns pid via fgguard.own()."""
import ctypes, json, os, subprocess, time
import fgguard
from ctypes import wintypes
CHROME = r"C:\Program Files\Google\Chrome\Application\chrome.exe"
u32 = ctypes.windll.user32
BASE = ["--remote-debugging-port=0", "--force-renderer-accessibility", "--no-first-run", "--no-default-browser-check", "--disable-sync", "--disable-features=CalculateNativeWinOcclusion", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling"]  # occlusion flags: an off-screen window otherwise exposes NO web content to UIA

def _port(prof, timeout=30):
    f = prof + r"\DevToolsActivePort"; t = time.time()
    while time.time() - t < timeout and not os.path.exists(f): time.sleep(0.1)
    port, path = open(f).read().split()[:2]; return port, path

def _create_window(port, path, left, top, w, h):
    from websockets.sync.client import connect
    ws = connect(f"ws://127.0.0.1:{port}{path}")
    ws.send(json.dumps(dict(id=1, method="Target.createTarget", params=dict(url="about:blank", newWindow=True, background=True, left=left, top=top, width=w, height=h))))
    r = ws.recv(); ws.close(); return r

def _windows_of(pid):
    res = []
    CB = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def cb(h, _):
        p = ctypes.c_ulong(0); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid and u32.IsWindowVisible(ctypes.c_void_p(h)): res.append(h)
        return True
    u32.EnumWindows(CB(cb), 0); return res

def launch(prof, method="a", extra=(), pos=(-3000, 0), size=(1100, 800)):
    """Starts chrome; returns (pid, port, path). Window creation/restore is part of the method, so a steal anywhere in here is caught by fgguard."""
    si = subprocess.STARTUPINFO(); si.dwFlags |= 1; si.wShowWindow = 4  # SW_SHOWNOACTIVATE
    args = [CHROME, f"--user-data-dir={prof}"] + BASE + list(extra)
    if method in ("a", "amin"):
        args += ["--no-startup-window"] + (["--start-minimized"] if method == "amin" else [])
        p = subprocess.Popen(args, startupinfo=si, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); fgguard.own(p.pid)
        port, path = _port(prof); time.sleep(0.5)
        _create_window(port, path, pos[0], pos[1], size[0], size[1])
        return p.pid, port, path
    if method == "b":
        args += ["--start-minimized", "--window-position=-32000,-32000", f"--window-size={size[0]},{size[1]}", "about:blank"]
        si.wShowWindow = 7  # SW_SHOWMINNOACTIVE
        p = subprocess.Popen(args, startupinfo=si, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); fgguard.own(p.pid)
        port, path = _port(prof); t = time.time(); ws = []
        while time.time() - t < 15 and not ws: ws = _windows_of(p.pid) or []; time.sleep(0.1)
        for h in ws:
            u32.ShowWindow(ctypes.c_void_p(h), 4)  # SW_SHOWNOACTIVATE restore
            u32.SetWindowPos(ctypes.c_void_p(h), ctypes.c_void_p(-2), pos[0], pos[1], size[0], size[1], 0x0010)  # SWP_NOACTIVATE, HWND_NOTOPMOST
        return p.pid, port, path
    if method == "c":  # harness-only, <=3 s, guaranteed unlock
        args += [f"--window-position={pos[0]},{pos[1]}", f"--window-size={size[0]},{size[1]}", "about:blank"]
        u32.LockSetForegroundWindow(1)  # LSFW_LOCK
        t0 = time.time()
        try:
            p = subprocess.Popen(args, startupinfo=si, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); fgguard.own(p.pid)
            port, path = _port(prof)
            while time.time() - t0 < 3.0: time.sleep(0.1)
        finally:
            u32.LockSetForegroundWindow(2)  # LSFW_UNLOCK
        return p.pid, port, path
    raise ValueError(method)
