import json, os, subprocess, sys, time, ctypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
from cuaclient import Daemon, prog
import m10_holdout_v2 as H
d = Daemon("m10wp2", fault=False)
pid = H.wmi_launch('"%s"' % H.WORDPAD, 7); fgguard.own(pid); time.sleep(2.5); d.allow(pid)
win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
r = d.run(prog(win, [{"id":"a","op":"set_value","target":{"role":"Document"},"value":"hello wp"}], delivery="background")); print(r["status"])
time.sleep(0.5)
hs = []
def child(h, _):
    cl = ctypes.create_unicode_buffer(64); H.u32.GetClassNameW(ctypes.c_void_p(h), cl, 64); hs.append((h, cl.value)); return True
def top(h, _):
    p = ctypes.c_ulong(); H.u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
    if p.value == pid: H.u32.EnumChildWindows(ctypes.c_void_p(h), H.EP(child), 0)
    return True
H.u32.EnumWindows(H.EP(top), 0)
print([x for x in hs if "rich" in x[1].lower() or "edit" in x[1].lower()])
for h, c in hs:
    if "rich" in c.lower():
        n = ctypes.c_size_t(0); H.u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x000E, 0, 0, 2, 2000, ctypes.byref(n)); print(h, c, "len", n.value)
print(repr(H.win_text(pid, "richedit50w")))
subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
