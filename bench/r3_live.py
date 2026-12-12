"""PUSHKA R3 live: run app skills through cua-skill (same renderer as MCP cua_skill), measure verified rate / steals / latency.
usage: python bench/r3_live.py <app> [reps]   (waits for idle>=120 s; one app per invocation; kills only what it started)"""
import sys; sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
from r3_lib import *
SK = ROOT + r"\target\release\cua-skill.exe"
B = ROOT + r"\build\r3"
def skill(pipe, app, action, params, title):
    t = time.perf_counter()
    p = subprocess.run([SK, "run", "--app", app, "--action", action, "--params", json.dumps(params), "--window-title", title, "--pipe", pipe, "--dir", ROOT + r"\skills"], capture_output=True, text=True, encoding="utf-8")
    ms = (time.perf_counter() - t) * 1000
    try: r = json.loads(p.stdout)
    except Exception: r = {"status": "error", "reason": (p.stderr or p.stdout)[:200]}
    return r, ms
def fgsteps(r): return sum(1 for s in r.get("steps", []) if s.get("foreground"))
def read_doc(d, W):
    r = d.observe(W, 300); 
    for x in r.get("data", {}).get("nodes", []):
        if x["role"] in ("Document", "Edit") and x.get("value") is not None and x["automation_id"] in ("59648", "15", ""): return x["value"]
    return None
CASES = {}
def case(app):
    def deco(f): CASES[app] = f; return f
    return deco
@case("wordpad")
def wordpad(d, W, title, reps, out):
    pipe = d.pipe.split("\\")[-1]
    for i in range(reps):
        for action, params, check in [
            ("set_text", {"text": "alpha beta gamma beta delta %d" % i}, None),
            ("format_text", {"text": "beta", "nth": 2, "bold": True, "color": "FF0000", "font_size": 16}, None),
            ("format_text", {"text": "alpha", "italic": True, "underline": True, "font_name": "Arial"}, None),
            ("save_new", {"path": B.replace("\\", "/") + "/wp_%d_%d.rtf" % (os.getpid(), i)}, "file")]:
            n0 = len(fgguard.EV)
            r, ms = skill(pipe, "wordpad", action, params, title)
            st = sum(1 for e in fgguard.EV[n0:] if e["steal"])
            ok = r.get("status") == "verified_success"
            extra = os.path.exists(params["path"].replace("/", "\\")) if check == "file" else None
            out.append(dict(action=action, ok=ok, status=r.get("status"), reason=r.get("reason"), fg_steps=fgsteps(r), steals=st, ms=round(ms), steps=len(r.get("steps", [])), file=extra, fg=[(x.get("id"), x.get("fg_cause"), x.get("backend")) for x in r.get("steps", []) if x.get("foreground")]))
            if check == "file":  # next iteration needs an unsaved doc again: new doc is not possible without menu; stop after first save
                return
@case("win32calc")
def calc(d, W, title, reps, out):
    pipe = d.pipe.split("\\")[-1]
    for ex, dsp in [("12+7*3","57"),("100/8","12,5"),("9*9-1","80"),("2.5*4","10")]*reps:
        n0 = len(fgguard.EV)
        r, ms = skill(pipe, "calculator", "compute", {"expression": ex, "expect_display": dsp}, "Калькулятор")
        out.append(dict(action="compute "+ex, ok=r.get("status")=="verified_success", status=r.get("status"), reason=r.get("reason"), fg_steps=fgsteps(r), steals=sum(1 for e in fgguard.EV[n0:] if e["steal"]), ms=round(ms), steps=len(r.get("steps", []))))
@case("notepad")
def notepad(d, W, title, reps, out):
    pipe = d.pipe.split("\\")[-1]
    tgt = B.replace("\\", "/") + "/np_%d.txt" % os.getpid()
    for action, params in [("set_text", {"text": "line one\nline two %d" % os.getpid()}), ("save_as", {"path": tgt}), ("save_as", {"path": tgt})]:
        n0 = len(fgguard.EV)
        r, ms = skill(pipe, "notepad", action, params, "Блокнот")
        out.append(dict(action=action, ok=r.get("status")=="verified_success", status=r.get("status"), reason=r.get("reason"), fg_steps=fgsteps(r), steals=sum(1 for e in fgguard.EV[n0:] if e["steal"]), ms=round(ms), steps=len(r.get("steps", [])), file=os.path.exists(tgt.replace("/", "\\"))))
@case("paint")
def paint(d, W, title, reps, out):
    pipe = d.pipe.split("\\")[-1]
    for action, params in [("select_tool", {"tool": "Карандаш"}), ("select_tool", {"tool": "Ластик"}), ("undo", {})]:
        n0 = len(fgguard.EV)
        r, ms = skill(pipe, "paint", action, params, "Paint")
        out.append(dict(action=action, ok=r.get("status")=="verified_success", status=r.get("status"), reason=r.get("reason"), fg_steps=fgsteps(r), steals=sum(1 for e in fgguard.EV[n0:] if e["steal"]), ms=round(ms), steps=len(r.get("steps", []))))
def main():
    app = sys.argv[1]; reps = int(sys.argv[2]) if len(sys.argv) > 2 else 2
    wait_idle()
    d = Daemon("r3l%d" % os.getpid(), fault=False); pids = []; out = []
    try:
        pid = launch(APPS[app]); pids.append(pid); time.sleep(3.5); d.allow(pid)
        w = find_win(d, pid); W = wid(w)
        cp = launch(APPS["win32calc"]); pids.append(cp); time.sleep(2.5)   # park the foreground on a harness-owned window
        CASES[app](d, W, w["title"][:6] if app != "wordpad" else "WordPad", reps, out)
    finally:
        for p in pids: subprocess.run(["taskkill", "/PID", str(p), "/T", "/F"], capture_output=True)
        d.close()
    for o in out: print(json.dumps(o, ensure_ascii=False))
main()
