import sys, os, json, time, ctypes, subprocess
sys.path.insert(0, __import__('os').path.dirname(__import__('os').path.abspath(__file__)))
import fgguard
u32 = ctypes.windll.user32
def hwnd_of_pid(pid):
    res = []
    EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def cb(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(h, ctypes.byref(p))
        if p.value == pid and u32.GetWindow(h, 4) == 0 and u32.IsWindowVisible(h): res.append(h)
        return True
    for _ in range(100):
        u32.EnumWindows(EP(cb), 0)
        if res: return res[0]
        time.sleep(0.1)
    return None

def launch(exe, args, wait_title=None):
    import tempfile
    d = os.path.join((__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\runs"), "r2_%d" % int(time.time() * 1000)); os.makedirs(d, exist_ok=True)
    p = subprocess.Popen([exe] + [a.replace("{dir}", d) for a in args])
    fgguard.own(p.pid)
    for _ in range(200):
        if os.path.exists(d + r"\state.json"): break
        time.sleep(0.05)
    return p, d

def state(d):
    for _ in range(5):
        try: return json.load(open(d + r"\state.json", encoding="utf8"))
        except Exception: time.sleep(0.05)
    return {}

