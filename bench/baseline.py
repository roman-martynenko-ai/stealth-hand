"""M0 baseline harness: drives installed GUI-automation backends WITHOUT an LLM against the controlled WinForms fixture.
Oracle = fixture's own state.json/events.jsonl (independent of backend success flags).
Safety: only the PID of the fixture process launched here is ever targeted. Fixture is terminated via its own Popen handle.
Usage: python bench/baseline.py --backends cua_mcp,cua_cli,ocu --seeds 11,12,13 --out reports/raw/baseline_<tag>.jsonl
"""
import argparse, ctypes, json, os, re, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcpclient import MCP
import os as _o, sys as _s; _s.path.insert(0, _o.path.dirname(_o.path.abspath(__file__))); import fgguard

ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__)))
FIXTURE = ROOT + r"\build\Fixture.exe"
CUA = os.environ["LOCALAPPDATA"] + r"\Programs\Cua\cua-driver\bin\cua-driver.exe"
OCU = os.environ["APPDATA"] + r"\npm\node_modules\open-computer-use\dist\windows\amd64\open-computer-use.exe"
now = time.perf_counter
def unix_ms(): return int(time.time() * 1000)

# ---------------------------------------------------------------- fixture + oracle
class Fixture:
    def __init__(self, seed, tag):
        self.seed = seed
        self.dir = os.path.join(ROOT, "build", "runs", f"{tag}_s{seed}_{int(time.time()*1000)}")
        os.makedirs(self.dir, exist_ok=True)
        t0 = now()
        # M5: launch through WMI (parent = WmiPrvSE, no foreground-activation privilege inherited from the harness)
        fgguard.gate_launch("fixture")
        cmd = '"%s" --seed %d --dir "%s"' % (FIXTURE, seed, self.dir)
        ps = "$si = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ShowWindow=[uint16]4}; (Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; CurrentDirectory='%s'; ProcessStartupInformation=$si}).ProcessId" % (cmd.replace("'", "''"), os.path.dirname(FIXTURE))
        rr = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60)
        assert rr.stdout.strip(), ("cim_create_failed", rr.stderr[:300], cmd)
        self.pid = int(rr.stdout.strip().splitlines()[-1]); self.p = None; fgguard.own(self.pid)
        for _ in range(200):
            if os.path.exists(self.dir + r"\state.json"): break
            time.sleep(0.05)
        time.sleep(0.2)
        self.launch_ms = (now() - t0) * 1000
        self.man = json.load(open(self.dir + r"\manifest.json", encoding="utf8"))
        self.hwnd = self._hwnd()
    def _hwnd(self):
        user32 = ctypes.windll.user32; res = []
        EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
        def cb(h, _):
            pid = ctypes.c_ulong(); user32.GetWindowThreadProcessId(h, ctypes.byref(pid))
            if pid.value == self.pid and user32.IsWindowVisible(h): res.append(h)
            return True
        user32.EnumWindows(EP(cb), 0)
        return res[0] if res else None
    def state(self):
        for _ in range(5):
            try: return json.load(open(self.dir + r"\state.json", encoding="utf8"))
            except Exception: time.sleep(0.01)
        return {}
    def events(self):
        try: return [json.loads(l) for l in open(self.dir + r"\events.jsonl", encoding="utf8") if l.strip()]
        except Exception: return []
    def close(self):
        try: subprocess.run(["taskkill", "/PID", str(self.pid), "/T", "/F"], capture_output=True, timeout=20)
        except Exception: pass

# ---------------------------------------------------------------- backends
class Node:  # normalized element
    def __init__(self, idx, role, name, depth, parent, token=None, actions=(), enabled=True):
        self.idx, self.role, self.name, self.depth, self.parent, self.token, self.actions, self.enabled = idx, role, name, depth, parent, token, actions, enabled

ROW = re.compile(r'^(\s*)- (?:\[(\d+)\] )?(\w+)(?: "(.*?)")?(?: \[(.*)\])?\s*$')
def parse_cua_md(md, snap):
    nodes, stack = [], []
    for line in md.splitlines():
        m = ROW.match(line)
        if not m: continue
        depth = len(m.group(1)) // 2
        while stack and stack[-1][0] >= depth: stack.pop()
        parent = stack[-1][1] if stack else None
        idx = int(m.group(2)) if m.group(2) is not None else None
        n = Node(idx, m.group(3), m.group(4) or "", depth, parent, f"{snap}:{idx}" if idx is not None else None,
                 re.findall(r'actions=\[(.*?)\]', m.group(5) or ""))
        nodes.append(n); stack.append((depth, n))
    return nodes

class CuaBackend:
    name = "cua"
    def __init__(self, fx, transport):
        self.fx, self.transport = fx, transport
        self.name = "cua_" + transport
        self.mcp = MCP([CUA, "mcp"]) if transport == "mcp" else None
        if self.mcp: self.mcp.init()
        self.wid = None
    def call(self, tool, args):
        t0 = now()
        if self.transport == "mcp":
            r = self.mcp.call(tool, args)
            res = r.get("result", {}); err = bool(res.get("isError")) or "error" in r
            sc = res.get("structuredContent") or {}
            text = " ".join(c.get("text", "") for c in res.get("content", []) if c.get("type") == "text")
        else:
            args = dict(args, session="m0-" + str(self.fx.pid))
            p = subprocess.run([CUA, "call", tool, json.dumps(args)], capture_output=True)
            err = p.returncode != 0
            out = p.stdout.decode("utf8", "replace")
            try: sc = json.loads(out)
            except Exception: sc = {}; 
            text = out if not sc else json.dumps(sc)[:300]
            if err: text = (p.stderr.decode("utf8", "replace") or out)[:300]
        return {"ms": (now() - t0) * 1000, "err": err, "sc": sc, "text": text}
    def setup(self):
        r = self.call("list_windows", {"pid": self.fx.pid})
        w = (r["sc"].get("windows") or [{}])[0]
        self.wid = w.get("window_id")
        return r
    def observe(self):
        r = self.call("get_window_state", {"pid": self.fx.pid, "window_id": self.wid, "include_screenshot": False})
        sc = r["sc"]; md = sc.get("tree_markdown") or r["text"]
        self.snap = sc.get("snapshot_id")
        if not self.snap:
            m = re.search(r"snapshot_id=(\S+)", r["text"]); self.snap = m.group(1) if m else None
        nodes = parse_cua_md(md, self.snap) if self.snap else []
        return nodes, r
    FG_LIST = False
    def click(self, n):
        if self.FG_LIST and n.role == "ListItem":
            # background UIA Invoke on a WinForms ListBox item is a silent no-op (measured in run1) -> physical click, foreground delivery, on our own fixture window
            t0 = now()
            r = self.call("get_window_state", {"pid": self.fx.pid, "window_id": self.wid, "tree_format": "elements"})
            sc = r["sc"]; wb = sc.get("window_bounds", {})
            e = [x for x in sc.get("elements", []) if x.get("role") == "ListItem" and x.get("label") == n.name]
            if len(e) == 1 and "frame" not in e[0]:
                # offscreen item: physical-click last visible item, then keyboard Down until the target gets a frame (harness scroll workaround for the cua baseline)
                vis = [x for x in sc.get("elements", []) if x.get("role") == "ListItem" and "frame" in x]
                lf = vis[-1]["frame"]
                self.call("click", {"pid": self.fx.pid, "window_id": self.wid, "x": lf["x"] + lf["w"] // 2 - wb["x"], "y": lf["y"] + lf["h"] // 2 - wb["y"], "delivery_mode": "foreground"})
                for _ in range(4):
                    self.call("press_key", {"pid": self.fx.pid, "window_id": self.wid, "key": "Down", "delivery_mode": "foreground"})
                    r = self.call("get_window_state", {"pid": self.fx.pid, "window_id": self.wid, "tree_format": "elements"})
                    sc = r["sc"]; wb = sc.get("window_bounds", {})
                    e = [x for x in sc.get("elements", []) if x.get("role") == "ListItem" and x.get("label") == n.name]
                    if len(e) == 1 and "frame" in e[0]: break
            if len(e) != 1 or "frame" not in e[0]: return {"ms": (now() - t0) * 1000, "err": True, "sc": {}, "text": f"fg_list: item not visible/no frame (needs scroll) n={len(e)} {n.name}"}
            f = e[0]["frame"]; x = f["x"] + f["w"] // 2 - wb["x"]; y = f["y"] + f["h"] // 2 - wb["y"]
            r2 = self.call("click", {"pid": self.fx.pid, "window_id": self.wid, "x": x, "y": y, "delivery_mode": "foreground"})
            r2["ms"] = (now() - t0) * 1000
            return r2
        return self.call("click", {"pid": self.fx.pid, "window_id": self.wid, "element_token": n.token})
    def set_value(self, n, v): return self.call("set_value", {"pid": self.fx.pid, "window_id": self.wid, "element_token": n.token, "value": v})
    def type_text(self, v): return self.call("type_text", {"pid": self.fx.pid, "window_id": self.wid, "text": v})
    def close(self):
        if self.mcp: self.mcp.close()
    # resolvers (agent-like: role + exact name, uniqueness required, parent group for duplicates)
    def find(self, role, name, group=None):
        want = {"button": "Button", "edit": "Edit", "check": "CheckBox", "combo": "ComboBox", "radio": "RadioButton", "slider": "Slider", "listitem": "ListItem"}[role]
        c = [n for n in self.nodes if n.role == want and n.name == name and n.idx is not None and (group is None or (n.parent and n.parent.name == group))]
        return c

class OcuBackend:
    name = "ocu"
    def __init__(self, fx):
        self.fx = fx; self.mcp = MCP([OCU, "mcp"]); self.mcp.init(); self.app = "Fixture"
    def call(self, tool, args):
        t0 = now()
        r = self.mcp.call(tool, args)
        res = r.get("result", {}); err = bool(res.get("isError")) or "error" in r
        text = " ".join(c.get("text", "") for c in res.get("content", []) if c.get("type") == "text")
        if "error" in r: text = json.dumps(r["error"])[:300]
        return {"ms": (now() - t0) * 1000, "err": err, "sc": {}, "text": text}
    def setup(self): return {"ms": 0, "err": False, "text": ""}
    def observe(self):
        r = self.call("get_app_state", {"app": self.app, "text_limit": "max"})
        nodes, stack = [], []
        for line in r["text"].splitlines():
            m = re.match(r"^(\t*)(\d+) (.+?) Frame: \{x: (-?\d+), y: (-?\d+), width: (\d+), height: (\d+)\}", line)
            if not m: continue
            depth = len(m.group(1)); rest = m.group(3)
            while stack and stack[-1][0] >= depth: stack.pop()
            parent = stack[-1][1] if stack else None
            # rest = "<localized role> <name>"; role is a single word except 'панель ID:'; name = remainder
            role, _, name = rest.partition(" ")
            n = Node(int(m.group(2)), role, name, depth, parent)
            nodes.append(n); stack.append((depth, n))
        return nodes, r
    def click(self, n): return self.call("click", {"app": self.app, "element_index": str(n.idx)})
    def set_value(self, n, v): return self.call("set_value", {"app": self.app, "element_index": str(n.idx), "value": v})
    def type_text(self, v): return self.call("type_text", {"app": self.app, "text": v})
    def close(self): self.mcp.close()
    def find(self, role, name, group=None):
        nodes = self.nodes; out = []
        if role in ("button", "check", "radio"):
            out = [n for n in nodes if n.name == name and (group is None or (n.parent and n.parent.name == group))]
        elif role in ("edit", "combo", "slider"):  # control unnamed ("ID: n"): take node right after its label node
            for i, n in enumerate(nodes[:-1]):
                if n.name == name and nodes[i + 1].name.startswith("ID:"): out.append(nodes[i + 1])
        elif role == "listitem":
            out = [n for n in nodes if n.name == name]
        return out

# ---------------------------------------------------------------- workflows
def build_workflows(man):
    B = man["buttons"]; C = man["checkboxes"]; R = man["radios"]["items"]
    cmb = man["combo"]; lst = man["list"]; g = man["groups"]; tb = man["textbox"]; sl = man["slider"]
    W = []
    def w(name, steps, exp_values=None, exp_clicks=None, exp_events=None, mode="state"):
        W.append(dict(name=name, steps=steps, values=exp_values or {}, clicks=exp_clicks or {}, events=exp_events or {}, mode=mode))
    for i in range(6):
        w(f"click_button_{i}", [("click", "button", B[i]["label"], None)], exp_clicks={B[i]["id"]: 1})
    w("set_text", [("set", "edit", tb["label"], "hello fixture")], exp_values={"text": "hello fixture"})
    w("set_text_cyrillic", [("set", "edit", tb["label"], "Привіт світ тест")], exp_values={"text": "Привіт світ тест"})
    w("type_text_keys", [("click", "edit", tb["label"], None), ("type", None, None, "abc123")], exp_values={"text": "abc123"})
    for k in range(3):
        w(f"check_on_{k}", [("click", "check", C[k]["label"], None)], exp_values={"check:" + C[k]["id"]: "true"})
    w("check_on_off", [("click", "check", C[0]["label"], None), ("click", "check", C[0]["label"], None)],
      exp_values={"check:" + C[0]["id"]: "false"}, exp_events={"check": 2})
    w("combo_select_2", [("set", "combo", cmb["label"], cmb["items"][2])], exp_values={"combo": cmb["items"][2]})
    w("combo_select_4", [("set", "combo", cmb["label"], cmb["items"][4])], exp_values={"combo": cmb["items"][4]})
    w("list_select_3", [("click", "listitem", lst["items"][3], None)], exp_values={"list": lst["items"][3]})
    w("list_select_6", [("click", "listitem", lst["items"][6], None)], exp_values={"list": lst["items"][6]})
    w("radio_1", [("click", "radio", R[1]["label"], None)], exp_values={"radio": R[1]["label"]})
    w("radio_2", [("click", "radio", R[2]["label"], None)], exp_values={"radio": R[2]["label"]})
    w("slider_37", [("set", "slider", sl["label"], "37")], exp_values={"slider": "37"})
    w("slider_80", [("set", "slider", sl["label"], "80")], exp_values={"slider": "80"})
    w("dup_group_A", [("click", "button", man["dup_label"], g[0]["group"])], exp_clicks={"dup@" + g[0]["group"]: 1})
    w("dup_group_B", [("click", "button", man["dup_label"], g[1]["group"])], exp_clicks={"dup@" + g[1]["group"]: 1})
    w("delayed_button", [("click", "button", man["delayed"]["label"], None)], exp_values={"delayed": "done"})
    w("disabled_button_noop", [("click", "button", man["disabled_label"], None)], mode="noop")
    w("multi_4step", [("set", "edit", tb["label"], "multi"), ("click", "check", C[1]["label"], None),
                      ("click", "button", B[2]["label"], None), ("click", "radio", R[0]["label"], None)],
      exp_values={"text": "multi", "check:" + C[1]["id"]: "true", "radio": R[0]["label"]}, exp_clicks={B[2]["id"]: 1})
    return W

def oracle_check(fx, wf, st0, timeout=3.0):
    """Poll until state satisfies expectation or timeout. Returns (ok, t_ok_ms_rel, final_state, reason)."""
    exp_v = dict(st0.get("values", {})); exp_v.update(wf["values"])
    exp_c = dict(st0.get("clicks", {}))
    for k, v in wf["clicks"].items(): exp_c[k] = exp_c.get(k, 0) + v
    t0 = now(); st = {}
    while True:
        st = fx.state()
        ok = st.get("values") == exp_v and st.get("clicks") == exp_c
        if ok and wf["events"]:
            ev = fx.events()
            for k, n in wf["events"].items():
                if sum(1 for e in ev if e["event"] == k) != n: ok = False
        if wf["mode"] == "noop" and ok:
            time.sleep(0.4)  # give a wrongful late effect a chance to show
            st = fx.state(); ok = st.get("values") == exp_v and st.get("clicks") == exp_c
            return ok, 0.0, st, None if ok else "state_changed_unexpectedly"
        if ok: return True, (now() - t0) * 1000, st, None
        if now() - t0 > timeout:
            diff = {"expected_values": exp_v, "got_values": st.get("values"), "expected_clicks": exp_c, "got_clicks": st.get("clicks")}
            return False, (now() - t0) * 1000, st, diff
        time.sleep(0.005)

def run_workflow(be, fx, wf):
    rec = dict(workflow=wf["name"], backend=be.name, seed=fx.seed, steps=[], status="ok", reason=None)
    t_start = now(); rec["start_unix_ms"] = unix_ms()
    st0 = fx.state(); ev0 = len(fx.events())
    claimed_ok = True
    for (op, role, name, arg) in wf["steps"]:
        s = dict(op=op, role=role, name=name)
        if op == "type":
            r = be.type_text(arg); s.update(act_ms=r["ms"], act_err=r["err"], act_text=r["text"][:160]); rec["steps"].append(s)
            if r["err"]: claimed_ok = False; rec["status"] = "backend_error"; rec["reason"] = r["text"][:200]; break
            continue
        nodes, r = be.observe(); be.nodes = nodes
        s.update(observe_ms=r["ms"], observe_err=r["err"], tree_nodes=len(nodes), observe_bytes=len(r["text"]))
        t_res = now(); cand = be.find(role, name, arg if op == "click" and role == "button" and arg else None)
        s["resolve_ms"] = (now() - t_res) * 1000; s["candidates"] = len(cand)
        if len(cand) != 1:
            s["resolve"] = "not_found" if not cand else "ambiguous"; rec["steps"].append(s)
            rec["status"] = "no_target" if not cand else "ambiguous"; rec["reason"] = f"{op} {role} {name!r}: {len(cand)} candidates"; claimed_ok = False
            break
        n = cand[0]
        t_disp = unix_ms()
        r = be.click(n) if op == "click" else be.set_value(n, arg)
        s.update(act_ms=r["ms"], act_err=r["err"], act_text=r["text"][:200], dispatch_unix_ms=t_disp)
        rec["steps"].append(s)
        if r["err"]: claimed_ok = False; rec["status"] = "backend_error"; rec["reason"] = r["text"][:200]; break
    ok, lag_ms, st, why = oracle_check(fx, wf, st0)
    rec["oracle_ok"] = ok; rec["oracle_wait_ms"] = lag_ms; rec["claimed_ok"] = claimed_ok
    rec["false_success"] = bool(claimed_ok and not ok)
    ev = fx.events()[ev0:]
    rec["new_events"] = len(ev)
    if ev and rec["steps"] and "dispatch_unix_ms" in rec["steps"][-1]:
        rec["dispatch_to_last_event_ms"] = ev[-1]["unix_ms"] - rec["steps"][-1]["dispatch_unix_ms"]
    if not ok:
        rec["status"] = rec["status"] if rec["status"] != "ok" else "oracle_fail"
        rec["oracle_diff"] = why if isinstance(why, dict) else {"reason": why}
    rec["total_ms"] = (now() - t_start) * 1000
    return rec

def host_cpu():
    try:
        out = subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-CimInstance Win32_Processor).LoadPercentage"], capture_output=True, timeout=20).stdout.decode().strip()
        return float(out)
    except Exception: return None

def integrity():
    try:
        return subprocess.run(["powershell", "-NoProfile", "-Command", r"[regex]::Match((& C:\Windows\System32\whoami.exe /groups | Out-String),'S-1-16-\d+').Value"], capture_output=True, timeout=20).stdout.decode().strip()
    except Exception: return None

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--backends", default="cua_mcp,cua_cli,ocu"); ap.add_argument("--seeds", default="11,12,13")
    ap.add_argument("--out", required=True); ap.add_argument("--fg-list", action="store_true"); ap.add_argument("--only", default=None)
    a = ap.parse_args()
    CuaBackend.FG_LIST = a.fg_list
    if os.path.exists(__import__("os").environ.get("CUA_PERF_LOCK", "")): print("PERF_LOCK present: latency numbers NOT valid for perf claims; running functional only")
    meta = dict(kind="meta", start_unix_ms=unix_ms(), host_cpu_pct_start=host_cpu(), integrity_sid=integrity(),
                perf_lock=os.path.exists(__import__("os").environ.get("CUA_PERF_LOCK", "")), cua_version="0.38.0", ocu_version="1.1.1", args=vars(a))
    out = open(a.out, "a", encoding="utf8"); out.write(json.dumps(meta, ensure_ascii=False) + "\n"); out.flush()
    for seed in [int(x) for x in a.seeds.split(",")]:
        # workflow list is derived from manifest of seed; use a throwaway fixture to read it
        probe = Fixture(seed, "probe"); wfs = build_workflows(probe.man); probe.close()
        order = list(a.backends.split(","))
        for wf in wfs:
            if a.only and wf["name"] not in a.only.split(","): continue
            for bname in order:   # interleaved backends per workflow
                fx = Fixture(seed, bname)
                try:
                    be = OcuBackend(fx) if bname == "ocu" else CuaBackend(fx, "mcp" if bname == "cua_mcp" else "cli")
                    t0 = now(); r = be.setup(); setup_ms = (now() - t0) * 1000
                    # fresh workflow objects bound to this fixture's manifest (same seed => same labels)
                    wf2 = [x for x in build_workflows(fx.man) if x["name"] == wf["name"]][0]
                    try: rec = run_workflow(be, fx, wf2)
                    except Exception as e: rec = dict(workflow=wf["name"], backend=bname, seed=seed, status="harness_exception", reason=repr(e)[:300], oracle_ok=False, claimed_ok=False, false_success=False)
                    rec["setup_ms"] = setup_ms; rec["fixture_launch_ms"] = fx.launch_ms
                    be.close()
                finally:
                    fx.close()
                out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush()
                print(f"{bname:8} s{seed} {wf['name']:22} {rec['status']:14} total={rec.get('total_ms',0):.0f}ms", flush=True)
    meta2 = dict(kind="meta_end", end_unix_ms=unix_ms(), host_cpu_pct_end=host_cpu()); out.write(json.dumps(meta2) + "\n"); out.close()

if __name__ == "__main__": main()
