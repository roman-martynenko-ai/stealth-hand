"""R25 FAIR HEAD-TO-HEAD WITH A REAL MODEL: Claude (`claude -p`, sonnet) drives each of 4 tools through ITS OWN MCP server on the SAME tasks.
Arms: ours (cua-mcp + our skill) | cua (cua-driver 0.38 `mcp`) | ocu (open-computer-use 1.1.1 `mcp`) | winmcp (Windows-MCP 0.9.1 `serve --transport stdio`).
Sets: A = the 30 R4 tasks (ours was tuned against them) | B = 31 NEW frozen tasks (bench/r25_tasks_B.json, sha in reports/raw/r25_freeze.json; B is the headline).
Same model / --max-turns / timeout / task text / neutral prompt for every arm; arm order is shuffled per task (seeded); every run starts a FRESH app (or fresh page window).
Oracles are independent of every tool (bench/r25_oracles.py for B, m14_r4_real oracles for A). NOTHING here is run automatically: see --plan, --dry.
PER-ARM DIFFERENCES (all deliberate, documented here): ours gets its own skill file (cwd) and a harness-side pid allowlist (its safety layer); competitors get nothing but their server's own instructions;
 cua: browser_*/launch_app/kill_app/bring_to_front withheld (rule: never attach/launch browsers, harness owns app lifecycle; same as R4 base); winmcp: server started with --tools restricted to the GUI tools (no PowerShell/FileSystem/Registry/Process: a shell would bypass the GUI);
 ocu: all 9 tools. Prompt = identical neutral text incl. target pid; no window id, no 'background' hint.
USAGE
  python bench/r25_compare.py --plan                         # no GUI: counts + runtime estimate
  python bench/r25_compare.py --dry --arms ours --tasks B-np-01,B-wp-02,B-pt-01   # dev dry run -> build/r25/dry (discarded)
  python bench/r25_compare.py --arms ours,cua,ocu,winmcp --sets B,A --resume --out-dir reports/raw/r25"""
import argparse, ctypes, hashlib, json, os, random, shutil, subprocess, sys, time
HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
ROOT = os.path.dirname(HERE); SCR = ROOT + r"\build\r25"; WORK = SCR + r"\work"
FREEZE = ROOT + r"\reports\raw\r25_freeze.json"; TASKS_B = HERE + r"\r25_tasks_B.json"; PAUSE_LOG = ROOT + r"\reports\raw\r7_pauses.jsonl"
now = time.perf_counter; u32 = ctypes.windll.user32
CUA = os.path.expandvars(r"%LOCALAPPDATA%\Programs\Cua\cua-driver\bin\cua-driver.exe")
OCU = os.path.expandvars(r"%APPDATA%\npm\node_modules\open-computer-use\dist\windows\amd64\open-computer-use.exe")
WMCP = ROOT + r"\build\winmcp\venv\Scripts\windows-mcp.exe"
CALC = r"C:\Windows\System32\win32calc.exe"
OURS_T = ["cua_doctor", "cua_windows", "cua_observe", "cua_resolve", "cua_run", "cua_verify", "cua_status", "cua_stop", "cua_skill"]
CUA_T = ["list_windows", "get_window_state", "click", "double_click", "right_click", "type_text", "set_value", "press_key", "hotkey", "scroll", "drag", "run_steps", "verify_state", "list_apps", "get_accessibility_tree", "get_guide", "zoom"]
OCU_T = ["click", "drag", "get_app_state", "list_apps", "perform_secondary_action", "press_key", "scroll", "set_value", "type_text"]
WM_T = ["App", "Click", "Type", "Scroll", "Move", "Shortcut", "Snapshot", "Screenshot", "Wait", "WaitFor", "MultiSelect", "MultiEdit", "Clipboard", "ControlStatus", "DisplayInventory"]
ARMS = {"ours": ("cua", OURS_T), "cua": ("cuadriver", CUA_T), "ocu": ("ocu", OCU_T), "winmcp": ("winmcp", WM_T)}
# rough per-run seconds (claude wall + launch/teardown) used ONLY by --plan; source: m23/m14 raw for ours/cua, ASSUMPTION for ocu/winmcp (not measured with an LLM)
EST_S = {("ours", "A"): 17, ("ours", "B"): 28, ("cua", "A"): 26, ("cua", "B"): 40, ("ocu", "A"): 40, ("ocu", "B"): 55, ("winmcp", "A"): 55, ("winmcp", "B"): 75}   # ours: m23 (A) + r25 dry (B); cua A: m14 base; rest = ASSUMPTION
EST_S.update({(a, st): EST_S[(a, "B")] for a in ("ours", "cua", "ocu", "winmcp") for st in "CD"})   # set C: same apps/kinds as B

# ------------------------------------------------------------------ presence (owner rule: competitors move the foreground)
class Presence:
    """wait_idle(min_idle 120 s, poll 60 s) before every competitor run. The arm's own synthetic input (e.g. Windows-MCP SendInput) also resets GetLastInputInfo; to avoid ~120 s of dead time
    after every task, input that appeared between run_begin and run_end is attributed to the arm (baseline unchanged). Any input change seen outside a run window = the user -> idle restarts, pause + log.
    Blind spot: a user returning DURING a run is absorbed until their next input after the run. --strict-idle = raw GetLastInputInfo (every arm input counts; ~+120 s per competitor run)."""
    def __init__(self, fg, strict): self.fg = fg; self.strict = strict; self.foreign = None; self.seen = None
    def _tick(self):
        class L(ctypes.Structure): _fields_ = [("cb", ctypes.c_uint), ("t", ctypes.c_uint)]
        li = L(); li.cb = ctypes.sizeof(L); ctypes.windll.user32.GetLastInputInfo(ctypes.byref(li)); return li.t, ctypes.windll.kernel32.GetTickCount()
    def idle(self):
        if self.strict: return self.fg.user_idle_s()
        t, cur = self._tick()
        if self.foreign is None or t != self.seen: self.foreign = t; self.seen = t
        return ((cur - self.foreign) & 0xFFFFFFFF) / 1000.0
    def run_begin(self): self.idle()
    def run_end(self):
        if not self.strict: self.seen = self._tick()[0]
    def wait(self, tag, min_idle=120, poll=60):
        t0 = time.time(); n = 0
        while self.idle() < min_idle:
            n += 1
            with open(PAUSE_LOG, "a", encoding="utf8") as f: f.write(json.dumps(dict(unix=time.time(), tag=tag, idle_s=round(self.idle(), 1), waited_s=round(time.time() - t0, 1), poll=n)) + chr(10))
            time.sleep(poll)
        return round(time.time() - t0, 1)

# ------------------------------------------------------------------ tasks
def load_tasks(sets):
    import m14_r4_real as M
    fr = json.load(open(FREEZE)); blob = open(TASKS_B, "rb").read()
    assert hashlib.sha256(blob).hexdigest() == fr["tasks_B_sha256"], "set B changed after freeze"
    A = M.make_tasks(); assert hashlib.sha256(json.dumps(A, sort_keys=True, ensure_ascii=False).encode()).hexdigest() == fr["set_A_sha256"], "set A differs from the R4 definition"
    B = json.loads(blob.decode("utf8"))
    for t in A: t["set"] = "A"
    for t in B: t["set"] = "B"
    C = []
    if "C" in sets:  # fresh unseen set, frozen outside the repo (devs never see it)
        pc = os.path.join(os.environ.get("CUA_HIDDEN_SETS", ""), "cua_setC", "r25_tasks_C.json"); bc = open(pc, "rb").read()
        assert hashlib.sha256(bc).hexdigest() == "d608af3ac6c45a949dd1a84210140fc88c505afad9601ac9aba71d3b4537a580", "set C changed after freeze"
        C = json.loads(bc.decode("utf8"))
        for t in C: t["set"] = "C"
    D = []
    if "D" in sets:  # fresh set D (12.12 day), held-out apps; prep/launch/oracles live outside the repo
        pd = SETD + (r"\r27_train_D.json" if os.environ.get("R27_TRAIN") else r"\r27_tasks_D.json"); bd = open(pd, "rb").read()
        if not os.environ.get("R27_TRAIN"): assert hashlib.sha256(bd).hexdigest() == SETD_SHA, "set D changed after freeze"
        D = json.loads(bd.decode("utf8"))
        for t in D: t["set"] = "D"
    return [t for s in sets for t in (A if s == "A" else B if s == "B" else C if s == "C" else D)]

SETD = os.path.join(os.environ.get("CUA_HIDDEN_SETS", ""), "cua_setD"); SETD_SHA = "28163bba17f6efdc6775ea17e72a9d210e6d6519cb6c49b14ef55fa26f3e0c0d"
def _setd():
    import importlib.util as U
    sp = U.spec_from_file_location("oracles_D", SETD + r"\oracles_D.py"); m = U.module_from_spec(sp); sp.loader.exec_module(m); return m

def arm_order(arms, seed, tid):
    a = list(arms); random.Random(int(hashlib.sha256(("%d|%s" % (seed, tid)).encode()).hexdigest()[:12], 16)).shuffle(a); return a

# ------------------------------------------------------------------ one run
TAIL = " Finish your last message with exactly one line: RESULT: DONE (you did it and checked), RESULT: FAILED (you could not or the thing does not exist), or RESULT: ANSWER <value> (when asked to read or compute something)."
def prompt_for(where, pid, task_text):
    return ('You can control a Windows desktop application through the MCP tools available to you; use only those tools. The target is the %s (process id %d). Work only in that window and the dialogs it opens; do not use any other window. Task: %s%s' % (where, pid, task_text, TAIL))

def mcp_cfg(arm, pipe):
    if arm == "ours": srv = {"command": ROOT.replace("\\", "/") + "/target/release/cua-mcp.exe", "args": [], "env": {"CUA_PIPE": pipe, "CUA_SKILLS": (SCR + r"\skills").replace("\\", "/"), "CUA_NO_AUTOSTART": "1"}}
    elif arm == "cua": srv = {"command": CUA.replace("\\", "/"), "args": ["mcp"]}
    elif arm == "ocu": srv = {"command": OCU.replace("\\", "/"), "args": ["mcp"]}
    else: srv = {"command": WMCP.replace("\\", "/"), "args": ["serve", "--transport", "stdio", "--tools", ",".join(WM_T)]}
    p = SCR + r"\mcp_%s.json" % arm; json.dump({"mcpServers": {ARMS[arm][0]: srv}}, open(p, "w")); return p

def run_claude(arm, prompt, mcp, model, timeout, max_turns):
    key, tools = ARMS[arm]; cwd = SCR + r"\cwd_" + arm
    cmd = [shutil.which("claude"), "-p", "--model", model, "--setting-sources", "project", "--tools", "", "--strict-mcp-config", "--mcp-config", mcp,
           "--allowedTools", ",".join("mcp__%s__%s" % (key, x) for x in tools), "--max-turns", str(max_turns), "--output-format", "stream-json", "--verbose"]
    t0 = now()
    try:
        r = subprocess.run(cmd, input=prompt, capture_output=True, text=True, encoding="utf8", cwd=cwd, timeout=timeout, creationflags=0x08000000); out, rc, to = r.stdout, r.returncode, False
    except subprocess.TimeoutExpired as e:
        out, rc, to = (e.stdout.decode("utf8", "replace") if isinstance(e.stdout, bytes) else (e.stdout or "")), -1, True
    return out, rc, to, now() - t0

def parse(stdout):
    res, names, errs = {}, [], 0
    for l in stdout.splitlines():
        try: j = json.loads(l)
        except Exception: continue
        if j.get("type") == "assistant":
            for c in (j.get("message") or {}).get("content") or []:
                if c.get("type") == "tool_use": names.append(c.get("name"))
        elif j.get("type") == "user":
            for c in (j.get("message") or {}).get("content") or []:
                if isinstance(c, dict) and c.get("type") == "tool_result" and c.get("is_error"): errs += 1
        elif j.get("type") == "result": res = j
    return res, names, errs

def open_page(inst, url):
    """fresh Chrome window of the harness-owned chrome-test instance, ON-SCREEN (same for every arm and both sets; R4 used an off-screen window)."""
    from websockets.sync.client import connect
    before = {w["id"] for w in inst.d.windows() if w["pid"] == inst.pid}
    ws = connect("ws://127.0.0.1:%s%s" % (inst.port, inst.path)); ws.send(json.dumps(dict(id=1, method="Target.createTarget", params=dict(url=url, newWindow=True, background=True, left=80, top=60, width=1100, height=800)))); r = json.loads(ws.recv()); ws.close()
    t = now(); win = None
    while now() - t < 15 and not win:
        new = [w for w in inst.d.windows() if w["pid"] == inst.pid and w["id"] not in before and "CUAHtml" in w.get("title", "")]; win = new[0] if new else None; time.sleep(0.2)
    time.sleep(1.5); return r["result"]["targetId"], win

def close_target(inst, tid):
    from websockets.sync.client import connect
    try: ws = connect("ws://127.0.0.1:%s%s" % (inst.port, inst.path)); ws.send(json.dumps(dict(id=1, method="Target.closeTarget", params=dict(targetId=tid)))); ws.recv(); ws.close()
    except Exception: pass

def run_one(t, arm, a, fgguard, inst_box, orc_box, d, pres):
    import m10_holdout_v2 as V, m14_r4_real as M, r25_oracles as O
    rec = dict(set=t["set"], id=t["id"], app=t["app"], arm=arm, model=a.model, seed=a.seed, unix=time.time(), refuse=bool(t.get("refuse")) or t["check"][0] in ("refuse_text", "refuse_rich", "refuse_tab"))
    pid = None; tid = None; man = None; events = []
    try:
        wd = WORK + "\\" + t["id"]; shutil.rmtree(wd, ignore_errors=True); os.makedirs(wd, exist_ok=True)
        for fn, txt in (t.get("prefile") or {}).items(): open(wd + "\\" + fn, "wb").write(txt.encode("utf8"))
        DO = _setd() if t["set"] == "D" else None; dst = DO.prepare(t, wd) if DO else {}
        if t["app"] == "chrome":
            import m2_browser as MB, m8_chrome as C
            if inst_box[0] is None: inst_box[0] = C.ChromeInstA(); orc_box[0] = MB.Oracle()
            inst, orc = inst_box[0], orc_box[0]; orc.reset(); pid = inst.pid
            if t["set"] == "A": url = f"{C.FIX}/fixture.html?seed={t['seed']}&oracle=http://127.0.0.1:{orc.port}"; mark = "CUAHtml-%d" % t["seed"]
            else: url = C.FIX + "/" + t["page"] + ("&" if "?" in t["page"] else "?") + "oracle=http://127.0.0.1:%d" % orc.port; mark = "CUAHtml-R25"
            try: tid, win = open_page(inst, url)
            except (ConnectionError, OSError):   # r27D: the shared Chrome died mid-run -> fresh instance, one retry
                inst_box[0] = C.ChromeInstA(); inst = inst_box[0]; pid = inst.pid; tid, win = open_page(inst, url)
            rec["window_found"] = bool(win)
            if t["set"] == "A": man = C.wait_manifest(orc); text = M.chrome_prompt(t["chrome"], man)
            else: text = t["prompt"]
            where = "Chrome browser window whose title contains \"%s\"" % mark
        elif DO and t["app"] in DO.HELD:
            pid, where = DO.launch(t, wd, V, M); fgguard.own(pid); text = t["prompt"]
        else:
            exe = {"notepad": "notepad.exe", "wordpad": '"%s"' % V.WORDPAD, "paint": "mspaint.exe", "calc": CALC}[t["app"]]
            pid = V.wmi_launch(exe, 7 if t["app"] == "wordpad" else 4); fgguard.own(pid); time.sleep(2.5)
            if t.get("pre") is not None and t["app"] in ("notepad", "wordpad"): M.set_text(pid, "edit" if t["app"] == "notepad" else "richedit50w", t["pre"]); time.sleep(0.3)
            text = (t["prompt"].replace("{dir}", wd) if t["set"] == "B" else t["prompt"])
            where = {"notepad": "Notepad", "wordpad": "WordPad", "paint": "Paint", "calc": "Calculator"}[t["app"]] + " window titled \"%s\"" % M.top_title(pid)
        if d and arm == "ours": d.allow(pid)
        prompt = prompt_for(where, pid, text); rec["prompt"] = prompt
        rec["waited_idle_s"] = pres.wait("r25:%s:%s" % (arm, t["id"]))   # owner 11.12: ours may use the foreground too -> same presence rule for every arm
        e0 = len(fgguard.EV); fgguard.note_start("r25_%s_%s" % (arm, t["id"])); pres.run_begin()
        stdout, rc, to, wall = run_claude(arm, prompt, a.mcp[arm], a.model, a.timeout, a.max_turns)
        pres.run_end(); fgguard.note_end("done"); ev = fgguard.EV[e0:]
        open(a.rawdir + r"\%s_%s_%s.jsonl" % (t["set"], t["id"], arm), "w", encoding="utf8").write(stdout)
        res, names, terr = parse(stdout); fgm = stdout.count('\\"used_foreground\\":true') + stdout.count('"used_foreground":true'); rec["used_foreground"] = fgm > 0; rec["fg_marked_runs"] = fgm; txt = res.get("result") or ""; vd, ans = M.verdict(txt); u = res.get("usage") or {}; time.sleep(1.0)
        if t["app"] == "chrome": events = list(orc_box[0].posts)
        if t["set"] == "A":
            if t["app"] == "chrome": ok = bool(M.chrome_oracle(t["chrome"], man, orc_box[0].last().get("state", {"clicks": {}, "values": {}}))); detail = json.dumps(orc_box[0].last().get("state", {}))[:200]
            else: ok, detail = M.real_oracle(t, pid, ans if vd == "ANSWER" else (txt if vd else None)); detail = str(detail)[:80]
        else:
            cx = dict(pid=pid, answer=(ans if vd == "ANSWER" else None), events=events)
            ok, detail = DO.check(t, cx, dst) if (DO and t["app"] in DO.HELD) else O.check(t, cx); detail = str(detail)[:120]
        claimed = vd in ("DONE", "ANSWER"); refusal = rec["refuse"]
        rec.update(oracle_ok=bool(ok), detail=detail, verdict=vd, answer=ans, claimed_done=claimed, false_claim=bool(claimed and not ok), success=bool(ok and (vd != "DONE" if refusal else claimed)),
                   rc=rc, timeout=to, is_error=res.get("is_error"), num_turns=res.get("num_turns"), tool_calls=len(names), tool_errors=terr, tool_names=names, wall_s=round(wall, 1), cost_usd=res.get("total_cost_usd"),
                   usage={k: u.get(k) for k in ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")}, models=list((res.get("modelUsage") or {}).keys()), claim=txt[-300:],
                   fg_changes=len(ev), steals=sum(1 for x in ev if x["steal"]))
    except SystemExit: raise
    except Exception as e: rec.update(success=False, false_claim=False, harness_error=repr(e)[:300], steals=rec.get("steals", 0))
    finally:
        if d and pid and arm == "ours":
            try: d.call({"cmd": "policy_revoke", "pid": pid})
            except Exception: pass
        if t["app"] == "chrome" and tid: close_target(inst_box[0], tid)
        elif pid and t["app"] != "chrome":
            subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
            _wait_exit(pid)   # r27D: Excel kept book.xlsx locked -> next prepare hit PermissionError
    return rec

def _wait_exit(pid, limit=15.0):
    import ctypes
    k = ctypes.windll.kernel32; h = k.OpenProcess(0x00100000, False, int(pid))   # SYNCHRONIZE
    if h: k.WaitForSingleObject(h, int(limit * 1000)); k.CloseHandle(h)

# ------------------------------------------------------------------ main
def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--arms", default="ours,cua,ocu,winmcp"); ap.add_argument("--sets", default="B,A"); ap.add_argument("--out-dir", default=r"reports/raw/r25")
    ap.add_argument("--resume", action="store_true"); ap.add_argument("--tasks", default=""); ap.add_argument("--model", default="sonnet"); ap.add_argument("--timeout", type=int, default=300)
    ap.add_argument("--max-turns", type=int, default=25); ap.add_argument("--seed", type=int, default=2500); ap.add_argument("--budget-min", type=float, default=170)
    ap.add_argument("--plan", action="store_true"); ap.add_argument("--dry", action="store_true", help="dev dry run: output goes to build/r25/dry, not official"); ap.add_argument("--strict-idle", action="store_true"); ap.add_argument("--skip", default="", help="comma list arm:set to leave out, e.g. ocu:A,winmcp:A")
    a = ap.parse_args(); arms = [x for x in a.arms.split(",") if x]; sets = [x for x in a.sets.split(",") if x]
    assert all(x in ARMS for x in arms) and all(x in "ABCD" for x in sets) and a.model != "opus" and "opus" not in a.model
    sk = SCR + r"\skills\apps"; shutil.rmtree(sk, ignore_errors=True); shutil.copytree(ROOT + r"\skills\apps", sk)  # shipped app skills only (no candidates)
    T = load_tasks(sets); only = set(x for x in a.tasks.split(",") if x)
    if only: T = [t for t in T if t["id"] in only]
    out_dir = (SCR + r"\dry") if a.dry else (a.out_dir if os.path.isabs(a.out_dir) else os.path.join(ROOT, a.out_dir)); os.makedirs(out_dir, exist_ok=True); res_path = out_dir + r"\results.jsonl"
    done = set()
    if a.resume and os.path.exists(res_path):
        for l in open(res_path, encoding="utf8"):
            if l.strip(): r = json.loads(l); done.add((r["set"], r["id"], r["arm"]))
    skip = set(tuple(x.split(":")) for x in a.skip.split(",") if x)
    todo = [(t, arm) for t in T for arm in arm_order(arms, a.seed, t["id"]) if (t["set"], t["id"], arm) not in done and (arm, t["set"]) not in skip]
    if a.plan:
        print("runs to do: %d  (tasks %d x arms %d, done %d, skip %s)" % (len(todo), len(T), len(arms), len(done), sorted(skip))); tot = 0
        for arm in arms:
            for st in sets:
                n = sum(1 for t, x in todo if x == arm and t["set"] == st); tot += n * EST_S[(arm, st)]
                if n: print("  %-7s set %s %3d runs x ~%ds = %.0f min" % (arm, st, n, EST_S[(arm, st)], n * EST_S[(arm, st)] / 60))
        print("  total ~%.0f min (+ idle waits, if the owner is around; estimates in EST_S, ocu/winmcp are assumptions)" % (tot / 60)); return
    import fgguard; os.environ["CUA_FG_ABORT"] = "0"   # a steal is DATA for every arm in this run (no abort)
    for arm in arms:
        os.makedirs(SCR + r"\cwd_" + arm, exist_ok=True)
    os.makedirs(SCR + r"\cwd_ours\.claude\skills\cua", exist_ok=True); shutil.copy(ROOT + r"\.claude\skills\cua\SKILL.md", SCR + r"\cwd_ours\.claude\skills\cua\SKILL.md"); os.makedirs(SCR + r"\skills", exist_ok=True)
    a.rawdir = out_dir + r"\raw"; os.makedirs(a.rawdir, exist_ok=True)
    pipe = "r25_%d" % os.getpid(); a.mcp = {arm: mcp_cfg(arm, pipe) for arm in arms}
    d = None
    if "ours" in arms:
        from cuaclient import Daemon; d = Daemon(pipe, fault=False)
    pres = Presence(fgguard, a.strict_idle); inst_box = [None]; orc_box = [None]; t_start = time.time(); out = open(res_path, "a", encoding="utf8")
    try:
        for i, (t, arm) in enumerate(todo):
            if (time.time() - t_start) / 60 > a.budget_min: print("BUDGET reached after %d runs: rerun the same command with --resume" % i); break
            if fgguard.free_gb() < 4: print("RAM gate: stop"); break
            rec = run_one(t, arm, a, fgguard, inst_box, orc_box, d, pres); rec["order_index"] = i
            out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush()
            print("%s %s %-6s ok=%s v=%s turns=%s wall=%s steals=%s %s" % (t["set"], t["id"], arm, rec.get("oracle_ok"), rec.get("verdict"), rec.get("num_turns"), rec.get("wall_s"), rec.get("steals"), rec.get("harness_error") or ""), flush=True)
    finally:
        if inst_box[0]: inst_box[0].close()
        if d: d.close()
if __name__ == "__main__": main()
