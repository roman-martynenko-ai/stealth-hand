# -*- coding: utf-8 -*-
"""dev#13 item 2: background control of the RUNNING classic calc (win32calc.exe). ONE setup launch (steal recorded as SETUP, excluded from runtime steal count), then n tasks:
clear + a op b = via runtime invoke steps (delivery=background, per-step expect = display text node), oracle = display static text (Win32 GetDlgItem 150, independent of the
runtime) vs python-computed result. Usage: m13_calc_ctrl.py out.jsonl n seed"""
import json, os, random, sys, time, ctypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
from m13_app_lib import *
from cuaclient import Daemon, prog
out, N, seed = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
assert not wins_of_class("CalcFrame")
park = None; park_evs = []; attempts = 0
for attempts in range(1, 9):   # SETUP only: demote (minimize/restore-noactivate, own hwnd) is flaky; relaunch until the foreground is NOT the app under test, so a steal is observable
    w, setup_evs = setup_launch(lambda: shellexec(r"C:\Windows\System32\win32calc.exe", None, 4), "CalcFrame")
    hwnd, pid, title = w; fgguard.own(pid)
    pre_fg, iconic = demote(hwnd, pid, restore=True); fg_observable = pre_fg != pid
    print("SETUP attempt", attempts, "launch fg events", setup_evs, "fg pid after demote", pre_fg, "calc pid", pid, "fg_observable", fg_observable, flush=True)
    if fg_observable: break
    close_pid(pid); time.sleep(1)
assert fg_observable, "app under test still foreground after 8 setup attempts"
d = Daemon("m13c", fault=False); d.allow(pid); win = [x for x in d.windows() if x["pid"] == pid][0]["id"]
def display():
    res = []; EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def ch(h, _):
        if u32.GetDlgCtrlID(ctypes.c_void_p(h)) == 150:
            b = ctypes.create_unicode_buffer(128); u32.SendMessageW(ctypes.c_void_p(h), 0x0D, 128, b); res.append(b.value.strip())
        return True
    u32.EnumChildWindows(ctypes.c_void_p(hwnd), EP(ch), 0); return res[0] if res else None
def F(n): return "{:,}".format(int(n)).replace(",", " ")  # calc groups digits with NBSP
OPN = {"+": "Сложение", "-": "Вычитание", "*": "Умножение"}
rng = random.Random(seed); n_runtime = len(fgguard.EV); rows = []; fg0 = u32.GetForegroundWindow()
try:
    for i in range(N):
        a, b = rng.randint(0, 999), rng.randint(0, 999); op = rng.choice("+-*"); exp = {"+": a + b, "-": a - b, "*": a * b}[op]
        seq = [("Очистить", "0")]; cur = 0
        for ch in str(a): cur = cur * 10 + int(ch); seq.append((ch, F(cur)))
        seq.append((OPN[op], F(a))); cur = 0
        for ch in str(b): cur = cur * 10 + int(ch); seq.append((ch, F(cur)))
        seq.append(("Равно", F(exp)))
        steps = [dict(id="s%d" % k, op="invoke", target=dict(role="Button", name=nm), expect=dict(exists=dict(role="Text", name=dsp))) for k, (nm, dsp) in enumerate(seq)]
        ev0 = len(fgguard.EV); t0 = time.perf_counter(); r = d.run(prog(win, steps, delivery="background")); ms = round((time.perf_counter() - t0) * 1000); time.sleep(0.2)
        got = display(); sts = [(s.get("status"), s.get("reason")) for s in r.get("steps", [])]
        row = dict(i=i, expr="%d %s %d" % (a, op, b), expected=F(exp), display=got, exact=(got == F(exp)), run_status=r.get("status"), wall_ms=ms, steps=len(seq), executed=len(sts), step_status=sorted(set(map(str, sts)))[:4], fg_events=len(fgguard.EV) - ev0)
        rows.append(row); print({k: row[k] for k in ("i", "expr", "expected", "display", "exact", "run_status", "wall_ms", "fg_events", "step_status")}, flush=True)
finally:
    runtime_fg = [(e["exe"], e["cls"], e["steal"]) for e in fgguard.EV[n_runtime:]]
    summ = dict(app="calc", n=len(rows), exact=sum(r["exact"] for r in rows), setup_fg_events=setup_evs, setup_attempts=attempts, fg_pid_before_control=pre_fg, fg_observable=fg_observable, iconic=iconic, calc_pid=pid, runtime_fg_changes=len(runtime_fg), runtime_fg_events=runtime_fg, final_fg_same=(u32.GetForegroundWindow() == fg0))
    with open(out, "w", encoding="utf8") as f:
        for r in rows: f.write(json.dumps(r, ensure_ascii=False) + "\n")
        f.write(json.dumps(dict(summary=summ), ensure_ascii=False) + "\n")
    print(summ, flush=True); d.close(); close_pid(pid)
