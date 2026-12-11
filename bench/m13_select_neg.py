"""dev#13 item 1: HTML <select> candidates that do NOT take the foreground, n trials each. exact = page oracle (fixture server) combo == wanted option.
Candidates: ia2_open (IAccessibleAction 'open'), acc_select (MSAA accSelect TAKESELECTION on the select), acc_putvalue, keys_post / keys_send (WM_KEYDOWN/WM_CHAR to the
control's OWN Chrome_RenderWidgetHostHWND after in-page focus via ia2_open). Options are absent from the a11y tree while collapsed, so option-level routes (a)(b) have no target.
Usage: m13_select_neg.py out.jsonl n"""
import sys, os, json; sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
from m13_select_lib import *
out, N = sys.argv[1], int(sys.argv[2])
env = Env(901)
def lp(vk, up=False, ext=False):
    sc = u32.MapVirtualKeyW(vk, 0); l = 1 | (sc << 16) | ((1 << 24) if ext else 0)
    if up: l |= (1 << 30) | (1 << 31)
    return l
try:
    rows = []
    for cand in ("ia2_open", "acc_select", "acc_putvalue", "keys_post", "keys_send"):
        for i in range(N):
            env.reopen(); h = render_hwnd(env.inst.pid); a, cid = acc_find_combo(h); want = env.items[(i % 5) + 1]
            n0 = fgn(); err = None; kids0 = a.accChildCount
            try:
                if cand == "ia2_open": ia2_action(a).doAction(0)
                elif cand == "acc_select": a.accSelect(SELFLAG_TAKESELECTION, cid)
                elif cand == "acc_putvalue": a.accValue[cid] = want
                else:
                    ia2_action(a).doAction(0); time.sleep(0.3)
                    def snd(m, w, l):
                        if cand == "keys_post": u32.PostMessageW(ctypes.c_void_p(h), m, w, l)
                        else:
                            r = ctypes.c_ulong(); u32.SendMessageTimeoutW(ctypes.c_void_p(h), m, w, l, 2, 500, ctypes.byref(r))
                    for _ in range(i % 5 + 1): snd(0x100, 0x28, lp(0x28, ext=True)); snd(0x101, 0x28, lp(0x28, True, True)); time.sleep(0.05)
                    snd(0x102, ord(want[0]), 1); snd(0x100, 0x0D, lp(0x0D)); snd(0x101, 0x0D, lp(0x0D, True))
            except Exception as ex: err = str(ex)[:80]
            time.sleep(0.6); v = env.oracle_val()
            r = dict(cand=cand, i=i, want=want, oracle=v, exact=(v == want), err=err, fg_changes=fgev(n0), kids_after=a.accChildCount, focused=bool(env.combo().CurrentHasKeyboardFocus))
            rows.append(r)
        sub = [r for r in rows if r["cand"] == cand]; print(cand, "n", len(sub), "exact", sum(r["exact"] for r in sub), "errs", sum(1 for r in sub if r["err"]), "fg_changes", sum(len(r["fg_changes"]) for r in sub), flush=True)
    with open(out, "w") as f:
        for r in rows: f.write(json.dumps(r) + "\n")
finally:
    env.close()
