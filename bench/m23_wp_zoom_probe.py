"""dev#23: map WordPad zoom slider position -> EM_GETZOOM + status label, via the control's own hwnd (silent TBM_SETPOS to pos-1 + one posted arrow key).
Usage: m23_wp_zoom_probe.py <out.jsonl> <lo> <hi> <show:7|4>"""
import ctypes, json, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
import m10_holdout_v2 as H
import m11_ribbon_probe as P
import m11_zoom_probe as Z
sm = P.sm
def main():
    out = open(sys.argv[1], "a", encoding="utf8"); lo, hi, show = int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
    pid = H.wmi_launch('"%s"' % H.WORDPAD, show); fgguard.own(pid); time.sleep(3)
    tb = P.children(pid, "trackbar")[0]
    def rec(**k):
        out.write(json.dumps(k, ensure_ascii=True) + "\n"); out.flush(); print(k, flush=True)
    try:
        rec(kind="info", rmin=sm(tb, 0x401), rmax=sm(tb, 0x402), line=sm(tb, 0x418), page=sm(tb, 0x416), **Z.state(pid, tb))
        for want in range(lo, hi + 1):
            cur = sm(tb, 0x400)
            if cur != want:
                if abs(cur - want) != 1: sm(tb, 0x405, 0, want - 1 if want > 0 else want + 1)
                cur2 = sm(tb, 0x400); Z.post_key(tb, 0x27 if want > cur2 else 0x25)
                time.sleep(0.35)
            rec(kind="pos", want=want, **Z.state(pid, tb))
    finally:
        subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
main()
