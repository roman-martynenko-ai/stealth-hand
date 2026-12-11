"""Foreground guard, imported by every bench (cuaclient / baseline / m2_browser / m8_chrome import it).
 1. Every subprocess started by a harness gets STARTUPINFO wShowWindow=SW_SHOWNOACTIVATE (never an activating launch).
 2. An EVENT_SYSTEM_FOREGROUND hook records every foreground change for the whole run. A STEAL = the new foreground window belongs to a
    harness-owned process (fixture exes, runtime exes, harness python/node, or a pid registered with own()). Changes caused by the human are
    counted separately and are not steals.
 3. At exit one record is appended to reports/raw/fg_monitor.jsonl: {script, changes, steals, owned_events:[...]}; a tripwire message is printed
    on the first steal (the run is NOT stopped here, the count is the evidence).
Never calls SetForegroundWindow / SetFocus / ShowWindow."""
import atexit, ctypes, json, os, subprocess, sys, threading, time
from ctypes import wintypes
u32 = ctypes.windll.user32; k32 = ctypes.windll.kernel32
u32.GetForegroundWindow.restype = ctypes.c_void_p
OWN_EXE = {"fixture.exe", "fixturewpf.exe", "canvasfixture.exe", "cua-daemon.exe", "cua-vision.exe", "cua-mcp.exe", "node.exe", "python.exe", "pythonw.exe", "chrome-headless-shell.exe"}
_own_pids = set(); EV = []; _started = False; _t0 = time.time()

def own(pid): _own_pids.add(int(pid))

def _pid_of(h):
    p = ctypes.c_ulong(0)
    if h: u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
    return p.value

def _exe(pid):
    h = k32.OpenProcess(0x1000, False, pid)
    if not h: return ""
    buf = ctypes.create_unicode_buffer(520); n = wintypes.DWORD(520)
    ok = k32.QueryFullProcessImageNameW(ctypes.c_void_p(h), 0, buf, ctypes.byref(n)); k32.CloseHandle(ctypes.c_void_p(h))
    return os.path.basename(buf.value).lower() if ok else ""

_steps = []; _inflight = []
def note_start(name): _inflight[:] = [name]; _steps.append(dict(name=name, route=None, t=round(time.time() - _t0, 3)))
def note_end(route, status=None):
    _inflight[:] = []
    if _steps: _steps[-1].update(route=route, status=status)

class _LII(ctypes.Structure): _fields_ = [("cbSize", wintypes.UINT), ("dwTime", wintypes.DWORD)]
def last_input_age():
    i = _LII(); i.cbSize = ctypes.sizeof(_LII)
    if not u32.GetLastInputInfo(ctypes.byref(i)): return 9999.0
    return (ctypes.windll.kernel32.GetTickCount() - i.dwTime) / 1000.0

def _run(ready):
    PROC = ctypes.WINFUNCTYPE(None, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_long, ctypes.c_long, wintypes.DWORD, wintypes.DWORD)
    def cb(hh, ev, hwnd, io, ic, th, ms):
        pid = _pid_of(hwnd or 0); exe = _exe(pid) if pid else ""
        steal = pid in _own_pids or exe in OWN_EXE
        cls = ctypes.create_unicode_buffer(128); u32.GetClassNameW(ctypes.c_void_p(hwnd or 0), cls, 128); ttl = ctypes.create_unicode_buffer(128); u32.GetWindowTextW(ctypes.c_void_p(hwnd or 0), ttl, 128)
        tid = u32.GetWindowThreadProcessId(ctypes.c_void_p(hwnd or 0), ctypes.byref(ctypes.c_ulong(0)))
        EV.append(dict(t=round(time.time() - _t0, 3), pid=pid, tid=tid, hwnd=int(hwnd or 0), exe=exe, steal=bool(steal), cls=cls.value, title=ttl.value[:40],
                       input_age_s=last_input_age(), human_le2s=last_input_age() <= 2.0, in_flight=list(_inflight), last_steps=list(_steps)[-3:]))
        _ev = EV[-1]
        if steal and _ev["human_le2s"] and not _ev["in_flight"]:
            _ev["steal"] = False; _ev["attributed"] = "human_input"  # user input within 2 s and no runtime step in flight: not a runtime steal
            steal = False
        if steal:
            print(f"[fgguard] STEAL: foreground -> {exe} pid {pid}", file=sys.stderr, flush=True)
            if os.environ.get("CUA_FG_ABORT", "1") == "1":
                _report()
                for q in list(_own_pids) + [pid]: subprocess.run(['taskkill','/PID',str(q),'/T','/F'], capture_output=True)
                os._exit(97)  # first steal aborts the whole run (launch time included)
    global _cb; _cb = PROC(cb)
    u32.SetWinEventHook.restype = ctypes.c_void_p
    u32.SetWinEventHook(3, 3, None, _cb, 0, 0, 0); ready.set(); msg = wintypes.MSG()
    while u32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
        u32.TranslateMessage(ctypes.byref(msg)); u32.DispatchMessageW(ctypes.byref(msg))

def _report():
    steals = [e for e in EV if e["steal"]]
    rec = dict(script=os.path.basename(sys.argv[0]), argv=sys.argv[1:], wall_s=round(time.time() - _t0, 1), changes=len(EV), steals=len(steals), human_changes=len(EV) - len(steals), steal_events=steals[:20])
    try:
        with open((__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\reports\raw\fg_monitor.jsonl"), "a", encoding="utf8") as f: f.write(json.dumps(rec) + "\n")
    except Exception: pass

# ---- resource hygiene: leftover sweep, caps, RAM gate, kill-tree on exit/abort/signal
BUILD = "e:" + chr(92) + "cua-runtime" + chr(92) + "build" + chr(92)
MAX_FIXTURES, MAX_CHROME, MIN_FREE_GB = 2, 1, 1.0
def _proc_kind(p):
    try:
        exe = (p.exe() or "").lower()
        if exe.startswith(BUILD): return "fixture"
        if os.path.basename(exe) == "chrome.exe":
            cl = p.cmdline()
            if "chrome-test" in " ".join(cl).lower() and not any(x.startswith("--type=") for x in cl): return "chrome"
    except Exception: pass
    return None
def live_counts():
    import psutil
    c = dict(fixture=0, chrome=0)
    for p in psutil.process_iter():
        k = _proc_kind(p)
        if k: c[k] += 1
    return c
def kill_tree(pid):
    try: subprocess.run(["taskkill", "/PID", str(int(pid)), "/T", "/F"], capture_output=True, timeout=20)
    except Exception: pass
def sweep_leftovers():
    """Kill fixtures under <repo>/build and chrome-test instances left over by earlier runs (nothing else)."""
    import psutil
    n = 0
    for p in psutil.process_iter():
        if _proc_kind(p) and p.pid != os.getpid(): kill_tree(p.pid); n += 1
    _gatelog(dict(ev="sweep_leftovers", killed=n)); return n
def _gatelog(rec):
    rec.update(t=round(time.time() - _t0, 1), script=os.path.basename(sys.argv[0]))
    try:
        with open((__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\reports\raw\resource_gate.jsonl"), "a", encoding="utf8") as f: f.write(json.dumps(rec) + chr(10))
    except Exception: pass
class _MS(ctypes.Structure): _fields_ = [("dwLength", wintypes.DWORD), ("dwMemoryLoad", wintypes.DWORD)] + [(n, ctypes.c_ulonglong) for n in ("ullTotalPhys", "ullAvailPhys", "ullTotalPageFile", "ullAvailPageFile", "ullTotalVirtual", "ullAvailVirtual", "ullAvailExtendedVirtual")]
def free_gb():
    """GlobalMemoryStatusEx.ullAvailPhys (includes standby cache)."""
    m = _MS(); m.dwLength = ctypes.sizeof(_MS); ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(m)); return m.ullAvailPhys / 2**30
def gate_launch(kind):
    """Before every fixture/chrome launch: RAM >= 1 GB (wait, log), at most 2 fixtures and 1 chrome-test alive."""
    waited = 0
    while free_gb() < MIN_FREE_GB:
        if waited == 0: _gatelog(dict(ev="ram_wait", kind=kind, free_gb=round(free_gb(), 2)))
        time.sleep(10); waited += 10
        if waited > 900: _gatelog(dict(ev="ram_giveup", kind=kind)); raise RuntimeError("host RAM below 1 GB for 15 min: refusing to launch")
    c = live_counts(); cap = MAX_FIXTURES if kind == "fixture" else MAX_CHROME
    for _ in range(40):  # a just-killed process tree needs a moment to disappear
        if c[kind] < cap: break
        time.sleep(0.25); c = live_counts()
    _gatelog(dict(ev="launch", kind=kind, alive_before=c, free_gb=round(free_gb(), 2), waited_s=waited))
    assert c[kind] < cap, "resource cap exceeded: %s alive=%d cap=%d" % (kind, c[kind], cap)
def _kill_all_owned():
    for q in list(_own_pids): kill_tree(q)
def _on_signal(sig, frm): _kill_all_owned(); os._exit(130)

if os.environ.get("CUA_FIXTURE_NOACT_FORCE") == "1": os.environ["CUA_FIXTURE_NOACT"] = "1"  # background runs: fixtures get WS_EX_NOACTIVATE

def start():
    global _started
    if _started: return
    _started = True
    ev = threading.Event(); threading.Thread(target=_run, args=(ev,), daemon=True).start(); ev.wait(5)
    _orig = subprocess.Popen
    class NoActPopen(_orig):
        def __init__(self, *a, **kw):
            if kw.get("startupinfo") is None:
                si = subprocess.STARTUPINFO(); si.dwFlags |= 1; si.wShowWindow = 4; kw["startupinfo"] = si  # SW_SHOWNOACTIVATE
            exe = str((a[0][0] if a and isinstance(a[0], (list, tuple)) else a[0] if a else "")).lower()
            kind = "fixture" if exe.startswith(BUILD) else "chrome" if exe.endswith("chrome.exe") else None
            if kind: gate_launch(kind)
            super().__init__(*a, **kw)
            if kind: own(self.pid)
    subprocess.Popen = NoActPopen
    atexit.register(_kill_all_owned); atexit.register(_report)
    import signal
    for sg in ("SIGINT", "SIGTERM", "SIGBREAK"):
        try: signal.signal(getattr(signal, sg), _on_signal)
        except Exception: pass
    sweep_leftovers()

def user_idle_s():
    class LII(ctypes.Structure): _fields_ = [("cbSize", wintypes.UINT), ("dwTime", wintypes.DWORD)]
    li = LII(); li.cbSize = ctypes.sizeof(LII)
    if not u32.GetLastInputInfo(ctypes.byref(li)): return 0.0
    return max(0, (k32.GetTickCount() - li.dwTime)) / 1000.0

def require_physical_ok(min_idle_s=120):
    """Gate for every harness path that takes the foreground or injects physical input (SetForegroundWindow, SendInput, keybd_event).
    Disabled by default: needs CUA_ALLOW_PHYSICAL=1 AND the human idle for min_idle_s. Otherwise the run exits before touching anything."""
    if os.environ.get("CUA_ALLOW_PHYSICAL") != "1":
        sys.exit("fgguard: physical input / foreground-taking is disabled (set CUA_ALLOW_PHYSICAL=1 only when the user is away)")
    idle = user_idle_s()
    if idle < min_idle_s:
        sys.exit(f"fgguard: user active (idle {idle:.0f}s < {min_idle_s}s), refusing physical input / foreground")

start()
