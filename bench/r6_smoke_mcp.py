"""R6 smoke test of the PACKAGED cua-mcp (dist\\bin) over stdio. No GUI, no window is touched:
initialize -> serverInfo version, tools/list (9, no admin tools), cua_doctor (health), cua_skill list,
protocol validation (unknown tool, malformed program, unknown op, wrong arg types must be refused, never success).
Usage: python r6_smoke_mcp.py <dist\\bin\\cua-mcp.exe> <pipe-name> <expected-version> <out.json>
The daemon for <pipe-name> must already be running (the script sets CUA_NO_AUTOSTART)."""
import json, os, queue, subprocess, sys, threading, time

exe, pipe, want_ver, out_path = sys.argv[1:5]
env = dict(os.environ, CUA_PIPE=pipe, CUA_NO_AUTOSTART="1")
env["CUA_SKILLS"] = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(exe))), "skills")
p = subprocess.Popen([exe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env, bufsize=0)
q = queue.Queue()
threading.Thread(target=lambda: [q.put(json.loads(l)) for l in iter(p.stdout.readline, b"") if l.strip()], daemon=True).start()
nid = [0]

def send(o):
    p.stdin.write((json.dumps(o) + "\n").encode()); p.stdin.flush()

def req(method, params=None, timeout=30):
    nid[0] += 1; i = nid[0]
    send({"jsonrpc": "2.0", "id": i, "method": method, "params": params or {}})
    end = time.time() + timeout
    while time.time() < end:
        try: m = q.get(timeout=0.5)
        except queue.Empty: continue
        if m.get("id") == i: return m
    raise TimeoutError(method)

res = []
def check(name, ok, detail=""):
    res.append({"check": name, "pass": bool(ok), "detail": str(detail)[:300]})

def refused(m):
    """protocol error, or tool result flagged isError, or a non-success status in the text"""
    if "error" in m: return True
    r = m.get("result", {})
    if r.get("isError"): return True
    txt = json.dumps(r.get("content", ""))
    return any(s in txt for s in ("invalid_program", "invalid", "refused", "error")) and "verified_success" not in txt

try:
    r = req("initialize", {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "r6-smoke", "version": "0"}})["result"]
    send({"jsonrpc": "2.0", "method": "notifications/initialized"})
    si = r.get("serverInfo", {})
    check("serverInfo.name == cua", si.get("name") == "cua", si)
    check("serverInfo.version == " + want_ver, si.get("version") == want_ver, si)
    tools = req("tools/list")["result"]["tools"]
    names = [t["name"] for t in tools]
    want_tools = {"cua_doctor", "cua_windows", "cua_observe", "cua_resolve", "cua_view", "cua_run", "cua_verify", "cua_status", "cua_stop", "cua_skill"}
    check("tools/list = exactly the 10 public tools", sorted(names) == sorted(want_tools), names)
    check("no allow/revoke/shutdown tool exposed", not any(k in n for n in names for k in ("allow", "revoke", "shutdown")), names)
    d = req("tools/call", {"name": "cua_doctor", "arguments": {}}, 60)
    dt = json.dumps(d.get("result", d))
    check("cua_doctor answers (health, no isError)", "result" in d and not d["result"].get("isError"), dt[:300])
    s = req("tools/call", {"name": "cua_skill", "arguments": {"action": "list"}})
    check("cua_skill list answers", "result" in s and not s["result"].get("isError"), json.dumps(s)[:200])
    napps = -1
    try:
        for c in s["result"]["content"]:
            if c.get("type") == "text":
                napps = len(json.loads(c["text"]).get("apps", []))
                break
    except Exception as e:
        napps = -1
    check("cua_skill list returns >= 4 app skills (1.0.0-1.0.2 shipped a wrong folder layout: apps was [])", napps >= 4, "apps=%s" % napps)
    check("unknown tool refused", refused(req("tools/call", {"name": "cua_shutdown", "arguments": {}})))
    check("cua_run with no steps refused", refused(req("tools/call", {"name": "cua_run", "arguments": {"window_title": "x", "steps": []}})), "")
    check("cua_run with unknown op refused", refused(req("tools/call", {"name": "cua_run", "arguments": {"window_title": "cua-smoke-no-such-window", "steps": [{"op": "format_disk", "target": {"name": "x"}}]}})))
    check("cua_run with wrong arg type refused", refused(req("tools/call", {"name": "cua_run", "arguments": {"window_title": 5, "steps": "nope"}})))
    nw = req("tools/call", {"name": "cua_run", "arguments": {"window_title": "cua-smoke-no-such-window-" + str(os.getpid()), "steps": [{"op": "invoke", "target": {"name": "x"}}]}})
    check("cua_run on a non-allowed/nonexistent window never reports success", "verified_success" not in json.dumps(nw), json.dumps(nw)[:300])
except Exception as e:
    check("exception", False, repr(e))
finally:
    try: p.stdin.close()
    except Exception: pass
    try: p.wait(5)
    except Exception: p.kill()

ok = all(c["pass"] for c in res)
json.dump({"exe": exe, "pipe": pipe, "all_pass": ok, "checks": res}, open(out_path, "w", encoding="utf8"), indent=1)
for c in res: print(("PASS " if c["pass"] else "FAIL ") + c["check"] + ("" if c["pass"] else "  <- " + c["detail"]))
sys.exit(0 if ok else 1)
