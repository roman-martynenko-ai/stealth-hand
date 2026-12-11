"""dev#11 DEV probe (not the frozen holdout): ribbon tab / Paint shape select through the runtime with CUA_RIBBON_ROUTE=<route>.
Independent oracle: separate comtypes UIA client (m11_uia_oracle). fg checked by fgguard and per step.
Usage: m11_select_dev.py out.jsonl <route> <app wordpad|paint> <n>"""
import ctypes, json, os, random, subprocess, sys, time
route, app, n = sys.argv[2], sys.argv[3], int(sys.argv[4])
if route != "default": os.environ["CUA_RIBBON_ROUTE"] = route
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
import m10_holdout_v2 as H
import m11_uia_oracle as O
from cuaclient import Daemon, prog
u32 = ctypes.windll.user32
out = open(sys.argv[1], "a", encoding="utf8")
d = Daemon("m11sel", fault=False)
exe = '"%s"' % H.WORDPAD if app == "wordpad" else "mspaint.exe"
pid = H.wmi_launch(exe, 7 if app == "wordpad" else 4); fgguard.own(pid); time.sleep(3.5); d.allow(pid)
win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
RU = lambda s: s.encode().decode("unicode_escape") if "\\u" in s else s
tabs = ["\u0412\u0438\u0434", "\u0413\u043b\u0430\u0432\u043d\u0430\u044f"]
shapes = ["\u041e\u0432\u0430\u043b", "\u041f\u0440\u044f\u043c\u043e\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "\u0422\u0440\u0435\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "\u0420\u043e\u043c\u0431", "\u0421\u0435\u0440\u0434\u0446\u0435", "\u041b\u0438\u043d\u0438\u044f", "\u041f\u044f\u0442\u0438\u043a\u043e\u043d\u0435\u0447\u043d\u0430\u044f \u0437\u0432\u0435\u0437\u0434\u0430", "\u041c\u043e\u043b\u043d\u0438\u044f"]
rng = random.Random(11); ok = 0
try:
    for i in range(n):
        if app == "wordpad" or (len(sys.argv) > 5 and sys.argv[5] == "tab"):
            ct, name = "TabItem", tabs[i % 2]
        else:
            ct, name = "ListItem", rng.choice(shapes)
        before = O.is_selected(pid, ct, name); fg0 = u32.GetForegroundWindow()
        t0 = time.time(); r = d.run(prog(win, [{"id": "a", "op": "select", "target": {"role": ct, "name": name}}], delivery="background")); ms = round((time.time() - t0) * 1000)
        time.sleep(0.3); after = O.is_selected(pid, ct, name)
        st = r["steps"][0] if r.get("steps") else {}
        good = after is True and r["status"] in ("verified_success", "noop_verified")
        ok += good
        rec = dict(route=route, app=app, i=i, ct=ct, name=name, status=r["status"], reason=st.get("reason"), pattern=st.get("pattern"), before=before, after=after, fg_changed=u32.GetForegroundWindow() != fg0, wall_ms=ms, oracle_ok=good)
        out.write(json.dumps(rec, ensure_ascii=True) + "\n"); out.flush(); print({k: rec[k] for k in ("i", "ct", "status", "reason", "before", "after", "fg_changed", "wall_ms")}, flush=True)
finally:
    subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
print("route", route, "ok", ok, "of", n)
