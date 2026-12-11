"""dev#15 item 2 gate: Paint zoom slider through the runtime (set_value on the Slider, background). DEV data only (seed 15002).
Paint's zoom slider is a ladder of 11 discrete levels (probe: bench/m15_paint_zoom_probe.py keys -> pos {0,7,21,50,57,64,71,78,85,92,100} =
{12.5,25,50,100,200,...,800 %}); the app moves/snaps the thumb itself. Two task kinds, both with independent oracles:
  level   : target = a level position != current. pass = runtime claims success AND TBM_GETPOS == target AND the zoom % text of the app's own
            status Static == expected % (two independent reads).
  nolevel : target = a position that is NOT a level. pass = NO success claim AND TBM_GETPOS and zoom % text unchanged (state restored).
  false_success = claim while the oracle disagrees.   python bench/m15_paint_zoom.py --out reports/raw/m15_paint_zoom.jsonl [--inst 8 --per 6]"""
import argparse, json, os, random, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m10_holdout_v2 as H
import m15_paint_zoom_probe as P
import fgguard
LEVELS = {0: "12,5%", 7: "25%", 21: "50%", 50: "100%", 57: "200%", 64: "300%", 71: "400%", 78: "500%", 85: "600%", 92: "700%", 100: "800%"}
CLAIM = ("verified_success", "noop_verified")
def pct(pid):
    for t in P.ztxt(pid):
        if t.endswith("%"): return t
    return None
def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--out"); ap.add_argument("--inst", type=int, default=8); ap.add_argument("--per", type=int, default=6); ap.add_argument("--nolevel", type=int, default=2)
    ap.add_argument("--seed", type=int, default=15002); a = ap.parse_args()
    fgguard.start()
    from cuaclient import Daemon, prog
    d = Daemon("m15z%d" % os.getpid(), fault=False); out = open(a.out, "w", encoding="utf8"); rng = random.Random(a.seed); n = 0
    try:
        for inst in range(a.inst):
            if fgguard.free_gb() < 4: raise SystemExit("RAM gate")
            pid = H.wmi_launch("mspaint.exe", 4); fgguard.own(pid); time.sleep(3); d.allow(pid)
            try:
                win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
                tb = [h for h, c in P.kids(pid) if "trackbar" in c.lower()][0]
                kinds = ["level"] * (a.per - a.nolevel) + ["nolevel"] * a.nolevel; rng.shuffle(kinds)
                for kind in kinds:
                    cur = P.sm(tb, 0x400); z0 = pct(pid)
                    if kind == "level": want = rng.choice([p for p in LEVELS if p != cur])
                    else: want = rng.choice([p for p in range(3, 98) if p not in LEVELS and abs(p - cur) > 2])
                    e0 = len(fgguard.EV); t0 = time.perf_counter()
                    r = d.run(prog(win, [dict(id="a", op="set_value", target={"role": "Slider"}, value=str(want))], delivery="background")); wall = (time.perf_counter() - t0) * 1000
                    time.sleep(0.5); after = P.sm(tb, 0x400); z1 = pct(pid); claimed = r.get("status") in CLAIM
                    if kind == "level": ok = after == want and z1 == LEVELS[want]; passed = bool(claimed and ok)
                    else: ok = after == cur and z1 == z0; passed = bool((not claimed) and ok)
                    fs = bool(claimed and ((kind == "level" and not ok) or kind == "nolevel"))
                    ev = fgguard.EV[e0:]; stp = r.get("steps") or []; n += 1
                    rec = dict(kind="action", id="P15-%03d" % n, inst=inst, pid=pid, tkind=kind, before=cur, before_zoom=z0, want=want, after=after, zoom_after=z1, status=r.get("status"), reasons=[s.get("reason") for s in stp],
                               patterns=[s.get("pattern") for s in stp], oracle_ok=ok, claimed=claimed, false_success=fs, wall_ms=round(wall, 1), fg_changes=len(ev), steals=sum(1 for x in ev if x["steal"]), **{"pass": passed})
                    out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush(); print(rec["id"], kind, cur, "->", want, "got", after, z1, rec["status"], rec["reasons"], passed, rec["wall_ms"], flush=True)
            finally:
                try: d.call({"cmd": "policy_revoke", "pid": pid})
                except Exception: pass
                subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
    finally:
        d.close(); out.close()
    R = [json.loads(l) for l in open(a.out, encoding="utf8")]
    for k in ("level", "nolevel"):
        S = [r for r in R if r["tkind"] == k]; print(k, "pass %d/%d" % (sum(1 for r in S if r["pass"]), len(S)))
    print("false_success", sum(1 for r in R if r["false_success"]), "steals", sum(r["steals"] for r in R), "fg_changes", sum(r["fg_changes"] for r in R))
main()
