import fgguard, ctypes, subprocess, time, os, sys
from ctypes import wintypes
u=ctypes.windll.user32; u.GetWindowLongPtrW.restype=ctypes.c_ssize_t; u.SetWindowLongPtrW.restype=ctypes.c_ssize_t
u.SetWindowLongPtrW.argtypes=[wintypes.HWND,ctypes.c_int,ctypes.c_ssize_t]; u.GetWindowLongPtrW.argtypes=[wintypes.HWND,ctypes.c_int]
d=(__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\runs\probe_%d")%int(time.time()); os.makedirs(d)
p=subprocess.Popen([(__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\FixtureWpf.exe"),"--seed","5","--dir",d]); time.sleep(3)
hs=[]
cb=ctypes.WINFUNCTYPE(ctypes.c_bool,wintypes.HWND,wintypes.LPARAM)(lambda h,l:(hs.append(h) if True else 0) or True)
pid=ctypes.c_ulong()
@ctypes.WINFUNCTYPE(ctypes.c_bool,wintypes.HWND,wintypes.LPARAM)
def f(h,l):
    u.GetWindowThreadProcessId(h,ctypes.byref(pid))
    if pid.value==p.pid and u.IsWindowVisible(h): hs.append(h)
    return True
u.EnumWindows(f,0)
for h in hs:
    cur=u.GetWindowLongPtrW(h,-20); prev=u.SetWindowLongPtrW(h,-20,cur|0x08000000); print(hex(h),hex(cur),hex(prev),hex(u.GetWindowLongPtrW(h,-20)),ctypes.GetLastError())
p.kill()
