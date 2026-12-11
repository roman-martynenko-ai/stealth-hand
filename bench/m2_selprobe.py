"""Does UIA SelectionItem.Select() notify the app? Same probe on WinForms (MSAA proxy) and WPF (native UIA);
oracle = fixture state.json written by the app's own SelectedIndexChanged/SelectionChanged handlers.
Also the negative control for our oracle: a UIA-only select where UIA says IsSelected=true but the app did not change."""
import json, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B

def probe(exe, seed, tag):
    B.FIXTURE = exe
    fx = B.Fixture(seed, tag)
    try:
        items = fx.man["list"]["items"]; res = []
        for it in items[2:5]:
            st0 = fx.state()
            out = subprocess.run([(__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\target\release\cua-uia-profile.exe"), str(fx.hwnd), "--uia-only-select", it], capture_output=True, timeout=60).stdout.decode().strip()
            time.sleep(0.4); st = fx.state()
            r = json.loads(out)
            if r.get("found") and "uia_is_selected" not in r: r["uia_is_selected"] = None
            r.update(item=it, app_list_before=st0.get("values", {}).get("list"), app_list_after=st.get("values", {}).get("list"),
                     app_notified=st.get("values", {}).get("list") == it, oracle_catches_false_success=bool(r.get("uia_is_selected") and st.get("values", {}).get("list") != it))
            res.append(r)
        return res
    finally:
        fx.close()

if __name__ == "__main__":
    out = open(sys.argv[1], "w", encoding="utf8")
    for name, exe in (("winforms", (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\Fixture.exe")), ("wpf", (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\FixtureWpf.exe"))):
        for seed in (401, 402):
            for r in probe(exe, seed, "sel" + name):
                r.update(toolkit=name, seed=seed); out.write(json.dumps(r) + "\n"); print(r, flush=True)
