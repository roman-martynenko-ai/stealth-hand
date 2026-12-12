"""dev#23: WordPad ribbon zoom commands via OUR runtime (set/invoke steps, background): does each Invoke change EM_GETZOOM, the status label and the slider pos?
Usage: m23_wp_ribbon_zoom_probe.py <out.jsonl> <show 7|4> <n_zoom_in>"""
import json, subprocess, sys, time, os
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
import m10_holdout_v2 as H
import m11_ribbon_probe as P
import m11_zoom_probe as Z
from cuaclient import Daemon, prog
VIEW = "\u0412\u0438\u0434"; ZIN = "\u0423\u0432\u0435\u043b\u0438\u0447\u0438\u0442\u044c"; ZOUT = "\u0423\u043c\u0435\u043d\u044c\u0448\u0438\u0442\u044c"
def main():
    out = open(sys.argv[1], "a", encoding="utf8"); show = int(sys.argv[2]); n = int(sys.argv[3])
    d = Daemon("m23p%d" % os.getpid(), fault=False)
    pid = H.wmi_launch('"%s"' % H.WORDPAD, show); fgguard.own(pid); time.sleep(3); d.allow(pid)
    tb = P.children(pid, "trackbar")[0]
    win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
    def rec(**k):
        k["show"] = show; out.write(json.dumps(k, ensure_ascii=True) + "\n"); out.flush(); print(k, flush=True)
    def run(step):
        r = d.run(prog(win, [dict(id="a", **step)], delivery="background")); time.sleep(0.5)
        s = (r.get("steps") or [{}])[0]
        return dict(status=r.get("status"), reason=s.get("reason") or r.get("reason"), side=s.get("side_effect_state"), ev=s.get("evidence"))
    try:
        rec(kind="start", **Z.state(pid, tb))
        rec(kind="tab", r=run(dict(op="select", target=dict(role="TabItem", name=VIEW))), **Z.state(pid, tb))
        rec(kind="b100", r=run(dict(op="invoke", target=dict(role="Button", name="100%"))), **Z.state(pid, tb))
        for i in range(n):
            rec(kind="zin", i=i, r=run(dict(op="invoke", target=dict(role="Button", name=ZIN))), **Z.state(pid, tb))
        rec(kind="zout", r=run(dict(op="invoke", target=dict(role="Button", name=ZOUT))), **Z.state(pid, tb))
    finally:
        d.close(); subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
main()
