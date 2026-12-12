"""Control experiment: does the TARGET APP activate itself when it receives ordinary input, with no Stealth Hand involved?
Sends (a) a posted WM_LBUTTONDOWN/UP from Python, (b) UIA InvokePattern and ValuePattern from a stock .NET UIA client (PowerShell),
to a background fixture and records EVENT_SYSTEM_FOREGROUND events, with the foreground lock off (default) and on (--lock)."""
import argparse, ctypes, json, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
from m7_background import *

def _cls(h):
    c = ctypes.create_unicode_buffer(128); u32.GetClassNameW(ctypes.c_void_p(h), c, 128); return c.value

def run(lock):
    if lock:
        import fgguard; fgguard.require_physical_ok()  # the foreground lock is system-wide: only when the user is away
    out = []
    mon = FgMonitor(); B.FIXTURE = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\Fixture.exe")
    for how in ("post_msg", "bm_click", "wm_settext", "wm_char", "observe_only"):
        fx = NPFixture(7100 + len(out), "winforms"); time.sleep(0.8)
        man = fx.man; b = man["buttons"][2]; tb = man["textbox"]
        if lock:
            lock_ok = bool(u32.LockSetForegroundWindow(1))
        else: lock_ok = None
        fg0 = pid_of(u32.GetForegroundWindow()); mark = len(FgMonitor.EV)
        if how in ("post_msg", "bm_click", "wm_settext", "wm_char"):
            res = []; EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
            def cb(h, _):
                t = ctypes.create_unicode_buffer(256); u32.GetWindowTextW(ctypes.c_void_p(h), t, 256)
                if t.value == (b["label"] if how in ("post_msg", "bm_click") else tb["label"]) or (how in ("wm_settext", "wm_char") and ctypes.create_unicode_buffer(64) and _cls(h).startswith("WindowsForms10.EDIT")): res.append(h)
                return True
            u32.EnumChildWindows(ctypes.c_void_p(fx.hwnd), EP(cb), 0); h = res[0]
            r = wintypes.RECT(); u32.GetClientRect(ctypes.c_void_p(h), ctypes.byref(r)); lp = ((r.bottom // 2) << 16) | (r.right // 2)
            if how == "post_msg": u32.PostMessageW(ctypes.c_void_p(h), 0x0201, 1, lp); u32.PostMessageW(ctypes.c_void_p(h), 0x0202, 0, lp)
            elif how == "bm_click": u32.PostMessageW(ctypes.c_void_p(h), 0x00F5, 0, 0)
            elif how == "wm_settext": u32.SendMessageW(ctypes.c_void_p(h), 0x000C, 0, ctypes.c_wchar_p("ctl"))
            else:
                for ch in "ctl": u32.PostMessageW(ctypes.c_void_p(h), 0x0102, ord(ch), 1)
        elif False:
            ps = ("Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes; $r=[System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]%d);"
                  "$c=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty,'%s');"
                  "$e=$r.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$c);" % (fx.hwnd, b["label"] if how == "uia_invoke" else tb["label"]))
            ps += ("$e.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()" if how == "uia_invoke" else
                   "$e.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('ctl')")
            subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60)
        time.sleep(0.6)
        evs = FgMonitor.EV[mark:]; st = fx.state()
        out.append(dict(how=how, lock=lock, lock_ok=lock_ok, fg_pid_before=fg0, fixture_pid=fx.pid, fg_events=len(evs), fg_events_fixture=sum(1 for e in evs if e[2] == fx.pid),
                        effect=bool(st.get("clicks") or st.get("values", {}).get("text"))))
        u32.LockSetForegroundWindow(2); fx.close()
    return out

if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("--lock", action="store_true"); ap.add_argument("--out", required=True); a = ap.parse_args()
    try: res = run(a.lock)
    finally: u32.LockSetForegroundWindow(2)
    open(a.out, "w", encoding="utf8").write("\n".join(json.dumps(r) for r in res) + "\n"); [print(r) for r in res]
