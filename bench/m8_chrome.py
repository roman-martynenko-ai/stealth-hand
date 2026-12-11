"""M8: control of a real Chrome. Layer B (extension + native host + chrome.debugger) vs Playwright on the same local fixtures,
independent app-side oracle (page handlers POST {event,trusted,state} to a separate server). Test instance only:
real chrome.exe, --user-data-dir=<repo>\\chrome-test\\prof, off-screen, never the user's profiles.
Usage: python bench/m8_chrome.py --layers B,PW --seeds 301-312 --out reports/raw/m8_chrome_BPW.jsonl"""
import argparse, json, os, subprocess, sys, time, shutil, ctypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m2_browser as MB
ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))); now = time.perf_counter
CHROME = r"C:\Program Files\Google\Chrome\Application\chrome.exe"
INST = ROOT + r"\chrome-test"; PROF = INST + r"\prof"; EXT = ROOT + r"\chrome-ext\extension"
PIPE = r"\\.\pipe\cua-chrome-bridge"
import http.server, socketserver, functools, threading
import os as _o, sys as _s; _s.path.insert(0, _o.path.dirname(_o.path.abspath(__file__))); import fgguard
class _Q(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *a): pass
_srv = socketserver.ThreadingTCPServer(("127.0.0.1", 0), functools.partial(_Q, directory=ROOT + "/fixtures/html")); _srv.daemon_threads = True
threading.Thread(target=_srv.serve_forever, daemon=True).start()
FIX = f"http://127.0.0.1:{_srv.server_address[1]}"  # http, not file://: the extension has no file-URL access in the test profile

class ChromeInst:
    """Test Chrome: own profile dir, our extension, window off-screen. Launched SW_SHOWNOACTIVATE-style (no foreground change expected; measured by caller)."""
    def __init__(self, fresh=True):
        if fresh: shutil.rmtree(PROF, ignore_errors=True)
        os.makedirs(PROF, exist_ok=True)
        args = [CHROME, f"--user-data-dir={PROF}"] + (["--headless=new"] if os.environ.get("CUA_CHROME_HEADED") != "1" else []) + [ "--remote-debugging-port=0"] + ([] if os.environ.get("CUA_CHROME_A") == "1" else ["--start-minimized"]) + [ "--enable-unsafe-extension-debugging",
                "--window-position=-3000,0", "--window-size=1100,800", "--force-renderer-accessibility", "--no-first-run", "--no-default-browser-check",
                "--disable-sync", "--disable-background-timer-throttling", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "about:blank"]
        si = subprocess.STARTUPINFO(); si.dwFlags |= 1; si.wShowWindow = 4 if os.environ.get("CUA_CHROME_A") == "1" else 7  # layer A: SW_SHOWNOACTIVATE, off-screen (UIA needs a non-minimized window); else SW_SHOWMINNOACTIVE
        if os.environ.get("CUA_CHROME_A") == "1" or os.environ.get("CUA_CHROME_HEADED") == "1":  # headed: WMI Win32_Process.Create (parent WmiPrvSE, no activation privilege); see launch_test CHROME_HEADED
            cmd = " ".join('"%s"' % x if (" " in x or "\\" in x) else x for x in args)
            ps = "(Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; CurrentDirectory='%s'}).ProcessId" % (cmd.replace("'", "''"), INST)
            rr = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60); assert rr.stdout.strip(), rr.stderr[:300]
            class _P: pass
            self.p = _P(); self.p.pid = int(rr.stdout.split()[-1])
        else:
            self.p = subprocess.Popen(args, startupinfo=si, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        fgguard.own(self.p.pid)
        self._load_extension()
    def _load_extension(self):
        """Chrome 158 (branded) ignores --load-extension; the test profile gets the extension through CDP Extensions.loadUnpacked
        (needs --enable-unsafe-extension-debugging, works on a non-default user-data-dir only)."""
        f = PROF + r"\DevToolsActivePort"; t = now()
        while now() - t < 30 and not os.path.exists(f): time.sleep(0.2)
        port, path = open(f).read().split()[:2]
        r = subprocess.run(["node", ROOT + r"\chrome-ext\load_ext.js", port, path, EXT], capture_output=True, text=True, timeout=60)
        self.ext = r.stdout.strip() or r.stderr.strip()
    def close(self):
        subprocess.run(["taskkill", "/PID", str(self.p.pid), "/T", "/F"], capture_output=True)

class ChromeInstA:
    """Headed chrome-test for layer A, launched by chrome_headed method a (no foreground change; proven by launch_test). Harness-only."""
    def __init__(self):
        import chrome_headed
        shutil.rmtree(PROF, ignore_errors=True); os.makedirs(PROF, exist_ok=True)
        self.pid, self.port, self.path = chrome_headed.launch(PROF, os.environ.get("CHROME_METHOD", "a")); fgguard.own(self.pid); time.sleep(1.0)
        from cuaclient import Daemon
        self.d = Daemon("m8a%d" % os.getpid(), fault=False); self.d.allow(self.pid)
    def close(self):
        try: self.d.close()
        except Exception: pass
        subprocess.run(["taskkill", "/PID", str(self.pid), "/T", "/F"], capture_output=True)
class Bridge:
    def __init__(self, timeout=30):
        tok = open(ROOT + r"\chrome-ext\host\bridge.token").read().strip()
        t = now(); self.f = None
        while now() - t < timeout:
            try: self.f = open(PIPE, "r+b", buffering=0); break
            except OSError: time.sleep(0.2)
        if not self.f: raise RuntimeError("bridge pipe not available (extension/host not started)")
        self.n = 0; self._raw({"auth": tok})
    def _raw(self, m):
        self.f.write((json.dumps(m) + "\n").encode()); buf = b""
        while not buf.endswith(b"\n"): buf += self.f.read(65536)
        return json.loads(buf)
    def call(self, **m):
        self.n += 1; m["id"] = self.n; return self._raw(m)


ROLE_BY_PREFIX = (("btn_", "Button"), ("dup_", "Button"), ("dis_", "Button"), ("dly_", "Button"), ("ifr_btn", "Button"), ("shd_btn", "Button"), ("heavy_btn", "Button"),
                  ("txt", "Edit"), ("ifr_txt", "Edit"), ("shd_txt", "Edit"), ("chk_", "CheckBox"), ("cmb_", "ComboBox"), ("rng_", "Slider"))
ROLEMAP = {"button": "Button", "textbox": "Edit", "checkbox": "CheckBox", "group": "Group", "combobox": "ComboBox", "slider": "Slider"}
class ALayer:
    """Layer A: runtime UIA program on a HEADED chrome-test window (renderer a11y on; no extension, no CDP for the action itself).
    CDP is used only by the harness to open/close fixture windows (background:true). The result status 'dispatched' = runtime verified_success; any other
    runtime status/reason is passed through (blocked/needs_foreground/ambiguous/no_target/...). Independent check = the fixture oracle in run_tasks."""
    name = "A_uia"
    def __init__(self, inst, daemon):
        self.inst = inst; self.d = daemon; self.targets = []; self.wins = []; self.known = {w["id"] for w in self.d.windows() if w["pid"] == inst.pid}
    def _cdp(self, method, **params):
        from websockets.sync.client import connect
        ws = connect(f"ws://127.0.0.1:{self.inst.port}{self.inst.path}"); ws.send(json.dumps(dict(id=1, method=method, params=params))); r = json.loads(ws.recv()); ws.close(); return r
    def open(self, url, key):
        before = {w["id"] for w in self.d.windows() if w["pid"] == self.inst.pid}
        r = self._cdp("Target.createTarget", url=url, newWindow=True, background=True, left=-3000, top=0, width=1100, height=800)
        self.targets.append(r["result"]["targetId"]); t = now(); win = None
        while now() - t < 10 and not win:
            new = [w for w in self.d.windows() if w["pid"] == self.inst.pid and w["id"] not in before and w["id"] not in self.known and not w.get("title", "").startswith("about:blank")]
            win = new[0] if new else None; time.sleep(0.1)
        if not win: return {"error": "window not found"}
        self.wins.append(win["id"]); self.cur = win["id"]; t = now()
        while now() - t < 10:  # wait for the renderer a11y tree (Document node)
            r = self.d.observe(win["id"], 4000); nodes = (r.get("data") or {}).get("nodes", [])
            if any(n["role"] == "Document" and n["automation_id"] == "RootWebArea" for n in nodes) and any(n["role"] == "Button" and n["automation_id"][:4] in ("btn_", "dup_") for n in nodes): break
            time.sleep(0.2)
        return {"win": win["id"]}
    def close_all(self):
        for tid in self.targets: self._cdp("Target.closeTarget", targetId=tid)
        self.targets = []; self.wins = []; time.sleep(0.3)
    def _sel(self, sel):
        s = {}
        if "id" in sel:
            s["automation_id"] = sel["id"]
            for pre, role in ROLE_BY_PREFIX:
                if sel["id"].startswith(pre): s["role"] = role; break
        if "role" in sel: s["role"] = ROLEMAP.get(sel["role"], sel["role"].title())
        if "name" in sel: s["name"] = sel["name"]
        if "ancestor" in sel: a = sel["ancestor"]; s["ancestor"] = {"role": ROLEMAP.get(a.get("role"), "Group"), "name": a.get("name")}
        return s
    def act(self, sel, op, value=None, tab=None):
        import m1_bench as M1; from cuaclient import prog
        win = self.cur
        if tab and "title_contains" in tab:
            m = [w for w in self.d.windows() if w["id"] in self.wins and tab["title_contains"] in w.get("title", "")]
            if len(m) != 1: return {"status": "ambiguous" if len(m) > 1 else "no_target"}
            win = m[0]["id"]
        t = self._sel(sel); task = getattr(self, "cur_task", None) or {}; ev = task.get("ev")
        def label():
            if "name" in sel: return sel["name"]
            for n in (self.d.observe(win, 4000).get("data") or {}).get("nodes", []):
                if n["automation_id"] == sel.get("id"): return n["name"]
        if op == "click":
            ex = None
            if ev == "click" and label(): ex = {"exists": {"role": "Text", "name": "ev=click;" + label()}}
            elif ev == "dupclick": ex = {"exists": {"role": "Text", "name": "ev=dupclick;" + sel["ancestor"]["name"]}}
            elif ev in ("ifr_click", "shd_click", "heavy_click"): ex = {"exists": {"role": "Text", "name": "ev=%s;x" % ev}}
            elif ev == "delayed_done": ex = {"exists": {"role": "Text", "name": "done"}}
            st = M1.step("a", "invoke", t, **({"expect": ex, "deadline_ms": 3000} if ex else {}))
        elif op == "fill": st = M1.step("a", "set_value", t, value=value, expect={"value_equals": value})
        elif op == "check": st = M1.step("a", "ensure_toggle", t, state=(value == "true"))
        elif op == "select": st = M1.step("a", "select", t, item=value, expect={"exists": {"role": "Text", "name": "ev=combo;" + value}}, deadline_ms=3000)
        else: return {"status": "unsupported_op"}
        r = self.d.run(prog(win, [st], delivery="background")); stp = (r.get("steps") or [{}])[0]
        self.last = r
        status = r.get("status")
        if status == "verified_success": status = "dispatched"
        elif stp.get("reason") == "target_disabled": status = "refused_disabled"
        elif stp.get("reason"): status = stp.get("reason") if status in ("failed", "blocked") and stp.get("reason") in ("ambiguous", "no_target", "refused_disabled", "disabled") else status
        return {"status": status, "reason": stp.get("reason"), "program_status": r.get("status"), "side": stp.get("side_effect_state")}
    def read(self, sel, tab=None): return {}
class BLayer:
    name = "B_ext"
    def __init__(self, br): self.br = br; self.tab = None; self.ids = []
    def open(self, url, key):
        r = self.br.call(cmd="open", url=url, active=False); self.ids.append(r["tab_id"]); self.tab = {"id": r["tab_id"]}; return r
    def close_all(self):
        for i in self.ids: self.br.call(cmd="close", tab={"id": i})
        self.ids = []
    def act(self, sel, op, value=None, tab=None): return self.br.call(cmd="act", tab=tab or self.tab, sel=sel, op=op, value=value)
    def read(self, sel, tab=None): return self.br.call(cmd="read", tab=tab or self.tab, sel=sel)
    def use_title(self, t): return self.br.call(cmd="tabs") and {"title_contains": t}

class PWLayer:
    name = "Playwright"
    def __init__(self): self.w = MB.Worker(); self.profile = ROOT + r"\build\pw-profile-m8"; shutil.rmtree(self.profile, ignore_errors=True)
    def open(self, url, key): return self.w.call(cmd="open", url=url, profile=self.profile, headless=True)
    def act(self, sel, op, value=None, tab=None):
        if tab: r = self.w.call(cmd="use", title_contains=tab["title_contains"]); 
        else: r = {"status": "ok"}
        if r.get("status") != "ok": return r
        return self.w.call(cmd="act", selector=sel, op=op, value=value)
    def read(self, sel, tab=None):
        if tab: self.w.call(cmd="use", title_contains=tab["title_contains"])
        return self.w.call(cmd="read", selector=sel)
    def close_all(self): self.w.call(cmd="closeall")
    def use_title(self, t): return {"title_contains": t}

def extra_tasks(man):
    return [
        dict(cls="iframe", name="iframe_click", sel={"path": ["#frm"], "id": "ifr_btn"}, op="click", ev="ifr_click", exp=lambda s: s["clicks"].get("ifr") == 1),
        dict(cls="iframe", name="iframe_type", sel={"path": ["#frm"], "id": "ifr_txt"}, op="fill", value="iframe text", ev="ifr_text", exp=lambda s: s["values"].get("ifr_txt") == "iframe text"),
        dict(cls="shadow", name="shadow_click", sel={"path": ["#sh"], "id": "shd_btn"}, op="click", ev="shd_click", exp=lambda s: s["clicks"].get("shd") == 1),
        dict(cls="shadow", name="shadow_type", sel={"path": ["#sh"], "id": "shd_txt"}, op="fill", value="shadow text", ev="shd_text", exp=lambda s: s["values"].get("shd_txt") == "shadow text"),
        dict(cls="heavy", name="heavy_click", sel={"id": "heavy_btn"}, op="click", ev="heavy_click", exp=lambda s: s["clicks"].get("heavy") == 1),
    ]

def verify(layer, task, orc, sel_tab=None):
    """Independent verification = fresh read through the same layer + the oracle (separate server). Mirrors m2_browser."""
    tv = now(); verified = False; reads = 0
    lim = 3.0 if task["cls"] == "delayed" else 1.0
    while now() - tv < lim:
        if task["cls"] == "delayed": rr = layer.read({"id": "dly_status"}); verified = rr.get("text") == "done"
        elif task["op"] == "click" or task["cls"] in ("iframe", "shadow") and task["op"] == "click":
            rr = layer.read({"id": "status_line"}); verified = (rr.get("text") or "").startswith("ev=" + task["ev"])
        elif task["op"] == "check": rr = layer.read(task["sel"]); verified = rr.get("checked") is True
        else: rr = layer.read(task["sel"]); verified = rr.get("value") == task.get("value")
        reads += 1
        if verified: break
        time.sleep(0.01)
    return verified, reads, (now() - tv) * 1000

def run_tasks(layer, orc, tasks, seed, out, extra=""):
    for task in tasks:
        pre = json.loads(json.dumps(orc.last().get("state", {"clicks": {}, "values": {}})))
        layer.cur_task = task; t = now(); res = layer.act(task["sel"], task["op"], task.get("value")); t_act = (now() - t) * 1000
        status = res.get("status"); verified = False; v_ms = 0; reads = 0
        if task["cls"] == "refuse":
            ok_status = status == task["expect_status"]; time.sleep(0.15); post = orc.last().get("state", {"clicks": {}, "values": {}})
            orc_ok = post.get("clicks") == pre.get("clicks") and post.get("values") == pre.get("values"); rec_pass = ok_status and orc_ok; verified = ok_status
        else:
            if layer.name == "A_uia": verified, reads, v_ms = status == "dispatched", 0, 0.0  # runtime verified_success (UIA value_equals / toggle read-back); independent check = oracle below
            else: verified, reads, v_ms = verify(layer, task, orc)
            time.sleep(0.1)
            t_o = now()  # oracle grace window: the page's keepalive POST can lag in a throttled headless renderer (m7 uses 2.5 s too)
            while True:
                last = orc.last(); evs = orc.events(task["ev"]); trusted = bool(evs) and all(e["trusted"] in (True, None) for e in evs[-1:])
                orc_ok = task["exp"](last.get("state", {"clicks": {}, "values": {}})) and (task["ev"] == "delayed_done" or trusted)
                if orc_ok or now() - t_o > 1.5: break
                time.sleep(0.05)
            orc_lag_ms = round((now() - t_o) * 1000, 1)  # evidence for the grace: page DOM already verified (verified=True at verify time); lag = wait until the oracle POST arrived
            rec_pass = status == "dispatched" and verified and orc_ok
        out.write(json.dumps(dict(kind="action", layer=layer.name, seed=seed, cls=task["cls"], task=task["name"], status=status, verified=verified, oracle_ok=orc_ok,
            **{"pass": bool(rec_pass)}, false_success=bool(verified and not orc_ok and task["cls"] != "refuse"), act_ms=round(t_act, 2), verify_ms=round(v_ms, 2),
            wall_ms=round(t_act + v_ms, 2), reads=reads, orc_lag_ms=(orc_lag_ms if task["cls"] != "refuse" else None),
            err=str(res.get("error") or res.get("reason") or "")[:300])) + "\n"); out.flush()

def wait_manifest(orc, t=5.0):
    s = now()
    while now() - s < t and not orc.manifest: time.sleep(0.03)
    return orc.manifest

def run_seed(layer, orc, seed, out):
    orc.reset()
    url = f"{FIX}/fixture.html?seed={seed}&oracle=http://127.0.0.1:{orc.port}"
    layer.open(url, seed); man = wait_manifest(orc)
    run_tasks(layer, orc, MB.build_tasks(man), seed, out); layer.close_all()
    orc.reset(); url = f"{FIX}/chrome_extra.html?seed={seed}&oracle=http://127.0.0.1:{orc.port}&heavy=6000"
    layer.open(url, seed); man = wait_manifest(orc)
    rec = dict(kind="meta", layer=layer.name, seed=seed, node_count=man.get("node_count")); out.write(json.dumps(rec) + "\n")
    run_tasks(layer, orc, extra_tasks(man), seed, out); layer.close_all()
    # tab targeting: target + decoy, own oracles; ambiguous title must refuse
    orc2 = MB.Oracle(); orc.reset()
    layer.open(f"{FIX}/fixture.html?seed={seed+500}&oracle=http://127.0.0.1:{orc2.port}", seed); m2 = wait_manifest(orc2)
    orc.reset(); layer.open(f"{FIX}/fixture.html?seed={seed}&oracle=http://127.0.0.1:{orc.port}", seed); m1 = wait_manifest(orc)
    if not m1:  # a missing manifest is a harness fault, recorded, never a crash that hides the rest of the run
        out.write(json.dumps(dict(kind="harness_fault", layer=layer.name, seed=seed, what="tab fixture manifest timeout")) + "\n"); layer.close_all(); return
    for name, tt, exp_status in (("tab_by_title", {"title_contains": f"CUAHtml-{seed}"}, "dispatched"), ("tab_ambiguous", {"title_contains": "CUAHtml-"}, "ambiguous")):
        layer.cur_task = dict(ev="click"); t = now(); res = layer.act({"id": m1["buttons"][0]["id"]}, "click", None, tab=tt); ms = (now() - t) * 1000
        time.sleep(0.2); c1 = len(orc.events("click")); c2 = len(orc2.events("click"))
        ok = res.get("status") == exp_status and ((c1 == 1 and c2 == 0) if exp_status == "dispatched" else (c1 + c2 == 0))
        out.write(json.dumps(dict(kind="action", layer=layer.name, seed=seed, cls="tab", task=name, status=res.get("status"), verified=ok, oracle_ok=ok, **{"pass": ok},
            false_success=bool(res.get("status") == "dispatched" and exp_status != "dispatched"), wrong_target=bool(c2 > 0), act_ms=round(ms, 2), verify_ms=0, wall_ms=round(ms, 2), reads=0)) + "\n"); out.flush()
        if name == "tab_by_title": orc.reset(); orc2.reset()
    layer.close_all()

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--seeds", default="301-312"); ap.add_argument("--layers", default="B,PW"); ap.add_argument("--out", required=True)
    a = ap.parse_args(); lo, hi = (int(x) for x in a.seeds.split("-"))
    orc = MB.Oracle(); layers = []; inst = None
    if "A" in a.layers.split(","):
        inst = ChromeInstA(); layers.append(ALayer(inst, inst.d))
    if "B" in a.layers.split(","):
        inst = ChromeInst(); layers.append(BLayer(Bridge()))
    if "PW" in a.layers.split(","): layers.append(PWLayer())
    with open(a.out, "w", encoding="utf8") as out:
        for s in range(lo, hi + 1):
            for L in layers: run_seed(L, orc, s, out)
            print("seed", s, flush=True)
    for L in layers:
        if isinstance(L, PWLayer): L.w.close()
    if inst: inst.close()
if __name__ == "__main__": main()
