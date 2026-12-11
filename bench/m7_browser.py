"""Browser in background: run the M2 browser bench (headless Playwright worker through CDP, no OS window) under an EVENT_SYSTEM_FOREGROUND
monitor and a cursor/foreground check; counts any foreground change and cursor movement during the run."""
import os, runpy, sys, time, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from m7_background import FgMonitor, cursor, u32, pid_of
out = sys.argv[sys.argv.index("--fgout") + 1]; del sys.argv[sys.argv.index("--fgout"):sys.argv.index("--fgout") + 2]
mon = FgMonitor(); c0 = cursor(); fg0 = u32.GetForegroundWindow(); t0 = time.time()
runpy.run_path(os.path.join(os.path.dirname(os.path.abspath(__file__)), "m2_browser.py"), run_name="__main__")
ev = list(FgMonitor.EV)
rec = dict(kind="browser_bg", seconds=round(time.time() - t0), fg_events=len(ev), fg_event_pids=sorted({e[2] for e in ev}), fg_changed=u32.GetForegroundWindow() != fg0, cursor_moved=(cursor() != c0),
           worker_headless=True, bringToFront_in_worker=("bringToFront" in open((__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\browser-worker\worker.js"), encoding="utf8").read()))
open(out, "w").write(json.dumps(rec) + "\n"); print(rec)
