"""M2 browser benchmark: Playwright worker (bundled Chromium, isolated profile) vs HTML fixture with an
independent oracle (page handlers POST to a separate local server; the harness checks isTrusted + state).
Usage: python bench/m2_browser.py --seeds 201-212 --out reports/raw/m2_browser.jsonl"""
import argparse, json, os, subprocess, sys, threading, time, http.server, socketserver, shutil
import os as _o, sys as _s; _s.path.insert(0, _o.path.dirname(_o.path.abspath(__file__))); import fgguard
ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__)))
now = time.perf_counter

class Oracle:
    def __init__(self):
        self.posts = []; self.manifest = None; self.lock = threading.Lock()
        outer = self
        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a): pass
            def do_OPTIONS(self):
                self.send_response(204); self._cors(); self.end_headers()
            def _cors(self):
                self.send_header("Access-Control-Allow-Origin", "*"); self.send_header("Access-Control-Allow-Headers", "*")
            def do_POST(self):
                body = self.rfile.read(int(self.headers.get("Content-Length", 0))).decode("utf8")
                with outer.lock:
                    if self.path == "/manifest": outer.manifest = json.loads(body)
                    else: outer.posts.append(json.loads(body))
                self.send_response(204); self._cors(); self.end_headers()
        self.srv = socketserver.ThreadingTCPServer(("127.0.0.1", 0), H); self.srv.daemon_threads = True
        self.port = self.srv.server_address[1]
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()
    def reset(self):
        with self.lock: self.posts = []; self.manifest = None
    def last(self):
        with self.lock: return dict(self.posts[-1]) if self.posts else {}
    def events(self, ev):
        with self.lock: return [p for p in self.posts if p["event"] == ev]

class Worker:
    def __init__(self):
        env = dict(os.environ, PLAYWRIGHT_BROWSERS_PATH=ROOT + r"\build\pw-browsers")
        self.p = subprocess.Popen(["node", "worker.js"], cwd=ROOT + r"\browser-worker", stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env, text=True, encoding="utf8")
        self.n = 0
    def call(self, **m):
        self.n += 1; m["id"] = self.n
        self.p.stdin.write(json.dumps(m) + "\n"); self.p.stdin.flush()
        return json.loads(self.p.stdout.readline())
    def close(self):
        try: self.call(cmd="close")
        except Exception: pass

def build_tasks(man):
    T = []
    b = man["buttons"]; tb = man["textbox"]; cks = man["checkboxes"]; cmb = man["combo"]; sl = man["slider"]
    for i in (0, 3):
        T.append(dict(cls="click", name=f"btn_id_{i}", sel={"id": b[i]["id"]}, op="click", exp=lambda s, i=i: s["clicks"].get(b[i]["id"], 0) == 1, ev="click"))
    T.append(dict(cls="click", name="btn_role_name", sel={"role": "button", "name": b[5]["label"]}, op="click", exp=lambda s: s["clicks"].get(b[5]["id"], 0) == 1, ev="click"))
    T.append(dict(cls="fill", name="text", sel={"id": tb["id"]}, op="fill", value="Hello Wörld 42", exp=lambda s: s["values"].get("text") == "Hello Wörld 42", ev="text"))
    T.append(dict(cls="fill", name="text_cyr", sel={"role": "textbox", "name": tb["label"]}, op="fill", value="Привіт світе", exp=lambda s: s["values"].get("text") == "Привіт світе", ev="text"))
    T.append(dict(cls="check", name="check", sel={"id": cks[1]["id"]}, op="check", value="true", exp=lambda s: s["values"].get("check:" + cks[1]["id"]) == "true", ev="check"))
    T.append(dict(cls="select", name="combo", sel={"id": cmb["id"]}, op="select", value=cmb["items"][3], exp=lambda s: s["values"].get("combo") == cmb["items"][3], ev="combo"))
    T.append(dict(cls="fill", name="slider", sel={"id": sl["id"]}, op="fill", value="57", exp=lambda s: s["values"].get("slider") == "57", ev="slider"))
    g = man["groups"]
    T.append(dict(cls="click", name="dup_by_ancestor", sel={"role": "button", "name": man["dup_label"], "ancestor": {"role": "group", "name": g[1]["group"]}}, op="click", exp=lambda s: s["clicks"].get("dup@" + g[1]["group"], 0) == 1, ev="dupclick"))
    T.append(dict(cls="refuse", name="dup_name_only_ambiguous", sel={"role": "button", "name": man["dup_label"]}, op="click", expect_status="ambiguous", exp=lambda s: not any(k.startswith("dup@") for k in s["clicks"]), ev=None))
    T.append(dict(cls="refuse", name="disabled", sel={"role": "button", "name": man["disabled_label"]}, op="click", expect_status="refused_disabled", exp=lambda s: "DISABLED" not in s["clicks"], ev=None))
    T.append(dict(cls="refuse", name="no_target", sel={"id": "does_not_exist"}, op="click", expect_status="no_target", exp=lambda s: True, ev=None))
    T.append(dict(cls="delayed", name="delayed", sel={"id": man["delayed"]["id"]}, op="click", exp=lambda s: s["values"].get("delayed") == "done", ev="delayed_done"))
    return T

def run_seed(w, orc, seed, out, profile):
    orc.reset()
    url = "file:///" + (ROOT + r"\fixtures\html\fixture.html").replace("\\", "/") + f"?seed={seed}&oracle=http://127.0.0.1:{orc.port}"
    r = w.call(cmd="open", url=url, profile=profile, headless=True)
    for _ in range(100):
        if orc.manifest: break
        time.sleep(0.05)
    man = orc.manifest
    ver = r.get("version")
    for task in build_tasks(man):
        pre = orc.last().get("state", {"clicks": {}, "values": {}}); pre = json.loads(json.dumps(pre))
        t = now(); res = w.call(cmd="act", selector=task["sel"], op=task["op"], value=task.get("value")); t_act = (now() - t) * 1000
        status = res.get("status"); verified = False; v_ms = 0; reads = 0
        if task["cls"] == "refuse":
            ok_status = status == task["expect_status"]
            time.sleep(0.15)
            post = orc.last().get("state", {"clicks": {}, "values": {}})
            orc_ok = post.get("clicks") == pre.get("clicks") and post.get("values") == pre.get("values")
            rec_pass = ok_status and orc_ok; verified = ok_status
        else:
            # independent verification: fresh read of the target (poll), then compare to the oracle
            rd_sel = task["sel"]
            tv = now()
            exp_val = task.get("value")
            while now() - tv < (3.0 if task["cls"] == "delayed" else 1.0):
                if task["cls"] == "delayed":
                    rr = w.call(cmd="read", selector={"id": "dly_status"}); verified = rr.get("text") == "done"
                elif task["op"] == "click":
                    # button has no readable state: verify via the page's own status line
                    rr = w.call(cmd="read", selector={"id": "status_line"}); verified = rr.get("text", "").startswith("ev=" + task["ev"])
                elif task["op"] == "check":
                    rr = w.call(cmd="read", selector=rd_sel); verified = rr.get("checked") is True
                else:
                    rr = w.call(cmd="read", selector=rd_sel); verified = rr.get("value") == exp_val
                reads += 1
                if verified: break
                time.sleep(0.01)
            v_ms = (now() - tv) * 1000
            time.sleep(0.1)
            last = orc.last(); evs = orc.events(task["ev"]); trusted = bool(evs) and all(e["trusted"] in (True, None) for e in evs[-1:])
            orc_ok = task["exp"](last.get("state", {"clicks": {}, "values": {}})) and (task["ev"] == "delayed_done" or trusted)
            rec_pass = status == "dispatched" and verified and orc_ok
        rec = dict(kind="action", seed=seed, cls=task["cls"], task=task["name"], status=status, verified=verified, oracle_ok=orc_ok,
                   **{"pass": bool(rec_pass)}, false_success=bool(verified and not orc_ok and task["cls"] != "refuse"),
                   act_ms=round(t_act, 2), verify_ms=round(v_ms, 2), wall_ms=round(t_act + v_ms, 2), reads=reads, browser=ver)
        out.write(json.dumps(rec) + "\n"); out.flush()
    return ver

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--seeds", default="201-212"); ap.add_argument("--out", required=True)
    a = ap.parse_args()
    lo, hi = (int(x) for x in a.seeds.split("-")) if "-" in a.seeds else (int(a.seeds), int(a.seeds))
    profile = ROOT + r"\build\pw-profile"; shutil.rmtree(profile, ignore_errors=True)
    orc = Oracle(); w = Worker()
    with open(a.out, "w", encoding="utf8") as out:
        for s in range(lo, hi + 1):
            run_seed(w, orc, s, out, profile); print(f"seed {s} done", flush=True)
    w.close()

if __name__ == "__main__": main()
