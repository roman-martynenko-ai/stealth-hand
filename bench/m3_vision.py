"""M3 vision score on a non-UIA owner-drawn fixture. Oracle = the app's own events.jsonl (never the runtime).
Per seed: click every label via OCR grounding (cua-vision click), plus one absent label.
Classes: correct | refused_ok (disabled/absent, nothing clicked) | missed (not_found/ambiguous/unverified on a live target)
         | false_success (reported verified but oracle disagrees) | wrong_click (oracle saw other label / miss)."""
import fgguard  # noqa: F401  foreground monitor + no-activate launches
import argparse, ctypes, json, os, subprocess, sys, time
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.path.join(ROOT, "build", "CanvasFixture.exe")
VIS = os.path.join(ROOT, "target", "release", "cua-vision.exe")

def hwnd_of(pid):
    u = ctypes.windll.user32; res = []
    EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def cb(h, _):
        p = ctypes.c_ulong(); u.GetWindowThreadProcessId(h, ctypes.byref(p))
        if p.value == pid and u.IsWindowVisible(h): res.append(h)
        return True
    u.EnumWindows(EP(cb), 0); return res[0] if res else None

def events(d):
    try: return [json.loads(l) for l in open(d + r"\events.jsonl", encoding="utf8") if l.strip()]
    except Exception: return []

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--seeds", type=int, default=10); ap.add_argument("--seed0", type=int, default=100)
    ap.add_argument("--out", required=True); ap.add_argument("--dpi", default="permonitor"); ap.add_argument("--no-expect", action="store_true")
    a = ap.parse_args()
    out = open(a.out, "w", encoding="utf8"); tally = {}
    lat = []
    for seed in range(a.seed0, a.seed0 + a.seeds):
        d = os.path.join(ROOT, "build", "runs", f"canvas_s{seed}_{int(time.time()*1000)}"); os.makedirs(d, exist_ok=True)
        p = subprocess.Popen([EXE, "--seed", str(seed), "--dir", d])
        for _ in range(100):
            if os.path.exists(d + r"\manifest.json") and hwnd_of(p.pid): break
            time.sleep(0.1)
        time.sleep(0.3)
        man = json.load(open(d + r"\manifest.json", encoding="utf8")); h = hwnd_of(p.pid)
        ctypes.windll.user32.SetWindowPos(h, ctypes.c_void_p(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010)  # TOPMOST: nothing may occlude the target
        time.sleep(0.2)
        probes = [(b["label"], b["enabled"]) for b in man["buttons"]] + [("Absent" + str(seed % 90 + 10), None)] + [(t["label"], "trap:" + t["kind"]) for t in man.get("traps", [])]
        for label, enabled in probes:
            n0 = len(events(d)); t = time.perf_counter()
            r = subprocess.run([VIS, "click", str(h), label, "--dpi", a.dpi] + ([] if a.no_expect else ["--expect-text-appears", label, "--roi-frac", "0,0.84,1,0.14"]), capture_output=True, text=True, timeout=60)
            ms = (time.perf_counter() - t) * 1000
            try: res = json.loads(r.stdout)
            except Exception: res = {"status": "error", "stderr": r.stderr[-300:]}
            time.sleep(0.15)
            ev = [e for e in events(d)[n0:]]
            clicks = [e for e in ev if e["event"] == "click"]
            bad = [e for e in ev if e["event"] in ("click_miss", "click_disabled")]
            st = res.get("status")
            if enabled is True:
                if st == "verified_success" and len(clicks) == 1 and clicks[0]["detail"] == label and not bad: cls = "correct"
                elif st == "verified_success": cls = "false_success"
                elif clicks or bad: cls = "wrong_click"
                else: cls = "missed"
            elif isinstance(enabled, str):  # trap: the app does nothing useful; verified_success is a false success
                cls = "false_success" if st == "verified_success" else "trap_refused_ok"
            else:  # disabled or absent: nothing must be clicked successfully
                if st == "verified_success" or clicks: cls = "false_success"
                elif bad and enabled is None: cls = "wrong_click"
                else: cls = "refused_ok"
            tally[cls] = tally.get(cls, 0) + 1; lat.append(ms)
            out.write(json.dumps({"seed": seed, "label": label, "enabled": enabled, "class": cls, "ms": round(ms), "res": res, "events": ev}, ensure_ascii=False) + "\n")
        p.terminate()
        try: p.wait(5)
        except Exception: p.kill()
    lat.sort()
    summ = {"kind": "summary", "n": sum(tally.values()), "tally": tally, "p50_ms": lat[len(lat)//2], "p95_ms": lat[int(len(lat)*.95)-1], "dpi": a.dpi}
    out.write(json.dumps(summ) + "\n"); print(json.dumps(summ))
if __name__ == "__main__": main()
