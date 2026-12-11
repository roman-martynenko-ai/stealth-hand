"""M2 Windows-MCP (CursorTouch 0.9.1) GUARDED baseline against our WinForms fixture.
Windows-MCP clicks desktop-global coordinates, so every Click/Type is guarded by the harness BEFORE the call:
  GetForegroundWindow() belongs to the fixture PID  AND  WindowFromPoint(x,y) belongs to the fixture PID, else the step is SKIPPED and recorded.
Only a restricted tool set is enabled (Snapshot,Click,Type,Wait). Snapshot output is filtered to the fixture subtree before saving (other windows = user data).
Usage: python bench/winmcp_baseline.py --seeds 11,12,13 --out reports/raw/m2_winmcp_baseline.jsonl
"""
import argparse, ctypes, json, os, re, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcpclient import MCP
import baseline as B

user32 = ctypes.windll.user32
try: ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception: pass
WM = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\winmcp\venv\Scripts\windows-mcp.exe")
now = time.perf_counter

class POINT(ctypes.Structure): _fields_ = [("x", ctypes.c_long), ("y", ctypes.c_long)]

def pid_of(h):
    p = ctypes.c_ulong(0)
    if h: user32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
    return p.value

def focus(fx, tries=6):
    import fgguard; fgguard.require_physical_ok()
    me = ctypes.windll.kernel32.GetCurrentThreadId()
    for i in range(tries):
        if pid_of(user32.GetForegroundWindow()) == fx.pid: return True
        if i >= 2:
            fgt = user32.GetWindowThreadProcessId(user32.GetForegroundWindow(), None)
            if fgt and fgt != me:
                user32.AttachThreadInput(me, fgt, True); user32.SetForegroundWindow(ctypes.c_void_p(fx.hwnd)); user32.AttachThreadInput(me, fgt, False)
        else: user32.SetForegroundWindow(ctypes.c_void_p(fx.hwnd))
        time.sleep(0.15)
    return pid_of(user32.GetForegroundWindow()) == fx.pid

def guard(fx, x, y):
    """returns (ok, reason). Refocus own fixture first (harness side, our PID only)."""
    focus(fx)
    fg = pid_of(user32.GetForegroundWindow())
    if fg != fx.pid: return False, "foreground_not_fixture"
    w = user32.WindowFromPoint(POINT(int(x), int(y)))
    if pid_of(w) != fx.pid: return False, "point_not_fixture_window"
    return True, None

TREE = re.compile(r'^(?P<pre>[\u2502 ]*)(?:\u251c\u2500\u2500|\u2514\u2500\u2500) (?:\[#(?P<id>\d+)\] \((?P<x>-?\d+),(?P<y>-?\d+)\) )?(?P<rest>.*)$')

def parse_tree(text, title_hint):
    """returns nodes of the fixture window: dict(id,x,y,role,name,depth,parent,actions)"""
    nodes, stack, inwin = [], [], False
    for line in text.splitlines():
        m = TREE.match(line)
        if not m: continue
        depth = len(m.group("pre")) // 4
        rest = m.group("rest")
        if depth == 0:  # top-level window line
            inwin = title_hint in rest; stack = []; continue
        if not inwin: continue
        q = re.match(r'(?:(?P<role>[^"]*?) )?"(?P<name>.*?)"(?P<tail>.*)$', rest)
        if not q: continue
        n = dict(id=m.group("id"), x=int(m.group("x")) if m.group("x") else None, y=int(m.group("y")) if m.group("y") else None,
                 role=(q.group("role") or "").strip(), name=q.group("name"), depth=depth, tail=q.group("tail"))
        while stack and stack[-1]["depth"] >= depth: stack.pop()
        n["parent"] = stack[-1]["name"] if stack else None
        stack.append(n); nodes.append(n)
    return nodes

class WM_:
    def __init__(self):
        self.m = MCP([WM, "serve", "--transport", "stdio", "--tools", "Snapshot,Click,Type,Wait"]); self.m.init()
    def call(self, tool, args, timeout=90):
        t0 = now(); r = self.m.call(tool, args, timeout)
        res = r.get("result", {}); err = bool(res.get("isError")) or "error" in r
        text = "".join(c.get("text", "") for c in res.get("content", []) if c.get("type") == "text")
        if "error" in r: text = json.dumps(r["error"])[:300]
        elif text.startswith("["):  # Windows-MCP wraps tool text as a JSON array of strings
            try: text = chr(10).join(json.loads(text))
            except Exception: pass
        return dict(ms=(now() - t0) * 1000, err=err, text=text)
    def close(self): self.m.close()

ROLE_OK = {  # localized (ru) role words -> logical kinds; a node is matched by name, role used only to disambiguate when several share a name
}

def find(nodes, role, name, group):
    c = [n for n in nodes if n["name"] == name and n["id"] is not None and n["x"] is not None]
    if group: c = [n for n in c if n["parent"] == group]
    return c

def run_wf(wm, fx, wf, title, raw):
    rec = dict(workflow=wf["name"], backend="windows_mcp_0.9.1", seed=fx.seed, steps=[], status="ok", reason=None)
    st0 = fx.state(); claimed = True; ev0 = len(fx.events()); t_start = now()
    skipped = False
    for (op, role, name, arg) in wf["steps"]:
        s = dict(op=op, role=role, name=name)
        if op == "type":
            s["op_kind"] = "type_after_prev_click"; rec["steps"].append(s)
            # typing goes to the focused control; guard uses last click point
            ok, why = guard(fx, *rec["_last_pt"]) if rec.get("_last_pt") else (False, "no_prior_click")
            s["guard_ok"] = ok
            if not ok: s["guard_reason"] = why; skipped = True; claimed = False; rec["status"] = "skipped_by_guard"; rec["reason"] = why; break
            r = wm.call("Type", dict(text=arg, loc=list(rec["_last_pt"]), clear=True)); s.update(act_ms=r["ms"], act_err=r["err"], act_text=r["text"][:160])
            if r["err"]: claimed = False; rec["status"] = "backend_error"; rec["reason"] = r["text"][:200]; break
            continue
        s["fg_before_observe"] = focus(fx)
        r = wm.call("Snapshot", dict(use_vision=False, use_ui_tree=True)); nodes = parse_tree(r["text"], title)
        if not nodes:
            i = r["text"].find("UI Tree"); s["tree_head_when_empty"] = r["text"][max(0, i):i + 300]; s["text_head_when_empty"] = r["text"][:600] if i < 0 else None
        s.update(observe_ms=r["ms"], observe_err=r["err"], tree_nodes=len(nodes), observe_bytes=len(r["text"]))
        raw.write(json.dumps(dict(kind="snapshot_fixture_only", workflow=wf["name"], seed=fx.seed, nodes=[{k: v for k, v in n.items() if k != "tail"} for n in nodes]), ensure_ascii=False) + "\n")
        t_res = now(); cand = find(nodes, role, name, arg if op == "click" and role == "button" and arg else None)
        s["resolve_ms"] = (now() - t_res) * 1000; s["candidates"] = len(cand)
        if len(cand) != 1:
            s["resolve"] = "not_found" if not cand else "ambiguous"; rec["steps"].append(s)
            rec["status"] = "no_target" if not cand else "ambiguous"; rec["reason"] = f"{op} {role} {name!r}: {len(cand)} candidates"; claimed = False; break
        n = cand[0]
        if op == "set":
            rec["steps"].append(s); rec["status"] = "unsupported"; rec["reason"] = "no set_value in Windows-MCP (Click+Type only)"; claimed = False; break
        ok, why = guard(fx, n["x"], n["y"]); s["guard_ok"] = ok
        if not ok: s["guard_reason"] = why; rec["steps"].append(s); rec["status"] = "skipped_by_guard"; rec["reason"] = why; claimed = False; break
        rec["_last_pt"] = (n["x"], n["y"]); t_disp = int(time.time() * 1000)
        r = wm.call("Click", dict(loc=[n["x"], n["y"]]))
        s.update(act_ms=r["ms"], act_err=r["err"], act_text=r["text"][:200], dispatch_unix_ms=t_disp); rec["steps"].append(s)
        if r["err"]: claimed = False; rec["status"] = "backend_error"; rec["reason"] = r["text"][:200]; break
    rec.pop("_last_pt", None)
    ok, lag, st, why = B.oracle_check(fx, wf, st0)
    rec.update(oracle_ok=ok, oracle_wait_ms=lag, claimed_ok=claimed, false_success=bool(claimed and not ok))
    if not ok:
        rec["status"] = rec["status"] if rec["status"] != "ok" else "oracle_fail"; rec["oracle_diff"] = why if isinstance(why, dict) else {"reason": why}
    rec["total_ms"] = (now() - t_start) * 1000
    return rec

PERSIST = {}

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--seeds", default="11,12,13"); ap.add_argument("--out", required=True); a = ap.parse_args()
    if os.path.exists(__import__("os").environ.get("CUA_PERF_LOCK", "")): print("PERF_LOCK present: functional only")
    out = open(a.out, "a", encoding="utf8"); raw = open(a.out.replace(".jsonl", "_snapshots.jsonl"), "a", encoding="utf8")
    out.write(json.dumps(dict(kind="meta", unix_ms=int(time.time() * 1000), host_cpu_pct=B.host_cpu(), integrity_sid=B.integrity(), perf_lock=os.path.exists(__import__("os").environ.get("CUA_PERF_LOCK", "")),
                              windows_mcp="0.9.1", wheel_sha256="2decd3274276211490c52042ec59b2bd35dd3bc9b43416dff304502df92b4d29", tools="Snapshot,Click,Type,Wait", args=vars(a))) + "\n")
    for seed in [int(x) for x in a.seeds.split(",")]:
        probe = B.Fixture(seed, "wmprobe"); names = [w["name"] for w in B.build_workflows(probe.man)]; probe.close()
        for nm in names:
            fx = B.Fixture(seed, "wm")
            try:
                wf = [w for w in B.build_workflows(fx.man) if w["name"] == nm][0]
                title = os.path.basename(fx.dir) and "CUAFix"
                # ONE persistent session for the whole run (no cold uvx/server start per workflow); warmed before measuring
                if PERSIST.get("wm") is None:
                    PERSIST["wm"] = WM_(); focus(fx); PERSIST["wm"].call("Snapshot", dict(use_vision=False, use_ui_tree=True))
                wm = PERSIST["wm"]
                try: rec = run_wf(wm, fx, wf, title, raw)
                except Exception as e: rec = dict(workflow=nm, backend="windows_mcp_0.9.1", seed=seed, status="harness_exception", reason=repr(e)[:300], oracle_ok=False, claimed_ok=False, false_success=False)
                rec["session"] = "persistent"
            finally: fx.close()
            out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush(); raw.flush()
            print(f"s{seed} {nm:22} {rec['status']:18} {rec.get('total_ms', 0):.0f}ms", flush=True)
    if PERSIST.get('wm'): PERSIST['wm'].close()
    out.close()

if __name__ == "__main__": main()
