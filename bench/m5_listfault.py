"""Rollback fault test: the ListBox/ComboBox is DISABLED, so the posted arrow is ignored. The runtime must return a
failure (never success), leave the selection unchanged and raise 0 SelectedIndexChanged events."""
import ctypes, json, os, random, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard
import baseline as B
from cuaclient import Daemon, prog
import m1_bench as M
u32 = ctypes.windll.user32
M.focus_fixture = lambda fx, tries=6: True
M.prog = lambda win, steps, **kw: prog(win, steps, delivery="background", **kw)
out = open(sys.argv[1], "a", encoding="utf8"); seeds = range(int(sys.argv[2]), int(sys.argv[3]) + 1)
d = Daemon("m5flt%d" % os.getpid(), fault=False)
try:
    for seed in seeds:
        fx = B.Fixture(seed, "flt")
        try:
            time.sleep(2.5); d.allow(fx.pid); win = M.allowed_windows(d, fx.pid)[0]["id"]
            tasks = [t for t in M.build_tasks(fx.man, random.Random(seed)) if t["name"].startswith(("list_item", "combo_item"))]
            EC = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
            ch = []
            def cb(h, _): ch.append(h); return True
            u32.EnumChildWindows(fx.hwnd, EC(cb), 0)
            cn = lambda h: (lambda b: (u32.GetClassNameW(h, b, 256), b.value)[1])(ctypes.create_unicode_buffer(256))
            lists = [h for h in ch if "listbox" in cn(h).lower() or "combobox" in cn(h).lower()]
            for h in lists: u32.EnableWindow(h, False)
            for task in tasks:
                n0 = len(fx.events())
                task = dict(task); task["kind"] = "refused"
                try: rec = M._run_task(d, fx, win, task, 0, False)
                except Exception as e: rec = dict(status="harness_exception", reason=repr(e)[:300])
                rec.update(seed=seed, task=task["name"], new_events=len(fx.events()) - n0)
                out.write(json.dumps(rec, ensure_ascii=False, default=str) + "\n"); out.flush()
                print(task["name"], rec.get("status"), rec.get("false_success"), "new_events", rec["new_events"], flush=True)
        finally:
            try: d.call({"cmd": "policy_revoke", "pid": fx.pid})
            except Exception: pass
            fx.close()
finally:
    d.close(); out.close()
