"""RELEASE R8 soak (gate G4) + crash recovery (gate G5), through the real cua-mcp.exe front end.
usage: python bench/r8_soak.py --minutes 120 [--out reports/raw/r8_soak.json] [--crash-every 0]
Soak: a private daemon; loop over Notepad (launched no-activate, killed at the end) doing
  cua_observe (orientation) -> cua_run set_value with expect -> cua_resolve batch -> cua_view (every 5th iter).
Records daemon RSS each minute, per-tool latency, failures, unexpected daemon exits, foreground steals (fgguard).
Pauses whenever the user is active (idle < 120 s) and resumes after; paused time is excluded from the soak clock.
Crash recovery (--crash-every N minutes, needs CUA autostart): the MCP server is started WITHOUT CUA_NO_AUTOSTART on a
private pipe; the daemon is killed hard; the next tool call must succeed (MCP respawns it). Reported, never faked."""
import sys, os, json, time, subprocess, statistics as st
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
from r3_lib import *          # Daemon, launch, find_win, wid, wait_idle, idle_ok, fgguard, ROOT, APPS
from mcpclient import MCP
import psutil

BIN = os.environ.get("R8_BIN", ROOT + r"\target\release")
MCP_EXE = BIN + r"\cua-mcp.exe"
A = sys.argv
MIN = float(A[A.index("--minutes") + 1]) if "--minutes" in A else 120.0
OUT = A[A.index("--out") + 1] if "--out" in A else ROOT + r"\reports\raw\r8_soak.json"
CRASH = float(A[A.index("--crash-every") + 1]) if "--crash-every" in A else 0.0


def tcall(m, lat, name, args, timeout=60):
    t = time.perf_counter(); r = m.call(name, args, timeout=timeout); ms = (time.perf_counter() - t) * 1000
    lat.setdefault(name, []).append(ms)
    res = r.get("result", {}); txt = "".join(c.get("text", "") for c in res.get("content", []) if c.get("type") == "text")
    try: j = json.loads(txt)
    except Exception: j = {"_text": txt[:200]}
    return j, bool(res.get("isError")), any(c.get("type") == "image" for c in res.get("content", []))


def daemon_pids(pipe):
    out = []
    for p in psutil.process_iter(["name", "cmdline"]):
        try:
            if p.info["name"] == "cua-daemon.exe" and pipe in " ".join(p.info["cmdline"] or []): out.append(p)
        except Exception: pass
    return out


def main():
    wait_idle(8 * 3600)
    tag = "r8s%d" % os.getpid()
    d = Daemon(tag, fault=False, exe=BIN + r"\cua-daemon.exe"); pipe = d.pipe; dproc = psutil.Process(d.p.pid)
    env = dict(os.environ, CUA_PIPE=pipe, CUA_NO_AUTOSTART="1"); m = MCP([MCP_EXE], env=env); m.init()
    npid = launch(APPS["notepad"]); time.sleep(3.0); d.allow(npid); W = wid(find_win(d, npid))
    lat, fails, rss, notes = {}, [], [], []
    it = 0; active = 0.0; t_last = time.time(); next_rss = 0.0; paused = 0.0
    rss0 = dproc.memory_info().rss
    try:
        while active < MIN * 60:
            if not idle_ok():
                tp = time.time(); wait_idle(6 * 3600); paused += time.time() - tp; t_last = time.time(); continue
            if d.p.poll() is not None:
                fails.append(dict(it=it, what="daemon_exited", code=d.p.returncode)); break
            it += 1; val = "soak %d %d" % (it, int(time.time()))
            o, e1, _ = tcall(m, lat, "cua_observe", {"window": W})
            r, e2, _ = tcall(m, lat, "cua_run", {"target_window": W, "steps": [
                {"op": "set_value", "target": {"role": "Edit"}, "value": val, "expect": {"value_equals": val}}]})
            if e1 or e2 or r.get("status") != "verified_success":
                fails.append(dict(it=it, what="run", status=r.get("status"), reason=str(r.get("reason") or r.get("_text") or "")[:120]))
            q, e3, _ = tcall(m, lat, "cua_resolve", {"window": W, "selectors": [{"role": "Edit"}, {"role": "MenuBar"}]})
            if e3: fails.append(dict(it=it, what="resolve", detail=str(q)[:120]))
            if it % 5 == 0:
                v, e4, img = tcall(m, lat, "cua_view", {"window": W, "marks": False})
                if e4 or not img: fails.append(dict(it=it, what="view", detail=str(v)[:120]))
            now = time.time(); active += now - t_last; t_last = now
            if active >= next_rss:
                rss.append(dict(min=round(active / 60, 1), rss_mb=round(dproc.memory_info().rss / 2**20, 1))); next_rss += 60
    finally:
        steals = [e for e in fgguard.EV if e.get("steal")]
        subprocess.run(["taskkill", "/PID", str(npid), "/T", "/F"], capture_output=True)
        m.close(); d.close()
    pct = lambda xs, q: round(sorted(xs)[min(len(xs) - 1, int(q * len(xs)))], 1) if xs else None
    summ = dict(minutes_active=round(active / 60, 1), minutes_paused=round(paused / 60, 1), iterations=it, failures=len(fails),
                fail_samples=fails[:10], rss_start_mb=round(rss0 / 2**20, 1), rss_end_mb=rss[-1]["rss_mb"] if rss else None,
                rss_max_mb=max((x["rss_mb"] for x in rss), default=None), rss_series=rss,
                latency_ms={k: dict(n=len(v), p50=pct(v, .5), p95=pct(v, .95), max=round(max(v), 1)) for k, v in lat.items()},
                fg_steals=len(steals), crashes=sum(1 for f in fails if f["what"] == "daemon_exited"))
    if CRASH > 0: summ["crash_recovery"] = crash_recovery()
    json.dump(summ, open(OUT, "w", encoding="utf-8"), indent=1)
    print(json.dumps({k: v for k, v in summ.items() if k not in ("rss_series", "fail_samples")}, indent=0)[:1500])


def crash_recovery(rounds=3):
    """MCP with autostart on a private pipe: kill the daemon hard, next call must work (respawn)."""
    pipe = r"\\.\pipe\r8cr%d" % os.getpid()
    env = dict(os.environ, CUA_PIPE=pipe); env.pop("CUA_NO_AUTOSTART", None)
    m = MCP([MCP_EXE], env=env); m.init(); lat = {}; res = []
    try:
        j, e, _ = tcall(m, lat, "cua_doctor", {}); res.append(dict(step="first_call_autostart", ok=not e))
        for i in range(rounds):
            ps = daemon_pids(pipe.split("\\")[-1])
            for p in ps: p.kill()
            time.sleep(0.5)
            t = time.perf_counter(); j, e, _ = tcall(m, lat, "cua_doctor", {})
            res.append(dict(step="after_kill_%d" % i, killed=len(ps), ok=not e, ms=round((time.perf_counter() - t) * 1000)))
    finally:
        m.close()
        for p in daemon_pids(pipe.split("\\")[-1]): p.kill()
    return res


if "--crash-only" in A:
    print(json.dumps(crash_recovery(), indent=0))
else:
    main()
