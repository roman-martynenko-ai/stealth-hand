"""dev#13 item 1 candidate (f): CDP Emulation.setFocusEmulationEnabled on the harness-owned chrome-test page (page believes it is focused; no OS focus call),
then the app's own a11y: IA2 'open' / UIA Expand + option Invoke. NOT a pure-a11y route (needs the CDP port of a Chrome we launched). Usage: mode(ia2|expand) n out"""
import sys, os, json; sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
from m13_select_lib import *
from websockets.sync.client import connect
mode, N, out = sys.argv[1], int(sys.argv[2]), sys.argv[3]
env = Env(901); KEEP = []
def focus_emu(on=True):
    ws = connect(f"ws://127.0.0.1:{env.inst.port}{env.inst.path}"); i = [0]
    def call(m, sid=None, **p):
        i[0] += 1; msg = dict(id=i[0], method=m, params=p)
        if sid: msg["sessionId"] = sid
        ws.send(json.dumps(msg))
        while True:
            r = json.loads(ws.recv())
            if r.get("id") == i[0]: return r
    tid = env.L.targets[-1]; sid = call("Target.attachToTarget", targetId=tid, flatten=True)["result"]["sessionId"]
    r = call("Emulation.setFocusEmulationEnabled", sid, enabled=on); KEEP.append(ws); return r
try:
    rows = []
    for i in range(N):
        [w.close() for w in KEEP]; KEEP.clear(); env.reopen(); r = focus_emu(True); h = render_hwnd(env.inst.pid); want = env.items[(i % 5) + 1]; n0 = fgn(); err = None; ok_open = None
        try:
            a, cid = acc_find_combo(h)
            e = env.combo(); ec = gp(e, "ExpandCollapse", U.IUIAutomationExpandCollapsePattern)
            if mode == "ia2": ia2_action(a).doAction(0)
            else: ec.Expand()
            t = time.time(); lis = []
            while time.time() - t < 2.0 and not lis:
                time.sleep(0.1); lis = [x for x in O.find_all(env.inst.pid, "ListItem") if x.CurrentName == want]
            ok_open = bool(lis)
            if lis: gp(lis[0], "Invoke", U.IUIAutomationInvokePattern).Invoke()
        except Exception as ex: err = str(ex)[:100]
        time.sleep(0.6); v = env.oracle_val()
        rows.append(dict(mode=mode, i=i, want=want, oracle=v, exact=(v == want), popup_options=ok_open, err=err, fg_changes=fgev(n0), emu=str(r)[:60]))
        print(rows[-1], flush=True)
    with open(out, "w") as f:
        for r in rows: f.write(json.dumps(r) + "\n")
finally:
    env.close()
