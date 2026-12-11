"""dev#15 item 1 gate: set_value with strings 9k-200k chars (unicode incl.) on Notepad (Edit) and WordPad (RichEdit), exact by an independent
WM_GETTEXT read (own implementation, 15 s timeout, not the runtime). DEV data only (seed 15001), never the holdout v4 list.
  python bench/m15_long_strings.py --out reports/raw/m15_long_strings.jsonl [--n 20] [--only notepad|wordpad]"""
import argparse, ctypes, json, os, random, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m10_holdout_v2 as V
import m14_holdout_v4 as H
u32 = ctypes.windll.user32
CLAIM = H.CLAIM
KINDS = {
    "ascii": lambda r: "Alpha bravo %d charlie. " % r.randint(1, 999),
    "ru": lambda r: "\u0421\u044a\u0435\u0448\u044c \u0436\u0435 \u0435\u0449\u0451 \u044d\u0442\u0438\u0445 \u043c\u044f\u0433\u043a\u0438\u0445 \u0431\u0443\u043b\u043e\u043a %d, \u0434\u0430 \u0432\u044b\u043f\u0435\u0439 \u0447\u0430\u044e. " % r.randint(1, 999),
    "cjk": lambda r: "\u65e5\u672c\u8a9e\u306e\u30c6\u30b9\u30c8%d \u4e2d\u6587\u6d4b\u8bd5 \ud55c\uad6d\uc5b4 " % r.randint(1, 999),
    "emoji": lambda r: "ok%d \U0001f468\u200d\U0001f469\u200d\U0001f467 \u2764\ufe0f \U0001f1fa\U0001f1e6 \u00e9\u00fc\u00df " % r.randint(1, 999),
    "lines": lambda r: "line %d: x=%d; y=\"q\" \\ // %% $ {}\r\n" % (r.randint(1, 9999), r.randint(1, 99)),
}
def gen(seed, n):
    r = random.Random(seed); names = list(KINDS); out = []
    sizes = sorted(int(9000 * (200000 / 9000) ** (i / max(n - 1, 1))) for i in range(n))  # geometric 9k .. 200k
    for i, sz in enumerate(sizes):
        k = names[i % len(names)]; parts = []; tot = 0
        while tot < sz:
            if i % 3 == 2:  # mixed
                p = KINDS[r.choice(names)](r)
            else:
                p = KINDS[k](r)
            parts.append(p); tot += len(p)
        s = "".join(parts).strip(" ")
        if not s.endswith("\n"): s = s.rstrip() + "."
        out.append((k if i % 3 != 2 else "mixed", s))
    return out
def read_text(pid, cls):
    h = V.child_hwnd(pid, cls)
    if not h: return None
    n = ctypes.c_size_t(0)
    if not u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x000E, 0, 0, 2, 15000, ctypes.byref(n)): return None
    buf = ctypes.create_unicode_buffer(n.value + 2); r = ctypes.c_size_t(0)
    if not u32.SendMessageTimeoutW(ctypes.c_void_p(h), 0x000D, n.value + 1, ctypes.cast(buf, ctypes.c_void_p), 2, 15000, ctypes.byref(r)): return None
    return buf.value
def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--out"); ap.add_argument("--n", type=int, default=20); ap.add_argument("--only", default=""); ap.add_argument("--seed", type=int, default=15001)
    a = ap.parse_args()
    import fgguard; fgguard.start()
    from cuaclient import Daemon, prog
    d = Daemon("m15l%d" % os.getpid(), fault=False); out = open(a.out, "w", encoding="utf8")
    strs = gen(a.seed, a.n); apps = [x for x in ("notepad", "wordpad") if not a.only or x == a.only]
    try:
        for app in apps:
            exe = {"notepad": "notepad.exe", "wordpad": '"%s"' % V.WORDPAD}[app]; sw = 7 if app == "wordpad" else 4
            role = "Edit" if app == "notepad" else "Document"; cls = "edit" if app == "notepad" else "richedit50w"
            for i, (kind, s) in enumerate(strs):
                if fgguard.free_gb() < 4: raise SystemExit("RAM gate")
                e0 = len(fgguard.EV); pid = V.wmi_launch(exe, sw); fgguard.own(pid); time.sleep(2.5); d.allow(pid)
                rec = dict(kind="action", id="L15-%s-%02d" % (app, i), app=app, text_kind=kind, chars=len(s), utf8=len(s.encode("utf8")), pid=pid)
                try:
                    win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
                    t0 = time.perf_counter()
                    r = d.run(prog(win, [dict(id="a", op="set_value", target={"role": role}, value=s)], delivery="background")); wall = (time.perf_counter() - t0) * 1000
                    time.sleep(0.5); after = read_text(pid, cls)
                    claimed = r.get("status") in CLAIM
                    ok = after is not None and V.norm(after) == V.norm(s)
                    stp = r.get("steps") or []
                    rec.update(status=r.get("status"), prog_reason=r.get("reason"), reasons=[x.get("reason") for x in stp], patterns=[x.get("pattern") for x in stp], oracle_ok=ok, oracle_len=None if after is None else len(after),
                               claimed=claimed, false_success=bool(claimed and not ok), wall_ms=round(wall, 1), **{"pass": bool(claimed and ok)})
                    if not ok and after is not None:
                        k = next((j for j, (x, y) in enumerate(zip(V.norm(after), V.norm(s))) if x != y), min(len(after), len(s))); rec["first_diff"] = k
                except Exception as e:
                    rec.update(status="harness_exception", reasons=[repr(e)[:300]], **{"pass": False, "false_success": False})
                finally:
                    try: d.call({"cmd": "policy_revoke", "pid": pid})
                    except Exception: pass
                    subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)
                ev = fgguard.EV[e0:]; rec.update(fg_changes=len(ev), steals=sum(1 for x in ev if x["steal"]))
                out.write(json.dumps(rec, ensure_ascii=False) + "\n"); out.flush(); print(rec["id"], rec["chars"], rec["status"], rec.get("reasons"), rec.get("oracle_ok"), rec.get("wall_ms"), flush=True)
    finally:
        d.close(); out.close()
    R = [json.loads(l) for l in open(a.out, encoding="utf8")]
    print("pass %d/%d false_success %d steals %d fg_changes %d" % (sum(1 for r in R if r.get("pass")), len(R), sum(1 for r in R if r.get("false_success")), sum(r.get("steals", 0) for r in R), sum(r.get("fg_changes", 0) for r in R)))
main()
