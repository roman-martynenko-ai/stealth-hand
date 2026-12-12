"""PUSHKA round 2 live checks: select_text (UIA TextPattern + rich-edit message route), format predicates, key sequences.
Controls: WinForms RichTextBox/TextBox, WPF RichTextBox/TextBox (own fixtures with oracle state.json), Notepad (EM_GETSEL oracle).
GUI only when user idle >= 120 s; background delivery only; fgguard counts foreground steals. Usage: r2_live.py <out.json>"""
import sys, os, json, time, ctypes, subprocess, statistics
from ctypes import wintypes
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
os.environ.setdefault("CUA_FG_ABORT", "0")
import fgguard
from cuaclient import Daemon, prog
OUT = sys.argv[1]
u32 = ctypes.windll.user32
now = time.perf_counter
R = {"controls": {}}
def idle_ok(): return fgguard.user_idle_s() >= 120
def steals(): return len([e for e in fgguard.EV if e["steal"]])
def pct(v, q):
    v = sorted(v); return round(v[min(len(v) - 1, int(len(v) * q))], 1) if v else None

def hwnd_of_pid(pid):
    res = []
    EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def cb(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(h, ctypes.byref(p))
        if p.value == pid and u32.GetWindow(h, 4) == 0 and u32.IsWindowVisible(h): res.append(h)
        return True
    for _ in range(100):
        u32.EnumWindows(EP(cb), 0)
        if res: return res[0]
        time.sleep(0.1)
    return None

def launch(exe, args, wait_title=None):
    import tempfile
    d = os.path.join((__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\runs"), "r2_%d" % int(time.time() * 1000)); os.makedirs(d, exist_ok=True)
    p = subprocess.Popen([exe] + [a.replace("{dir}", d) for a in args])
    fgguard.own(p.pid)
    for _ in range(200):
        if os.path.exists(d + r"\state.json"): break
        time.sleep(0.05)
    return p, d

def state(d):
    for _ in range(5):
        try: return json.load(open(d + r"\state.json", encoding="utf8"))
        except Exception: time.sleep(0.05)
    return {}

def nl(s): return s.replace("\r\n", "\n").replace("\r", "\n")

def occ(text, sub, n):
    i = -1
    for _ in range(n):
        i = text.find(sub, i + 1 if i < 0 else i + len(sub))
        if i < 0: return None
    return i

def run_sel(d, wid, tgt, text, nth):
    st = {"id": "s1", "op": "select_text", "target": tgt, "value": text}
    if nth: st["nth"] = nth
    t = now(); r = d.run(prog(wid, [st], delivery="background", proof="off")); ms = (now() - t) * 1000
    s = (r.get("data", r).get("steps") or [{}])[0]
    return ms, s

def sel_cases(ctl_text):
    cases = [("two", 1), ("two", 2), ("two", 3), ("BOLDWORD", None), ("ITALWORD", 1), ("one", 2), ("REDWORD", 1), ("nothere", 1)]
    return cases

def control_stage(d, wid, tgt, oracle_sel, full_text, formats=None, tag=""):
    """oracle_sel(): current selected text read from the app itself (independent of the runtime)."""
    out = {"cases": [], "lat_ms": []}; s0 = steals(); ok = 0; n = 0
    for text, nth in sel_cases(full_text):
        if not idle_ok(): out["aborted_idle"] = True; break
        ms, s = run_sel(d, wid, tgt, text, nth)
        want_found = occ(nl(full_text), text, nth or 1) is not None
        time.sleep(0.15); got = nl(oracle_sel() or "") if oracle_sel else text
        if want_found:
            good = s.get("status") == "verified_success" and got == text
        else:
            good = s.get("status") in ("failed", "blocked") and s.get("reason", "").find("occurrence_not_found") >= 0
        n += 1; ok += 1 if good else 0; out["lat_ms"].append(round(ms, 1))
        out["cases"].append({"text": text, "nth": nth, "status": s.get("status"), "reason": s.get("reason"), "backend": s.get("backend"), "pattern": s.get("pattern") or s.get("evidence_pattern"), "evidence": str(s.get("evidence"))[-48:], "oracle_sel": got[:30] if oracle_sel else "(none: runtime-only)", "good": good})
    out["select_verified_rate"] = "%d/%d" % (ok, n); out["lat_p50_ms"] = pct(out["lat_ms"], .5); out["lat_p95_ms"] = pct(out["lat_ms"], .95)
    out["steals"] = steals() - s0
    if formats:
        fo = 0; fn = 0; fres = []
        for seg in formats:
            if not idle_ok(): break
            t = seg["text"].strip("\n").strip()
            if len(t) < 4: continue
            want = {"text": t, "bold": seg["bold"], "italic": seg["italic"], "underline": seg["underline"], "font_name": seg["font"], "font_size": seg["size"], "color": seg["color"]}
            r = d.run(prog(wid, [{"id": "f1", "op": "assert", "target": tgt, "predicate": {"format": want}}], delivery="background", proof="off"))
            s = (r.get("data", r).get("steps") or [{}])[0]
            # negative control: flip bold, must NOT match
            neg = dict(want); neg["bold"] = not seg["bold"]
            r2 = d.run(prog(wid, [{"id": "f2", "op": "assert", "target": tgt, "predicate": {"format": neg}, "deadline_ms": 300}], delivery="background", proof="off"))
            s2 = (r2.get("data", r2).get("steps") or [{}])[0]
            good = s.get("status") == "verified_success" and s2.get("status") != "verified_success"
            fn += 1; fo += 1 if good else 0
            fres.append({"text": t, "pos": s.get("status"), "neg": s2.get("status"), "ev": str(s.get("evidence"))[:110]})
        out["format_correct"] = "%d/%d" % (fo, fn); out["format_detail"] = fres[:8]
    return out

def keys_stage(d, wid, tgt, get_keys):
    out = {}; s0 = steals()
    r = d.run(prog(wid, [{"id": "k1", "op": "shortcut", "target": tgt, "keys": "F5 F11 Right Left", "expect": None}], delivery="background", proof="off"))
    s = (r.get("data", r).get("steps") or [{}])[0]; time.sleep(0.3)
    out["seq_unmodified"] = {"status": s.get("status"), "reason": s.get("reason"), "app_saw": (get_keys() or "")[-60:]}
    r = d.run(prog(wid, [{"id": "k2", "op": "shortcut", "target": tgt, "keys": "Right shift+End"}], delivery="background", proof="off"))
    s = (r.get("data", r).get("steps") or [{}])[0]
    out["seq_modified_bg"] = {"status": s.get("status"), "reason": s.get("reason")}
    out["steals"] = steals() - s0
    return out

def main():
    if not idle_ok():
        R["abort"] = "user not idle >=120s (%.0f s)" % fgguard.user_idle_s(); json.dump(R, open(OUT, "w"), indent=1); print(R["abort"]); return
    d = Daemon("r2live%d" % os.getpid(), audit=(__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\r2_audit.jsonl"))
    try:
        for tk, exe in (("winforms", (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\RichFixture.exe")), ("wpf", (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\RichFixtureWpf.exe"))):
            if not idle_ok(): R["controls"][tk] = {"skipped": "idle"}; continue
            p, dr = launch(exe, ["--dir", "{dir}"])
            try:
                d.allow(p.pid); h = hwnd_of_pid(p.pid); wid = "w%d" % h
                man = json.load(open(dr + r"\manifest.json", encoding="utf8"))
                full = "".join(s["text"] for s in man["segments"])
                for ctl in ("rtb", "tb"):
                    tgt = {"automation_id": ctl}
                    ft = full if ctl == "rtb" else state(dr).get("tb", {}).get("text", "")
                    res = control_stage(d, wid, tgt, lambda c=ctl: state(dr).get(c, {}).get("sel"), ft, man["segments"] if ctl == "rtb" else None)
                    if ctl == "tb": res["keys"] = keys_stage(d, wid, tgt, lambda: state(dr).get("keys"))
                    R["controls"]["%s.%s" % (tk, ctl)] = res
            finally:
                p.kill()
        # Notepad (Edit control, EM_GETSEL oracle)
        if idle_ok():
            si = subprocess.STARTUPINFO(); si.dwFlags |= 1; si.wShowWindow = 7
            tf = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\r2_note.txt"); open(tf, "w").write("one two BOLDWORD mid two\r\nline2 one two\r\n")
            p = subprocess.Popen([r"C:\Windows\System32\notepad.exe", tf], startupinfo=si); fgguard.own(p.pid); time.sleep(1.5)
            h = hwnd_of_pid(p.pid)
            if h:
                d.allow(p.pid); ed = u32.FindWindowExW(h, None, "Edit", None)
                def esel():
                    a = wintypes.DWORD(); b = wintypes.DWORD(); u32.SendMessageW(ed, 0xB0, ctypes.byref(a), ctypes.byref(b))
                    buf = ctypes.create_unicode_buffer(4096); u32.SendMessageW(ed, 0xD, 4096, buf)
                    return buf.value[a.value:b.value]
                full = ctypes.create_unicode_buffer(4096); u32.SendMessageW(ed, 0xD, 4096, full)
                R["controls"]["notepad"] = control_stage(d, "w%d" % h, {"role": "Edit"}, esel, full.value)
                R["controls"]["notepad"]["keys"] = None
            p.kill()
        # WordPad (RICHEDIT50W; RTF file with bold/italic/underline/colour/Arial oracle by construction)
        if idle_ok():
            rtf = r"{\rtf1\ansi{\fonttbl{\f0 Segoe UI;}{\f1 Arial;}}{\colortbl;\red255\green0\blue0;}\f0\fs20 one two \b BOLDWORD\b0  mid two \i ITALWORD\i0  mid \ul UNDERWORD\ul0  mid \f1\fs28\cf1 REDWORD\cf0\f0\fs20  end two}"
            tf = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\r2_wp.rtf"); open(tf, "w").write(rtf)
            si = subprocess.STARTUPINFO(); si.dwFlags |= 1; si.wShowWindow = 4
            wpx = r"C:\Program Files\Windows NT\Accessories\wordpad.exe"
            p = subprocess.Popen([wpx, tf], startupinfo=si); fgguard.own(p.pid); time.sleep(2.5)
            h = hwnd_of_pid(p.pid)
            if h:
                d.allow(p.pid)
                segs = [{"text": "one two", "bold": False, "italic": False, "underline": False, "font": "Segoe UI", "size": 10, "color": "000000"},
                        {"text": "BOLDWORD", "bold": True, "italic": False, "underline": False, "font": "Segoe UI", "size": 10, "color": "000000"},
                        {"text": "ITALWORD", "bold": False, "italic": True, "underline": False, "font": "Segoe UI", "size": 10, "color": "000000"},
                        {"text": "UNDERWORD", "bold": False, "italic": False, "underline": True, "font": "Segoe UI", "size": 10, "color": "000000"},
                        {"text": "REDWORD", "bold": False, "italic": False, "underline": False, "font": "Arial", "size": 14, "color": "FF0000"}]
                full = "one two BOLDWORD mid two ITALWORD mid UNDERWORD mid REDWORD end two"
                rich = [c for c in __import__("json").loads(json.dumps(d.observe("w%d" % h).get("data", {}).get("nodes", []))) if c.get("role") in ("Document", "Edit")]
                R["controls"]["wordpad_nodes"] = [(c.get("role"), c.get("automation_id"), c.get("class_name")) for c in rich][:3]
                tg = {"role": rich[0]["role"]} if rich else {"role": "Document"}
                if rich and rich[0].get("automation_id"): tg = {"automation_id": rich[0]["automation_id"]}
                R["controls"]["wordpad"] = control_stage(d, "w%d" % h, tg, None, full, segs)
            p.kill()
        R["steals_total"] = steals()
    finally:
        d.close(); json.dump(R, open(OUT, "w"), indent=1, default=str)
if __name__ == "__main__": main()
