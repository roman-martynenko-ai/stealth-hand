"""PUSHKA R3 helpers: daemon with audit, no-activate launch of classic apps, window lookup, compact node dumps."""
import sys, os, time, json, subprocess
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__))); os.environ.setdefault("CUA_FG_ABORT", "0")
import fgguard
from cuaclient import Daemon, prog
ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__)))
APPS = {"notepad": r"C:\Windows\System32\notepad.exe", "wordpad": r"C:\Program Files\Windows NT\Accessories\wordpad.exe",
        "paint": r"C:\Windows\System32\mspaint.exe", "charmap": r"C:\Windows\System32\charmap.exe",
        "win32calc": r"C:\Windows\System32\win32calc.exe"}
def idle_ok(): return fgguard.user_idle_s() >= 120 and not os.path.exists(ROOT + r"\build\REVIEWER_GUI_BUSY.flag")
def launch(cmd):
    ps = "$si = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ShowWindow=[uint16]4}; (Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; ProcessStartupInformation=$si}).ProcessId" % cmd
    pid = int(subprocess.check_output(["powershell", "-NoProfile", "-Command", ps], text=True).strip()); fgguard.own(pid); return pid
def find_win(d, pid=None, title=None, tries=60):
    for _ in range(tries):
        for w in d.windows():
            if (pid is None or w.get("pid") == pid) and (title is None or title.lower() in w.get("title", "").lower()) and w.get("visible", True):
                return w
        time.sleep(0.2)
    return None
def wid(w): return w.get("id") or "w%d" % w["hwnd"]
def dump(d, win, n=400, roles=None):
    r = d.observe(win, n); nodes = r.get("data", {}).get("nodes", [])
    out = []
    for x in nodes:
        if roles and x["role"] not in roles: continue
        out.append("%s|%s|%s|%s|%s" % (x["role"], x["name"][:40], x["automation_id"][:30], ",".join(p[:6] for p in x["patterns"]), (x.get("value") or "")[:20]))
    return out
def wait_idle(timeout=900):
    t = time.time()
    while time.time() - t < timeout:
        if idle_ok(): return True
        time.sleep(5)
    raise SystemExit("never idle >=120 s within %d s" % timeout)
def summarize(r):
    return {"status": r.get("status"), "reason": r.get("reason"), "steps": [(s.get("status"), s.get("reason"), bool(s.get("foreground")), s.get("fg_cause")) for s in r.get("steps", [])], "changes": str(r.get("changes"))[:300]}
