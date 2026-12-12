"""PUSHKA R3 A1 (late foreground declared) + A2 (set_format on fixtures). Idle-gated, background only."""
import sys, json; sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__))); sys.argv += ["x"]
import os; os.environ["CUA_FG_ABORT"] = "0"
from r3_lib import *
import r2_live_helpers as H
def P(d, wid, steps): return prog(wid, steps, delivery="background", proof="off")
from cuaclient import prog
res = {}
wait_idle()
d = Daemon("r3ab%d" % os.getpid(), fault=False); pids = []
try:
    cp = launch(APPS["win32calc"]); pids.append(cp); time.sleep(2.5)
    # ---- A1: multiline WinForms TextBox, background VK_DOWN, foreground must be declared whenever it changed
    p, dr = H.launch((__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\RichFixture.exe"), ["--dir", "{dir}"]); pids.append(p.pid)
    d.allow(p.pid); h = H.hwnd_of_pid(p.pid); W = "w%d" % h; time.sleep(0.8)
    a1 = []
    for i in range(6):
        n0 = len(fgguard.EV)
        r = d.run(P(d, W, [{"id": "k", "op": "shortcut", "target": {"automation_id": "tb"}, "keys": "Down Down Up", "expect": None}]))
        time.sleep(0.15)
        mine = [e for e in fgguard.EV[n0:] if e["pid"] == p.pid]
        decl = any(s.get("foreground") for s in r.get("steps", []))
        a1.append(dict(status=r.get("status"), fg_events_on_app=len(mine), declared=decl, ok=(not mine) or decl))
        if mine: d.run(P(d, "w%d" % cp, []))  # no-op
    res["A1"] = dict(runs=a1, undeclared=sum(1 for x in a1 if not x["ok"]))
    # ---- A2 WinForms RichTextBox
    man = json.load(open(dr + r"\manifest.json", encoding="utf8")); tgt = {"automation_id": "rtb"}
    full = "".join(s["text"] for s in man["segments"]); word = "two"
    a2 = []
    for fmt in [{"bold": True}, {"italic": True, "underline": True}, {"color": "FF0000", "font_size": 14}, {"font_name": "Arial", "strikethrough": True}]:
        n0 = len(fgguard.EV); t = time.perf_counter()
        r = d.run(P(d, W, [{"id": "s", "op": "select_text", "target": tgt, "value": word, "nth": 1},
                           {"id": "f", "op": "set_format", "target": tgt, "format": fmt, "expect": None},
                           {"id": "v", "op": "assert", "target": tgt, "predicate": {"format": dict(fmt)}}]))
        a2.append(dict(fmt=fmt, status=r.get("status"), reason=r.get("reason"), steals=sum(1 for e in fgguard.EV[n0:] if e["steal"] and e["pid"] == p.pid), ms=round((time.perf_counter() - t) * 1000)))
    res["A2_winforms_rtb"] = a2
    # ---- A2 WPF RichTextBox: expect blocked needs_foreground
    p2, dr2 = H.launch((__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\RichFixtureWpf.exe"), ["--dir", "{dir}"]); pids.append(p2.pid)
    d.allow(p2.pid); h2 = H.hwnd_of_pid(p2.pid)
    r = d.run(P(d, "w%d" % h2, [{"id": "s", "op": "select_text", "target": tgt, "value": "two", "nth": 1},
                                {"id": "f", "op": "set_format", "target": tgt, "format": {"bold": True}, "expect": None}]))
    res["A2_wpf"] = dict(status=r.get("status"), reason=r.get("reason"), steps=[(s.get("id"), s.get("status"), s.get("reason")) for s in r.get("steps", [])])
finally:
    for q in pids: subprocess.run(["taskkill", "/PID", str(q), "/T", "/F"], capture_output=True)
    d.close()
print(json.dumps(res, ensure_ascii=False)[:3500])
