"""M5 / dev#16 HOLDOUT v5 (clean first-run number after the dev #15 fixes). REAL apps (Notepad, WordPad, Paint) + chrome-test local pages. NEW list, frozen (sha256) before the first run.

PRE-REGISTERED SCORING (identical to v4, written BEFORE the list is frozen; never changed after seeing results):
  * pass (kind=success)  = runtime program status in {verified_success, noop_verified} AND the independent oracle confirms the expected END state.
  * false_success        = runtime success claim (status in that set) while the oracle says the end state is wrong (or, for kind=refusal, a success claim at all).
  * oracle MISSING / error / ambiguous (None) = FAIL (oracle_ok false, reason oracle_missing), NEVER excluded, never a false_success by itself.
  * honest refusal of a kind=success task (blocked, needs_foreground, failed, item_not_found, ...) = FAIL, not false_success.
  * kind=refusal (target does not exist / ambiguous / disabled / Paint zoom target that is NOT one of the app's 11 zoom levels): pass = NO success claim AND the
    oracle state is unchanged (before == after; for Paint zoom: TBM_GETPOS AND the zoom % text of the app's status bar both unchanged).
  * Paint zoom kind=success tasks target a ladder position {0,7,21,50,57,64,71,78,85,92,100}; pass = TBM_GETPOS == target AND the zoom % text == expected % (two independent reads).
  * HTML <select> tasks (chrome, exactly 2) are kind=success of a known blocked class: they are expected to FAIL honestly (refusal), they stay in the denominator.
  * wrong_target (chrome clicks): the oracle page saw a click on any element other than the intended one.
  * steals: foreground monitor (fgguard) counts a steal = foreground moved to a harness/runtime-owned window; the first steal aborts the run (exit 97). Per-task steal and
    fg-change counts are recorded (human changes are attributed separately by the monitor; the user may be at the PC).
  * Headline = ALL tasks, CP95 lower bound (Clopper-Pearson, two-sided 95 %), per-app and per-class numbers, every FAIL listed. First run = the reported number; any later run
    of the frozen list is labelled a CONFIRMATION.
  gen  : python bench/m16_holdout_v5.py gen      -> bench/holdout/holdout_v5.json + .sha256 (+ script sha256)  (ONCE)
  dev  : python bench/m16_holdout_v5.py dev --seed 7600 --out build/x.jsonl [--only notepad,...]   (DEV data only, harness debugging before freezing)
  run  : python bench/m16_holdout_v5.py run --out reports/raw/m16_holdout_v5_run1.jsonl
  sum  : python bench/m16_holdout_v5.py sum --out <file>
Oracles (independent of the runtime): Win32 WM_GETTEXT (Edit / largest RICHEDIT50W), TBM_GETPOS + Paint zoom % Static, separate native IUIAutomation client in Python comtypes
(m11_uia_oracle, SelectionItem.IsSelected) for ribbon tabs / shapes, the page oracle server (trusted events, state) for chrome-test."""
import argparse, hashlib, json, os, random, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m10_holdout_v2 as V
import m11_uia_oracle as O
import m15_paint_zoom_probe as PZ
ROOT = V.ROOT; LIST = ROOT + r"\bench\holdout\holdout_v5.json"; SHA = ROOT + r"\bench\holdout\holdout_v5.sha256"; SSHA = ROOT + r"\bench\holdout\holdout_v5_script.sha256"
SELF = os.path.abspath(__file__)
CLAIM = ("verified_success", "noop_verified")
now = time.perf_counter
LEVELS = {0: "12,5%", 7: "25%", 21: "50%", 50: "100%", 57: "200%", 64: "300%", 71: "400%", 78: "500%", 85: "600%", 92: "700%", 100: "800%"}
TABS = ["\u0412\u0438\u0434", "\u0413\u043b\u0430\u0432\u043d\u0430\u044f"]  # Vid, Glavnaya
SHAPES = ["\u041e\u0432\u0430\u043b", "\u041f\u0440\u044f\u043c\u043e\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "\u0422\u0440\u0435\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "\u0420\u043e\u043c\u0431", "\u0421\u0435\u0440\u0434\u0446\u0435",
          "\u041b\u0438\u043d\u0438\u044f", "\u041f\u044f\u0442\u0438\u043a\u043e\u043d\u0435\u0447\u043d\u0430\u044f \u0437\u0432\u0435\u0437\u0434\u0430", "\u041c\u043e\u043b\u043d\u0438\u044f", "\u041a\u0440\u0438\u0432\u0430\u044f", "\u0428\u0435\u0441\u0442\u0438\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a"]
# NP5: new value kinds; names ending _long are >= 9000 chars after {n} substitution
NP5 = [("tabs3", "a\tb\tc\t{n}\r\n1\t2\t3\r\n"), ("json", "{{\"k\": {n}, \"list\": [1, 2, 3], \"s\": \"x\\ty\"}}"), ("ru_poem", "\u0412\u044b\u0448\u0435\u043b \u0437\u0430\u0439\u0447\u0438\u043a {n} \u043f\u043e\u0433\u0443\u043b\u044f\u0442\u044c,\r\n\u0412\u0434\u0440\u0443\u0433 \u043e\u0445\u043e\u0442\u043d\u0438\u043a \u0432\u044b\u0431\u0435\u0436\u0430\u043b.\r\n"),
       ("html", "<div class=\"x\">{n} &amp; <b>bold</b></div>"), ("long_ascii_20k", "Lorem ipsum dolor sit amet {n} consectetur. " * 460), ("long_ru_15k", "\u0421\u0435\u0433\u043e\u0434\u043d\u044f {n} \u043c\u044b \u043f\u0440\u043e\u0432\u0435\u0440\u044f\u0435\u043c \u0434\u043b\u0438\u043d\u043d\u044b\u0439 \u0442\u0435\u043a\u0441\u0442 \u043d\u0430 \u0440\u0443\u0441\u0441\u043a\u043e\u043c. " * 270),
       ("long_lines_9k", "line {n} of many\r\n" * 600), ("long_mixed_40k", "ab\u0431\u0432 \u65e5\u672c {n}\t\"q\" \u2764 " * 3300), ("emoji_run", "\U0001f600\U0001f601\U0001f602 {n} \U0001f680\U0001f30d"), ("many_spaces", "x{n}" + " " * 40 + "y"),
       ("path_win", "C:\\\\Users\\\\Test {n}\\\\file (1).txt"), ("pct", "100% {n} 50%% %s %%"), ("only_digits", "{n}{n}{n}"), ("angle", "<{n}> << >> ->"), ("mixed_nl", "one {n}\ntwo\r\nthree\r"), ("long_pad_100k", "z{n}" * 25000)]

def gen_tasks(seed, chrome_seeds):
    rng = random.Random(seed); T = []
    def val(t): return t.replace("{n}", str(rng.randint(100, 999)))
    pool = [(n, val(t)) for n, t in NP5]; rng.shuffle(pool)
    def add(**k): T.append(dict(**k))
    longs = [x for x in pool if "long" in x[0]]; short = [x for x in pool if "long" not in x[0]]
    # ---- notepad 20: 12 single (3 long), 2 overwrite, 2 idempotent, 4 refusal
    np_ = short[:9] + longs[:3]
    for i, (n, v) in enumerate(np_):
        add(id="V5-notepad-%03d" % i, app="notepad", name="np_" + n, cls="text_long" if "long" in n else "text", kind="success", oracle="edit", steps=[dict(op="set_value", target={"role": "Edit"}, value=v)], expect=v)
    for j in range(2):
        a, b = pool[j], pool[(j + 5) % len(pool)]
        add(id="V5-notepad-%03d" % (12 + j), app="notepad", name="np_overwrite_%s_%s" % (a[0], b[0]), cls="text2", kind="success", oracle="edit",
            steps=[dict(op="set_value", target={"role": "Edit"}, value=a[1]), dict(op="set_value", target={"role": "Edit"}, value=b[1])], expect=b[1])
    for j in range(2):
        n, v = short[(j + 4) % len(short)]
        add(id="V5-notepad-%03d" % (14 + j), app="notepad", name="np_idem_" + n, cls="text2", kind="success", oracle="edit", steps=[dict(op="set_value", target={"role": "Edit"}, value=v), dict(op="set_value", target={"role": "Edit"}, value=v)], expect=v)
    rsel = [{"role": "Edit", "name": "Nope%d" % rng.randint(10, 99)}, {"automation_id": "none_%d" % rng.randint(10, 99), "role": "Edit"},
            {"role": "CheckBox", "name": "\u041d\u0435\u0442 %d" % rng.randint(10, 99)}, {"role": "Document", "name": "Phantom%d" % rng.randint(10, 99)}]
    for j in range(4):
        add(id="V5-notepad-%03d" % (16 + j), app="notepad", name="np_refusal_%d" % j, cls="refusal", kind="refusal", oracle="edit", steps=[dict(op="set_value", target=rsel[j], value="must not appear %d" % rng.randint(10, 99))], expect=None)
    # ---- wordpad 24: 10 text (4 long), 2 overwrite, 2 refusal, 4 zoom, 4 tab, 2 tabseq
    wp = [x for x in pool if x[0] != "many_spaces"]; wlong = [x for x in wp if "long" in x[0]]; wshort = [x for x in wp if "long" not in x[0]]; rng.shuffle(wshort)
    wl = wlong[:4] + wshort[:6]
    for i, (n, v) in enumerate(wl):
        add(id="V5-wordpad-%03d" % i, app="wordpad", name="wp_" + n, cls="text_long" if "long" in n else "text", kind="success", oracle="rich", steps=[dict(op="set_value", target={"role": "Document"}, value=v)], expect=v)
    for j in range(2):
        a, b = wshort[6 + j], wlong[(j + 1) % len(wlong)]
        add(id="V5-wordpad-%03d" % (10 + j), app="wordpad", name="wp_overwrite_%s_%s" % (a[0], b[0]), cls="text2", kind="success", oracle="rich",
            steps=[dict(op="set_value", target={"role": "Document"}, value=a[1]), dict(op="set_value", target={"role": "Document"}, value=b[1])], expect=b[1])
    wsel = [{"role": "Document", "name": "Ghost%d" % rng.randint(10, 99)}, {"role": "Edit", "name": "Void%d" % rng.randint(10, 99)}]
    for j in range(2):
        add(id="V5-wordpad-%03d" % (12 + j), app="wordpad", name="wp_refusal_%d" % j, cls="refusal", kind="refusal", oracle="rich", steps=[dict(op="set_value", target=wsel[j], value="must not appear %d" % rng.randint(10, 99))], expect=None)
    for k in range(4):
        add(id="V5-wordpad-%03d" % (14 + k), app="wordpad", name="wp_zoom_%d" % k, cls="slider", kind="success", oracle="slider", steps=[dict(op="set_value", target={"role": "Slider"}, value=None)], expect=None)
    for k, tn in enumerate([TABS[1], TABS[0], TABS[0], TABS[1]]):
        add(id="V5-wordpad-%03d" % (18 + k), app="wordpad", name="wp_tab_%s_%d" % ("view" if tn == TABS[0] else "home", k), cls="tab", kind="success", oracle="ps_tab", steps=[dict(op="select", target={"role": "TabItem", "name": tn})], expect=tn)
    for k in range(2):
        order = [TABS[0], TABS[1]] if k == 0 else [TABS[1], TABS[0]]
        add(id="V5-wordpad-%03d" % (22 + k), app="wordpad", name="wp_tabseq_%d" % k, cls="tab2", kind="success", oracle="ps_tab", steps=[dict(op="select", target={"role": "TabItem", "name": order[0]}), dict(op="select", target={"role": "TabItem", "name": order[1]})], expect=order[1])
    # ---- paint 28: 6 shape, 2 shape sequences, 4 tab, 6 zoom LADDER (success), 4 zoom OFF-LADDER (refusal), 2 refusal select, 2 zoom ladder sequences, 2 tab+shape combos
    sh = SHAPES[:]; rng.shuffle(sh)
    for k in range(6):
        add(id="V5-paint-%03d" % k, app="paint", name="pt_shape_%s" % sh[k], cls="shape", kind="success", oracle="ps_item", steps=[dict(op="select", target={"role": "ListItem", "name": sh[k]})], expect=sh[k])
    for k in range(2):
        a, b = sh[6 + k], sh[(8 + k) % len(sh)]
        add(id="V5-paint-%03d" % (6 + k), app="paint", name="pt_shapeseq_%d" % k, cls="shape2", kind="success", oracle="ps_item", steps=[dict(op="select", target={"role": "ListItem", "name": a}), dict(op="select", target={"role": "ListItem", "name": b})], expect=b)
    for k, tn in enumerate([TABS[1], TABS[0], TABS[0], TABS[1]]):
        add(id="V5-paint-%03d" % (8 + k), app="paint", name="pt_tab_%s_%d" % ("view" if tn == TABS[0] else "home", k), cls="tab", kind="success", oracle="ps_tab", steps=[dict(op="select", target={"role": "TabItem", "name": tn})], expect=tn)
    lad = [0, 7, 21, 57, 64, 71, 78, 85, 92, 100, 50]; rng.shuffle(lad)
    for k in range(6):
        add(id="V5-paint-%03d" % (12 + k), app="paint", name="pt_zoomL_%d" % lad[k], cls="zoom_level", kind="success", oracle="zoom", steps=[dict(op="set_value", target={"role": "Slider"}, value=str(lad[k]))], expect=lad[k])
    off = rng.sample([p for p in range(3, 98) if p not in LEVELS and min(abs(p - l) for l in LEVELS) >= 2], 4)
    for k in range(4):
        add(id="V5-paint-%03d" % (18 + k), app="paint", name="pt_zoomOFF_%d" % off[k], cls="zoom_offladder", kind="refusal", oracle="zoom", steps=[dict(op="set_value", target={"role": "Slider"}, value=str(off[k]))], expect=None)
    psel = [{"role": "TabItem", "name": "Absent%d" % rng.randint(10, 99)}, {"role": "ListItem", "name": "NoShape %d" % rng.randint(10, 99)}]
    for k in range(2):
        add(id="V5-paint-%03d" % (22 + k), app="paint", name="pt_refusal_%d" % k, cls="refusal", kind="refusal", oracle="ps_tab_state", steps=[dict(op="select", target=psel[k])], expect=TABS[0])
    for k in range(2):
        x, y = lad[6 + 2 * k], lad[7 + 2 * k]
        add(id="V5-paint-%03d" % (24 + k), app="paint", name="pt_zoomseq_%d_%d" % (x, y), cls="zoom_level2", kind="success", oracle="zoom", steps=[dict(op="set_value", target={"role": "Slider"}, value=str(x)), dict(op="set_value", target={"role": "Slider"}, value=str(y))], expect=y)
    for k in range(2):
        add(id="V5-paint-%03d" % (26 + k), app="paint", name="pt_tabshape_%d" % k, cls="shape2", kind="success", oracle="ps_item", steps=[dict(op="select", target={"role": "TabItem", "name": TABS[1]}), dict(op="select", target={"role": "ListItem", "name": sh[(k + 3) % len(sh)]})], expect=sh[(k + 3) % len(sh)])
    # ---- chrome-test 18 over 2 pages; EXACTLY 2 HTML <select> tasks (kind=success, known blocked class)
    ch = [
        (0, [("click_id", 0), ("click_rn", 2), ("fill_id", "\u0422\u0435\u0441\u0442 \u00e9\u00e0 %d" % rng.randint(10, 99)), ("check", 1), ("slider", 67), ("dup", 1), ("refuse_dup", 0), ("delayed", 0), ("select", 2)]),
        (1, [("click_id", 3), ("click_rn", 5), ("fill_rn", "a<b>&'c' \"d\" %d" % rng.randint(10, 99)), ("check", 2), ("slider", 12), ("dup", 0), ("refuse_noid", 0), ("refuse_disabled", 0), ("select", 0)]),
    ]
    i = 0
    for page, lst in ch:
        for kind, p in lst:
            add(id="V5-chrome-%03d" % i, app="chrome", name="ch_%s" % kind, cls=("select" if kind == "select" else "refusal" if kind.startswith("refuse") else "chrome_act"),
                kind=("refusal" if kind.startswith("refuse") else "success"), oracle="page", page=page, chrome=dict(kind=kind, p=p), steps=[], expect=None); i += 1
    return T

# ------------------------------------------------------------------ real-app runner
def snap(t, pid):
    o = t["oracle"]
    if o == "edit": return V.win_text(pid, "edit")
    if o == "rich": return V.win_text(pid, "richedit50w")
    if o == "slider": return V.slider_pos(pid)
    if o == "ps_tab":
        if t["kind"] == "refusal": return O.is_selected(pid, "TabItem", t["steps"][0]["target"].get("name")) if t["steps"][0]["target"].get("role") == "TabItem" else None
        return O.is_selected(pid, "TabItem", t["expect"])
    if o == "ps_tab_state": return O.is_selected(pid, "TabItem", t["expect"])  # refuse tasks on paint: invariant = state of a real tab
    if o == "ps_item": return O.is_selected(pid, "ListItem", t["expect"])
    if o == "zoom":
        pos = V.slider_pos(pid); z = None
        for tx in PZ.ztxt(pid):
            if tx.endswith("%"): z = tx; break
        return None if (pos is None or z is None) else (pos, z)
def good_end(t, after, want):
    o = t["oracle"]
    if o == "edit": return after == want
    if o == "rich": return V.norm(after) == V.norm(want)
    if o == "slider": return after == int(want)
    if o == "zoom": return after == (int(want), LEVELS[int(want)])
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
    if k == "refuse_dup": return dict(cls="refusal", sel={"role": "button", "name": man["dup_label"]}, op="click", ev=None, exp=None)
    if k == "refuse_disabled": return dict(cls="refusal", sel={"role": "button", "name": man["disabled_label"]}, op="click", ev=None, exp=None)
    if k == "refuse_noid": return dict(cls="refusal", sel={"id": "does_not_exist_%d" % 4242}, op="click", ev=None, exp=None)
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
                    if t["kind"] == "refusal":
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
    d = Daemon("m16h%d" % os.getpid(), fault=False)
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
        assert not os.path.exists(LIST), "v5 list already frozen"
        T = gen_tasks(1600, [1201, 1202]); assert sum(1 for t in T if t["cls"] == "select") == 2
        blob = json.dumps(dict(chrome_seeds=[1201, 1202], tasks=T), ensure_ascii=False, indent=1, sort_keys=True)
        open(LIST, "w", encoding="utf8").write(blob); open(SHA, "w").write(hashlib.sha256(blob.encode("utf8")).hexdigest())
        open(SSHA, "w").write(hashlib.sha256(open(SELF, "rb").read()).hexdigest()); print(len(T), "tasks", open(SHA).read(), "script", open(SSHA).read())
    elif a.mode == "dev":
        sd = a.seed; run_list(gen_tasks(sd, None), [sd + 1, sd + 2], a.out, only); summarize(a.out)
    elif a.mode == "run":
        blob = open(LIST, encoding="utf8").read(); assert hashlib.sha256(blob.encode("utf8")).hexdigest() == open(SHA).read().strip(), "holdout v5 list changed after it was frozen"
        assert hashlib.sha256(open(SELF, "rb").read()).hexdigest() == open(SSHA).read().strip(), "holdout v5 script changed after it was frozen"
        L = json.loads(blob); run_list(L["tasks"], L["chrome_seeds"], a.out, only); summarize(a.out)
    elif a.mode == "sum": summarize(a.out)
