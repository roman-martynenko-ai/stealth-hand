"""M9 / R3 holdout suite. Two modes:
  gen : build bench/holdout/holdout_v1.json (full task specs) + .sha256 BEFORE any run. Never run after tuning.
  run : verify the hash, run every task in the list in BACKGROUND delivery (fgguard counts steals, aborts on the first),
        write one record per task to --out, print the summary.
Classes: K = known repeatable (same task types as dev, held-out seeds/data), U = unseen composition (multi-step programs),
W = unseen app/workflow (WPF fixture, real Notepad, chrome-test local page). Oracles are independent of the runtime:
fixture state.json, Win32 WM_GETTEXT of Notepad's Edit, the page oracle server.
Usage: python bench/m9_holdout.py gen | run --out reports/raw/m9_holdout_run1.jsonl [--only K,U,W]"""
import argparse, hashlib, json, os, random, subprocess, sys, time, ctypes
from ctypes import wintypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))); LIST = ROOT + r"\bench\holdout\holdout_v1.json"; SHA = ROOT + r"\bench\holdout\holdout_v1.sha256"
now = time.perf_counter
WINFORMS_SEEDS = {"K": 901, "U1": 902, "U2": 904}; WPF_SEED = 903; CHROME_SEED = 951

def S(d, role=None): return {"automation_id": d["id"], "role": role}
def N(label, role, anc=None):
    s = {"name": label, "role": role}
    if anc: s["ancestor"] = anc
    return s

# ---------------------------------------------------------------- gen
def u_templates(man, rng):
    import m1_bench as M
    B = man["buttons"]; C = man["checkboxes"]; R = man["radios"]["items"]; cmb = man["combo"]; lst = man["list"]; g = man["groups"]; tb = man["textbox"]; sl = man["slider"]
    st = M.step; ex = M.ex_status
    def sid(d, role): return M.sel_id(d["id"], role)
    def sname(d, role): return M.sel_name(d["label"], role)
    def btn(b): return st("x", "invoke", sid(b, "Button"), expect=ex("ev=click;" + b["label"]))
    def pk(seq): return rng.choice(seq)
    ci = lambda: rng.randrange(len(cmb["items"])); li = lambda: rng.randrange(len(lst["items"]))
    T = []
    def add(name, steps, values=None, clicks=None, kind="success", desc=""):
        for i, s in enumerate(steps): s["id"] = "s%d" % i
        T.append(dict(cls="program", name=name, strategy="composition", steps=steps, values=values or {}, clicks=clicks or {}, kind=kind, desc_en=desc, desc_ru=desc))
    b = rng.sample(B, 4); v = "holdout %d" % rng.randint(100, 999)
    add("u01_text_check_button", [st("", "set_value", sid(tb, "Edit"), value=v), st("", "ensure_toggle", sid(C[0], "CheckBox"), state=True), btn(b[0])],
        {"text": v, "check:" + C[0]["id"]: "true"}, {b[0]["id"]: 1}, desc="Fill text, tick box 1, press a button")
    r = rng.randrange(3); sv = rng.randint(5, 95)
    add("u02_radio_slider_button", [st("", "select", sid(R[r], "RadioButton")), st("", "set_value", sid(sl, "Slider"), value=str(sv)), btn(b[1])],
        {"radio": R[r]["label"], "slider": str(sv)}, {b[1]["id"]: 1}, desc="Choose a radio, set slider, press a button")
    c1, l1 = ci(), li(); ic, il = cmb["items"][c1], lst["items"][l1]
    add("u03_combo_then_list", [st("", "select", sid(cmb, "ComboBox"), item=ic, expect=ex("ev=combo;" + ic), deadline_ms=3000),
                                st("", "select", M.sel_name(il, "ListItem", {"automation_id": lst["id"]}), expect=ex("ev=list;" + il), deadline_ms=3000)],
        {"combo": ic, "list": il}, desc="Pick a combo item then a list item")
    add("u04_cyr_check_off_on", [st("", "set_value", sid(tb, "Edit"), value="Тест кирилиця"), st("", "ensure_toggle", sid(C[1], "CheckBox"), state=False), st("", "ensure_toggle", sid(C[1], "CheckBox"), state=True)],
        {"text": "Тест кирилиця", "check:" + C[1]["id"]: "true"}, desc="Cyrillic text, untick then tick box 2")
    add("u05_two_dup_groups", [st("", "invoke", M.sel_name(man["dup_label"], "Button", {"role": "Group", "name": g[0]["group"]}), expect=ex("ev=dupclick;" + g[0]["group"])),
                                st("", "invoke", M.sel_name(man["dup_label"], "Button", {"role": "Group", "name": g[1]["group"]}), expect=ex("ev=dupclick;" + g[1]["group"]))],
        clicks={"dup@" + g[0]["group"]: 1, "dup@" + g[1]["group"]: 1}, desc="Press the same-named button in group A, then in group B")
    add("u06_three_buttons", [btn(b[0]), btn(b[2]), btn(b[3])], clicks={b[0]["id"]: 1, b[2]["id"]: 1, b[3]["id"]: 1}, desc="Press three different buttons")
    a1, a2 = rng.randint(1, 40), rng.randint(60, 99)
    add("u07_slider_twice", [st("", "set_value", sid(sl, "Slider"), value=str(a1)), st("", "set_value", sid(sl, "Slider"), value=str(a2))], {"slider": str(a2)}, desc="Slider to A then to B; final B")
    v2 = "same %d" % rng.randint(10, 99)
    add("u08_text_idempotent", [st("", "set_value", sid(tb, "Edit"), value=v2), st("", "set_value", sid(tb, "Edit"), value=v2)], {"text": v2}, desc="Same text twice (second is a no-op)")
    add("u09_radio_sweep", [st("", "select", sid(R[0], "RadioButton")), st("", "select", sid(R[1], "RadioButton")), st("", "select", sid(R[2], "RadioButton"))], {"radio": R[2]["label"]}, desc="Radios 1,2,3 in order; final 3")
    c2, c3 = rng.sample(range(len(cmb["items"])), 2); i2, i3 = cmb["items"][c2], cmb["items"][c3]
    add("u10_combo_twice", [st("", "select", sid(cmb, "ComboBox"), item=i2, expect=ex("ev=combo;" + i2), deadline_ms=3000), st("", "select", sid(cmb, "ComboBox"), item=i3, expect=ex("ev=combo;" + i3), deadline_ms=3000)],
        {"combo": i3}, desc="Combo item A then item B; final B")
    l2 = li(); it2 = lst["items"][l2]
    add("u11_list_then_button", [st("", "select", M.sel_name(it2, "ListItem", {"automation_id": lst["id"]}), expect=ex("ev=list;" + it2), deadline_ms=3000), btn(b[1])], {"list": it2}, {b[1]["id"]: 1}, desc="List item then a button")
    v3 = "w%d" % rng.randint(1000, 9999); s3 = rng.randint(2, 98)
    add("u12_text_slider_check", [st("", "set_value", sname(tb, "Edit"), value=v3), st("", "set_value", sname(sl, "Slider"), value=str(s3)), st("", "ensure_toggle", sname(C[2], "CheckBox"), state=True)],
        {"text": v3, "slider": str(s3), "check:" + C[2]["id"]: "true"}, desc="Text, slider, tick box 3, all addressed by visible label")
    add("u13_id_then_name_buttons", [st("", "invoke", sid(b[3], "Button"), expect=ex("ev=click;" + b[3]["label"])), st("", "invoke", sname(b[0], "Button"), expect=ex("ev=click;" + b[0]["label"]))],
        clicks={b[3]["id"]: 1, b[0]["id"]: 1}, desc="One button by id, another by label")
    add("u14_delayed_then_text", [st("", "invoke", M.sel_id(man["delayed"]["id"], "Button"), expect={"exists": {"automation_id": "dly_status", "name": "done"}}, deadline_ms=3000), st("", "set_value", sid(tb, "Edit"), value="after delay")],
        {"delayed": "done", "text": "after delay"}, desc="Press the delayed button (400 ms), then fill text")
    add("u15_disabled_refused", [st("", "invoke", M.sel_name(man["disabled_label"], "Button"))], kind="refused", desc="Disabled button must be refused, nothing changes")
    add("u16_all_checks", [st("", "ensure_toggle", sid(C[0], "CheckBox"), state=True), st("", "ensure_toggle", sid(C[1], "CheckBox"), state=True), st("", "ensure_toggle", sid(C[2], "CheckBox"), state=True)],
        {"check:" + C[0]["id"]: "true", "check:" + C[1]["id"]: "true", "check:" + C[2]["id"]: "true"}, desc="Tick all three boxes")
    r2 = rng.randrange(3); c4 = ci(); i4 = cmb["items"][c4]; s4 = rng.randint(3, 97)
    add("u17_slider_combo_radio", [st("", "set_value", sid(sl, "Slider"), value=str(s4)), st("", "select", sid(cmb, "ComboBox"), item=i4, expect=ex("ev=combo;" + i4), deadline_ms=3000), st("", "select", sid(R[r2], "RadioButton"))],
        {"slider": str(s4), "combo": i4, "radio": R[r2]["label"]}, desc="Slider, combo item, radio")
    return T

NP_TEXTS = [
    ("np01_short_en", "Hello from the holdout suite"), ("np02_short_ru", "Привет, это тест холдаут"), ("np03_digits", "20261210 0123456789"),
    ("np04_multiline_crlf", "line one\r\nline two\r\nline three"), ("np05_unicode_mix", "Ünïcödé ✓ — 日本語 — Привіт"), ("np06_symbols", "{[()]} <tag attr=\"x\"> & % $ # @ ! ~ ^ | \\ /"),
    ("np07_long_5000", ("The quick brown fox jumps over the lazy dog. " * 120)[:5000]), ("np08_leading_trailing_space", "   padded text   "), ("np09_tabs", "col1\tcol2\tcol3"),
    ("np10_empty_after_text", ""), ("np11_json_like", '{"a": 1, "b": [1, 2, 3], "c": "x"}'), ("np12_url", "https://example.com/path?q=1&r=2#frag"),
]

def gen():
    import baseline as B, m1_bench as M
    import m2_browser as MB, m8_chrome as C
    tasks = []
    def fixture_tasks(app, exe, seed, set_, rng_seed, builder, take=None):
        if exe: B.FIXTURE = exe
        fx = B.Fixture(seed, "gen")
        try:
            man = fx.man; mh = hashlib.sha256(json.dumps(man, sort_keys=True).encode()).hexdigest()[:16]
            T = builder(man, random.Random(rng_seed))
            if take: T = take(T)
            for i, t in enumerate(T):
                tasks.append(dict(id="%s-%s-%03d" % (set_, app, i), set=set_, app=app, seed=seed, manifest_sha=mh, task=t))
        finally: fx.close()
    fixture_tasks("winforms", None, WINFORMS_SEEDS["K"], "K", WINFORMS_SEEDS["K"], M.build_tasks)
    fixture_tasks("winforms", None, WINFORMS_SEEDS["U1"], "U", WINFORMS_SEEDS["U1"], u_templates)
    fixture_tasks("winforms", None, WINFORMS_SEEDS["U2"], "U", WINFORMS_SEEDS["U2"], u_templates)
    def wpf_builder(man, rng):
        import m2_wpf
        T = []
        for mode in ("id", "name"):
            for cls, name, steps, vals, clicks in m2_wpf.tasks(man, mode):
                T.append(dict(cls=cls, name="%s_%s" % (name, mode), strategy=mode, steps=steps, values=vals, clicks=clicks, kind="success", desc_en="WPF fixture: " + name + " by " + mode, desc_ru="WPF: " + name))
        return T
    fixture_tasks("wpf", os.path.join(ROOT, "build", "FixtureWpf.exe"), WPF_SEED, "W", WPF_SEED, wpf_builder)
    B.FIXTURE = ROOT + r"\build\Fixture.exe"
    for i, (name, text) in enumerate(NP_TEXTS):
        tasks.append(dict(id="W-notepad-%03d" % i, set="W", app="notepad", task=dict(name=name, kind="success", sel={"role": "Edit", "automation_id": "15"} if i % 3 else {"role": "Edit"}, value=text, desc_en="Set Notepad text (" + name + ")", desc_ru="Задать текст в Блокноте (" + name + ")")))
    for j in range(12):
        sel = [{"role": "Edit", "automation_id": "999"}, {"role": "Button", "automation_id": "15"}, {"role": "Edit", "name": "No such control"}, {"role": "Edit", "name": "Нет такого элемента"}][j % 4]
        tasks.append(dict(id="W-notepad-%03d" % (12 + j), set="W", app="notepad", task=dict(name="np%02d_no_target_%d" % (12 + j, j % 4), kind="no_target", sel=sel, value="MUST NOT APPEAR %d" % j, desc_en="Nonexistent / wrong-role target must be refused and leave Notepad untouched", desc_ru="Несуществующая цель должна быть отклонена")))
    inst = C.ChromeInstA(); L = C.ALayer(inst, inst.d); orc = MB.Oracle()
    try:
        orc.reset(); L.open(f"{C.FIX}/fixture.html?seed={CHROME_SEED}&oracle=http://127.0.0.1:{orc.port}", CHROME_SEED); man = C.wait_manifest(orc)
        names = [(t["cls"], t["name"]) for t in MB.build_tasks(man)]
        per = {}
        for c, n in names: per.setdefault(c, []).append(n)
        pick = []
        while len(pick) < 12 and any(per.values()):
            for k in sorted(per):
                if per[k] and len(pick) < 12: pick.append(per[k].pop(0))
        for i, n in enumerate(pick): tasks.append(dict(id="W-chrome-%03d" % i, set="W", app="chrome", seed=CHROME_SEED, task=dict(name=n, kind="success", desc_en="chrome-test local page, layer A (UIA)")))
        L.close_all()
    finally: inst.close()
    os.makedirs(os.path.dirname(LIST), exist_ok=True)
    blob = json.dumps(dict(version=1, created=time.strftime("%Y-%m-%dT%H:%M:%S"), n=len(tasks), tasks=tasks), ensure_ascii=False, sort_keys=True, indent=1)
    open(LIST, "w", encoding="utf8").write(blob); h = hashlib.sha256(blob.encode("utf8")).hexdigest(); open(SHA, "w").write(h + "\n")
    from collections import Counter
    print("holdout tasks:", len(tasks), dict(Counter(t["set"] for t in tasks)), dict(Counter(t["app"] for t in tasks)), "sha256", h)

# ---------------------------------------------------------------- run
u32 = ctypes.windll.user32
def wmi_launch(cmdline):
    ps = "$si = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ShowWindow=[uint16]4}; (Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; ProcessStartupInformation=$si}).ProcessId" % cmdline.replace("'", "''")
    rr = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60); return int(rr.stdout.strip().splitlines()[-1])
def edit_text(pid):
    res = []
    EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def child(h, _):
        cl = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), cl, 64)
        if cl.value.lower() == "edit": res.append(h)
        return True
    def top(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid: u32.EnumChildWindows(ctypes.c_void_p(h), EP(child), 0)
        return True
    u32.EnumWindows(EP(top), 0)
    if not res: return None
    h = res[0]; n = ctypes.c_size_t(0)
    u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x000E, 0, 0, 2, 2000, ctypes.byref(n))
    buf = ctypes.create_unicode_buffer(n.value + 2); r = ctypes.c_size_t(0)
    u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x000D, n.value + 1, ctypes.cast(buf, ctypes.c_void_p), 2, 2000, ctypes.byref(r))
    return buf.value

def run_fixture_group(d, M, B, items, out, delivery):
    for it in items:
        t = it["task"]
        try: rec = M._run_task(d, it["fx"], it["win"], t, 0, False)
        except Exception as e: rec = dict(kind="action", task=t["name"], cls=t["cls"], status="harness_exception", reason=repr(e)[:300], **{"pass": False})
        rec.update(id=it["id"], set=it["set"], app=it["app"], desc_en=t.get("desc_en")); out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush()

def run(a):
    import fgguard; fgguard.start()
    import baseline as B, m1_bench as M
    from cuaclient import Daemon, prog
    blob = open(LIST, encoding="utf8").read()
    assert hashlib.sha256(blob.encode("utf8")).hexdigest() == open(SHA).read().strip(), "holdout list changed after it was frozen"
    L = json.loads(blob)["tasks"]; only = set(a.only.split(",")) if a.only else None
    M.focus_fixture = lambda fx, tries=6: True
    M.prog = lambda win, steps, **kw: prog(win, steps, delivery="background", **kw)
    out = open(a.out, "w", encoding="utf8"); d = Daemon("m9h%d" % os.getpid(), fault=False)
    out.write(json.dumps(dict(kind="meta", list_sha256=open(SHA).read().strip(), n=len(L), host_cpu=M.host_cpu(), unix_ms=M.unix_ms())) + "\n")
    groups = {}
    for it in L:
        if only and it["set"] not in only: continue
        key = (it["app"], it.get("seed")) if it["app"] in ("winforms", "wpf", "chrome") else (it["app"], None)
        groups.setdefault((key, it["set"] if it["app"] == "winforms" else ""), []).append(it)
    try:
        for (key, _), items in groups.items():
            app, seed = key
            if app in ("winforms", "wpf"):
                B.FIXTURE = ROOT + (r"\build\FixtureWpf.exe" if app == "wpf" else r"\build\Fixture.exe")
                fx = B.Fixture(seed, "m9"); time.sleep(2.5)
                try:
                    d.allow(fx.pid); win = M.allowed_windows(d, fx.pid)[0]["id"]
                    mh = hashlib.sha256(json.dumps(fx.man, sort_keys=True).encode()).hexdigest()[:16]
                    for it in items:
                        assert it["manifest_sha"] == mh, "manifest drift for seed %s" % seed
                        it["fx"], it["win"] = fx, win
                    run_fixture_group(d, M, B, items, out, "background")
                finally:
                    try: d.call({"cmd": "policy_revoke", "pid": fx.pid})
                    except Exception: pass
                    fx.close()
            elif app == "notepad":
                for it in items:
                    t = it["task"]; fgguard.gate_launch("fixture") if False else None
                    pid = wmi_launch("notepad.exe"); fgguard.own(pid); time.sleep(2.5); d.allow(pid)
                    try:
                        win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
                        before = edit_text(pid); t0 = now()
                        r = d.run(prog(win, [dict(id="a", op="set_value", target=t["sel"], value=t["value"])], delivery="background")); wall = (now() - t0) * 1000
                        time.sleep(0.3); after = edit_text(pid); claimed = r.get("status") in ("verified_success", "success")
                        if t["kind"] == "success": ok = after == t["value"]; passed = bool(claimed and ok)
                        else: ok = after == before; passed = bool((not claimed) and ok)
                        rec = dict(kind="action", id=it["id"], set="W", app="notepad", task=t["name"], status=r.get("status"), reason=r.get("reason") or (r.get("steps") or [{}])[0].get("reason"), oracle_ok=ok, false_success=bool(claimed and not ok),
                                   **{"pass": passed}, wall_ms=round(wall, 1), got_len=None if after is None else len(after), desc_en=t.get("desc_en"))
                    except Exception as e: rec = dict(kind="action", id=it["id"], set="W", app="notepad", task=t["name"], status="harness_exception", reason=repr(e)[:300], **{"pass": False})
                    finally:
                        try: d.call({"cmd": "policy_revoke", "pid": pid})
                        except Exception: pass
                        subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
                    out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush()
            elif app == "chrome":
                import m2_browser as MB, m8_chrome as C
                inst = C.ChromeInstA(); LA = C.ALayer(inst, inst.d); orc = MB.Oracle(); want = {i["task"]["name"]: i for i in items}
                try:
                    orc.reset(); LA.open(f"{C.FIX}/fixture.html?seed={seed}&oracle=http://127.0.0.1:{orc.port}", seed); man = C.wait_manifest(orc)
                    tasks = [t for t in MB.build_tasks(man) if t["name"] in want]; tmp = a.out + ".chrome.tmp"
                    with open(tmp, "w", encoding="utf8") as tf: C.run_tasks(LA, orc, tasks, seed, tf)
                    for l in open(tmp, encoding="utf8"):
                        r = json.loads(l)
                        if r.get("kind") != "action": continue
                        it = want[r["task"]]; r.update(id=it["id"], set="W", app="chrome"); out.write(json.dumps(r, ensure_ascii=False) + "\n")
                    LA.close_all()
                finally: inst.close()
    finally:
        d.close(); out.close()

def summarize(path):
    from math import comb
    R = [json.loads(l) for l in open(path, encoding="utf8")]; A = [r for r in R if r.get("kind") == "action"]
    def cp_lower(k, n, a=0.05):
        if n == 0: return 0.0
        if k == 0: return 0.0
        lo, hi = 0.0, 1.0
        for _ in range(60):
            mid = (lo + hi) / 2; tail = sum(comb(n, i) * mid ** i * (1 - mid) ** (n - i) for i in range(k, n + 1))
            if tail < a / 2: lo = mid
            else: hi = mid
        return lo
    def line(name, rs):
        n = len(rs); k = sum(1 for r in rs if r.get("pass")); fs = sum(1 for r in rs if r.get("false_success"))
        return "%-22s n=%3d pass=%3d (%.1f%%) CP95-lower=%.3f false_success=%d" % (name, n, k, 100 * k / max(n, 1), cp_lower(k, n), fs)
    print(line("ALL", A))
    for k in ("K", "U", "W"): print(line("set " + k, [r for r in A if r.get("set") == k]))
    for k in sorted({r.get("app") for r in A}): print(line("app " + str(k), [r for r in A if r.get("app") == k]))
    for r in A:
        if not r.get("pass"): print("FAIL", r.get("id"), r.get("task"), r.get("status"), str(r.get("reason"))[:100], "oracle_ok=", r.get("oracle_ok"))

if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("mode"); ap.add_argument("--out"); ap.add_argument("--only", default="")
    a = ap.parse_args()
    if a.mode == "gen": gen()
    elif a.mode == "run": run(a); summarize(a.out)
    elif a.mode == "sum": summarize(a.out)
