"""M5 / dev#10 holdout v2: REAL apps only (Notepad, WordPad, Paint, chrome-test local page). NEW list, frozen (sha256) before the first run.
  dev  : python bench/m10_holdout_v2.py dev --seed 801 --out build/x.jsonl   (feasibility/tuning on DEV data, never the frozen list)
  gen  : python bench/m10_holdout_v2.py gen        -> bench/holdout/holdout_v2.json + .sha256 (run once, BEFORE any holdout run)
  run  : python bench/m10_holdout_v2.py run --out reports/raw/m10_holdout_v2_run1.jsonl [--only notepad,wordpad,paint,chrome]
  sum  : python bench/m10_holdout_v2.py sum --out <file>
Oracles (independent of the runtime): Win32 WM_GETTEXT of the Edit / RICHEDIT50W child, TBM_GETPOS of the zoom trackbar, a separate
PowerShell System.Windows.Automation client (SelectionItem.IsSelected) for ribbon tabs / shapes, the page oracle server for chrome.
Every launch goes through WMI with SW_SHOWNOACTIVATE (4) or SW_SHOWMINNOACTIVE (7, WordPad) and the fg monitor counts steals.
Excluded real apps (launch steals the foreground even with SW 4/7/2/6, see PROGRESS dev#10): Calculator; Explorer (shared shell pid);
Settings (ApplicationFrameHost, foreground change at launch)."""
import argparse, hashlib, json, os, random, subprocess, sys, time, ctypes
import ctypes.wintypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))); LIST = ROOT + r"\bench\holdout\holdout_v2.json"; SHA = ROOT + r"\bench\holdout\holdout_v2.sha256"
now = time.perf_counter; u32 = ctypes.windll.user32
WORDPAD = r"C:\Program Files\Windows NT\Accessories\wordpad.exe"
SUCCESS = ("verified_success", "success")
PS_ORACLE = ROOT + r"\bench\m10_ps_oracle.ps1"

def wmi_launch(cmdline, sw=4):
    ps = "$si = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ShowWindow=[uint16]%d}; (Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; ProcessStartupInformation=$si}).ProcessId" % (sw, cmdline.replace("'", "''"))
    rr = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60); return int(rr.stdout.strip().splitlines()[-1])

EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
def child_hwnd(pid, cls):
    res = []
    def child(h, _):
        cl = ctypes.create_unicode_buffer(64); u32.GetClassNameW(ctypes.c_void_p(h), cl, 64)
        if cl.value.lower() == cls: res.append(h)
        return True
    def top(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid: u32.EnumChildWindows(ctypes.c_void_p(h), EP(child), 0)
        return True
    u32.EnumWindows(EP(top), 0)
    def area(h):
        r = ctypes.wintypes.RECT(); u32.GetWindowRect(ctypes.c_void_p(h), ctypes.byref(r)); return (r.right - r.left) * (r.bottom - r.top)
    return max(res, key=area) if res else None   # WordPad has 3 RICHEDIT50W (ribbon helpers); the document is the largest
def win_text(pid, cls):
    h = child_hwnd(pid, cls)
    if not h: return None
    n = ctypes.c_size_t(0); u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x000E, 0, 0, 2, 2000, ctypes.byref(n))
    buf = ctypes.create_unicode_buffer(n.value + 2); r = ctypes.c_size_t(0)
    u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x000D, n.value + 1, ctypes.cast(buf, ctypes.c_void_p), 2, 2000, ctypes.byref(r)); return buf.value
def slider_pos(pid):
    h = child_hwnd(pid, "msctls_trackbar32")
    if not h: return None
    r = ctypes.c_size_t(0); u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x0400, 0, 0, 2, 2000, ctypes.byref(r)); return int(r.value)
def slider_range(pid):
    h = child_hwnd(pid, "msctls_trackbar32"); a = ctypes.c_size_t(0); b = ctypes.c_size_t(0)
    u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x0401, 0, 0, 2, 2000, ctypes.byref(a)); u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x0402, 0, 0, 2, 2000, ctypes.byref(b)); return int(a.value), int(b.value)
def norm(s): return None if s is None else s.replace("\r\n", "\n").replace("\r", "\n")
def ps_selected(pid, ctype, name):
    """independent UIA client (PowerShell, separate process): SelectionItem.IsSelected of the first {ctype, name} element in pid's windows"""
    env = dict(os.environ, CUA_ORC=json.dumps(dict(pid=pid, ctype=ctype, name=name), ensure_ascii=True))
    rr = subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", PS_ORACLE], capture_output=True, text=True, timeout=60, env=env)
    return rr.stdout.strip().splitlines()[-1] if rr.stdout.strip() else "ERR:" + rr.stderr[:100]

# ------------------------------------------------------------------ task generation (deterministic by seed)
NP = [("short_en", "Quarterly note {n}: ship the release"), ("short_ru", "Заметка {n}: проверить отчёт"), ("digits", "{n}{n} 9876543210"),
      ("multiline", "alpha {n}\r\nbeta\r\ngamma"), ("unicode", "Žluťoučký kůň {n} — ✓ — 한국어 — العربية"), ("symbols", "<a href=\"x\">{n}</a> & ; : ' ` ~ * + = ? \\\\ //"),
      ("long_7000", "Lorem ipsum {n} dolor sit amet. " * 220), ("pad", "  \t lead {n} and trail \t  "), ("csv", "id,name,qty\r\n{n},widget,3\r\n"),
      ("emoji", "ok {n} 😀 test 🚀 end"), ("json", '{"k": [%d, {"z": null}], "s": "v"}'), ("path", "C:\\Users\\test\\Docs {n}\\file (1).txt"),
      ("long_line_2000", "x{n}" * 500), ("one_char", "Z"), ("newline_end", "line {n}\r\n"), ("mixed_ru_en", "Договор No{n} / Contract №{n} — OK")]
def gen_tasks(seed):
    rng = random.Random(seed); T = []
    def val(t):
        v = t.replace("{n}", str(rng.randint(100, 999)))
        return v if "%d" not in v else v % rng.randint(10, 99)
    npv = [(n, val(t)) for n, t in NP]; rng.shuffle(npv)
    for i, (n, v) in enumerate(npv[:15]):
        T.append(dict(id="V2-notepad-%03d" % i, app="notepad", name="np_" + n, kind="success", sel={"role": "Edit"}, value=v, oracle="edit"))
    for j in range(3):
        T.append(dict(id="V2-notepad-%03d" % (15 + j), app="notepad", name="np_refuse_%d" % j, kind="refuse",
                      sel=[{"role": "Edit", "name": "NoSuchField%d" % rng.randint(10, 99)}, {"automation_id": "no_such_id_%d" % rng.randint(10, 99), "role": "Edit"}, {"role": "Button", "name": "Нет такой %d" % rng.randint(10, 99)}][j],
                      value="must not appear %d" % rng.randint(10, 99), oracle="edit"))
    wpv = [(n, val(t)) for n, t in NP if n not in ("one_char",)]; rng.shuffle(wpv)
    for i, (n, v) in enumerate(wpv[:12]):
        T.append(dict(id="V2-wordpad-%03d" % i, app="wordpad", name="wp_" + n, kind="success", sel={"role": "Document"}, value=v, oracle="rich"))
    for j in range(3):
        T.append(dict(id="V2-wordpad-%03d" % (12 + j), app="wordpad", name="wp_refuse_%d" % j,
                      kind="refuse", sel=[{"role": "Document", "name": "NoSuchDoc%d" % rng.randint(10, 99)}, {"automation_id": "no_such_id_%d" % rng.randint(10, 99), "role": "Document"}, {"role": "ComboBox", "name": "Нет такого %d" % rng.randint(10, 99)}][j],
                      value="must not appear %d" % rng.randint(10, 99), oracle="rich"))
    for k in range(4):
        T.append(dict(id="V2-wordpad-%03d" % (15 + k), app="wordpad", name="wp_zoom_%d" % k, kind="success", sel={"role": "Slider"}, value=None, oracle="slider"))  # value filled at run time from the control's own range
    for k in range(3):
        T.append(dict(id="V2-wordpad-%03d" % (19 + k), app="wordpad", name="wp_tab_view_%d" % k, kind="success", sel={"role": "TabItem", "name": "Вид"}, value=None, oracle="ps_tab"))
    shapes = ["Линия", "Овал", "Прямоугольник", "Многоугольник", "Кривая", "Скругленный прямоугольник"]; rng.shuffle(shapes)
    for k in range(5):
        T.append(dict(id="V2-paint-%03d" % k, app="paint", name="pt_shape_%s" % shapes[k], kind="success", sel={"role": "ListItem", "name": shapes[k]}, value=None, oracle="ps_item"))
    for k in range(3):
        T.append(dict(id="V2-paint-%03d" % (5 + k), app="paint", name="pt_tab_view_%d" % k, kind="success", sel={"role": "TabItem", "name": "Вид"}, value=None, oracle="ps_tab"))
    for k in range(2):
        T.append(dict(id="V2-paint-%03d" % (8 + k), app="paint", name="pt_refuse_%d" % k, kind="refuse", sel=[{"role": "TabItem", "name": "НетТакойВкладки%d" % rng.randint(10, 99)}, {"role": "ListItem", "name": "Нет фигуры %d" % rng.randint(10, 99)}][k], value=None, oracle="ps_tab"))
    return T

# ------------------------------------------------------------------ runner
def run_task(d, prog, fgguard, t):
    app = t["app"]; exe = {"notepad": "notepad.exe", "wordpad": '"%s"' % WORDPAD, "paint": "mspaint.exe"}[app]; sw = 7 if app == "wordpad" else 4
    pid = wmi_launch(exe, sw); fgguard.own(pid); time.sleep(2.5); d.allow(pid)
    rec = dict(kind="action", id=t["id"], app=app, task=t["name"], desc_en="%s %s on %s" % (t["kind"], t["oracle"], app), pid=pid)
    try:
        win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
        cls = "edit" if t["oracle"] == "edit" else "richedit50w"
        def snap():
            if t["oracle"] in ("edit", "rich"): return win_text(pid, cls)
            if t["oracle"] == "slider": return slider_pos(pid)
            if t["oracle"] == "ps_tab": return ps_selected(pid, "TabItem", t["sel"].get("name"))
            return ps_selected(pid, "ListItem", t["sel"].get("name"))
        val = t["value"]
        if t["oracle"] == "slider":
            lo, hi = slider_range(pid); cur = slider_pos(pid); rng = random.Random(t["id"]); val = str(rng.choice([x for x in range(lo + 5, hi - 5) if abs(x - cur) > 5])); rec["range"] = [lo, hi]
        before = snap(); op = "set_value" if t["oracle"] in ("edit", "rich", "slider") else "select"
        step = dict(id="a", op=op, target=t["sel"]);
        if op == "set_value": step["value"] = val
        t0 = now(); r = d.run(prog(win, [step], delivery="background")); wall = (now() - t0) * 1000; time.sleep(0.4); after = snap()
        claimed = r.get("status") in SUCCESS
        if t["kind"] == "success":
            if t["oracle"] == "edit": ok = after == val
            elif t["oracle"] == "rich": ok = norm(after) == norm(val)
            elif t["oracle"] == "slider": ok = after == int(val)
            else: ok = after == "True"
            passed = bool(claimed and ok)
        else:
            ok = after == before; passed = bool((not claimed) and ok)
        rec.update(status=r.get("status"), reason=(r.get("steps") or [{}])[0].get("reason") or r.get("reason"), side=(r.get("steps") or [{}])[0].get("side_effect_state"), oracle_ok=ok, false_success=bool(claimed and not ok), wall_ms=round(wall, 1),
                   before=str(before)[:40], after=str(after)[:40], got_len=len(after) if isinstance(after, str) else None, **{"pass": passed})
    except Exception as e:
        rec.update(status="harness_exception", reason=repr(e)[:300], **{"pass": False})
    finally:
        try: d.call({"cmd": "policy_revoke", "pid": pid})
        except Exception: pass
        subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
    return rec

def run_list(tasks, out_path, only, chrome_seed):
    import fgguard; fgguard.start()
    import baseline as B, m1_bench as M
    from cuaclient import Daemon, prog
    d = Daemon("m10h%d" % os.getpid(), fault=False); out = open(out_path, "w", encoding="utf8")
    out.write(json.dumps(dict(kind="meta", n=len(tasks), host_cpu=M.host_cpu(), unix_ms=M.unix_ms())) + "\n")
    try:
        for t in tasks:
            if only and t["app"] not in only: continue
            if fgguard.free_gb() < 4: raise SystemExit("RAM gate")
            rec = run_task(d, prog, fgguard, t); out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush()
        if (not only) or "chrome" in only:
            import m2_browser as MB, m8_chrome as C
            inst = C.ChromeInstA(); LA = C.ALayer(inst, inst.d); orc = MB.Oracle()
            try:
                orc.reset(); LA.open(f"{C.FIX}/fixture.html?seed={chrome_seed}&oracle=http://127.0.0.1:{orc.port}", chrome_seed); man = C.wait_manifest(orc)
                tasks_c = MB.build_tasks(man); tmp = out_path + ".chrome.tmp"
                with open(tmp, "w", encoding="utf8") as tf: C.run_tasks(LA, orc, tasks_c, chrome_seed, tf)
                i = 0
                for l in open(tmp, encoding="utf8"):
                    r = json.loads(l)
                    if r.get("kind") != "action": continue
                    r.update(id="V2-chrome-%03d" % i, app="chrome"); i += 1; out.write(json.dumps(r, ensure_ascii=False) + "\n")
                LA.close_all()
            finally: inst.close()
    finally: d.close(); out.close()

def summarize(path):
    sys.path.insert(0, ROOT + r"\bench"); import m9_holdout as H
    H.summarize(path)

if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("mode"); ap.add_argument("--out"); ap.add_argument("--only", default=""); ap.add_argument("--seed", type=int, default=801)
    a = ap.parse_args(); only = set(x for x in a.only.split(",") if x)
    if a.mode == "gen":
        assert not os.path.exists(LIST), "v2 list already frozen"
        T = gen_tasks(970); blob = json.dumps(dict(chrome_seed=961, tasks=T), ensure_ascii=False, indent=1, sort_keys=True)
        open(LIST, "w", encoding="utf8").write(blob); open(SHA, "w").write(hashlib.sha256(blob.encode("utf8")).hexdigest()); print(len(T), "real-app tasks + the chrome-test tasks of seed 961 (13 on the dev seeds)", open(SHA).read())
    elif a.mode == "dev":
        run_list(gen_tasks(a.seed), a.out, only, a.seed); summarize(a.out)
    elif a.mode == "run":
        blob = open(LIST, encoding="utf8").read(); assert hashlib.sha256(blob.encode("utf8")).hexdigest() == open(SHA).read().strip(), "holdout v2 list changed after it was frozen"
        L = json.loads(blob); run_list(L["tasks"], a.out, only, L["chrome_seed"]); summarize(a.out)
    elif a.mode == "sum": summarize(a.out)
