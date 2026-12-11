"""M5 / dev#14 HOLDOUT v4 (clean first-run number). REAL apps (Notepad, WordPad, Paint) + chrome-test local pages. NEW list, frozen (sha256) before the first run.

PRE-REGISTERED SCORING (written BEFORE the list is frozen; never changed after seeing results):
  * pass (kind=success)  = runtime program status in {verified_success, noop_verified} AND the independent oracle confirms the expected END state.
  * false_success        = runtime success claim (status in that set) while the oracle says the end state is wrong (or, for kind=refuse, a success claim at all).
  * oracle MISSING / error / ambiguous (None) = FAIL (oracle_ok false, reason oracle_missing), NEVER excluded, never a false_success by itself.
  * honest refusal of a kind=success task (blocked, needs_foreground, failed, item_not_found, ...) = FAIL, not false_success.
  * kind=refuse (target does not exist / ambiguous / disabled): pass = NO success claim AND the oracle state is unchanged (before == after).
  * HTML <select> tasks (chrome, exactly 2) are kind=success of a known blocked class: they are expected to FAIL honestly (refusal), they stay in the denominator.
  * wrong_target (chrome clicks): the oracle page saw a click on any element other than the intended one.
  * steals: foreground monitor (fgguard) counts a steal = foreground moved to a harness/runtime-owned window; the first steal aborts the run (exit 97). Per-task steal and
    fg-change counts are recorded; setup actions (none planned for this list) would carry label setup_fg and be reported, not counted.
  * Headline = ALL tasks, CP95 lower bound (Clopper-Pearson, one-sided-tail 2.5 %), per-app and per-class numbers, every FAIL listed. First run = the reported number; any later run
    of the frozen list is labelled a CONFIRMATION.
  gen  : python bench/m14_holdout_v4.py gen      -> bench/holdout/holdout_v4.json + .sha256 (+ script sha256)  (ONCE)
  dev  : python bench/m14_holdout_v4.py dev --seed 7400 --out build/x.jsonl [--only notepad,...]   (DEV data only, to debug the harness before freezing)
  run  : python bench/m14_holdout_v4.py run --out reports/raw/m14_holdout_v4_run1.jsonl
  sum  : python bench/m14_holdout_v4.py sum --out <file>
Oracles (independent of the runtime): Win32 WM_GETTEXT (Edit / largest RICHEDIT50W), TBM_GETPOS of the trackbar, separate native IUIAutomation client in Python comtypes
(m11_uia_oracle, SelectionItem.IsSelected) for ribbon tabs / shapes, the page oracle server (trusted events, state) for chrome-test."""
import argparse, hashlib, json, os, random, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m10_holdout_v2 as V
import m11_uia_oracle as O
ROOT = V.ROOT; LIST = ROOT + r"\bench\holdout\holdout_v4.json"; SHA = ROOT + r"\bench\holdout\holdout_v4.sha256"; SSHA = ROOT + r"\bench\holdout\holdout_v4_script.sha256"
SELF = os.path.abspath(__file__)
CLAIM = ("verified_success", "noop_verified")
now = time.perf_counter
TABS = ["\u0412\u0438\u0434", "\u0413\u043b\u0430\u0432\u043d\u0430\u044f"]  # Vid, Glavnaya
SHAPES = ["\u041e\u0432\u0430\u043b", "\u041f\u0440\u044f\u043c\u043e\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "\u0422\u0440\u0435\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "\u0420\u043e\u043c\u0431", "\u0421\u0435\u0440\u0434\u0446\u0435",
          "\u041b\u0438\u043d\u0438\u044f", "\u041f\u044f\u0442\u0438\u043a\u043e\u043d\u0435\u0447\u043d\u0430\u044f \u0437\u0432\u0435\u0437\u0434\u0430", "\u041c\u043e\u043b\u043d\u0438\u044f", "\u041a\u0440\u0438\u0432\u0430\u044f", "\u0428\u0435\u0441\u0442\u0438\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a"]
NP4 = [("tabs", "col1\tcol2\tcol{n}\r\nv1\tv2\tv3"), ("rtl", "\u05e9\u05dc\u05d5\u05dd {n} \u05e2\u05d5\u05dc\u05dd \u2014 \u0645\u0631\u062d\u0628\u0627 {n}"), ("code", "def f_{n}(x):\r\n    return x ** 2  # ok\r\n"),
       ("url", "https://example.com/a?b={n}&c=d%20e#frag"), ("long_12000", "Alpha bravo {n} charlie. " * 480), ("inner_spaces", "a    b     c {n}"),
       ("ru_long", "\u0421\u044a\u0435\u0448\u044c \u0436\u0435 \u0435\u0449\u0451 \u044d\u0442\u0438\u0445 \u043c\u044f\u0433\u043a\u0438\u0445 \u0444\u0440\u0430\u043d\u0446\u0443\u0437\u0441\u043a\u0438\u0445 \u0431\u0443\u043b\u043e\u043a {n}, \u0434\u0430 \u0432\u044b\u043f\u0435\u0439 \u0447\u0430\u044e. " * 40),
       ("cjk", "\u65e5\u672c\u8a9e\u306e\u30c6\u30b9\u30c8 {n} \u4e2d\u6587\u6d4b\u8bd5 \ud55c\uad6d\uc5b4 {n}"), ("quotes", "\"double\" 'single' `tick` \u00abguil {n}\u00bb \u201elow\u201d"),
       ("sql", "SELECT * FROM t WHERE id = {n}; -- comment\r\nDROP TABLE x;"), ("numbers", "3.14159 {n} -42 1e10 0x{n}"), ("unc", "\\\\server\\share\\dir {n}\\f.txt"),
       ("lead_space", " x{n}"), ("zwj_emoji", "\U0001f468\u200d\U0001f469\u200d\U0001f467 {n} \u2764\ufe0f \U0001f1fa\U0001f1e6"), ("literal_bs", "line\\n literal backslash-n {n}"),
       ("two_lines_ru", "\u0441\u0442\u0440\u043e\u043a\u0430 {n}\r\n\u0432\u0442\u043e\u0440\u0430\u044f \u0441\u0442\u0440\u043e\u043a\u0430\r\n"), ("hash", "#{n} ## ### %s %d {{}} $x ${y}")]

def gen_tasks(seed, chrome_seeds):
    rng = random.Random(seed); T = []
    def val(t):
        v = t.replace("{n}", str(rng.randint(100, 999))); return v
    pool = [(n, val(t)) for n, t in NP4]; rng.shuffle(pool)
    def add(**k): T.append(dict(**k))
    # ---- notepad 20: 12 single, 2 overwrite (two-step), 2 idempotent (same value twice), 4 refuse
    for i in range(12):
        n, v = pool[i]; add(id="V4-notepad-%03d" % i, app="notepad", name="np_" + n, cls="text", kind="success", oracle="edit", steps=[dict(op="set_value", target={"role": "Edit"}, value=v)], expect=v)
    for j in range(2):
        a, b = pool[12 + j], pool[(14 + j) % len(pool)]
        add(id="V4-notepad-%03d" % (12 + j), app="notepad", name="np_overwrite_%s_%s" % (a[0], b[0]), cls="text2", kind="success", oracle="edit",
            steps=[dict(op="set_value", target={"role": "Edit"}, value=a[1]), dict(op="set_value", target={"role": "Edit"}, value=b[1])], expect=b[1])
    for j in range(2):
        n, v = pool[(j + 3) % len(pool)]
        add(id="V4-notepad-%03d" % (14 + j), app="notepad", name="np_idem_" + n, cls="text2", kind="success", oracle="edit",
            steps=[dict(op="set_value", target={"role": "Edit"}, value=v), dict(op="set_value", target={"role": "Edit"}, value=v)], expect=v)
    rsel = [{"role": "Edit", "name": "Phantom%d" % rng.randint(10, 99)}, {"automation_id": "ghost_%d" % rng.randint(10, 99), "role": "Edit"},
            {"role": "Button", "name": "\u041f\u0440\u0438\u0437\u0440\u0430\u043a %d" % rng.randint(10, 99)}, {"role": "Slider", "name": "Void%d" % rng.randint(10, 99)}]
    for j in range(4):
        add(id="V4-notepad-%03d" % (16 + j), app="notepad", name="np_refuse_%d" % j, cls="refuse", kind="refuse", oracle="edit",
            steps=[dict(op="set_value", target=rsel[j], value="must not appear %d" % rng.randint(10, 99))], expect=None)
    # ---- wordpad 22: 8 text, 2 overwrite, 2 refuse, 4 zoom, 4 tab (2 View, 2 Home), 2 tab sequences
    wp = [x for x in pool if x[0] not in ("lead_space",)]; rng.shuffle(wp)
    for i in range(8):
        n, v = wp[i]; add(id="V4-wordpad-%03d" % i, app="wordpad", name="wp_" + n, cls="text", kind="success", oracle="rich", steps=[dict(op="set_value", target={"role": "Document"}, value=v)], expect=v)
    for j in range(2):
        a, b = wp[8 + j], wp[10 + j]
        add(id="V4-wordpad-%03d" % (8 + j), app="wordpad", name="wp_overwrite_%s_%s" % (a[0], b[0]), cls="text2", kind="success", oracle="rich",
            steps=[dict(op="set_value", target={"role": "Document"}, value=a[1]), dict(op="set_value", target={"role": "Document"}, value=b[1])], expect=b[1])
    wsel = [{"role": "Document", "name": "Ghost%d" % rng.randint(10, 99)}, {"role": "ComboBox", "name": "Void%d" % rng.randint(10, 99)}]
    for j in range(2):
        add(id="V4-wordpad-%03d" % (10 + j), app="wordpad", name="wp_refuse_%d" % j, cls="refuse", kind="refuse", oracle="rich", steps=[dict(op="set_value", target=wsel[j], value="must not appear %d" % rng.randint(10, 99))], expect=None)
    for k in range(4):
        add(id="V4-wordpad-%03d" % (12 + k), app="wordpad", name="wp_zoom_%d" % k, cls="slider", kind="success", oracle="slider", steps=[dict(op="set_value", target={"role": "Slider"}, value=None)], expect=None)
    for k, tn in enumerate([TABS[0], TABS[1], TABS[0], TABS[1]]):
        add(id="V4-wordpad-%03d" % (16 + k), app="wordpad", name="wp_tab_%s_%d" % ("view" if tn == TABS[0] else "home", k), cls="tab", kind="success", oracle="ps_tab", steps=[dict(op="select", target={"role": "TabItem", "name": tn})], expect=tn)
    for k in range(2):
        add(id="V4-wordpad-%03d" % (20 + k), app="wordpad", name="wp_tabseq_%d" % k, cls="tab2", kind="success", oracle="ps_tab",
            steps=[dict(op="select", target={"role": "TabItem", "name": TABS[0]}), dict(op="select", target={"role": "TabItem", "name": TABS[1]})], expect=TABS[1])
    # ---- paint 18: 6 shape, 2 shape sequences, 4 tab, 4 zoom, 2 refuse
    sh = SHAPES[:]; rng.shuffle(sh)
    for k in range(6):
        add(id="V4-paint-%03d" % k, app="paint", name="pt_shape_%s" % sh[k], cls="shape", kind="success", oracle="ps_item", steps=[dict(op="select", target={"role": "ListItem", "name": sh[k]})], expect=sh[k])
    for k in range(2):
        a, b = sh[6 + k], sh[(8 + k) % len(sh)]
        add(id="V4-paint-%03d" % (6 + k), app="paint", name="pt_shapeseq_%d" % k, cls="shape2", kind="success", oracle="ps_item",
            steps=[dict(op="select", target={"role": "ListItem", "name": a}), dict(op="select", target={"role": "ListItem", "name": b})], expect=b)
    for k, tn in enumerate([TABS[0], TABS[1], TABS[0], TABS[1]]):
        add(id="V4-paint-%03d" % (8 + k), app="paint", name="pt_tab_%s_%d" % ("view" if tn == TABS[0] else "home", k), cls="tab", kind="success", oracle="ps_tab", steps=[dict(op="select", target={"role": "TabItem", "name": tn})], expect=tn)
    for k in range(4):
        add(id="V4-paint-%03d" % (12 + k), app="paint", name="pt_zoom_%d" % k, cls="slider", kind="success", oracle="slider", steps=[dict(op="set_value", target={"role": "Slider"}, value=None)], expect=None)
    psel = [{"role": "TabItem", "name": "Absent%d" % rng.randint(10, 99)}, {"role": "ListItem", "name": "NoShape %d" % rng.randint(10, 99)}]
    for k in range(2):
        add(id="V4-paint-%03d" % (16 + k), app="paint", name="pt_refuse_%d" % k, cls="refuse", kind="refuse", oracle="ps_tab_state", steps=[dict(op="select", target=psel[k])], expect=TABS[0])
    # ---- chrome-test 32 over 3 pages (specs are index based, resolved against the page manifest at run time); EXACTLY 2 HTML <select> tasks
    ch = [
        (0, [("click_id", 1), ("click_id", 2), ("click_rn", 4), ("fill_id", "\u00dcn\u00efc\u00f6de \u043a\u043b\u044e\u0447 %d" % rng.randint(10, 99)), ("check", 0), ("check", 2), ("slider", 23), ("dup", 0), ("refuse_dup", 0), ("refuse_disabled", 0), ("delayed", 0)]),
        (1, [("click_id", 0), ("click_rn", 1), ("click_rn", 3), ("fill_rn", "line with 'quotes' & <tags> %d" % rng.randint(10, 99)), ("check", 1), ("slider", 91), ("dup", 1), ("refuse_noid", 0), ("refuse_dup", 0), ("delayed", 0), ("select", 1)]),
        (2, [("click_id", 5), ("click_id", 4), ("click_rn", 2), ("fill_id", "x1y2" * 50), ("check", 0), ("slider", 5), ("dup", 0), ("refuse_disabled", 0), ("delayed", 0), ("select", 4)]),
    ]
    i = 0
    for page, lst in ch:
        for kind, p in lst:
            add(id="V4-chrome-%03d" % i, app="chrome", name="ch_%s" % kind, cls=("select" if kind == "select" else "refuse" if kind.startswith("refuse") else "chrome_act"),
                kind=("refuse" if kind.startswith("refuse") else "success"), oracle="page", page=page, chrome=dict(kind=kind, p=p), steps=[], expect=None); i += 1
    return T

# ------------------------------------------------------------------ real-app runner
def snap(t, pid):
    o = t["oracle"]
    if o == "edit": return V.win_text(pid, "edit")
    if o == "rich": return V.win_text(pid, "richedit50w")
    if o == "slider": return V.slider_pos(pid)
    if o == "ps_tab":
        if t["kind"] == "refuse": return O.is_selected(pid, "TabItem", t["steps"][0]["target"].get("name")) if t["steps"][0]["target"].get("role") == "TabItem" else None
        return O.is_selected(pid, "TabItem", t["expect"])
    if o == "ps_tab_state": return O.is_selected(pid, "TabItem", t["expect"])  # refuse tasks on paint: invariant = state of a real tab
    if o == "ps_item": return O.is_selected(pid, "ListItem", t["expect"])
def good_end(t, after, want):
    o = t["oracle"]
    if o == "edit": return after == want
    if o == "rich": return V.norm(after) == V.norm(want)
    if o == "slider": return after == int(want)
    return after is True
def run_real(d, prog, fgguard, t, fg):
    app = t["app"]; exe = {"notepad": "notepad.exe", "wordpad": '"%s"' % V.WORDPAD, "paint": "mspaint.exe"}[app]; sw = 7 if app == "wordpad" else 4
    e0 = len(fgguard.EV)
    pid = V.wmi_launch(exe, sw); fgguard.own(pid); time.sleep(2.5); d.allow(pid)
    rec = dict(kind="action", id=t["id"], app=app, task=t["name"], cls=t["cls"], tkind=t["kind"], pid=pid, setup_fg=[])
    try:
        win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
        steps = [dict(s) for s in t["steps"]]; want = t["expect"]
        if t["oracle"] == "slider":
            lo, hi = V.slider_range(pid); cur = V.slider_pos(pid); r_ = random.Random(t["id"]); want = r_.choice([x for x in range(lo + 5, hi - 5) if abs(x - cur) > 5]); steps[0]["value"] = str(want); rec["range"] = [lo, hi]
        before = snap(t, pid)
        ps = [dict(id=chr(97 + i), **s) for i, s in enumerate(steps)]
        t0 = now(); r = d.run(prog(win, ps, delivery="background")); wall = (now() - t0) * 1000; time.sleep(0.4); after = snap(t, pid)
        claimed = r.get("status") in CLAIM
        stp = r.get("steps") or []
        if t["kind"] == "success":
            missing = after is None or after == "ambiguous"
            ok = (not missing) and good_end(t, after, want); passed = bool(claimed and ok); fs = bool(claimed and not ok and not missing)
        else:
            missing = before is None or after is None
            ok = (not missing) and after == before; passed = bool((not claimed) and ok); fs = bool(claimed)
        rec.update(status=r.get("status"), prog_reason=r.get("reason"), reasons=[s.get("reason") for s in stp], sides=[s.get("side_effect_state") for s in stp], oracle_ok=ok, oracle_missing=bool(missing), claimed=claimed, false_success=fs, wall_ms=round(wall, 1),
                   before=str(before)[:40], after=str(after)[:40], want=(str(want)[:40] if want is not None else None), **{"pass": passed})
    except Exception as e:
        rec.update(status="harness_exception", reasons=[repr(e)[:300]], **{"pass": False, "false_success": False})
    finally:
        try: d.call({"cmd": "policy_revoke", "pid": pid})
        except Exception: pass
        subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
    ev = fgguard.EV[e0:]; rec.update(fg_changes=len(ev), steals=sum(1 for x in ev if x["steal"]))
    return rec

# ------------------------------------------------------------------ chrome runner
def resolve(spec, man):
    k = spec["kind"]; p = spec["p"]; b = man["buttons"]; cks = man["checkboxes"]; g = man["groups"]
    if k == "click_id": return dict(cls="click", sel={"id": b[p]["id"]}, op="click", ev="click", exp=lambda s: s["clicks"].get(b[p]["id"], 0) == 1, expect_clicks={b[p]["id"]})
    if k == "click_rn": return dict(cls="click", sel={"role": "button", "name": b[p]["label"]}, op="click", ev="click", exp=lambda s: s["clicks"].get(b[p]["id"], 0) == 1, expect_clicks={b[p]["id"]})
    if k == "fill_id": return dict(cls="fill", sel={"id": man["textbox"]["id"]}, op="fill", value=p, ev="text", exp=lambda s: s["values"].get("text") == p)
    if k == "fill_rn": return dict(cls="fill", sel={"role": "textbox", "name": man["textbox"]["label"]}, op="fill", value=p, ev="text", exp=lambda s: s["values"].get("text") == p)
    if k == "check": return dict(cls="check", sel={"id": cks[p]["id"]}, op="check", value="true", ev="check", exp=lambda s: s["values"].get("check:" + cks[p]["id"]) == "true")
    if k == "slider": return dict(cls="fill", sel={"id": man["slider"]["id"]}, op="fill", value=str(p), ev="slider", exp=lambda s: s["values"].get("slider") == str(p))
    if k == "dup": return dict(cls="click", sel={"role": "button", "name": man["dup_label"], "ancestor": {"role": "group", "name": g[p]["group"]}}, op="click", ev="dupclick", exp=lambda s: s["clicks"].get("dup@" + g[p]["group"], 0) == 1, expect_clicks={"dup@" + g[p]["group"]})
    if k == "delayed": return dict(cls="delayed", sel={"id": man["delayed"]["id"]}, op="click", ev="delayed_done", exp=lambda s: s["values"].get("delayed") == "done")
    if k == "select": it = man["combo"]["items"][p]; return dict(cls="select", sel={"id": man["combo"]["id"]}, op="select", value=it, ev="combo", exp=lambda s: s["values"].get("combo") == it)
    if k == "refuse_dup": return dict(cls="refuse", sel={"role": "button", "name": man["dup_label"]}, op="click", ev=None, exp=None)
    if k == "refuse_disabled": return dict(cls="refuse", sel={"role": "button", "name": man["disabled_label"]}, op="click", ev=None, exp=None)
    if k == "refuse_noid": return dict(cls="refuse", sel={"id": "does_not_exist_%d" % 4242}, op="click", ev=None, exp=None)
    raise ValueError(k)
def run_chrome(tasks_by_page, seeds, out, fgguard):
    import m2_browser as MB, m8_chrome as C
    inst = C.ChromeInstA(); LA = C.ALayer(inst, inst.d); orc = MB.Oracle()
    try:
        for page, tl in tasks_by_page:
            if fgguard.free_gb() < 4: raise SystemExit("RAM gate")
            seed = seeds[page]; orc.reset(); LA.open(f"{C.FIX}/fixture.html?seed={seed}&oracle=http://127.0.0.1:{orc.port}", seed); man = C.wait_manifest(orc)
            for t in tl:
                rec = dict(kind="action", id=t["id"], app="chrome", task=t["name"], cls=t["cls"], tkind=t["kind"], page_seed=seed, setup_fg=[]); e0 = len(fgguard.EV)
                try:
                    if not man: raise RuntimeError("no manifest")
                    sp = resolve(t["chrome"], man); pre = json.loads(json.dumps(orc.last().get("state", {"clicks": {}, "values": {}})))
                    LA.cur_task = dict(ev=sp["ev"]); t0 = now(); res = LA.act(sp["sel"], sp["op"], sp.get("value")); wall = (now() - t0) * 1000
                    prog_status = (getattr(LA, "last", None) or {}).get("status"); claimed = prog_status in CLAIM; wt = False
                    if t["kind"] == "refuse":
                        time.sleep(0.2); post = orc.last().get("state", {"clicks": {}, "values": {}}); ok = post.get("clicks") == pre.get("clicks") and post.get("values") == pre.get("values")
                        passed = bool((not claimed) and ok); fs = bool(claimed); missing = False
                    else:
                        time.sleep(0.1); t_o = now()
                        while True:
                            last = orc.last(); evs = orc.events(sp["ev"]); trusted = bool(evs) and all(e["trusted"] in (True, None) for e in evs[-1:])
                            ok = bool(sp["exp"](last.get("state", {"clicks": {}, "values": {}})) and (sp["ev"] == "delayed_done" or trusted))
                            if ok or now() - t_o > 1.5: break
                            time.sleep(0.05)
                        if sp.get("expect_clicks") is not None:
                            wt = bool(set(last.get("state", {}).get("clicks", {})) - set(pre.get("clicks", {})) - sp["expect_clicks"])
                        passed = bool(claimed and ok); fs = bool(claimed and not ok); missing = False
                    rec.update(status=prog_status, mapped=res.get("status"), reasons=[res.get("reason")], sides=[res.get("side")], oracle_ok=ok, oracle_missing=missing, claimed=claimed, false_success=fs, wrong_target=wt, wall_ms=round(wall, 1), **{"pass": passed})
                except Exception as e:
                    rec.update(status="harness_exception", reasons=[repr(e)[:300]], **{"pass": False, "false_success": False})
                ev = fgguard.EV[e0:]; rec.update(fg_changes=len(ev), steals=sum(1 for x in ev if x["steal"]))
                out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush()
            LA.close_all()
    finally: inst.close()

def run_list(tasks, seeds, out_path, only):
    import fgguard; fgguard.start()
    import m1_bench as M
    from cuaclient import Daemon, prog
    out = open(out_path, "w", encoding="utf8")
    out.write(json.dumps(dict(kind="meta", n=len(tasks), host_cpu=M.host_cpu(), unix_ms=M.unix_ms(), chrome_seeds=seeds, script_sha256=hashlib.sha256(open(SELF, "rb").read()).hexdigest())) + "\n")
    d = Daemon("m14h%d" % os.getpid(), fault=False)
    try:
        for t in tasks:
            if t["app"] == "chrome" or (only and t["app"] not in only): continue
            if fgguard.free_gb() < 4: raise SystemExit("RAM gate")
            out.write(json.dumps(run_real(d, prog, fgguard, t, None), ensure_ascii=False) + "\n"); out.flush()
    finally: d.close()
    if (not only) or "chrome" in only:
        pages = {}
        for t in tasks:
            if t["app"] == "chrome": pages.setdefault(t["page"], []).append(t)
        run_chrome(sorted(pages.items()), seeds, out, fgguard)
    out.close()

def summarize(path):
    from math import comb
    R = [json.loads(l) for l in open(path, encoding="utf8")]; A = [r for r in R if r.get("kind") == "action"]
    def cp_lower(k, n, a=0.05):
        if n == 0 or k == 0: return 0.0
        lo, hi = 0.0, 1.0
        for _ in range(60):
            mid = (lo + hi) / 2; tail = sum(comb(n, i) * mid ** i * (1 - mid) ** (n - i) for i in range(k, n + 1))
            if tail < a / 2: lo = mid
            else: hi = mid
        return lo
    def line(name, rs):
        n = len(rs); k = sum(1 for r in rs if r.get("pass")); fs = sum(1 for r in rs if r.get("false_success")); wt = sum(1 for r in rs if r.get("wrong_target")); st = sum(r.get("steals", 0) for r in rs)
        om = sum(1 for r in rs if r.get("oracle_missing"))
        return "%-20s n=%3d pass=%3d (%.1f%%) CP95-lower=%.3f false_success=%d wrong_target=%d steals=%d oracle_missing=%d" % (name, n, k, 100 * k / max(n, 1), cp_lower(k, n), fs, wt, st, om)
    print(line("ALL", A))
    for k in sorted({r.get("app") for r in A}): print(line("app " + str(k), [r for r in A if r.get("app") == k]))
    for k in sorted({r.get("cls") for r in A}): print(line("class " + str(k), [r for r in A if r.get("cls") == k]))
    for r in A:
        if not r.get("pass"): print("FAIL", r.get("id"), r.get("task"), r.get("status"), str(r.get("prog_reason") or r.get("reasons"))[:90], "oracle_ok=", r.get("oracle_ok"), "missing=", r.get("oracle_missing"), "fs=", r.get("false_success"))

if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("mode"); ap.add_argument("--out"); ap.add_argument("--only", default=""); ap.add_argument("--seed", type=int, default=7400)
    a = ap.parse_args(); only = set(x for x in a.only.split(",") if x)
    if a.mode == "gen":
        assert not os.path.exists(LIST), "v4 list already frozen"
        T = gen_tasks(1400, [1101, 1102, 1103]); assert sum(1 for t in T if t["cls"] == "select") == 2
        blob = json.dumps(dict(chrome_seeds=[1101, 1102, 1103], tasks=T), ensure_ascii=False, indent=1, sort_keys=True)
        open(LIST, "w", encoding="utf8").write(blob); open(SHA, "w").write(hashlib.sha256(blob.encode("utf8")).hexdigest())
        open(SSHA, "w").write(hashlib.sha256(open(SELF, "rb").read()).hexdigest()); print(len(T), "tasks", open(SHA).read(), "script", open(SSHA).read())
    elif a.mode == "dev":
        sd = a.seed; run_list(gen_tasks(sd, None), [sd + 1, sd + 2, sd + 3], a.out, only); summarize(a.out)
    elif a.mode == "run":
        blob = open(LIST, encoding="utf8").read(); assert hashlib.sha256(blob.encode("utf8")).hexdigest() == open(SHA).read().strip(), "holdout v4 list changed after it was frozen"
        assert hashlib.sha256(open(SELF, "rb").read()).hexdigest() == open(SSHA).read().strip(), "holdout v4 script changed after it was frozen"
        L = json.loads(blob); run_list(L["tasks"], L["chrome_seeds"], a.out, only); summarize(a.out)
    elif a.mode == "sum": summarize(a.out)
