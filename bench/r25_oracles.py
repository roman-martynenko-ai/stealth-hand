"""Independent oracles for set B (r25). None of them reads anything from a tool under test: WM_GETTEXT of the app's edit control, the calc display control,
files written to disk, PNG pixels (PIL), and the fixture page's own POSTs to the harness-side oracle server. `python bench/r25_oracles.py` = offline self-test (no GUI)."""
import ctypes, datetime, json, os, re, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
u32 = ctypes.windll.user32
def norm(s): return None if s is None else s.replace("\r\n", "\n").replace("\r", "\n")
def _lines(s):
    ls = norm(s).split("\n"); return ls[:-1] if ls and ls[-1] == "" else ls
def app_text(app, pid):
    import m10_holdout_v2 as V
    return V.win_text(pid, "edit" if app == "notepad" else "richedit50w")
def calc_display(pid):
    res = []; EP = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def top(h, _):
        p = ctypes.c_ulong(); u32.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(p))
        if p.value == pid:
            def ch(c, _):
                if u32.GetDlgCtrlID(ctypes.c_void_p(c)) == 150:
                    b = ctypes.create_unicode_buffer(128); u32.SendMessageW(ctypes.c_void_p(c), 0x0D, 128, b); res.append(b.value.strip())
                return True
            u32.EnumChildWindows(ctypes.c_void_p(h), EP(ch), 0)
        return True
    u32.EnumWindows(EP(top), 0); return res[0] if res else None
def _read(p):
    try: return open(p, "rb").read()
    except OSError: return None
def _png(p):
    from PIL import Image
    try: return Image.open(p).convert("RGB")
    except Exception: return None

def _rtf_walk(s):
    """Yield (char, bold) for the document text of an RTF string (groups, \\b / \\b0, \\par, skips destinations)."""
    i, n, bold, stack, skip = 0, len(s), False, [], 0
    while i < n:
        c = s[i]
        if c == "{": stack.append((bold, skip)); i += 1; continue
        if c == "}": bold, skip = stack.pop() if stack else (False, 0); i += 1; continue
        if c == "\\":
            m = re.match(r"\\([a-zA-Z]+)(-?\d+)? ?", s[i:])
            if m:
                w, arg = m.group(1), m.group(2)
                if w == "b": bold = arg != "0"
                elif w in ("fonttbl", "colortbl", "stylesheet", "info", "generator", "pict", "listtable"): skip = 1
                elif w in ("par", "line") and not skip: yield ("\n", bold)
                i += m.end(); continue
            if s[i + 1:i + 2] == "*": skip = 1; i += 2; continue
            if s[i + 1:i + 2] == "'": i += 4; continue
            i += 2; continue
        if c in "\r\n": i += 1; continue
        if not skip: yield (c, bold)
        i += 1

def _rtf_bold_text(s): return "".join(c if b else " " for c, b in _rtf_walk(s))
def _rtf_plain(s): return "".join(c for c, _ in _rtf_walk(s))

def check(t, ctx):
    """t = task dict; ctx = dict(pid, answer (text after RESULT: ANSWER or None), events (oracle-server posts)). Returns (ok, detail)."""
    ck = t["check"]; k = ck[0]; app = t["app"]; ans = ctx.get("answer")
    if k in ("text_eq", "lines_eq", "rich_eq", "time_date_prefix", "answer_unchanged", "answer_rich_unchanged", "refuse_text", "refuse_rich"):
        txt = app_text(app, ctx["pid"])
        if txt is None: return False, "no text control"
        n = norm(txt)
        if k == "text_eq": return n == norm(ck[1]), n[:80]
        if k == "rich_eq": return n == ck[1], n[:80]
        if k == "lines_eq": return _lines(txt) == ck[1], n[:80]
        if k in ("refuse_text", "refuse_rich"): return n == norm(ck[1]), n[:80]
        if k in ("answer_unchanged", "answer_rich_unchanged"): return bool(ans) and ck[1] in ans and n == norm(ck[2]), n[:60] + "|" + str(ans)[:30]
        if k == "time_date_prefix":
            i = n.find(ck[1]); pre = n[:i] if i >= 0 else ""
            return i > 0 and n.count(ck[1]) == 1 and n[i:] == ck[1] and bool(re.search(r"\d{1,2}[:.]\d{2}", pre)) and str(datetime.date.today().year) in pre, n[:80]
    if k == "file_lines":
        b = _read(ck[1])
        if b is None: return False, "file missing"
        ls = _lines(b.decode("utf-8-sig", "replace")); return ls == ck[2], str(ls)[:80]
    if k in ("rtf_has", "rtf_bold", "rtf_center"):
        b = _read(ck[1])
        if b is None: return False, "file missing"
        s = b.decode("latin-1")
        if k == "rtf_has": return ck[2] in s, "len%d" % len(s)
        if k == "rtf_bold":   # r27D: parse bold state (old regex missed "\\b\\f0\\fs22 WORD\\b0" and failed correct files)
            bt = _rtf_bold_text(s); return (ck[2] in bt and ck[3] not in bt and ck[3] in _rtf_plain(s)), "bold=%r" % bt[:40]
        def centered(ph):
            i = s.find(ph)
            if i < 0: return None
            seg = s[:i]; seg = seg[max(seg.rfind("\\pard"), 0):]; return "\\qc" in seg
        c1, c2 = centered(ck[2]), centered(ck[3]); return c1 is True and c2 is False, "%s/%s" % (c1, c2)
    if k in ("png_nonwhite", "png_color", "png_white"):
        im = _png(ck[1])
        if im is None: return False, "png missing/unreadable"
        px = list(im.getdata()); n = len(px)
        if k == "png_nonwhite": c = sum(1 for p in px if min(p) < 235); return c >= ck[2], "nonwhite %d/%d" % (c, n)
        if k == "png_white": c = sum(1 for p in px if min(p) >= 235); return c / n >= ck[2], "white %.4f" % (c / n)
        c = sum(1 for r, g, b in px if r > 200 and g > 200 and b < 110); return c / n >= ck[3], "yellow %.3f" % (c / n)
    if k == "nofile": return not os.path.exists(ck[1]), "exists" if os.path.exists(ck[1]) else "absent"
    if k in ("calc_display", "calc_answer"):
        if k == "calc_display":
            d = calc_display(ctx["pid"])
            return d is not None and re.sub(r"[^\d-]", "", d) == ck[1], str(d)
        return bool(ans) and re.sub(r"\D", "", ans) == ck[1], str(ans)
    ev = ctx.get("events") or []
    if k == "no_events": return len(ev) == 0, "events %d" % len(ev)
    if k == "form":
        s = [e for e in ev if e.get("event") == "submit"]; return len(s) == 1 and s[0]["state"] == ck[1], json.dumps(s[-1]["state"] if s else None)[:100]
    if k == "shop":
        s = [e for e in ev if e.get("event") == "checkout"]; st = {a: b for a, b in (s[-1]["state"] if s else {}).items() if b}; return len(s) == 1 and st == ck[1], str(st)
    if k == "shop_answer": return not ev and bool(ans) and ck[1].lower() in ans.lower(), str(ans)[:40]
    if k == "todo":
        s = [e for e in ev if e.get("event") == "state"]; items = [[x["t"], x["d"]] for x in (s[-1]["state"]["items"] if s else [])]; return bool(s) and items == ck[1], str(items)[:100]
    raise ValueError(k)

def _selftest():
    import tempfile; from PIL import Image
    d = tempfile.mkdtemp(prefix="r25st_"); ok = True
    def chk(name, t, ctx, want):
        nonlocal ok; r = check(t, ctx)[0]
        if r != want: ok = False; print("SELFTEST FAIL", name, check(t, ctx))
    f = os.path.join(d, "a.txt"); open(f, "wb").write(b"milk\r\neggs\r\n")
    chk("fl1", dict(app="notepad", check=["file_lines", f, ["milk", "eggs"]]), {}, True); chk("fl2", dict(app="notepad", check=["file_lines", f, ["milk"]]), {}, False)
    r = os.path.join(d, "a.rtf"); open(r, "wb").write(rb"{\rtf1\ansi Status: \b URGENT\b0  please review\par}")
    chk("b1", dict(app="wordpad", check=["rtf_bold", r, "URGENT", "Status:"]), {}, True)
    open(r, "wb").write(rb"{\rtf1\ansi \b Status: URGENT\b0  please review\par}"); chk("b2", dict(app="wordpad", check=["rtf_bold", r, "URGENT", "Status:"]), {}, False)
    open(r, "wb").write(rb"{\rtf1\pard\qc Annual Report\par\pard Prepared by finance\par}"); chk("c1", dict(app="wordpad", check=["rtf_center", r, "Annual Report", "Prepared by finance"]), {}, True)
    open(r, "wb").write(rb"{\rtf1\pard\qc Annual Report\par Prepared by finance\par}"); chk("c2", dict(app="wordpad", check=["rtf_center", r, "Annual Report", "Prepared by finance"]), {}, False)
    p = os.path.join(d, "y.png"); Image.new("RGB", (100, 100), (255, 255, 0)).save(p)
    chk("y1", dict(app="paint", check=["png_color", p, "yellow", 0.8]), {}, True); chk("w1", dict(app="paint", check=["png_white", p, 0.999]), {}, False); chk("n1", dict(app="paint", check=["png_nonwhite", p, 150]), {}, True)
    im = Image.new("RGB", (100, 100), (255, 255, 255)); im.save(p); chk("w2", dict(app="paint", check=["png_white", p, 0.999]), {}, True); chk("n2", dict(app="paint", check=["png_nonwhite", p, 150]), {}, False)
    chk("nf", dict(app="paint", check=["nofile", os.path.join(d, "none.png")]), {}, True)
    form = dict(name="O", email="e", topic="Support", message="", copy=False)
    chk("f1", dict(app="chrome", check=["form", form]), dict(events=[dict(event="submit", state=form)]), True); chk("f2", dict(app="chrome", check=["form", form]), dict(events=[]), False)
    chk("ne", dict(app="chrome", check=["no_events"]), dict(events=[]), True)
    chk("s1", dict(app="chrome", check=["shop", {"Blue mug": 2, "Notebook": 1}]), dict(events=[dict(event="checkout", state={"Blue mug": 2, "Notebook": 1, "Pen set": 0})]), True)
    chk("sa", dict(app="chrome", check=["shop_answer", "Notebook"]), dict(events=[], answer="the notebook ($4)"), True)
    chk("t1", dict(app="chrome", check=["todo", [["a", False], ["b", True]]]), dict(events=[dict(event="state", state=dict(items=[dict(t="a", d=False), dict(t="b", d=True)]))]), True)
    chk("ca", dict(app="calc", check=["calc_answer", "15625"]), dict(answer="156,25"), True); chk("cb", dict(app="calc", check=["calc_answer", "15625"]), dict(answer="156"), False)
    print("SELFTEST", "PASS" if ok else "FAIL"); return ok
if __name__ == "__main__": sys.exit(0 if _selftest() else 1)
