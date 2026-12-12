"""PUSHKA R5 local replay: calls and reply bytes per scenario, BEFORE vs AFTER, through the real MCP front end.
No LLM, no set C/D, no R25. BEFORE = the typical call sequence of the opening ritual (skill list, windows, raw observe,
run with post:"off", separate verify/resolve/observe between programs) using the old-format switches (raw:true, post:"off").
AFTER = one orientation call + one program with expect + post-state. It is a SCRIPTED PROXY of model behaviour, not a model run.
usage: python bench/r5_calls.py [--out reports/raw/r5_calls.json]   (waits for user idle >= 120 s; launches fixtures/Notepad
no-activate, kills only what it started)"""
import sys, os, json, time, subprocess
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
from r3_lib import *          # Daemon, launch, find_win, wid, wait_idle, fgguard, ROOT, APPS
from mcpclient import MCP

MCP_EXE = ROOT + r"\target\release\cua-mcp.exe"
FIXTURE = ROOT + r"\build\Fixture.exe"


class Counter:
    def __init__(self, m):
        self.m = m; self.calls = []

    def call(self, name, args):
        t = time.perf_counter()
        r = self.m.call(name, args, timeout=60)
        ms = (time.perf_counter() - t) * 1000
        res = r.get("result", {})
        content = res.get("content", [])
        text = "".join(c.get("text", "") for c in content if c.get("type") == "text")
        imgs = sum(1 for c in content if c.get("type") == "image")
        self.calls.append(dict(tool=name, bytes=len(text.encode("utf-8")), images=imgs, ms=round(ms)))
        try:
            return json.loads(text)
        except Exception:
            return {"_text": text}

    def summary(self):
        return dict(calls=len(self.calls), bytes=sum(c["bytes"] for c in self.calls), ms=sum(c["ms"] for c in self.calls),
                    per_call=[(c["tool"], c["bytes"]) for c in self.calls])


def mcp_for(pipe):
    env = dict(os.environ, CUA_PIPE=pipe, CUA_NO_AUTOSTART="1")
    m = MCP([MCP_EXE], env=env); m.init(); return m


def pick(nodes, role=None, aid_prefix=None, name=None):
    for n in nodes:
        if role and n["role"] != role: continue
        if aid_prefix and not n["automation_id"].startswith(aid_prefix): continue
        if name and name.lower() not in n["name"].lower(): continue
        return n
    return None


def scen_notepad(d, pipe, W, title, out):
    text = "r5 replay %d" % os.getpid()
    m = mcp_for(pipe); c = Counter(m)
    raw = c.call("cua_observe", {"window": W, "raw": True}); nodes = raw["data"]["nodes"]
    doc = pick(nodes, role="Document") or pick(nodes, role="Edit")
    step = {"op": "set_value", "target": {"role": doc["role"], "automation_id": doc["automation_id"]}, "value": text}
    # BEFORE (ritual): skill list, windows, raw observe, run (no expect, no post), separate verify
    c = Counter(m)
    c.call("cua_skill", {"action": "list", "window_title": title[:6]})
    c.call("cua_windows", {})
    c.call("cua_observe", {"window": W, "raw": True})
    c.call("cua_run", {"target_window": W, "post": "off", "steps": [dict(step)]})
    c.call("cua_verify", {"window": W, "selector": step["target"], "predicate": {"value_equals": text}})
    before = c.summary()
    # AFTER: one orientation call, one program with expect
    c = Counter(m)
    o = c.call("cua_observe", {"window": W})
    s2 = dict(step, expect={"value_equals": text + "!"}, value=text + "!")
    r = c.call("cua_run", {"target_window": W, "steps": [s2]})
    after = c.summary()
    out["notepad_set_and_confirm"] = dict(before=before, after=after, after_ok=r.get("status") == "verified_success",
                                          orient_keys=sorted(o.keys()), orient_has_skills="skills" in o, verified=r.get("verified"))
    m.close()


def scen_form(d, pipe, W, out):
    print("W", W)
    m = mcp_for(pipe)
    raw = d.observe(W, 400)["data"]["nodes"]
    tb = pick(raw, role="Edit"); cb = pick(raw, role="CheckBox"); cm = pick(raw, role="ComboBox")
    st = [{"op": "set_value", "target": {"automation_id": tb["automation_id"]}, "value": "hello r5"},
          {"op": "ensure_toggle", "target": {"automation_id": cb["automation_id"]}, "state": True}]
    sels = [{"automation_id": tb["automation_id"]}, {"automation_id": cb["automation_id"]}, {"role": "Text"}]
    c = Counter(m)   # BEFORE
    c.call("cua_skill", {"action": "list"}); c.call("cua_windows", {})
    c.call("cua_observe", {"window": W, "raw": True})
    c.call("cua_run", {"target_window": W, "post": "off", "steps": [dict(s) for s in st]})
    for s in sels: c.call("cua_resolve", {"window": W, "selector": s})      # read several values: one call each
    before = c.summary()
    c = Counter(m)   # AFTER
    c.call("cua_observe", {"window": W})
    ex = [dict(st[0], expect={"value_equals": "hello r5 2"}, value="hello r5 2"), dict(st[1], state=False, expect={"toggled_on": False})]
    r = c.call("cua_run", {"target_window": W, "steps": ex})
    rb = c.call("cua_resolve", {"window": W, "selectors": sels})              # batch read, only if still needed
    after = c.summary()
    out["form_fill_and_read_3_values"] = dict(before=before, after=after, after_ok=r.get("status") == "verified_success",
                                              post_chars=len(json.dumps(r.get("post", {}))), changes_chars=len(json.dumps(r.get("changes", {}))),
                                              batch_results=len(rb.get("data", {}).get("results", [])))
    m.close()


def scen_dialog(d, pipe, W, out):
    m = mcp_for(pipe)
    raw = d.observe(W, 400)["data"]["nodes"]
    mb = pick(raw, aid_prefix="modal_btn")
    open_step = {"op": "invoke", "target": {"automation_id": "modal_btn"}}
    c = Counter(m)   # BEFORE: run -> windows -> observe dialog -> run
    c.call("cua_windows", {}); c.call("cua_observe", {"window": W, "raw": True})
    r = c.call("cua_run", {"target_window": W, "post": "off", "steps": [dict(open_step)]})
    wo = (r.get("changes") or {}).get("windows_opened") or []
    c.call("cua_windows", {})
    dw = wo[0]["id"] if wo else None
    if dw: c.call("cua_observe", {"window": dw, "raw": True})
    c.call("cua_run", {"target_window": W, "post": "off", "steps": [{"op": "invoke", "target": {"automation_id": "modal_ok"}, "window": {"title": wo[0]["title"] if wo else ""}}]})
    before = c.summary()
    c = Counter(m)   # AFTER: observe once, run; post carries the dialog and its controls -> next program directly
    c.call("cua_observe", {"window": W})
    r = c.call("cua_run", {"target_window": W, "steps": [dict(open_step)]})
    dlg = (r.get("post") or {}).get("dialogs") or []
    title = (dlg[0]["title"] if dlg else "")
    r2 = c.call("cua_run", {"target_window": W, "steps": [{"op": "invoke", "target": {"automation_id": "modal_ok"}, "window": {"title": title}}]})
    after = c.summary()
    out["modal_dialog_open_and_confirm"] = dict(before=before, after=after, post_had_dialog=bool(dlg), dialog_controls=dlg[0]["controls"] if dlg else None,
                                                second_run=r2.get("status"))
    m.close()


def main():
    outp = sys.argv[sys.argv.index("--out") + 1] if "--out" in sys.argv else ROOT + r"\reports\raw\r5_calls.json"
    wait_idle()
    d = Daemon("r5c%d" % os.getpid(), fault=False); pids = []; out = {}
    try:
        npid = launch(APPS["notepad"]); pids.append(npid); time.sleep(3.0); d.allow(npid)
        nw = find_win(d, npid); scen_notepad(d, d.pipe, wid(nw), nw["title"], out)
        fdir = ROOT + r"\build\runs\r5_%d" % os.getpid(); os.makedirs(fdir, exist_ok=True)
        fpid = launch('"%s" --seed 7 --dir "%s"' % (FIXTURE, fdir)); pids.append(fpid); time.sleep(3.0); d.allow(fpid)
        fw = find_win(d, fpid)
        scen_form(d, d.pipe, wid(fw), out)
        scen_dialog(d, d.pipe, wid(fw), out)
        out["_fg"] = dict(steals=sum(1 for e in fgguard.EV if e.get("steal")))
    finally:
        for p in pids: subprocess.run(["taskkill", "/PID", str(p), "/T", "/F"], capture_output=True)
        d.close()
    for k, v in out.items():
        if k.startswith("_"): continue
        b, a = v["before"], v["after"]
        print("%-34s calls %d -> %d   bytes %d -> %d   ms %d -> %d" % (k, b["calls"], a["calls"], b["bytes"], a["bytes"], b["ms"], a["ms"]))
    json.dump(out, open(outp, "w", encoding="utf-8"), indent=1, ensure_ascii=False)
    print("fg steals:", out["_fg"]["steals"], "->", outp)


main()
