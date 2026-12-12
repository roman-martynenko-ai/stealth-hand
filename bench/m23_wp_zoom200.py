"""dev#23: WordPad exact zoom through ribbon commands with the window-level zoom_percent postcondition (background, minimized).
One program: View tab select, 100% (expect 100), 10 x Zoom in (expect 110..200). Independent oracle = EM_GETZOOM from the harness. Also a negative:
a Zoom-in step with a WRONG expect (zoom_percent 999) must not claim success. Usage: m23_wp_zoom200.py <out.jsonl> <runs>"""
import json, subprocess, sys, time, os
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
import m10_holdout_v2 as H
import m11_ribbon_probe as P
from cuaclient import Daemon, prog
VIEW = "\u0412\u0438\u0434"; ZIN = "\u0423\u0432\u0435\u043b\u0438\u0447\u0438\u0442\u044c"
def main():
    out = open(sys.argv[1], "a", encoding="utf8"); runs = int(sys.argv[2]); d = Daemon("m23z%d" % os.getpid(), fault=False)
    try:
        for k in range(runs + 1):
            neg = k == runs
            pid = H.wmi_launch('"%s"' % H.WORDPAD, 7); fgguard.own(pid); time.sleep(3); d.allow(pid)
            e0 = len(fgguard.EV)
            try:
                win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
                steps = [dict(id="t", op="select", target=dict(role="TabItem", name=VIEW)),
                         dict(id="h", op="invoke", target=dict(role="Button", name="100%"), expect=dict(zoom_percent=100))]
                for i in range(1, 11):
                    steps.append(dict(id="z%d" % i, op="invoke", target=dict(role="Button", name=ZIN), expect=dict(zoom_percent=999 if (neg and i == 3) else 100 + 10 * i)))
                t0 = time.time(); r = d.run(prog(win, steps, delivery="background")); wall = time.time() - t0
                z = P.zoom(pid); ev = fgguard.EV[e0:]
                rec = dict(run=k, negative=neg, status=r.get("status"), reason=r.get("reason"), step_status=[s.get("status") for s in r.get("steps", [])], last_ev=[s.get("evidence") for s in r.get("steps", [])][-3:], oracle_zoom=z, wall_s=round(wall, 2), fg_changes=len(ev), steals=sum(1 for x in ev if x["steal"]))
                out.write(json.dumps(rec, ensure_ascii=True) + "\n"); out.flush(); print(rec, flush=True)
            finally:
                subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
    finally:
        d.close()
main()
