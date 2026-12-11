"""M5 / dev#12 holdout v3: REAL apps (Notepad, WordPad, Paint incl. shape gallery via the app's UIA Invoke, chrome-test local page). NEW list (seed 990,
chrome seed 991), frozen (sha256) before the first run. Reuses the v2 runner/oracles (m10_holdout_v2) unchanged; only the task list is new.
  gen : python bench/m12_holdout_v3.py gen     -> bench/holdout/holdout_v3.json + .sha256 (ONCE, before any v3 run)
  run : python bench/m12_holdout_v3.py run --out reports/raw/m12_holdout_v3_run1.jsonl
Excluded (documented, not silently dropped): Calculator, Explorer, Settings (launch steals the foreground, see PROGRESS dev#12 item 2)."""
import argparse, hashlib, json, os, random, sys
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import m10_holdout_v2 as V
def _comtypes_selected(pid, ctype, name):
    """FIX after v3 run1: the v2 PowerShell oracle (managed System.Windows.Automation) cannot see the ribbon elements (MISSING for every
    ribbon task, before and after; found in v3 run1). Independent oracle = separate native IUIAutomation client (m11_uia_oracle)."""
    import m11_uia_oracle as O
    r = O.is_selected(pid, ctype, name)
    return "MISSING" if r is None else ("True" if r is True else ("False" if r is False else str(r)))
if os.environ.get("V3_ORACLE", "comtypes") == "comtypes": V.ps_selected = _comtypes_selected
ROOT = V.ROOT; LIST = ROOT + r"\bench\holdout\holdout_v3.json"; SHA = ROOT + r"\bench\holdout\holdout_v3.sha256"
SHAPES = ["\u041e\u0432\u0430\u043b", "\u041f\u0440\u044f\u043c\u043e\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "\u0422\u0440\u0435\u0443\u0433\u043e\u043b\u044c\u043d\u0438\u043a", "\u0420\u043e\u043c\u0431", "\u0421\u0435\u0440\u0434\u0446\u0435", "\u041b\u0438\u043d\u0438\u044f", "\u041f\u044f\u0442\u0438\u043a\u043e\u043d\u0435\u0447\u043d\u0430\u044f \u0437\u0432\u0435\u0437\u0434\u0430", "\u041c\u043e\u043b\u043d\u0438\u044f"]
TABS_W = ["\u0412\u0438\u0434", "\u0413\u043b\u0430\u0432\u043d\u0430\u044f"]
def gen_tasks(seed):
    rng = random.Random(seed); T = []
    def val(t):
        v = t.replace("{n}", str(rng.randint(100, 999)))
        return v if "%d" not in v else v % rng.randint(10, 99)
    npv = [(n, val(t)) for n, t in V.NP]; rng.shuffle(npv)
    for i, (n, v) in enumerate(npv[:16]):
        T.append(dict(id="V3-notepad-%03d" % i, app="notepad", name="np_" + n, kind="success", sel={"role": "Edit"}, value=v, oracle="edit"))
    for j in range(4):
        T.append(dict(id="V3-notepad-%03d" % (16 + j), app="notepad", name="np_refuse_%d" % j, kind="refuse",
                      sel=[{"role": "Edit", "name": "Missing%d" % rng.randint(10, 99)}, {"automation_id": "absent_%d" % rng.randint(10, 99), "role": "Edit"}, {"role": "Button", "name": "\u041d\u0435\u0442 \u043a\u043d\u043e\u043f\u043a\u0438 %d" % rng.randint(10, 99)}, {"role": "CheckBox", "name": "Nope%d" % rng.randint(10, 99)}][j],
                      value="must not appear %d" % rng.randint(10, 99), oracle="edit"))
    wpv = [(n, val(t)) for n, t in V.NP if n != "one_char"]; rng.shuffle(wpv)
    for i, (n, v) in enumerate(wpv[:12]):
        T.append(dict(id="V3-wordpad-%03d" % i, app="wordpad", name="wp_" + n, kind="success", sel={"role": "Document"}, value=v, oracle="rich"))
    for j in range(3):
        T.append(dict(id="V3-wordpad-%03d" % (12 + j), app="wordpad", name="wp_refuse_%d" % j, kind="refuse",
                      sel=[{"role": "Document", "name": "Absent%d" % rng.randint(10, 99)}, {"automation_id": "absent_%d" % rng.randint(10, 99), "role": "Document"}, {"role": "ComboBox", "name": "Nope%d" % rng.randint(10, 99)}][j],
                      value="must not appear %d" % rng.randint(10, 99), oracle="rich"))
    for k in range(5):
        T.append(dict(id="V3-wordpad-%03d" % (15 + k), app="wordpad", name="wp_zoom_%d" % k, kind="success", sel={"role": "Slider"}, value=None, oracle="slider"))
    for k in range(4):
        T.append(dict(id="V3-wordpad-%03d" % (20 + k), app="wordpad", name="wp_tab_%d" % k, kind="success", sel={"role": "TabItem", "name": TABS_W[k % 2]}, value=None, oracle="ps_tab"))
    sh = SHAPES[:]; rng.shuffle(sh)
    for k in range(8):
        T.append(dict(id="V3-paint-%03d" % k, app="paint", name="pt_shape_%s" % sh[k], kind="success", sel={"role": "ListItem", "name": sh[k]}, value=None, oracle="ps_item"))
    for k in range(4):
        T.append(dict(id="V3-paint-%03d" % (8 + k), app="paint", name="pt_tab_%d" % k, kind="success", sel={"role": "TabItem", "name": TABS_W[k % 2]}, value=None, oracle="ps_tab"))
    for k in range(2):
        T.append(dict(id="V3-paint-%03d" % (12 + k), app="paint", name="pt_refuse_%d" % k, kind="refuse", sel=[{"role": "TabItem", "name": "Absent%d" % rng.randint(10, 99)}, {"role": "ListItem", "name": "NoShape %d" % rng.randint(10, 99)}][k], value=None, oracle="ps_tab"))
    return T
if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("mode"); ap.add_argument("--out"); a = ap.parse_args()
    if a.mode == "gen":
        assert not os.path.exists(LIST), "v3 list already frozen"
        T = gen_tasks(990); blob = json.dumps(dict(chrome_seed=991, tasks=T), ensure_ascii=False, indent=1, sort_keys=True)
        open(LIST, "w", encoding="utf8").write(blob); open(SHA, "w").write(hashlib.sha256(blob.encode("utf8")).hexdigest()); print(len(T), "real-app tasks + the chrome-test tasks of seed 991", open(SHA).read())
    elif a.mode == "run":
        blob = open(LIST, encoding="utf8").read(); assert hashlib.sha256(blob.encode("utf8")).hexdigest() == open(SHA).read().strip(), "holdout v3 list changed after it was frozen"
        L = json.loads(blob); V.run_list(L["tasks"], a.out, set(), L["chrome_seed"])
        rows = [l for l in open(a.out, encoding="utf8")]; open(a.out, "w", encoding="utf8").write("".join(l.replace('"V2-chrome-', '"V3-chrome-') for l in rows)); V.summarize(a.out)
