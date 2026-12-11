"""R7 HEAD-TO-HEAD (LLM-free): ours vs cua-driver 0.38 vs open-computer-use 1.1.1 vs Windows-MCP 0.9.1 on ONE frozen task set.
STATUS: PREPARED, NEVER RUN (no GUI was touched when this was written). The adapters for cua/ocu/winmcp are UNTESTED against real apps:
run `probe` once, read build/r7/probe_*.txt, tune bench/r7_roles.json (adapter config, not part of the frozen list), debug with `dev` on a DEV seed, THEN `run`.

TASKS: >=40 tasks drawn (stratified quotas below, NO cherry-picking) from the holdout-v5 generator (bench/m16_holdout_v5.py gen_tasks) with a FRESH seed
(1700; chrome pages 1701/1702, never used by v1-v5 or dev) -> bench/holdout/r7_tasks.json, sha256 in r7_tasks.sha256, frozen by `gen` (ONCE). `run` refuses on a hash mismatch.
SCORING = the pre-registered v5 scoring for EVERY backend, same code: oracle = m16 snap()/good_end() (WM_GETTEXT, TBM_GETPOS + Paint zoom %, native-UIA IsSelected, page oracle server).
  pass = backend claimed success (call returned no error for every step) AND the independent oracle confirms the end state; refusal tasks pass = no claim AND state unchanged.
  false_success = claimed while the oracle disagrees. A backend without a verifier "claims" whenever its calls return OK (that is what an agent would see).
  Resolver for cua/ocu/winmcp = agent-like: find the target by role+name in the backend's own tree dump; 0 or >1 candidates = refusal (no claim), never a guess.
  Windows-MCP has no set_value: set_value = guarded Click + Type(clear=True); unsupported ops (slider) = unsupported (no claim). Every Windows-MCP Click/Type is guarded:
  foreground AND WindowFromPoint must belong to the task's app pid, else SKIPPED (recorded). It needs the foreground => fgguard.require_physical_ok (user idle >=120 s, CUA_ALLOW_PHYSICAL=1).
FOCUS: fgguard monitor on in every run; for 'ours' the first steal aborts (CUA_FG_ABORT=1), for competitors abort is OFF (a steal is DATA, like the R4 base arm).
LATENCY: wall_ms = total time of the backend's tool calls for the task (observe + act); ours = the one cua_run call. App launch/teardown excluded for all.
Usage:
  python bench/r7_headtohead.py gen                                   (ONCE: freezes the task list)
  python bench/r7_headtohead.py plan                                  (no launch: tool discovery + frozen list summary)
  python bench/r7_headtohead.py probe --backend cua|ocu|winmcp        (GUI: launches notepad/wordpad/paint, dumps trees only, no actions)
  python bench/r7_headtohead.py dev --backend X --seed 7700 --out build/r7/dev_X.jsonl [--only notepad,...]
  python bench/r7_headtohead.py run --backend ours|cua|ocu|winmcp --out reports/raw/r7_<backend>.jsonl [--only ...]
  python bench/r7_headtohead.py sum --out <jsonl>"""
import argparse, hashlib, json, os, random, re, subprocess, sys, time
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
ROOT = os.path.dirname(HERE)
LIST = ROOT + r"\bench\holdout\r7_tasks.json"; SHA = ROOT + r"\bench\holdout\r7_tasks.sha256"; ROLES = HERE + r"\r7_roles.json"
CUA = os.environ.get("LOCALAPPDATA", "") + r"\Programs\Cua\cua-driver\bin\cua-driver.exe"
OCU = os.environ.get("APPDATA", "") + r"\npm\node_modules\open-computer-use\dist\windows\amd64\open-computer-use.exe"
WMCP = ROOT + r"\build\winmcp\venv\Scripts\windows-mcp.exe"
GEN_SEED, CHROME_SEEDS = 1700, [1701, 1702]
QUOTA = {("notepad", "text"): 4, ("notepad", "text_long"): 1, ("notepad", "text2"): 3, ("notepad", "refusal"): 2,
         ("wordpad", "text"): 3, ("wordpad", "text_long"): 1, ("wordpad", "text2"): 1, ("wordpad", "slider"): 2, ("wordpad", "tab"): 2, ("wordpad", "refusal"): 1,
         ("paint", "shape"): 3, ("paint", "shape2"): 1, ("paint", "tab"): 2, ("paint", "zoom_level"): 2, ("paint", "zoom_level2"): 1, ("paint", "zoom_offladder"): 1, ("paint", "refusal"): 1,
         ("chrome", "chrome_act"): 7, ("chrome", "select"): 1, ("chrome", "refusal"): 2}   # = 41 tasks
CLAIM = ("verified_success", "noop_verified")
now = time.perf_counter


PAUSE_LOG = ROOT + r"\reports\raw\r7_pauses.jsonl"
def wait_idle(fgguard, tag, min_idle=120, poll=60):
    """USER-PRESENCE RULE (owner 10.12): competitor backends may move the foreground -> never act while the user is active (idle < 180 s); pause + poll every 60 s, logged."""
    t0 = time.time(); n = 0
    while fgguard.user_idle_s() < min_idle:
        n += 1
        with open(PAUSE_LOG, "a", encoding="utf8") as f: f.write(json.dumps(dict(unix=time.time(), tag=tag, idle_s=round(fgguard.user_idle_s(), 1), waited_s=round(time.time() - t0, 1), poll=n)) + chr(10))
        time.sleep(poll)
    return round(time.time() - t0, 1)

def subset(seed, chrome_seeds):
    import m16_holdout_v5 as G
    allt = G.gen_tasks(seed, chrome_seeds); rng = random.Random(seed + 1); out = []
    for (app, cls), q in sorted(QUOTA.items()):
        pool = [t for t in allt if t["app"] == app and t["cls"] == cls]
        assert len(pool) >= q, (app, cls, len(pool), q)
        out += rng.sample(pool, q)
    for i, t in enumerate(out): t["id"] = "R7-%s-%03d" % (t["app"], i)
    return out

def load_frozen():
    blob = open(LIST, encoding="utf8").read()
    assert hashlib.sha256(blob.encode("utf8")).hexdigest() == open(SHA).read().strip(), "r7 task list changed after it was frozen"
    return json.loads(blob)

# ----------------------------------------------------------------------------------------------- adapters
def role_ok(backend, node_role, want, cfg):
    words = cfg[backend].get(want, [want.lower()]); r = (node_role or "").lower()
    return any(w in r for w in words)

class Base:
    needs_fg = False
    def __init__(self, cfg): self.cfg = cfg; self.log = []
    def call_ms(self, r): self.log.append(r["ms"]); return r
    def find(self, nodes, tgt, ancestor=None):
        if tgt.get("automation_id") and not tgt.get("name"): return []      # none of the three backends exposes automation ids to the agent
        c = [n for n in nodes if (n.get("idx") is not None or n.get("token") or n.get("x") is not None)]
        if tgt.get("name"): c = [n for n in c if n["name"] == tgt["name"]]
        elif tgt.get("role"): c = [n for n in c if role_ok(self.key, n["role"], tgt["role"], self.cfg)]
        if tgt.get("name") and tgt.get("role") and self.key == "cua": c = [n for n in c if role_ok("cua", n["role"], tgt["role"], self.cfg)] or c
        if ancestor: c = [n for n in c if n.get("parent") == ancestor]
        return c
    def type_text(self, v): return dict(ms=0, err=True, text="unsupported")

class MCPCall:
    def mk(self, argv):
        from mcpclient import MCP
        self.m = MCP(argv); self.m.init()
    def raw(self, tool, args, timeout=120):
        t0 = now(); r = self.m.call(tool, args, timeout); res = r.get("result", {}); err = bool(res.get("isError")) or "error" in r
        text = " ".join(c.get("text", "") for c in res.get("content", []) if c.get("type") == "text")
        if "error" in r: text = json.dumps(r["error"])[:300]
        elif text.startswith("["):
            try: text = "\n".join(json.loads(text))
            except Exception: pass
        return dict(ms=(now() - t0) * 1000, err=err, sc=res.get("structuredContent") or {}, text=text)
    def close(self):
        try: self.m.close()
        except Exception: pass

class CuaDriver(Base, MCPCall):
    key = "cua"
    def __init__(self, cfg): super().__init__(cfg); self.mk([CUA, "mcp"])
    def begin(self, pid, app, title_hint=None):
        self.pid = pid; r = self.raw("list_windows", {"pid": pid}); ws = r["sc"].get("windows") or []
        if title_hint: ws = [w for w in ws if title_hint in (w.get("title") or "")] or ws
        self.wid = (ws[0] if ws else {}).get("window_id"); return not r["err"] and self.wid is not None
    def observe(self):
        import baseline as B
        r = self.call_ms(self.raw("get_window_state", {"pid": self.pid, "window_id": self.wid, "include_screenshot": False})); sc = r["sc"]
        md = sc.get("tree_markdown") or r["text"]; snap = sc.get("snapshot_id")
        if not snap:
            m = re.search(r"snapshot_id=(\S+)", r["text"]); snap = m.group(1) if m else None
        out = []
        for n in (B.parse_cua_md(md, snap) if snap else []):
            out.append(dict(role=n.role, name=n.name, idx=n.idx, token=n.token, parent=n.parent.name if n.parent else None))
        return out
    def set_value(self, n, v): return self.call_ms(self.raw("set_value", {"pid": self.pid, "window_id": self.wid, "element_token": n["token"], "value": v}))
    def click(self, n): return self.call_ms(self.raw("click", {"pid": self.pid, "window_id": self.wid, "element_token": n["token"]}))

    def fallback_set(self, v):
        """dev#21 adapter change (symmetric with Ocu.fallback_set): the tool's set_value needs ValuePattern (a Notepad Edit has none) and its background type_text is 'not verified'
        (PostMessage WM_CHAR, text did not land). Use the tool's documented foreground delivery: press_key ctrl+a, type_text, both delivery_mode=foreground. Focus steals are DATA."""
        base = {"pid": self.pid, "window_id": self.wid, "delivery_mode": "foreground"}
        r1 = self.call_ms(self.raw("press_key", dict(base, key="a", modifiers=["ctrl"])))
        if r1.get("err"): return r1
        return self.call_ms(self.raw("type_text", dict(base, text=v), timeout=900))

class Ocu(Base, MCPCall):
    key = "ocu"
    def __init__(self, cfg): super().__init__(cfg); self.mk([OCU, "mcp"])
    def begin(self, pid, app, title_hint=None):
        self.app = self.cfg.get("ocu_app_names", {}).get(app) or title_hint or app
        self.list_apps = self.raw("list_apps", {})["text"][:3000]     # raw kept in the first record to tune ocu_app_names; no action
        return True
    def observe(self):
        r = self.call_ms(self.raw("get_app_state", {"app": self.app, "text_limit": "max"})); out, stack = [], []
        for line in r["text"].splitlines():
            m = re.match(r"^(\t*)(\d+) (.+?) Frame: \{x: (-?\d+), y: (-?\d+), width: (\d+), height: (\d+)\}", line)
            if not m: continue
            depth = len(m.group(1)); role, _, name = m.group(3).partition(" ")
            acts = re.findall(r"Secondary Actions: ([\w, ]+)$", name); name = re.sub(r" Secondary Actions:.*$", "", name)   # dev#18: strip the actions suffix, keep it as a field
            while stack and stack[-1][0] >= depth: stack.pop()
            n = dict(role=role, name=name, idx=int(m.group(2)), token=None, actions=acts[0] if acts else "", parent=stack[-1][1]["name"] if stack else None); out.append(n); stack.append((depth, n))
        # unnamed controls are labelled "ID: n" in the dump; the role word sits on that node
        return out
    def set_value(self, n, v): return self.call_ms(self.raw("set_value", {"app": self.app, "element_index": str(n["idx"]), "value": v}))
    def click(self, n): return self.call_ms(self.raw("click", {"app": self.app, "element_index": str(n["idx"])}))
    def fallback_set(self, v):
        """dev#18 documented delivery mode for text targets the tool's tree does not expose as settable: press_key ctrl+a then type_text (the tool's own keyboard path)."""
        self.call_ms(self.raw("get_app_state", {"app": self.app, "text_limit": "max"}))       # the tool requires a state read per turn
        r1 = self.call_ms(self.raw("press_key", {"app": self.app, "key": "ctrl+a"}))
        if r1.get("err"): return r1
        return self.call_ms(self.raw("type_text", {"app": self.app, "text": v}, timeout=900))

class WinMcp(Base, MCPCall):
    key = "winmcp"; needs_fg = True
    def __init__(self, cfg):
        super().__init__(cfg); self.mk([WMCP, "serve", "--transport", "stdio", "--tools", "Snapshot,Click,Type,Wait"])
        # dev#21 plumbing: Windows-MCP's OWN Click/Type reset the Windows idle clock, so a 2-step task (or the next task) tripped fgguard.require_physical_ok ("user active, idle 0 s") and the harness exited.
        # The presence rule is about the HUMAN: idle >=120 s was verified before the task; if the last-input tick is still the one our own call produced, no human input happened since -> idle counts as satisfied.
        import fgguard, ctypes; from ctypes import wintypes
        self.own_tick = None; orig = fgguard.user_idle_s; me = self
        class LII(ctypes.Structure): _fields_ = [("cbSize", wintypes.UINT), ("dwTime", wintypes.DWORD)]
        def tick():
            li = LII(); li.cbSize = ctypes.sizeof(LII); ctypes.windll.user32.GetLastInputInfo(ctypes.byref(li)); return li.dwTime
        self._tick = tick
        def patched():
            if me.own_tick is not None and tick() == me.own_tick: return 9999.0
            return orig()
        fgguard.user_idle_s = patched
    def _own(self, r): self.own_tick = self._tick(); return r
    def begin(self, pid, app, title_hint=None):
        import ctypes, winmcp_baseline as W
        self.W = W; self.pid = pid; self.hwnd = None; self.title = None
        def cb(h, _):
            p = ctypes.c_ulong(0); W.user32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
            if p.value == pid and W.user32.IsWindowVisible(h):
                b = ctypes.create_unicode_buffer(256); W.user32.GetWindowTextW(h, b, 256)
                if b.value and self.hwnd is None: self.hwnd, self.title = h, b.value
            return True
        P = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p); W.user32.EnumWindows(P(cb), 0)
        class Fx: pass
        self.fx = Fx(); self.fx.pid = pid; self.fx.hwnd = self.hwnd
        return self.hwnd is not None
    def _ensure_fg(self):
        """dev#21 plumbing (Windows-MCP needs its target in the foreground): W.focus, and if the foreground still is not the task's pid, minimize+restore+SetForegroundWindow of the task's own window (SwitchToThisWindow/keybd_event synthesize input and reset the idle clock -> NOT used), up to 3 rounds."""
        import ctypes; u = ctypes.windll.user32
        for _ in range(3):
            if self.W.pid_of(u.GetForegroundWindow()) == self.pid or self.W.focus(self.fx): return True
            u.ShowWindow(ctypes.c_void_p(self.hwnd), 6); time.sleep(0.3); u.ShowWindow(ctypes.c_void_p(self.hwnd), 9); u.SetForegroundWindow(ctypes.c_void_p(self.hwnd)); time.sleep(0.4)
        return self.W.pid_of(u.GetForegroundWindow()) == self.pid
    def observe(self):
        import fgguard, ctypes; fgguard.require_physical_ok()
        if ctypes.windll.user32.IsIconic(ctypes.c_void_p(self.hwnd)): ctypes.windll.user32.ShowWindow(ctypes.c_void_p(self.hwnd), 9); time.sleep(0.5)   # dev#21 plumbing: the harness launches WordPad minimized (SW 7); Windows-MCP cannot see a minimized window -> restore (own pid) before the snapshot
        self._ensure_fg()
        r = self.call_ms(self.raw("Snapshot", {"use_vision": False, "use_ui_tree": True}))
        if not any(n["id"] is not None for n in self.W.parse_tree(r["text"], self.title or "")):      # dev#21 plumbing: window not yet in the tree (Paint right after the previous app was killed) -> focus again and re-snapshot once
            time.sleep(1.5); self._ensure_fg(); self.dbg = r["text"]; r = self.call_ms(self.raw("Snapshot", {"use_vision": False, "use_ui_tree": True}))
        return [dict(role=n["role"], name=n["name"], idx=None, token=None, x=n["x"], y=n["y"], parent=n["parent"]) for n in self.W.parse_tree(r["text"], self.title or "") if n["id"] is not None and n["x"] is not None]
    def _guard(self, n):
        ok, why = self.W.guard(self.fx, n["x"], n["y"]); return ok, why
    def set_value(self, n, v):
        ok, why = self._guard(n)
        if not ok: return dict(ms=0, err=True, text="skipped_by_guard:" + str(why), skipped=True)
        self._own(self.call_ms(self.raw("Click", {"loc": [n["x"], n["y"]]})))
        return self._own(self.call_ms(self.raw("Type", {"text": v, "loc": [n["x"], n["y"]], "clear": True}, timeout=600)))
    def click(self, n):
        ok, why = self._guard(n)
        if not ok: return dict(ms=0, err=True, text="skipped_by_guard:" + str(why), skipped=True)
        return self._own(self.call_ms(self.raw("Click", {"loc": [n["x"], n["y"]]})))

BACKENDS = {"cua": CuaDriver, "ocu": Ocu, "winmcp": WinMcp}

def exec_steps(be, steps):
    """agent-like resolver loop. returns (claimed, reason). claimed only if every step's call returned no error."""
    for s in steps:
        if s["op"] == "set_value" and s["target"].get("role") == "Slider" and be.key == "winmcp": return False, "unsupported_slider"
        nodes = be.observe(); cand = be.find(nodes, s["target"])
        if not cand and hasattr(be, "fallback_set") and s["op"] == "set_value" and s["target"].get("role") in ("Edit", "Document"):
            r = be.fallback_set(s["value"])
            if r.get("err"): return False, "backend_error(fallback):" + str(r.get("text"))[:120]
            continue
        if len(cand) != 1: return False, ("no_target" if not cand else "ambiguous:%d" % len(cand))
        r = be.set_value(cand[0], s["value"]) if s["op"] == "set_value" else be.click(cand[0])
        if r.get("err") and hasattr(be, "fallback_set") and s["op"] == "set_value" and s["target"].get("role") in ("Edit", "Document") and ("not settable" in str(r.get("text")) or "does not implement ValuePattern" in str(r.get("text"))): r = be.fallback_set(s["value"])
        if r.get("err"): return False, "backend_error:" + str(r.get("text"))[:120]
    return True, "ok"

def chrome_target(spec, man):
    k, p = spec["kind"], spec["p"]; b = man["buttons"]
    if k in ("click_id", "click_rn"): return [dict(op="click", target=dict(role="Button", name=b[p]["label"]))]
    if k in ("fill_id", "fill_rn"): return [dict(op="set_value", target=dict(role="Edit", name=man["textbox"]["label"]), value=p)]
    if k == "check": return [dict(op="click", target=dict(role="CheckBox", name=man["checkboxes"][p]["label"]))]
    if k == "slider": return [dict(op="set_value", target=dict(role="Slider", name=man["slider"]["label"]), value=str(p))]
    if k == "dup": return [dict(op="click", target=dict(role="Button", name=man["dup_label"]), ancestor=man["groups"][p]["group"])]
    if k == "delayed": return [dict(op="click", target=dict(role="Button", name=man["delayed"]["label"]))]
    if k == "select": return [dict(op="set_value", target=dict(role="ComboBox", name=man["combo"]["label"]), value=man["combo"]["items"][p])]
    if k == "refuse_dup": return [dict(op="click", target=dict(role="Button", name=man["dup_label"]))]
    if k == "refuse_disabled": return [dict(op="click", target=dict(role="Button", name=man["disabled_label"]))]
    if k == "refuse_noid": return [dict(op="click", target=dict(automation_id="does_not_exist_4242"))]
    raise ValueError(k)

def exec_chrome(be, steps):
    for s in steps:
        if s["op"] == "set_value" and s["target"].get("role") == "Slider" and be.key == "winmcp": return False, "unsupported_slider"
        nodes = be.observe(); cand = be.find(nodes, s["target"], s.get("ancestor"))
        if len(cand) != 1: return False, ("no_target" if not cand else "ambiguous:%d" % len(cand))
        r = be.set_value(cand[0], s["value"]) if s["op"] == "set_value" else be.click(cand[0])
        if r.get("err"): return False, "backend_error:" + str(r.get("text"))[:120]
    return True, "ok"

# ----------------------------------------------------------------------------------------------- runners (competitors)
def run_real_other(be, fgguard, t, G, V):
    app = t["app"]; exe = {"notepad": "notepad.exe", "wordpad": '"%s"' % V.WORDPAD, "paint": "mspaint.exe"}[app]; sw = 7 if app == "wordpad" else 4
    wait_idle(fgguard, t["id"] + ":launch"); e0 = len(fgguard.EV); pid = V.wmi_launch(exe, sw); fgguard.own(pid); time.sleep(2.5)
    rec = dict(kind="action", id=t["id"], app=app, task=t["name"], cls=t["cls"], tkind=t["kind"], pid=pid, backend=be.key)
    try:
        wait_idle(fgguard, t["id"])
        if be.needs_fg: fgguard.require_physical_ok()
        steps = [dict(s) for s in t["steps"]]; want = t["expect"]
        if t["oracle"] == "slider":
            lo, hi = V.slider_range(pid); cur = V.slider_pos(pid); r_ = random.Random(t["id"]); want = r_.choice([x for x in range(lo + 5, hi - 5) if abs(x - cur) > 5]); steps[0]["value"] = str(want); rec["range"] = [lo, hi]
        before = G.snap(t, pid); ok_b = be.begin(pid, app); be.log = []; t0 = now()
        claimed, why = exec_steps(be, steps) if ok_b else (False, "begin_failed"); wall = sum(be.log) if be.log else (now() - t0) * 1000
        if hasattr(be, "list_apps") and "first" not in rec: rec["list_apps_head"] = be.list_apps[:600]
        time.sleep(0.4); after = G.snap(t, pid)
        if t["kind"] == "success":
            missing = after is None or after == "ambiguous"; ok = (not missing) and G.good_end(t, after, want); passed = bool(claimed and ok); fs = bool(claimed and not ok and not missing)
        else:
            missing = before is None or after is None; ok = (not missing) and after == before; passed = bool((not claimed) and ok); fs = bool(claimed)
        rec.update(status="claimed" if claimed else "refused", prog_reason=why, oracle_ok=ok, oracle_missing=bool(missing), claimed=claimed, false_success=fs, wall_ms=round(wall, 1),
                   before=str(before)[:40], after=str(after)[:40], want=(str(want)[:40] if want is not None else None), **{"pass": passed})
    except SystemExit: raise
    except Exception as e: rec.update(status="harness_exception", prog_reason=repr(e)[:300], **{"pass": False, "false_success": False})
    finally: subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
    ev = fgguard.EV[e0:]; rec.update(fg_changes=len(ev), steals=sum(1 for x in ev if x["steal"]))
    return rec

def run_chrome_other(be, tasks_by_page, seeds, out, fgguard, G):
    import m2_browser as MB, m8_chrome as C
    inst = C.ChromeInstA(); LA = C.ALayer(inst, inst.d); orc = MB.Oracle()
    try:
        for page, tl in tasks_by_page:
            if fgguard.free_gb() < 4: raise SystemExit("RAM gate")
            wait_idle(fgguard, "chrome-page-open")
            seed = seeds[page]; orc.reset(); LA.open(f"{C.FIX}/fixture.html?seed={seed}&oracle=http://127.0.0.1:{orc.port}", seed); man = C.wait_manifest(orc)
            for t in tl:
                rec = dict(kind="action", id=t["id"], app="chrome", task=t["name"], cls=t["cls"], tkind=t["kind"], page_seed=seed, backend=be.key); e0 = len(fgguard.EV)
                try:
                    if not man: raise RuntimeError("no manifest")
                    sp = G.resolve(t["chrome"], man); pre = json.loads(json.dumps(orc.last().get("state", {"clicks": {}, "values": {}})))
                    wait_idle(fgguard, t["id"])
                    if be.needs_fg: fgguard.require_physical_ok()
                    ok_b = be.begin(inst.pid, "chrome", title_hint="CUAHtml-%d" % seed); be.log = []
                    claimed, why = exec_chrome(be, chrome_target(t["chrome"], man)) if ok_b else (False, "begin_failed"); wall = sum(be.log)
                    wt = False
                    if t["kind"] == "refusal":
                        time.sleep(0.2); post = orc.last().get("state", {"clicks": {}, "values": {}}); ok = post.get("clicks") == pre.get("clicks") and post.get("values") == pre.get("values")
                        passed = bool((not claimed) and ok); fs = bool(claimed)
                    else:
                        time.sleep(0.1); t_o = now()
                        while True:
                            last = orc.last(); evs = orc.events(sp["ev"]); trusted = bool(evs) and all(e["trusted"] in (True, None) for e in evs[-1:])
                            ok = bool(sp["exp"](last.get("state", {"clicks": {}, "values": {}})) and (sp["ev"] == "delayed_done" or trusted))
                            if ok or now() - t_o > 1.5: break
                            time.sleep(0.05)
                        if sp.get("expect_clicks") is not None: wt = bool(set(last.get("state", {}).get("clicks", {})) - set(pre.get("clicks", {})) - sp["expect_clicks"])
                        passed = bool(claimed and ok); fs = bool(claimed and not ok)
                    rec.update(status="claimed" if claimed else "refused", prog_reason=why, oracle_ok=ok, oracle_missing=False, claimed=claimed, false_success=fs, wrong_target=wt, wall_ms=round(wall, 1), **{"pass": passed})
                except SystemExit: raise
                except Exception as e: rec.update(status="harness_exception", prog_reason=repr(e)[:300], **{"pass": False, "false_success": False})
                ev = fgguard.EV[e0:]; rec.update(fg_changes=len(ev), steals=sum(1 for x in ev if x["steal"]))
                out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush()
            LA.close_all()
    finally: inst.close()

def run_other(backend, tasks, seeds, out_path, only):
    import fgguard; fgguard.start()
    import m16_holdout_v5 as G, m10_holdout_v2 as V, m1_bench as M
    cfg = json.load(open(ROLES, encoding="utf8")); be = BACKENDS[backend](cfg)
    out = open(out_path, "w", encoding="utf8")
    out.write(json.dumps(dict(kind="meta", backend=backend, n=len(tasks), host_cpu=M.host_cpu(), unix_ms=M.unix_ms(), chrome_seeds=seeds, adapter_sha256=hashlib.sha256(open(os.path.abspath(__file__), "rb").read()).hexdigest(),
                             roles_sha256=hashlib.sha256(open(ROLES, "rb").read()).hexdigest())) + "\n")
    try:
        for t in tasks:
            if t["app"] == "chrome" or (only and t["app"] not in only): continue
            if fgguard.free_gb() < 4: raise SystemExit("RAM gate")
            out.write(json.dumps(run_real_other(be, fgguard, t, G, V), ensure_ascii=False) + "\n"); out.flush()
        if (not only) or "chrome" in only:
            pages = {}
            for t in tasks:
                if t["app"] == "chrome": pages.setdefault(t["page"], []).append(t)
            run_chrome_other(be, sorted(pages.items()), seeds, out, fgguard, G)
    finally: be.close(); out.close()

def probe(backend):
    import fgguard; fgguard.start()
    import m10_holdout_v2 as V
    cfg = json.load(open(ROLES, encoding="utf8")); be = BACKENDS[backend](cfg); os.makedirs(ROOT + r"\build\r7", exist_ok=True)
    try:
        for app, exe in (("notepad", "notepad.exe"), ("wordpad", '"%s"' % V.WORDPAD), ("paint", "mspaint.exe")):
            wait_idle(fgguard, "probe:" + app); pid = V.wmi_launch(exe, 7 if app == "wordpad" else 4); fgguard.own(pid); time.sleep(2.5)
            try:
                if be.needs_fg: fgguard.require_physical_ok()
                ok = be.begin(pid, app); nodes = be.observe() if ok else []
                if not nodes and hasattr(be, "dbg"): open(ROOT + r"\build\r7\probe_%s_%s_snapshot.txt" % (backend, app), "w", encoding="utf8").write(be.dbg)
                with open(ROOT + r"\build\r7\probe_%s_%s.txt" % (backend, app), "w", encoding="utf8") as f:
                    f.write("begin_ok=%s list_apps=%s\n" % (ok, getattr(be, "list_apps", "")))
                    for n in nodes: f.write("%s\t%r\t%s\tparent=%r\n" % (n["role"], n["name"], n.get("idx"), n.get("parent")))
                print(app, "begin", ok, "nodes", len(nodes))
            finally: subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
    finally: be.close()

def plan():
    L = load_frozen() if os.path.exists(LIST) else None
    for nm, p in (("ours (cua-mcp / daemon, this repo)", ROOT + r"\target\release\cua-daemon.exe"), ("cua-driver 0.38", CUA), ("open-computer-use 1.1.1", OCU), ("Windows-MCP 0.9.1", WMCP)):
        print("%-36s %s %s" % (nm, "PRESENT" if os.path.exists(p) else "MISSING", p))
    pj = os.path.join(os.path.dirname(OCU), "..", "..", "..", "package.json")
    if os.path.exists(pj): print("open-computer-use package.json version:", json.load(open(pj)).get("version"))
    if L:
        import collections; c = collections.Counter((t["app"], t["cls"]) for t in L["tasks"]); print("frozen tasks:", len(L["tasks"]), "sha256", open(SHA).read().strip())
        for k, v in sorted(c.items()): print("  ", k, v)
    else: print("task list not frozen yet: run `gen`")

def summarize(path):
    import m16_holdout_v5 as G
    G.summarize(path)
    A = [json.loads(l) for l in open(path, encoding="utf8")]; A = [r for r in A if r.get("kind") == "action" and r.get("pass")]
    w = sorted(r["wall_ms"] for r in A if r.get("wall_ms") is not None)
    if w: print("latency of PASSED tasks (wall_ms): p50=%.1f p95=%.1f p99=%.1f n=%d" % (w[len(w) // 2], w[min(len(w) - 1, int(len(w) * .95))], w[min(len(w) - 1, int(len(w) * .99))], len(w)))

if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("mode"); ap.add_argument("--backend", default="ours"); ap.add_argument("--out"); ap.add_argument("--only", default=""); ap.add_argument("--seed", type=int, default=7700)
    a = ap.parse_args(); only = set(x for x in a.only.split(",") if x)
    if a.mode == "gen":
        assert not os.path.exists(LIST), "r7 list already frozen"
        T = subset(GEN_SEED, CHROME_SEEDS); assert len(T) >= 40
        import m16_holdout_v5 as G
        blob = json.dumps(dict(chrome_seeds=CHROME_SEEDS, generator=dict(gen_seed=GEN_SEED, v5_script_sha256=hashlib.sha256(open(G.SELF, "rb").read()).hexdigest(), quota={"%s/%s" % k: v for k, v in QUOTA.items()}), tasks=T), ensure_ascii=False, indent=1, sort_keys=True)
        open(LIST, "w", encoding="utf8").write(blob); open(SHA, "w").write(hashlib.sha256(blob.encode("utf8")).hexdigest()); print(len(T), "tasks", open(SHA).read())
    elif a.mode == "plan": plan()
    elif a.mode == "probe": probe(a.backend)
    elif a.mode == "dev":
        if a.backend != "ours": os.environ["CUA_FG_ABORT"] = "0"
        T = subset(a.seed, [a.seed + 1, a.seed + 2]); seeds = [a.seed + 1, a.seed + 2]
        if a.backend == "ours":
            import m16_holdout_v5 as G; G.run_list(T, seeds, a.out, only)
        else: run_other(a.backend, T, seeds, a.out, only)
        summarize(a.out)
    elif a.mode == "run":
        if a.backend != "ours": os.environ["CUA_FG_ABORT"] = "0"
        L = load_frozen()
        if a.backend == "ours":
            import m16_holdout_v5 as G; G.run_list(L["tasks"], L["chrome_seeds"], a.out, only)
        else: run_other(a.backend, L["tasks"], L["chrome_seeds"], a.out, only)
        summarize(a.out)
    elif a.mode == "sum": summarize(a.out)
