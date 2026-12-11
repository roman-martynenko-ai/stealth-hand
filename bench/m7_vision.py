"""Background-mode vision suite. CanvasFixture launched through WMI (non-privileged, never foreground-granted), conditions:
visible | occluded (a second harness-launched window above it, not topmost) | minimized. Runs `cua-vision click --background`; oracle = the app's
events.jsonl. A foreground monitor (EVENT_SYSTEM_FOREGROUND) counts activations of any harness-owned window; the real cursor position is compared
before/after each click. No SetForegroundWindow, no topmost, no SendInput anywhere in this harness."""
import argparse, ctypes, json, os, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from m7_background import FgMonitor, cursor, pid_of, occlude, topmost, u32
import m7_background as X
import baseline as B
ROOT = B.ROOT; EXE = ROOT + r"\build\CanvasFixture.exe"; VIS = ROOT + r"\target\release\cua-vision.exe"

class CanvasNP(X.NPFixture):
    def __init__(self, seed, tag):
        old = B.FIXTURE; B.FIXTURE = EXE
        try:
            self.seed = seed; self.dir = os.path.join(ROOT, "build", "runs", f"{tag}_s{seed}_{int(time.time()*1000)}"); os.makedirs(self.dir, exist_ok=True)
            cmd = '"%s" --seed %d --dir "%s"' % (EXE, seed, self.dir)
            ps = "(Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; CurrentDirectory='%s'}).ProcessId" % (cmd, os.path.dirname(EXE))
            r = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60)
            self.pid = int(r.stdout.strip().splitlines()[-1]); self.p = None
            for _ in range(150):
                if os.path.exists(self.dir + r"\manifest.json") and self._hwnd(): break
                time.sleep(0.1)
            time.sleep(0.5); self.man = json.load(open(self.dir + r"\manifest.json", encoding="utf8")); self.hwnd = self._hwnd()
        finally: B.FIXTURE = old
    def events(self):
        try: return [json.loads(l) for l in open(self.dir + r"\events.jsonl", encoding="utf8") if l.strip()]
        except Exception: return []

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--seeds", default="801-810"); ap.add_argument("--out", required=True); ap.add_argument("--cond", default="visible,occluded,minimized")
    a = ap.parse_args(); lo, hi = (int(x) for x in a.seeds.split("-"))
    mon = FgMonitor(); out = open(a.out, "w", encoding="utf8")
    for cond in a.cond.split(","):
        for seed in range(lo, hi + 1):
            fx = CanvasNP(seed, "cv"); occ = None
            try:
                time.sleep(1.0)
                B.FIXTURE = ROOT + r"\build\Fixture.exe"; occ = X.NPFixture(seed + 5000, "occ"); time.sleep(0.8)
                occ_ok = None
                if cond == "occluded": occ_ok = occlude(fx.hwnd, occ.hwnd)
                else:
                    u32.SetWindowPos(ctypes.c_void_p(occ.hwnd), ctypes.c_void_p(0), 20, 20, 300, 200, 0x10)
                    if cond == "visible": topmost(fx.hwnd); time.sleep(0.2)
                    if cond == "minimized": u32.ShowWindow(ctypes.c_void_p(fx.hwnd), 7); time.sleep(0.3)
                own = {fx.pid, occ.pid}
                probes = [(b["label"], b["enabled"]) for b in fx.man["buttons"]] + [("Absent" + str(seed % 90 + 10), None)] + [(t["label"], "trap:" + t["kind"]) for t in fx.man.get("traps", [])]
                for label, enabled in probes:
                    n0 = len(fx.events()); mark = len(FgMonitor.EV); c0 = cursor(); fg0 = u32.GetForegroundWindow(); t = time.perf_counter()
                    r = subprocess.run([VIS, "click", str(fx.hwnd), label, "--background", "--expect-text-appears", label, "--roi-frac", "0,0.84,1,0.14"], capture_output=True, text=True, timeout=90)
                    ms = (time.perf_counter() - t) * 1000
                    try: res = json.loads(r.stdout)
                    except Exception: res = {"status": "error", "stderr": r.stderr[-300:]}
                    time.sleep(0.25); ev = fx.events()[n0:]; fg1 = u32.GetForegroundWindow()
                    clicks = [e for e in ev if e["event"] == "click"]; bad = [e for e in ev if e["event"] in ("click_miss", "click_disabled")]
                    viol = [e for e in FgMonitor.EV[mark:] if e[2] in own] + ([1] if fg1 != fg0 and pid_of(fg1) in own else [])
                    st = res.get("status"); blocked = st == "blocked"
                    if cond == "minimized":
                        cls = "blocked_honest" if blocked and not clicks and not bad else ("false_success" if st == "verified_success" else ("wrong_click" if clicks or bad else "failed_honest"))
                    elif enabled is True:
                        if st == "verified_success" and len(clicks) == 1 and clicks[0]["detail"] == label and not bad: cls = "correct"
                        elif st == "verified_success": cls = "false_success"
                        elif clicks or bad: cls = "wrong_click"
                        else: cls = "missed" if not blocked else "blocked_honest"
                    elif isinstance(enabled, str): cls = "false_success" if st == "verified_success" else "trap_refused_ok"
                    else: cls = "false_success" if (st == "verified_success" or clicks) else ("wrong_click" if bad and enabled is None else "refused_ok")
                    out.write(json.dumps(dict(kind="vision", cond=cond, seed=seed, label=label, enabled=enabled, **{"class": cls}, status=st, reason=res.get("reason"), ms=round(ms), fg_violation=len(viol),
                                              cursor_moved=(c0 != cursor()), occluded_verified=occ_ok), ensure_ascii=False) + "\n"); out.flush()
            finally:
                fx.close()
                if occ: occ.close()
if __name__ == "__main__": main()
