"""dev#12: launch an app (WMI, SW=<sw>) and poll the foreground window every 20 ms for 5 s; no fgguard abort. Prints events and pid."""
import ctypes, ctypes.wintypes as W, subprocess, sys, time, json
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m10_holdout_v2 as H
u=ctypes.windll.user32
def info(h):
    p=W.DWORD(); u.GetWindowThreadProcessId(h, ctypes.byref(p)); c=ctypes.create_unicode_buffer(64); u.GetClassNameW(h,c,64); return (h,p.value,c.value)
cmd, sw = sys.argv[1], int(sys.argv[2])
fg0=info(u.GetForegroundWindow()); pid=H.wmi_launch(cmd, sw); ev=[]; last=fg0[0]; t0=time.time()
while time.time()-t0<5:
    c=u.GetForegroundWindow()
    if c!=last: ev.append((round(time.time()-t0,2),)+info(c)); last=c
    time.sleep(0.02)
print(json.dumps(dict(cmd=cmd,sw=sw,pid=pid,fg0=fg0,events=ev)))
