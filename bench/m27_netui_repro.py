"""dev#27: reproduce the mspaint 'Net UI Tool Window' foreground event seen in the R4 ours arm (R4-pt-05).
Background-only ops on the Paint ribbon (shapes gallery, ribbon popups) against OUR OWN fresh Paint instances, under fgguard (CUA_FG_ABORT=0).
For every op: records new visible 'Net UI Tool Window' top-levels of the pid, every foreground change (class/title/pid) and in_flight.
  python bench/m27_netui_repro.py --mode ops|seq --reps 50 --out reports/raw/m27_netui_repro.jsonl
mode ops: persistent instance, one op kind at a time (instance relaunched every --relaunch iterations or when a popup is left behind).
mode seq: FRESH Paint per iteration replaying the model's R4-pt-05 call sequence (observe, resolve missing, resolve Shapes, expand Shapes, observe, resolve ListItem, collapse)."""
import argparse, ctypes, json, os, subprocess, sys, time
os.environ["CUA_FG_ABORT"] = "0"
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard
import m10_holdout_v2 as V
from cuaclient import Daemon, prog
u32 = ctypes.windll.user32
u32.GetForegroundWindow.restype = ctypes.c_void_p
U = lambda s: s.encode().decode("unicode_escape")
N_SHAPES = U("\\u0424\\u0438\\u0433\\u0443\\u0440\\u044b")          # button "Shapes" (more-shapes dropdown)
N_BRUSH = U("\\u041a\\u0438\\u0441\\u0442\\u0438")
N_OUTLINE = U("\\u041a\\u043e\\u043d\\u0442\\u0443\\u0440")
N_FILL = U("\\u0417\\u0430\\u043b\\u0438\\u0432\\u043a\\u0430")
N_SIZE = U("\\u0422\\u043e\\u043b\\u0449\\u0438\\u043d\\u0430")
N_OVAL = U("\\u041e\\u0432\\u0430\\u043b")
N_HEART = U("\\u0421\\u0435\\u0440\\u0434\\u0446\\u0435")
N_BOLT = U("\\u041c\\u043e\\u043b\\u043d\\u0438\\u044f")
N_VIEW = U("\\u0412\\u0438\\u0434")
N_MENU = U("\\u041c\\u0435\\u043d\\u044e \\u043f\\u0440\\u0438\\u043b\\u043e\\u0436\\u0435\\u043d\\u0438\\u044f")  # not used for selection, only documentation


def cls_of(h):
    b = ctypes.create_unicode_buffer(128); u32.GetClassNameW(ctypes.c_void_p(h), b, 128); return b.value


def netui(pid):
    """visible top-level windows of pid whose class is 'Net UI Tool Window' (hwnd set)"""
    res = set(); EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def cb(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid and u32.IsWindowVisible(ctypes.c_void_p(h)) and cls_of(h) == "Net UI Tool Window": res.add(h)
        return True
    u32.EnumWindows(EP(cb), 0); return res


class Ctx:
    def __init__(self, d): self.d = d; self.pid = None; self.win = None; self.n_launch = 0
    def launch(self):
        self.kill()
        self.pid = V.wmi_launch("mspaint.exe", 4); fgguard.own(self.pid); time.sleep(2.5)
        self.d.allow(self.pid); ws = [w for w in self.d.windows() if w["pid"] == self.pid]; self.win = ws[0]["id"]; self.n_launch += 1
        self.d.observe(self.win, 400)
    def kill(self):
        if self.pid:
            try: self.d.call({"cmd": "policy_revoke", "pid": self.pid})
            except Exception: pass
            subprocess.run(["taskkill", "/PID", str(self.pid), "/T", "/F"], capture_output=True); self.pid = None; time.sleep(0.3)
    def step(self, op, name=None, role=None, item=None):
        s = dict(id="s1", op=op)
        if name or role: s["target"] = {k: v for k, v in (("name", name), ("role", role)) if v}
        if item: s["item"] = item
        r = self.d.run(prog(self.win, [s], delivery="background"))
        st = r.get("steps") or [{}]
        return "%s:%s" % (st[0].get("status"), st[0].get("reason"))
    def resolve(self, name=None, role=None):
        sel = {k: v for k, v in (("name", name), ("role", role)) if v}
        r = self.d.call({"cmd": "resolve", "session": "s", "window": self.win, "selector": sel}); return str(r.get("data", r))[:60].encode("ascii", "replace").decode()
    def observe(self): r = self.d.observe(self.win, 400); return "n=%d" % len(r.get("data", {}).get("nodes", []))


import threading
def sampler(pid, seen, stop):
    while not stop.is_set():
        try: seen |= netui(pid)
        except Exception: pass
        time.sleep(0.004)


def timed(ctx, tag, fn, out, rep):
    e0 = len(fgguard.EV); n0 = netui(ctx.pid); fg0 = u32.GetForegroundWindow()
    seen = set(); stop = threading.Event(); th = threading.Thread(target=sampler, args=(ctx.pid, seen, stop), daemon=True); th.start()
    fgguard.note_start(tag)
    try: res = fn()
    except Exception as e: res = "EXC " + repr(e)[:80]
    fgguard.note_end("done"); time.sleep(0.35); stop.set(); th.join()
    n1 = netui(ctx.pid) | seen; ev = fgguard.EV[e0:]
    evs = [dict(cls=x["cls"], exe=x["exe"], title=x["title"], t=x["t"], in_flight=x["in_flight"], steal=x["steal"], human=x.get("attributed")) for x in ev if x["pid"] == ctx.pid or x["exe"] == "mspaint.exe"]
    rec = dict(tag=tag, rep=rep, launch=ctx.n_launch, res=res, netui_new=len(n1 - n0), netui_open=len(n1), fg_events=evs, fg_netui=any(x["cls"] == "Net UI Tool Window" for x in evs), fg_any_paint=bool(evs), fg_after_cls=cls_of(u32.GetForegroundWindow()) if u32.GetForegroundWindow() else "")
    out.write(json.dumps(rec, ensure_ascii=True) + "\n"); out.flush(); return rec


def ops_table(ctx):
    S = ctx
    return [
        ("observe", lambda: S.observe(), None),
        ("resolve_missing", lambda: S.resolve(name="Hexagram-672"), None),
        ("resolve_missing_listitem", lambda: S.resolve(role="ListItem", name="Hexagram-672"), None),
        ("resolve_shapes_btn", lambda: S.resolve(name=N_SHAPES), None),
        ("resolve_listitem_any", lambda: S.resolve(role="ListItem"), None),
        ("select_oval_visible", lambda: S.step("select", name=N_OVAL, role="ListItem"), None),
        ("select_heart_overflow", lambda: S.step("select", name=N_HEART, role="ListItem"), None),
        ("select_bolt_overflow", lambda: S.step("select", name=N_BOLT, role="ListItem"), None),
        ("scroll_heart", lambda: S.step("scroll", name=N_HEART, role="ListItem"), None),
        ("scroll_oval", lambda: S.step("scroll", name=N_OVAL, role="ListItem"), None),
        ("expand_shapes", lambda: S.step("expand", name=N_SHAPES, role="Button"), lambda: S.step("collapse", name=N_SHAPES, role="Button")),
        ("expand_brush_split", lambda: S.step("expand", name=N_BRUSH, role="SplitButton"), lambda: S.step("collapse", name=N_BRUSH, role="SplitButton")),
        ("expand_brush_btn", lambda: S.step("expand", name=N_BRUSH, role="Button"), lambda: S.step("collapse", name=N_BRUSH, role="Button")),
        ("expand_outline", lambda: S.step("expand", name=N_OUTLINE, role="SplitButton"), lambda: S.step("collapse", name=N_OUTLINE, role="SplitButton")),
        ("expand_fill", lambda: S.step("expand", name=N_FILL, role="SplitButton"), lambda: S.step("collapse", name=N_FILL, role="SplitButton")),
        ("expand_size", lambda: S.step("expand", name=N_SIZE, role="SplitButton"), lambda: S.step("collapse", name=N_SIZE, role="SplitButton")),
        ("expand_shapes_then_select_heart", lambda: S.step("expand", name=N_SHAPES, role="Button") + "|" + S.step("select", name=N_HEART, role="ListItem"), lambda: S.step("collapse", name=N_SHAPES, role="Button")),
        ("expand_shapes_twice_observe", lambda: S.step("expand", name=N_SHAPES, role="Button") + "|" + S.observe() + "|" + S.resolve(role="ListItem"), lambda: S.step("collapse", name=N_SHAPES, role="Button")),
        ("invoke_brush_btn", lambda: S.step("invoke", name=N_BRUSH, role="Button"), lambda: S.step("collapse", name=N_BRUSH, role="Button")),
        ("invoke_size", lambda: S.step("invoke", name=N_SIZE, role="SplitButton"), lambda: S.step("collapse", name=N_SIZE, role="SplitButton")),
        ("invoke_shapes_btn", lambda: S.step("invoke", name=N_SHAPES, role="Button"), lambda: S.step("collapse", name=N_SHAPES, role="Button")),
        ("invoke_outline", lambda: S.step("invoke", name=N_OUTLINE, role="SplitButton"), lambda: S.step("collapse", name=N_OUTLINE, role="SplitButton")),
        ("select_view_tab", lambda: S.step("select", name=N_VIEW, role="TabItem"), None),
    ]


def run_ops(ctx, reps, relaunch, out, only):
    for tag, fn, undo in ops_table(ctx):
        if only and tag not in only: continue
        for rep in range(reps):
            if ctx.pid is None or rep % relaunch == 0: ctx.launch()
            if netui(ctx.pid): ctx.launch()
            rec = timed(ctx, tag, fn, out, rep)
            if undo:
                try: undo()
                except Exception: pass
                time.sleep(0.3)
            if tag.startswith("select_view_tab"): ctx.step("select", name=U("\\u0413\\u043b\\u0430\\u0432\\u043d\\u0430\\u044f"), role="TabItem")
            print(tag, rep, rec["res"][:50], "netui_new", rec["netui_new"], "fgNetUI", rec["fg_netui"], flush=True)


def run_seq(ctx, reps, out):
    for rep in range(reps):
        ctx.launch(); S = ctx
        steps = [("observe200", lambda: S.d.observe(S.win, 200) and "ok"), ("resolve_missing", lambda: S.resolve(name="Hexagram-672")), ("resolve_shapes", lambda: S.resolve(name=N_SHAPES)),
                 ("expand_shapes", lambda: S.step("expand", name=N_SHAPES, role="Button")), ("observe400", lambda: S.observe()), ("resolve_listitem", lambda: S.resolve(role="ListItem")),
                 ("collapse_shapes", lambda: S.step("collapse", name=N_SHAPES, role="Button"))]
        for tag, fn in steps:
            time.sleep(1.0)  # model think time
            rec = timed(ctx, "seq_" + tag, fn, out, rep)
            if rec["fg_netui"] or rec["netui_new"]: print("seq", rep, tag, "netui_new", rec["netui_new"], "fgNetUI", rec["fg_netui"], flush=True)
        print("seq", rep, "done", flush=True)


if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("--mode", default="ops"); ap.add_argument("--reps", type=int, default=50); ap.add_argument("--relaunch", type=int, default=25)
    ap.add_argument("--only", default=""); ap.add_argument("--out", required=True); ap.add_argument("--exe", default=None); a = ap.parse_args()
    fgguard.start(); out = open(a.out, "a", encoding="utf8")
    d = Daemon("m27rep%d" % os.getpid(), fault=False, exe=a.exe); ctx = Ctx(d)
    try:
        if a.mode == "ops": run_ops(ctx, a.reps, a.relaunch, out, set(x for x in a.only.split(",") if x))
        else: run_seq(ctx, a.reps, out)
    finally:
        ctx.kill(); d.close(); out.close()
