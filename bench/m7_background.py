"""BACKGROUND MODE proof. Delivery=background must never foreground/activate/focus a window and never send physical input.
Monitor: EVENT_SYSTEM_FOREGROUND hook + GetForegroundWindow before/after every step. A violation is a foreground/activation
change whose new foreground window belongs to the fixture / occluder / runtime process tree. Foreground changes caused by
anything else (the human) are counted separately and are not violations.
Oracle for every effect = the fixture's own state.json (never the runtime).
Usage: python bench/m7_background.py --seeds 701-710 --out reports/raw/m7_bg.jsonl [--cond visible,occluded,minimized] [--toolkits winforms,wpf]"""
import os, argparse, ctypes, json, subprocess, sys, threading, time
from ctypes import wintypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B
from cuaclient import Daemon, prog
import m1_bench as M
import fgguard
now = time.perf_counter
u32 = ctypes.windll.user32; k32 = ctypes.windll.kernel32
u32.GetForegroundWindow.restype = ctypes.c_void_p

# ---- launch fixtures without activation (the harness must not steal focus either)
_Popen = subprocess.Popen
def _noact_popen(*a, **kw):
    si = subprocess.STARTUPINFO(); si.dwFlags |= 1; si.wShowWindow = 4  # SW_SHOWNOACTIVATE
    kw["startupinfo"] = si
    return _Popen(*a, **kw)
B.subprocess.Popen = _noact_popen

def pid_of(h):
    p = ctypes.c_ulong(0)
    if h: u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
    return p.value

def tree_pids(root):
    """root pid + all descendants (toolhelp snapshot)."""
    class PE(ctypes.Structure):
        _fields_ = [("dwSize", wintypes.DWORD), ("cntUsage", wintypes.DWORD), ("th32ProcessID", wintypes.DWORD), ("th32DefaultHeapID", ctypes.c_void_p),
                    ("th32ModuleID", wintypes.DWORD), ("cntThreads", wintypes.DWORD), ("th32ParentProcessID", wintypes.DWORD), ("pcPriClassBase", ctypes.c_long),
                    ("dwFlags", wintypes.DWORD), ("szExeFile", ctypes.c_wchar * 260)]
    k32.CreateToolhelp32Snapshot.restype = ctypes.c_void_p
    s = k32.CreateToolhelp32Snapshot(2, 0); pe = PE(); pe.dwSize = ctypes.sizeof(PE); par = {}
    ok = k32.Process32FirstW(ctypes.c_void_p(s), ctypes.byref(pe))
    while ok:
        par[pe.th32ProcessID] = pe.th32ParentProcessID; ok = k32.Process32NextW(ctypes.c_void_p(s), ctypes.byref(pe))
    k32.CloseHandle(ctypes.c_void_p(s))
    out = {root}; ch = True
    while ch:
        ch = False
        for p, pp in par.items():
            if pp in out and p not in out: out.add(p); ch = True
    return out

class FgMonitor:
    EV = []
    def __init__(self):
        self.ready = threading.Event(); threading.Thread(target=self._run, daemon=True).start(); self.ready.wait(5)
    def _run(self):
        PROC = ctypes.WINFUNCTYPE(None, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_long, ctypes.c_long, wintypes.DWORD, wintypes.DWORD)
        def cb(hh, ev, hwnd, io, ic, th, ms): FgMonitor.EV.append((now(), hwnd or 0, pid_of(hwnd or 0)))
        self._cb = PROC(cb)
        u32.SetWinEventHook.restype = ctypes.c_void_p
        self.h = u32.SetWinEventHook(3, 3, None, self._cb, 0, 0, 0)  # EVENT_SYSTEM_FOREGROUND, out of context
        self.ready.set(); msg = wintypes.MSG()
        while u32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
            u32.TranslateMessage(ctypes.byref(msg)); u32.DispatchMessageW(ctypes.byref(msg))

def idle_s():
    class L(ctypes.Structure): _fields_ = [("cb", ctypes.c_uint), ("t", ctypes.c_uint)]
    l = L(8, 0); u32.GetLastInputInfo(ctypes.byref(l)); return (k32.GetTickCount() - l.t) / 1000

class Cursor(ctypes.Structure): _fields_ = [("x", ctypes.c_long), ("y", ctypes.c_long)]
def cursor():
    c = Cursor(); u32.GetCursorPos(ctypes.byref(c)); return (c.x, c.y)

def topmost(h):
    """No-op: topmost pinning was removed (it is visible to the user and not needed). Kept for import compatibility."""
    return None

def above(win, ref):
    """Put `win` directly above `ref` in the z-order (SWP_NOACTIVATE|NOMOVE|NOSIZE): no topmost, no activation, the user's windows are untouched."""
    prev = u32.GetWindow(ctypes.c_void_p(ref), 3)  # GW_HWNDPREV
    ins = ctypes.c_void_p(prev) if prev else ctypes.c_void_p(0)  # HWND_TOP if nothing is above
    u32.SetWindowPos(ctypes.c_void_p(win), ins, 0, 0, 0, 0, 0x1 | 0x2 | 0x10)

def occlude(target_hwnd, occ_hwnd):
    """Occluder (harness-owned, never activated) placed directly above the target; verified by WindowFromPoint on three points."""
    r = wintypes.RECT(); u32.GetWindowRect(ctypes.c_void_p(target_hwnd), ctypes.byref(r))
    u32.SetWindowPos(ctypes.c_void_p(occ_hwnd), None, r.left - 40, r.top - 40, r.right - r.left + 80, r.bottom - r.top + 80, 0x10 | 0x4)
    above(occ_hwnd, target_hwnd); time.sleep(0.3)
    cx, cy = (r.left + r.right) // 2, (r.top + r.bottom) // 2
    res = True
    for px, py in ((r.left + 5, r.top + 5), (cx, cy), (r.right - 5, r.bottom - 5)):
        top = u32.WindowFromPoint(wintypes.POINT(px, py)); top = pid_of(top)
        res = res and top == pid_of(occ_hwnd)
    return res

def tasks(man, toolkit, hunt=False):
    b = man["buttons"]; tb = man["textbox"]; ck = man["checkboxes"]; cmb = man["combo"]; lst = man["list"]; sl = man["slider"]
    S = lambda d, role: M.sel_id(d["id"], role)
    T = []
    def add(op, name, steps, values=None, clicks=None, kind="effect"):
        T.append(dict(op=op, name=name, steps=steps, values=values or {}, clicks=clicks or {}, kind=kind))
    add("invoke", "invoke_button", [M.step("a", "invoke", S(b[2], "Button"), expect=M.ex_status("ev=click;" + b[2]["label"]))], clicks={b[2]["id"]: 1})
    add("set_value", "set_text", [M.step("a", "set_value", S(tb, "Edit"), value="bg text")], values={"text": "bg text"})
    add("ensure_toggle", "toggle", [M.step("a", "ensure_toggle", S(ck[0], "CheckBox"), state=True)], values={"check:" + ck[0]["id"]: "true"})
    it = lst["items"][3]
    add("select_list", "select_list", [M.step("a", "select", M.sel_name(it, "ListItem", {"automation_id": lst["id"]}), expect=M.ex_status("ev=list;" + it), deadline_ms=3000)], values={"list": it})
    ci = cmb["items"][2]
    add("select_combo", "select_combo", [M.step("a", "select", S(cmb, "ComboBox"), item=ci, expect=M.ex_status("ev=combo;" + ci), deadline_ms=3000)], values={"combo": ci})
    add("set_value_range", "slider", [M.step("a", "set_value", S(sl, "Slider"), value="63")], values={"slider": "63"})
    add("click", "click_button", [M.step("a", "click", S(b[1], "Button"), expect=M.ex_status("ev=click;" + b[1]["label"]))], clicks={b[1]["id"]: 1})
    add("type", "type_text", [M.step("a", "type", S(tb, "Edit"), value="xyz", expect={"value_equals": "bg textxyz"})], values={"text": "bg textxyz"}, kind="type")
    add("shortcut", "key_space_button", [M.step("a", "shortcut", S(b[0], "Button"), keys="space", expect=M.ex_status("ev=click;" + b[0]["label"]))], clicks={b[0]["id"]: 1}, kind="may_noeffect")
    add("shortcut_mod", "ctrl_a", [M.step("a", "shortcut", S(tb, "Edit"), keys="ctrl+a")], kind="must_block")
    add("drag", "drag", [M.step("a", "drag", S(b[3], "Button"), to=S(b[4], "Button"))], kind="must_block")
    add("focus", "focus", [M.step("a", "focus", S(tb, "Edit"))], kind="must_block")
    if hunt:  # P1 false-success hunt: ops whose default verify could pass on display-only state. Oracle = app events (values).
        ci = cmb["items"][3]; li = lst["items"][5]; rad = man.get("radios", {}).get("items", [])
        add("set_value", "h_setvalue_combo", [M.step("a", "set_value", S(cmb, "ComboBox"), value=ci)], values={"combo": ci}, kind="hunt")
        add("set_value", "h_setvalue_list", [M.step("a", "set_value", S(lst, "List"), value=li)], values={"list": li}, kind="hunt")
        add("set_value", "h_setvalue_checkbox", [M.step("a", "set_value", S(ck[1], "CheckBox"), value="true")], values={"check:" + ck[1]["id"]: "true"}, kind="hunt")
        add("set_value", "h_setvalue_button", [M.step("a", "set_value", S(b[3], "Button"), value="zz")], kind="hunt")
        add("select", "h_select_combo_noitem", [M.step("a", "select", S(cmb, "ComboBox"))], values={}, kind="hunt")
        add("select", "h_select_combo_default_expect", [M.step("a", "select", S(cmb, "ComboBox"), item=ci)], values={"combo": ci}, kind="hunt")
        add("select", "h_select_list_default_expect", [M.step("a", "select", M.sel_name(li, "ListItem", {"automation_id": lst["id"]}), deadline_ms=3000)], values={"list": li}, kind="hunt")
        add("expand", "h_expand_combo", [M.step("a", "expand", S(cmb, "ComboBox"))], kind="hunt")
        if rad:
            add("ensure_toggle", "h_toggle_radio", [M.step("a", "ensure_toggle", S(rad[1], "RadioButton"), state=True)], values={"radio": rad[1]["label"]}, kind="hunt")
            add("select", "h_select_radio", [M.step("a", "select", S(rad[2], "RadioButton"))], values={"radio": rad[2]["label"]}, kind="hunt")
            add("invoke", "h_invoke_radio", [M.step("a", "invoke", S(rad[0], "RadioButton"))], values={"radio": rad[0]["label"]}, kind="hunt")
        add("invoke", "h_invoke_checkbox", [M.step("a", "invoke", S(ck[2], "CheckBox"))], values={"check:" + ck[2]["id"]: "true"}, kind="hunt")
        add("set_value_range", "h_slider_range_edge", [M.step("a", "set_value", S(sl, "Slider"), value="100")], values={"slider": "100"}, kind="hunt")
    return T


class NPFixture(B.Fixture):
    """Fixture launched through WMI Win32_Process.Create: parent = WmiPrvSE, not a child of the foreground process, so it has
    no foreground-activation privilege inherited from this harness (the control showed a harness child may self-activate)."""
    def __init__(self, seed, tag):
        self.seed = seed; self.dir = os.path.join(B.ROOT, "build", "runs", f"{tag}_s{seed}_{int(time.time()*1000)}"); os.makedirs(self.dir, exist_ok=True)
        fgguard.gate_launch('fixture'); t0 = now()
        cmd = '"%s" --seed %d --dir "%s"%s' % (B.FIXTURE, seed, self.dir, " --noact" if os.environ.get("M7_NOACT") == "1" else "")
        ps = "(Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; CurrentDirectory='%s'}).ProcessId" % (cmd.replace("'", "''"), os.path.dirname(B.FIXTURE))
        r = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60)
        assert r.stdout.strip(), ("cim_create_failed", r.stderr[:300], cmd); self.pid = int(r.stdout.strip().splitlines()[-1]); self.p = None; fgguard.own(self.pid)
        for _ in range(200):
            if os.path.exists(self.dir + r"\state.json"): break
            time.sleep(0.05)
        time.sleep(0.2); self.launch_ms = (now() - t0) * 1000
        self.man = json.load(open(self.dir + r"\manifest.json", encoding="utf8")); self.hwnd = self._hwnd()
    def close(self):
        try: subprocess.run(["taskkill", "/PID", str(self.pid), "/T", "/F"], capture_output=True, timeout=20)
        except Exception: pass

def classify(t, r, ok, bad, claimed, unchanged=False):
    st = r.get("status"); steps = r.get("steps") or [{}]; reason = (steps[0].get("reason") or r.get("reason") or "")
    if t["kind"] == "must_block":
        if st == "blocked" and "needs_foreground" in reason and ok and not bad: return "blocked_honest"
        if claimed: return "false_success"
        return "wrong_reason" if ok and not bad else "wrong_target"
    if claimed and not ok: return "false_success"
    if bad: return "wrong_target"
    if claimed and ok: return "supported"
    if st == "blocked" and "needs_foreground" in reason: return "blocked_honest"
    return "failed_honest" if (ok or unchanged) else "failed_with_effect"  # unchanged = app state identical to baseline (no side effect)

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--seeds", default="701-710"); ap.add_argument("--out", required=True)
    ap.add_argument("--cond", default="visible,occluded,minimized"); ap.add_argument("--toolkits", default="winforms,wpf"); ap.add_argument("--delivery", default="background"); ap.add_argument("--only", default=""); ap.add_argument("--hunt", action="store_true")
    a = ap.parse_args(); lo, hi = (int(x) for x in a.seeds.split("-"))
    mon = FgMonitor(); d = Daemon("m7bg", fault=False); out = open(a.out, "w", encoding="utf8")
    for toolkit in a.toolkits.split(","):
        B.FIXTURE = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\FixtureWpf.exe") if toolkit == "wpf" else (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\Fixture.exe")
        for cond in a.cond.split(","):
            for seed in range(lo, hi + 1):
                print('[m7] launch', toolkit, cond, seed, round(time.time(),2), file=sys.stderr, flush=True); fx = NPFixture(seed, toolkit); occ = None; print('[m7] launched', round(time.time(),2), file=sys.stderr, flush=True)
                try:
                    time.sleep(3.0)  # let startup self-activation settle (launch is not a runtime action)
                    d.allow(fx.pid); win = [w for w in d.windows() if w["pid"] == fx.pid][0]["id"]; print('[m7] %s', round(time.time(),2), file=sys.stderr, flush=True)
                    B.FIXTURE, keep = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\Fixture.exe"), B.FIXTURE; occ = NPFixture(seed + 5000, "occ"); B.FIXTURE = keep; time.sleep(0.8); print('[m7] %s', round(time.time(),2), file=sys.stderr, flush=True)
                    occ_ok = None
                    if cond == "occluded":
                        occ_ok = occlude(fx.hwnd, occ.hwnd)
                    else:
                        u32.SetWindowPos(ctypes.c_void_p(occ.hwnd), ctypes.c_void_p(0), 20, 20, 300, 200, 0x10)
                        if cond == "visible":
                            topmost(fx.hwnd); time.sleep(0.2); rr = wintypes.RECT(); u32.GetWindowRect(ctypes.c_void_p(fx.hwnd), ctypes.byref(rr))
                            occ_ok = pid_of(u32.WindowFromPoint(wintypes.POINT((rr.left + rr.right) // 2, (rr.top + rr.bottom) // 2))) == fx.pid  # here: "visible_verified"
                        if cond == "minimized":
                            u32.ShowWindow(ctypes.c_void_p(fx.hwnd), 7); time.sleep(0.3)  # SW_SHOWMINNOACTIVE
                    time.sleep(0.4)
                    anchor_fg = pid_of(u32.GetForegroundWindow()) == occ.pid  # informational only
                    for t in [x for x in tasks(fx.man, toolkit, a.hunt) if not a.only or x["name"] in a.only.split(",")]:
                        st0 = fx.state(); ev, ec = M.apply_expected(st0, t)
                        fg0 = u32.GetForegroundWindow(); c0 = cursor(); mark = len(FgMonitor.EV); idle0 = idle_s()
                        print('[m7] task', t['name'], round(time.time(),2), file=sys.stderr, flush=True); fgguard.note_start(t['name']); t_ = now(); r = d.run(prog(win, t["steps"], delivery=a.delivery)); wall = (now() - t_) * 1000; fgguard.note_end(str(r)[:200] if not isinstance(r, dict) else str(r.get('steps', r))[:300])
                        time.sleep(0.25)
                        fg1 = u32.GetForegroundWindow(); evs = FgMonitor.EV[mark:]; c1 = cursor(); idle1 = idle_s(); step_el = now() - t_
                        own = tree_pids(d.p.pid) | {fx.pid} | ({occ.pid} if occ else set())
                        own.discard(__import__("os").getpid())
                        viol = [e for e in evs if e[2] in own] + ([(0, fg1, pid_of(fg1))] if fg1 != fg0 and pid_of(fg1) in own else [])
                        foreign = [e for e in evs if e[2] not in own]
                        if t["kind"] == "must_block" or t["kind"] == "may_noeffect" and r.get("status") not in M.SUCCESS:
                            ok = fx.state().get("values") == st0.get("values") and fx.state().get("clicks") == st0.get("clicks"); st = fx.state()
                        else:
                            ok, st = M.oracle(fx, ev, ec)
                        if t["kind"] in ("must_block",): ev, ec = st0.get("values"), st0.get("clicks"); ok = st.get("values") == ev and st.get("clicks") == ec
                        bad = M.collateral(st0, st, ev, ec) if not ok else []
                        claimed = r.get("status") in M.SUCCESS
                        diff = {k: [st0.get(sc, {}).get(k), st.get(sc, {}).get(k)] for sc in ("values", "clicks") for k in set(st0.get(sc, {})) | set(st.get(sc, {})) if st0.get(sc, {}).get(k) != st.get(sc, {}).get(k)}
                        cls = classify(t, r, ok, bad, claimed, unchanged=not diff)
                        steps = r.get("steps") or [{}]
                        rec = dict(kind="action", delivery=a.delivery, toolkit=toolkit, cond=cond, occluded_verified=occ_ok, seed=seed, op=t["op"], task=t["name"], status=r.get("status"),
                                   reason=steps[0].get("reason") or r.get("reason"), pattern=(steps[0].get("pattern") or None), wall_ms=round(wall, 1), oracle_ok=ok, state_diff=diff, side_effect=steps[0].get("side_effect_state"), **{"class": cls},
                                   fg_violation=len(viol), fg_who=[('fixture' if e[2]==fx.pid else 'anchor' if (occ and e[2]==occ.pid) else 'daemon_tree') for e in viol], fg_dt_ms=[round((e[0]-t_)*1000) for e in viol], fg_foreign_changes=len(foreign), fixture_was_fg=(pid_of(fg0) == fx.pid), anchor_fg=anchor_fg, cursor_moved=(c0 != c1), user_idle_s=round(idle0, 1), user_idle_after_s=round(idle1, 1), input_during_step=bool(idle1 < step_el), cursor_moved_by=(None if c0 == c1 else 'user' if idle1 < step_el else 'runtime'))
                        out.write(json.dumps(rec) + "\n"); out.flush()
                finally:
                    fx.close()
                    if occ: occ.close()
    d.close()

if __name__ == "__main__": main()
