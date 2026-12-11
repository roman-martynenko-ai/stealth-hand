"""dev#16 item 2a probe: background drawing in Paint by posting mouse messages to the CANVAS' own hwnd. Logs: tree, steals (fgguard), pixel diff (PrintWindow oracle).
usage: python bench/m16_paint_bg_probe.py [n_strokes] [out.jsonl]"""
import ctypes, json, random, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard
import m10_holdout_v2 as H
import m16_paint_draw_lib as D


def main():
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 3
    outp = sys.argv[2] if len(sys.argv) > 2 else (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\m16\paint_bg_probe.jsonl")
    fgguard.start(); out = open(outp, "w", encoding="utf8")
    for inst in range(int(sys.argv[3]) if len(sys.argv) > 3 else 1):
      pid = H.wmi_launch("mspaint.exe", 4); fgguard.own(pid); time.sleep(3)
      try:
          t = D.tree(pid)
          for x in t:
              if x[4]: print("TREE", x[0], x[1], "d%d" % x[2], x[3])
          c = D.canvas_hwnd(pid); print("CANVAS", c)
          if not c: return
          h = c[0]; w, hh = c[3]; rng = random.Random(16)
          for i in range(n):
              before = D.grab(h); e0 = len(fgguard.EV)
              p0 = (rng.randint(40, w // 2), rng.randint(40, hh - 40)); p1 = (rng.randint(w // 2, w - 40), rng.randint(40, hh - 40))
              pts = D.interp(p0, p1)
              mode = sys.argv[4] if len(sys.argv) > 4 else "plain"
              root = ctypes.windll.user32.GetAncestor(ctypes.c_void_p(h), 2); u = ctypes.windll.user32; u.GetWindowLongPtrW.restype = ctypes.c_ssize_t; u.SetWindowLongPtrW.restype = ctypes.c_ssize_t
              u.SetWindowLongPtrW.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_ssize_t]; u.GetWindowLongPtrW.argtypes = [ctypes.c_void_p, ctypes.c_int]
              cur = u.GetWindowLongPtrW(root, -20)
              if mode == "noact": u.SetWindowLongPtrW(root, -20, cur | 0x08000000)
              if mode != "nopost": D.post_stroke(h, pts)
              time.sleep(0.4)
              if mode == "noact": u.SetWindowLongPtrW(root, -20, cur)
              after = D.grab(h); m, bb = D.diff(before, after)
              ev = fgguard.EV[e0:]
              rec = dict(mode=mode, i=i, p0=p0, p1=p1, changed=int(m.sum()) if m is not None else None, bbox=bb, steals=sum(1 for x in ev if x["steal"]), fg_changes=len(ev), fg=[x for x in ev][:3])
              print(json.dumps(rec, default=str)); out.write(json.dumps(rec, default=str) + "\n"); out.flush()
      finally:
          subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)


main()
