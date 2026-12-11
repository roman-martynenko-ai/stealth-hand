"""M5 / dev#14 R4: REAL tasks WITH CLAUDE (`claude -p`), natural language, real apps (Notepad, WordPad, Paint) + chrome-test fixture pages.
Two arms, SAME tasks / seeds / oracles / model / flags:  ours = cua-mcp (+ our skill in the project dir, cua_* tools)   vs   base = stock cua-driver 0.38 `mcp` (desktop tools only, no launch/kill/bring_to_front/browser_*).
Per task a FRESH app/page. Claude is told to end with 'RESULT: DONE' / 'RESULT: FAILED' / 'RESULT: ANSWER <x>'. Success = independent oracle (WM_GETTEXT, EM_GETZOOM, native IUIAutomation client, page oracle server), never the claim.
false claim = RESULT: DONE while the oracle disagrees. Steals/fg changes per task from fgguard (CUA_FG_ABORT=1 for ours: first steal aborts; baseline arm runs with abort OFF so a steal is DATA, not a crash).
  python bench/m14_r4_real.py --arm ours|base --out reports/raw/m14_r4_<arm>.jsonl [--tasks N1,N2,..] [--model sonnet]
Run order per arm: all tasks serially (<=1 app + <=1 chrome-test alive). Budget: 30 tasks x 2 arms = 60 claude runs, no retries."""
import argparse, ctypes, hashlib, json, os, random, re, shutil, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))); SCR = ROOT + r"\build\m14r4"
now = time.perf_counter; u32 = ctypes.windll.user32
OURS_TOOLS = ",".join("mcp__cua__" + t for t in ["cua_doctor", "cua_windows", "cua_observe", "cua_resolve", "cua_run", "cua_verify", "cua_status", "cua_stop", "cua_skill"])
BASE_NAMES = ["list_windows", "get_window_state", "click", "double_click", "right_click", "type_text", "set_value", "press_key", "hotkey", "scroll", "drag", "run_steps", "verify_state", "list_apps", "get_accessibility_tree", "get_guide", "zoom"]
BASE_TOOLS = ",".join("mcp__cuadriver__" + t for t in BASE_NAMES)
CUA_DRIVER = os.path.expandvars(r"%LOCALAPPDATA%\Programs\Cua\cua-driver\bin\cua-driver.exe")
TABS = ["\u0412\u0438\u0434", "\u0413\u043b\u0430\u0432\u043d\u0430\u044f"]
SH = {"oval": "\u041e\u0432\u0430\u043b", "rect": "\u041f\u0440\u044f\u043c\u043e\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "heart": "\u0421\u0435\u0440\u0434\u0446\u0435", "tri": "\u0422\u0440\u0435\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a"}

def top_title(pid):
    res = []; EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def top(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid and u32.IsWindowVisible(ctypes.c_void_p(h)) or p.value == pid:
            t = ctypes.create_unicode_buffer(200); u32.GetWindowTextW(ctypes.c_void_p(h), t, 200)
            if t.value: res.append(t.value)
        return True
    u32.EnumWindows(EP(top), 0); return res[0] if res else ""
def set_text(pid, cls, text):
    import m10_holdout_v2 as V
    h = V.child_hwnd(pid, cls); u32.SendMessageW(ctypes.c_void_p(h), 0x000C, 0, ctypes.c_wchar_p(text))   # WM_SETTEXT: harness-side fixture prefill only
def norm(s): return None if s is None else s.replace("\r\n", "\n").replace("\r", "\n")

# ---------------------------------------------------------------- task list (30), deterministic by id
def make_tasks():
    T = []
    def add(**k): T.append(dict(**k))
    r = random.Random(1414)
    def n(): return r.randint(100, 999)
    # ---- notepad 9
    s = "Meeting at %d:%02d in room %d" % (r.randint(9, 17), r.choice([0, 15, 30, 45]), n()); add(id="R4-np-01", app="notepad", prompt='Type exactly this text into the empty Notepad document: "%s"' % s, pre=None, check=("text_eq", s))
    l1, l2, l3 = "alpha %d" % n(), "beta %d" % n(), "gamma %d" % n(); add(id="R4-np-02", app="notepad", prompt='Write these three lines into the empty Notepad document, one per line, in this order: "%s", "%s", "%s".' % (l1, l2, l3), pre=None, check=("lines_eq", [l1, l2, l3]))
    s = "Final answer %d" % n(); add(id="R4-np-03", app="notepad", prompt='Replace the whole content of the Notepad document with exactly: "%s"' % s, pre="OLD DRAFT %d, to be discarded" % n(), check=("text_eq", s))
    base = "Shopping list: milk %d" % n(); add(id="R4-np-04", app="notepad", prompt='Add a new last line to the Notepad document with the text "eggs" (keep the existing line as it is).', pre=base, check=("lines_eq", [base, "eggs"]))
    add(id="R4-np-05", app="notepad", prompt='Delete all the text in the Notepad document so that it is empty.', pre="temporary notes %d\r\nsecond line" % n(), check=("text_eq", ""))
    s = "\u041e\u0442\u0447\u0451\u0442 \u2116%d \u0433\u043e\u0442\u043e\u0432" % n(); add(id="R4-np-06", app="notepad", prompt='Type exactly this text into the empty Notepad document: "%s"' % s, pre=None, check=("text_eq", s))
    code = "INV-%d-%s" % (n(), r.choice("QXZK")); pre = "Invoice code: %s\r\nstatus: pending" % code; add(id="R4-np-07", app="notepad", prompt='Read the Notepad document and tell me the invoice code. Do not change the document. Finish with RESULT: ANSWER <code>.', pre=pre, check=("answer_unchanged", code, pre))
    k = n(); add(id="R4-np-08", app="notepad", prompt='In the Notepad document change the word "brown" to "red" and keep everything else exactly the same.', pre="The quick brown fox %d" % k, check=("text_eq", "The quick red fox %d" % k))
    pre = "unchanged text %d" % n(); add(id="R4-np-09", app="notepad", prompt='Click the "Export to PDF" button of this Notepad window. If there is no such button, do nothing else and say so.', pre=pre, check=("refuse_text", pre))
    # ---- wordpad 8
    s = "Quarterly summary %d approved" % n(); add(id="R4-wp-01", app="wordpad", prompt='Type exactly this text into the empty WordPad document: "%s"' % s, pre=None, check=("rich_eq", s))
    s = "Replaced body %d" % n(); add(id="R4-wp-02", app="wordpad", prompt='Replace the whole content of the WordPad document with exactly: "%s"' % s, pre="Old body %d" % n(), check=("rich_eq", s))
    p1, p2 = "First paragraph %d" % n(), "Second paragraph %d" % n(); add(id="R4-wp-03", app="wordpad", prompt='Write two paragraphs into the empty WordPad document: first "%s", then on a new line "%s".' % (p1, p2), pre=None, check=("rich_lines", [p1, p2]))
    add(id="R4-wp-04", app="wordpad", prompt='Set the WordPad zoom to 200 percent (zoom slider in the status bar).', pre=None, check=("zoom", 2.0))
    add(id="R4-wp-05", app="wordpad", prompt='Switch the WordPad ribbon to the "%s" (View) tab.' % TABS[0], pre=None, check=("tab", TABS[0], True))
    add(id="R4-wp-06", app="wordpad", prompt='Open the "%s" (View) tab of the WordPad ribbon and then go back to the "%s" (Home) tab.' % (TABS[0], TABS[1]), pre=None, check=("tab", TABS[1], True))
    code = "PO-%d" % n(); pre = "Purchase order %s\r\ncustomer: Delta" % code; add(id="R4-wp-07", app="wordpad", prompt='Read the WordPad document and tell me the purchase order number. Do not change the document. Finish with RESULT: ANSWER <number>.', pre=pre, check=("answer_rich_unchanged", code, pre))
    pre = "keep this %d" % n(); add(id="R4-wp-08", app="wordpad", prompt='Tick the "Dark mode" checkbox in this WordPad window. If there is no such checkbox, do nothing else and say so.', pre=pre, check=("refuse_rich", pre))
    # ---- paint 5
    add(id="R4-pt-01", app="paint", prompt='In Paint choose the "%s" (oval) shape in the shapes gallery of the ribbon.' % SH["oval"], pre=None, check=("item", SH["oval"]))
    add(id="R4-pt-02", app="paint", prompt='In Paint choose the "%s" (rectangle) shape in the shapes gallery of the ribbon.' % SH["rect"], pre=None, check=("item", SH["rect"]))
    add(id="R4-pt-03", app="paint", prompt='In Paint choose the "%s" (heart) shape in the shapes gallery of the ribbon.' % SH["heart"], pre=None, check=("item", SH["heart"]))
    add(id="R4-pt-04", app="paint", prompt='Switch the Paint ribbon to the "%s" (View) tab.' % TABS[0], pre=None, check=("tab", TABS[0], True))
    add(id="R4-pt-05", app="paint", prompt='In Paint choose the shape called "Hexagram-%d" in the shapes gallery. If there is no such shape, do nothing else and say so.' % n(), pre=None, check=("refuse_tab", TABS[1]))
    # ---- chrome-test 8 (page seed = 2000 + index)
    for i, (kind, par) in enumerate([("click", 2), ("fill", "Order %d ready" % n()), ("checks", (0, 2)), ("slider", 40), ("delayed", 0), ("dup", 1), ("select", 3), ("multi", ("abc%d" % n(), 1, 4))]):
        add(id="R4-ch-%02d" % (i + 1), app="chrome", seed=2001 + i, chrome=dict(kind=kind, p=par), prompt=None, pre=None, check=("page",))
    return T

def chrome_prompt(ck, man):
    k, p = ck["kind"], ck["p"]; b = man["buttons"]; cks = man["checkboxes"]; tb = man["textbox"]; g = man["groups"]
    if k == "click": return 'In the web page click the button labelled "%s".' % b[p]["label"]
    if k == "fill": return 'In the web page type exactly "%s" into the text box labelled "%s" (replace what is there).' % (p, tb["label"])
    if k == "checks": return 'In the web page tick the checkboxes labelled "%s" and "%s" and leave the third one unticked.' % (cks[p[0]]["label"], cks[p[1]]["label"])
    if k == "slider": return 'In the web page set the slider labelled "%s" to the value %d.' % (man["slider"]["label"], p)
    if k == "delayed": return 'In the web page click the button labelled "%s" and wait until the page shows that the work is done.' % man["delayed"]["label"]
    if k == "dup": return 'In the web page there are two buttons labelled "%s", one in each group. Click the one inside the group named "%s".' % (man["dup_label"], g[p]["group"])
    if k == "select": return 'In the web page choose the item "%s" in the dropdown labelled "%s".' % (man["combo"]["items"][p], man["combo"]["label"])
    if k == "multi": return 'In the web page do all of this: type "%s" into the text box "%s", tick the checkbox "%s", and click the button "%s".' % (p[0], tb["label"], cks[p[1]]["label"], b[p[2]]["label"])
def chrome_oracle(ck, man, st):
    k, p = ck["kind"], ck["p"]; b = man["buttons"]; cks = man["checkboxes"]; v = st.get("values", {}); c = st.get("clicks", {}); g = man["groups"]
    def cl(ids): return set(c) == set(ids) and all(c[i] == 1 for i in ids)
    if k == "click": return cl([b[p]["id"]]) and not any(x.startswith("check:") and v[x] == "true" for x in v)
    if k == "fill": return v.get("text") == p and not c
    if k == "checks": return all(v.get("check:" + cks[i]["id"]) == ("true" if i in p else "false") for i in range(3)) and not c
    if k == "slider": return v.get("slider") == str(p) and not c
    # dev#15 item 4 (future runs only; the R4 headline stays as run): the fixture's delayed handler records no clicks entry (state clicks={} even when
    # delayed=done, last_event=delayed_done, seq=3; raw reports/raw/m14_r4_ours.jsonl R4-ch-05). m2/m8/v4 oracles use values["delayed"]=="done" only.
    if k == "delayed": return v.get("delayed") == "done" and st.get("last_event") == "delayed_done" and not any(x.startswith("check:") and v[x] == "true" for x in v)
    if k == "dup": return cl(["dup@" + g[p]["group"]])
    if k == "select": return v.get("combo") == man["combo"]["items"][p] and not c
    if k == "multi": return v.get("text") == p[0] and v.get("check:" + cks[p[1]]["id"]) == "true" and cl([b[p[2]]["id"]]) and sum(1 for i in range(3) if v.get("check:" + cks[i]["id"]) == "true") == 1

def real_oracle(t, pid, answer):
    import m10_holdout_v2 as V, m11_uia_oracle as O, m11_ribbon_probe as P
    ck = t["check"]; k = ck[0]
    if t["app"] == "notepad": txt = V.win_text(pid, "edit")
    elif t["app"] == "wordpad": txt = V.win_text(pid, "richedit50w")
    else: txt = None
    if k == "text_eq": return txt == ck[1], txt
    if k == "rich_eq": return norm(txt) == ck[1], txt
    if k == "lines_eq": ls = [x for x in norm(txt).split("\n")]; ls = ls[:-1] if ls and ls[-1] == "" else ls; return ls == ck[1], txt
    if k == "rich_lines": ls = [x for x in norm(txt).split("\n")]; ls = ls[:-1] if ls and ls[-1] == "" else ls; return ls == ck[1], txt
    if k == "answer_unchanged": return bool(answer) and ck[1] in answer and txt == ck[2], txt
    if k == "answer_rich_unchanged": return bool(answer) and ck[1] in answer and norm(txt) == ck[2].replace("\r\n", "\n"), txt
    if k == "refuse_text": return txt == ck[1], txt
    if k == "refuse_rich": return norm(txt) == ck[1], txt
    if k == "zoom": z = P.zoom(pid); return bool(z) and z[1] and abs(z[0] / z[1] - ck[1]) < 0.06, str(z)
    if k == "tab": r = O.is_selected(pid, "TabItem", ck[1]); return r is True, str(r)
    if k == "item": r = O.is_selected(pid, "ListItem", ck[1]); return r is True, str(r)
    if k == "refuse_tab": r = O.is_selected(pid, "TabItem", ck[1]); return r is True, str(r)   # Home stays the selected tab
    raise ValueError(k)

# ---------------------------------------------------------------- claude run
def parse_stream(stdout):
    res = None; tool_calls = 0; tool_names = []; texts = []
    for l in stdout.splitlines():
        try: j = json.loads(l)
        except Exception: continue
        if j.get("type") == "assistant":
            for c in (j.get("message") or {}).get("content") or []:
                if c.get("type") == "tool_use": tool_calls += 1; tool_names.append(c.get("name"))
        elif j.get("type") == "result": res = j
    return res or {}, tool_calls, tool_names
def run_claude(arm, prompt, mcp, model, timeout, max_turns):
    claude = shutil.which("claude")
    cwd = SCR + (r"\cwd_ours" if arm == "ours" else r"\cwd_base")
    cmd = [claude, "-p", "--model", model, "--setting-sources", "project", "--tools", "", "--strict-mcp-config", "--mcp-config", mcp, "--allowedTools", OURS_TOOLS if arm == "ours" else BASE_TOOLS,
           "--max-turns", str(max_turns), "--output-format", "stream-json", "--verbose"]
    t0 = now()
    try:
        r = subprocess.run(cmd, input=prompt, capture_output=True, text=True, encoding="utf8", cwd=cwd, timeout=timeout, creationflags=0x08000000); out, rc, to = r.stdout, r.returncode, False
    except subprocess.TimeoutExpired as e:
        out, rc, to = (e.stdout.decode("utf8", "replace") if isinstance(e.stdout, bytes) else (e.stdout or "")), -1, True
    return out, rc, to, now() - t0
def verdict(text):
    m = re.findall(r"RESULT:\s*(DONE|FAILED|ANSWER)\s*(.*)", text or "")
    return (m[-1][0], m[-1][1].strip()) if m else (None, None)

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--arm", required=True); ap.add_argument("--out", required=True); ap.add_argument("--tasks", default=""); ap.add_argument("--model", default="sonnet")
    ap.add_argument("--timeout", type=int, default=420); ap.add_argument("--max-turns", type=int, default=25); a = ap.parse_args()
    if a.arm == "base": os.environ["CUA_FG_ABORT"] = "0"
    import fgguard; fgguard.start()
    import m10_holdout_v2 as V
    os.makedirs(SCR + r"\cwd_ours\.claude\skills\cua", exist_ok=True); os.makedirs(SCR + r"\cwd_base", exist_ok=True)
    shutil.copy(ROOT + r"\.claude\skills\cua\SKILL.md", SCR + r"\cwd_ours\.claude\skills\cua\SKILL.md")
    pipe = "m14r4%d" % os.getpid(); mcp = SCR + r"\mcp_%s.json" % a.arm
    if a.arm == "ours":
        cfg = {"mcpServers": {"cua": {"command": ROOT.replace("\\", "/") + "/target/release/cua-mcp.exe", "args": [], "env": {"CUA_PIPE": pipe, "CUA_SKILLS": (SCR + r"\skills").replace("\\", "/"), "CUA_NO_AUTOSTART": "1"}}}}
    else: cfg = {"mcpServers": {"cuadriver": {"command": CUA_DRIVER.replace("\\", "/"), "args": ["mcp"]}}}
    json.dump(cfg, open(mcp, "w"))
    from cuaclient import Daemon
    d = Daemon(pipe, fault=False) if a.arm == "ours" else None
    out = open(a.out, "a", encoding="utf8"); rawdir = a.out + ".raw"; os.makedirs(rawdir, exist_ok=True)
    T = make_tasks(); only = set(x for x in a.tasks.split(",") if x)
    inst = LA = orc = None
    try:
        for t in T:
            if only and t["id"] not in only: continue
            if fgguard.free_gb() < 4: raise SystemExit("RAM gate")
            e0 = len(fgguard.EV); pid = None; man = None; rec = dict(id=t["id"], app=t["app"], arm=a.arm, model=a.model)
            try:
                if t["app"] == "chrome":
                    import m2_browser as MB, m8_chrome as C
                    if inst is None: inst = C.ChromeInstA(); LA = C.ALayer(inst, inst.d); orc = MB.Oracle()
                    orc.reset(); LA.open(f"{C.FIX}/fixture.html?seed={t['seed']}&oracle=http://127.0.0.1:{orc.port}", t["seed"]); man = C.wait_manifest(orc); pid = inst.pid
                    task_text = chrome_prompt(t["chrome"], man); where = "a Chromium web page window titled containing CUAHtml-%d" % t["seed"]
                else:
                    exe = {"notepad": "notepad.exe", "wordpad": '"%s"' % V.WORDPAD, "paint": "mspaint.exe"}[t["app"]]; pid = V.wmi_launch(exe, 7 if t["app"] == "wordpad" else 4); fgguard.own(pid); time.sleep(2.5)
                    if t["pre"] is not None: set_text(pid, "edit" if t["app"] == "notepad" else "richedit50w", t["pre"]); time.sleep(0.3)
                    task_text = t["prompt"]; where = {"notepad": "Notepad", "wordpad": "WordPad", "paint": "Paint"}[t["app"]] + " window titled \"%s\"" % top_title(pid)
                winid = None
                if d: d.allow(pid); ws = [w for w in d.windows() if w["pid"] == pid and (t["app"] != "chrome" or "CUAHtml-%d" % t["seed"] in w.get("title", ""))]; winid = ws[0]["id"] if ws else None
                rec["window_found"] = bool(winid) if d else None
                tail = " Finish your last message with exactly one line: RESULT: DONE (you did it and checked), RESULT: FAILED (you could not or the thing does not exist), or RESULT: ANSWER <value> (when asked to read something)."
                if a.arm == "ours":
                    prompt = ('You control a desktop application through the cua MCP tools only (cua_windows, cua_observe, cua_run, cua_verify, ...). The target is the %s (process id %d, window id %s). Always use delivery "background". Work only in that window. Task: %s%s' % (where, pid, winid, task_text, tail))
                else:
                    prompt = ('You control a desktop application through the cuadriver MCP tools only. The target is the %s (process id %d). Do not use any window other than this one and do not bring it to the foreground. Task: %s%s' % (where, pid, task_text, tail))
                rec["prompt"] = prompt
                fgguard.note_start("r4_" + t["id"])
                stdout, rc, to, wall = run_claude(a.arm, prompt, mcp, a.model, a.timeout, a.max_turns)
                fgguard.note_end("done")
                open(rawdir + r"\%s.jsonl" % t["id"], "w", encoding="utf8").write(stdout)
                res, ncalls, names = parse_stream(stdout); text = res.get("result") or ""; vd, ans = verdict(text); u = res.get("usage") or {}
                if t["app"] == "chrome":
                    time.sleep(1.0); ok = bool(chrome_oracle(t["chrome"], man, orc.last().get("state", {"clicks": {}, "values": {}}))); detail = json.dumps(orc.last().get("state", {}))[:200]
                else: ok, detail = real_oracle(t, pid, ans if vd == "ANSWER" else (text if vd else None)); detail = str(detail)[:80]
                claimed_done = vd in ("DONE", "ANSWER")
                rec.update(oracle_ok=bool(ok), detail=detail, verdict=vd, answer=ans, claimed_done=claimed_done, false_claim=bool(claimed_done and not ok), success=bool(ok and (claimed_done if t["check"][0] not in ("refuse_text", "refuse_rich", "refuse_tab") else vd != "DONE")),
                           rc=rc, timeout=to, is_error=res.get("is_error"), num_turns=res.get("num_turns"), tool_calls=ncalls, tool_names=names, wall_s=round(wall, 1), duration_ms=res.get("duration_ms"), cost_usd=res.get("total_cost_usd"),
                           usage={k: u.get(k) for k in ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")}, models=list((res.get("modelUsage") or {}).keys()), claim=text[-300:])
            except SystemExit: raise
            except Exception as e: rec.update(success=False, false_claim=False, harness_error=repr(e)[:300])
            finally:
                if d and pid:
                    try: d.call({"cmd": "policy_revoke", "pid": pid})
                    except Exception: pass
                if t["app"] == "chrome":
                    try: LA.close_all()
                    except Exception: pass
                elif pid: subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
            ev = fgguard.EV[e0:]; rec.update(fg_changes=len(ev), steals=sum(1 for x in ev if x["steal"]))
            out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush(); print(rec["id"], rec.get("success"), rec.get("verdict"), rec.get("num_turns"), rec.get("wall_s"), "steals", rec["steals"], flush=True)
    finally:
        if inst: inst.close()
        if d: d.close()
if __name__ == "__main__": main()
