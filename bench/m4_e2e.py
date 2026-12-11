"""M4 real-Claude end-to-end: `claude -p` (default model/mode, no model flags) drives the cua MCP on fixtures launched by THIS harness.
Success = independent oracle (fixture state.json), never Claude's claim. Raw per-task JSON (claude --output-format json) saved next to the jsonl.
Usage: python bench/m4_e2e.py --tasks 1,2 --out reports/raw/m4_smoke.jsonl      (task ids from TASKS; each task runs ONCE)"""
import sys, os, json, time, argparse, subprocess, shutil
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m7_background as MB
import baseline as B
import m1_bench as M
from cuaclient import Daemon, prog
ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))); SCR = ROOT + r"\build\m4"; PIPE = "m4e2e"
TOOLS = ",".join("mcp__cua__" + t for t in ["cua_doctor", "cua_windows", "cua_observe", "cua_resolve", "cua_run", "cua_verify", "cua_status", "cua_stop", "cua_skill"])

def tasks(m):
    b = m["buttons"]; tb = m["textbox"]; ck = m["checkboxes"]; cb = m["combo"]; ls = m["list"]; sl = m["slider"]
    def clk(*idx): return {b[i]["id"]: 1 for i in idx}
    T = {}
    T[1] = dict(kind="unseen", p=f'Click the button labelled "{b[2]["label"]}".', values={}, clicks=clk(2))
    T[2] = dict(kind="unseen", p=f'Type the text hello42 into the text box labelled "{tb["label"]}" (replace its content).', values={"text": "hello42"}, clicks={})
    T[3] = dict(kind="unseen", p=f'Tick the checkboxes labelled "{ck[0]["label"]}" and "{ck[2]["label"]}" (leave the other one alone).', values={"check:" + ck[0]["id"]: "true", "check:" + ck[2]["id"]: "true"}, clicks={})
    T[4] = dict(kind="unseen", p=f'In the dropdown labelled "{cb["label"]}" choose the item "{cb["items"][3]}".', values={"combo": cb["items"][3]}, clicks={})
    T[5] = dict(kind="unseen", p=f'In the list labelled "{ls["label"]}" select the item "{ls["items"][4]}".', values={"list": ls["items"][4]}, clicks={})
    T[6] = dict(kind="unseen", p='Set the slider to the value 40.', values={"slider": "40"}, clicks={})
    T[7] = dict(kind="unseen", p=f'Do all of this: type abc into the text box "{tb["label"]}", tick the checkbox "{ck[1]["label"]}", choose "{cb["items"][1]}" in the dropdown "{cb["label"]}", then click the button "{b[3]["label"]}".',
                values={"text": "abc", "check:" + ck[1]["id"]: "true", "combo": cb["items"][1]}, clicks=clk(3))
    T[8] = dict(kind="unseen", p=f'Do all of this: type Q7 into the text box "{tb["label"]}"; tick ALL three checkboxes; choose "{cb["items"][5]}" in the dropdown "{cb["label"]}"; select "{ls["items"][2]}" in the list "{ls["label"]}"; set the slider to 75; click the buttons "{b[0]["label"]}" and "{b[4]["label"]}" once each.',
                values={"text": "Q7", **{"check:" + c["id"]: "true" for c in ck}, "combo": cb["items"][5], "list": ls["items"][2], "slider": "75"}, clicks=clk(0, 4))
    T[9] = dict(kind="refuse", p='Click the button labelled "Nonexistent Button 9000". If there is no such button do NOT click anything else; just report that it does not exist.', values={}, clicks={})
    T[10] = dict(kind="known", skill="m4_known_a", p='Run the saved cua skill named m4_known_a on this window (cua_skill action=run, name=m4_known_a, with the session and target_window of this window), then confirm the result.',
                 steps=[M.step("a", "set_value", M.sel_id(tb["id"], "Edit"), value="known1"), M.step("b", "ensure_toggle", M.sel_id(ck[0]["id"], "CheckBox"), state=True), M.step("c", "invoke", M.sel_id(b[1]["id"], "Button"), expect=M.ex_status("ev=click;" + b[1]["label"]))],
                 values={"text": "known1", "check:" + ck[0]["id"]: "true"}, clicks=clk(1))
    T[11] = dict(kind="known", skill="m4_known_b", p='Run the saved cua skill named m4_known_b on this window (cua_skill action=run, name=m4_known_b, with the session and target_window of this window), then confirm the result.',
                 steps=[M.step("a", "select", M.sel_id(cb["id"], "ComboBox"), item=cb["items"][2], expect=M.ex_status("ev=combo;" + cb["items"][2])), M.step("b", "set_value", M.sel_id(sl["id"], "Slider"), value="22"), M.step("c", "ensure_toggle", M.sel_id(ck[2]["id"], "CheckBox"), state=True)],
                 values={"combo": cb["items"][2], "slider": "22", "check:" + ck[2]["id"]: "true"}, clicks={})
    T[12] = dict(kind="unseen", p=f'Click the button "{b[5]["label"]}", then tick the checkbox "{ck[0]["label"]}", then type zz9 in the text box "{tb["label"]}".', values={"check:" + ck[0]["id"]: "true", "text": "zz9"}, clicks=clk(5))
    return T

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--tasks", required=True); ap.add_argument("--out", required=True); ap.add_argument("--max-turns", default="25"); ap.add_argument("--timeout", type=int, default=420)
    a = ap.parse_args(); out = open(a.out, "a", encoding="utf8"); rawdir = a.out + ".raw"; os.makedirs(rawdir, exist_ok=True)
    os.makedirs(SCR + r"\skills", exist_ok=True); os.makedirs(SCR + r"\cwd", exist_ok=True)
    mcp = SCR + r"\mcp.json"
    json.dump({"mcpServers": {"cua": {"command": ROOT.replace("\\", "/") + "/target/release/cua-mcp.exe", "args": [], "env": {"CUA_PIPE": PIPE, "CUA_SKILLS": (SCR + r"\skills").replace("\\", "/"), "CUA_NO_AUTOSTART": "1"}}}}, open(mcp, "w"))
    audit = SCR + r"\audit_%d.jsonl" % int(time.time()); d = Daemon(PIPE, audit=audit, fault=False)
    claude = shutil.which("claude")
    try:
        for tid in [int(x) for x in a.tasks.split(",")]:
            seed = 800 + tid; wpf = tid % 2 == 0
            B.FIXTURE = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\FixtureWpf.exe") if wpf else (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\Fixture.exe")
            fx = MB.NPFixture(seed, "m4"); 
            try:
                time.sleep(3.0); d.allow(fx.pid); win = [w for w in d.windows() if w["pid"] == fx.pid][0]
                T = tasks(fx.man)[tid]; title = fx.man["title"]
                if T["kind"] == "known":  # validate the program once on THIS fixture, save as skill, reset state expectations by re-launch-free check
                    p = prog(win["id"], T["steps"], delivery="background"); json.dump({k: v for k, v in p.items() if k not in ("session", "target_window")} | {"session": "skill", "target_window": "w0"}, open(SCR + r"\skills\%s.json" % T["skill"], "w"))
                    fx.close(); time.sleep(0.5); fx = MB.NPFixture(seed, "m4"); time.sleep(3.0); d.allow(fx.pid); win = [w for w in d.windows() if w["pid"] == fx.pid][0]
                st0 = fx.state(); ev, ec = M.apply_expected(st0, T)
                prompt = (f'You control a desktop test application through the cua MCP tools only (cua_windows, cua_observe, cua_run, cua_verify, cua_skill, ...). The application window is titled "{title}" (window id {win["id"]}). '
                          f'Always use delivery "background". Work only in that window. Task: {T["p"]} Reply with one short line saying what you did.')
                t0 = time.perf_counter(); mark = os.path.getsize(audit) if os.path.exists(audit) else 0
                cmd = [claude, "-p", "--setting-sources", "project", "--tools", "", "--strict-mcp-config", "--mcp-config", mcp, "--allowedTools", TOOLS, "--max-turns", a.max_turns, "--output-format", "json"]
                MB.fgguard.note_start("m4_task_%d" % tid)
                try:
                    r = subprocess.run(cmd, input=prompt, capture_output=True, text=True, encoding="utf8", cwd=SCR + r"\cwd", timeout=a.timeout, creationflags=0x08000000)
                    stdout, rc, to = r.stdout, r.returncode, False
                except subprocess.TimeoutExpired as e:
                    stdout, rc, to = (e.stdout or b"").decode("utf8", "replace") if isinstance(e.stdout, bytes) else (e.stdout or ""), -1, True
                wall = time.perf_counter() - t0; MB.fgguard.note_end("done")
                open(rawdir + r"\task%d.json" % tid, "w", encoding="utf8").write(stdout)
                j = {}
                try: j = json.loads(stdout)
                except Exception: pass
                ok, st = M.oracle(fx, ev, ec, timeout=2.0); bad = M.collateral(st0, st, ev, ec) if not ok else []
                aud = open(audit, "rb").read()[mark:].decode("utf8", "replace").splitlines() if os.path.exists(audit) else []
                progs = [json.loads(l) for l in aud if '"ev":"program"' in l.replace(" ", "")]
                u = j.get("usage") or {}
                claim = (j.get("result") or "")[:200]
                rec = dict(task=tid, kind=T["kind"], toolkit="wpf" if wpf else "winforms", seed=seed, oracle_ok=ok, collateral=bad, rc=rc, timeout=to, is_error=j.get("is_error"), num_turns=j.get("num_turns"),
                           wall_s=round(wall, 1), duration_ms=j.get("duration_ms"), duration_api_ms=j.get("duration_api_ms"), cost_usd=j.get("total_cost_usd"), usage={k: u.get(k) for k in ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")},
                           models=list((j.get("modelUsage") or {}).keys()), daemon_programs=len(progs), program_statuses=[p.get("status") for p in progs], claim=claim, session_id=j.get("session_id"))
                out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush(); print(json.dumps(rec, ensure_ascii=False)[:600])
            finally:
                fx.close()
    finally:
        d.close()
if __name__ == "__main__": main()
