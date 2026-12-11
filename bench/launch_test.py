"""Launch-only foreground test: N launches of each fixture kind; fgguard aborts the whole run on the first steal.
Usage: python bench/launch_test.py --n 20 --kinds winforms,wpf,canvas,chrome --out reports/raw/launch_test.jsonl"""
import fgguard
import argparse, json, os, subprocess, sys, time, shutil
ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__)))
EXE = dict(winforms=ROOT + r"\build\Fixture.exe", wpf=ROOT + r"\build\FixtureWpf.exe", canvas=ROOT + r"\build\CanvasFixture.exe")
CHROME = r"C:\Program Files\Google\Chrome\Application\chrome.exe"
ap = argparse.ArgumentParser(); ap.add_argument("--n", type=int, default=20); ap.add_argument("--kinds", default="winforms,wpf,canvas,chrome"); ap.add_argument("--out", required=True)
a = ap.parse_args(); out = open(a.out, "a", encoding="utf8")
for kind in a.kinds.split(","):
    for i in range(a.n):
        ev0 = len(fgguard.EV); t = time.time()
        if kind == "chrome":
            prof = ROOT + r"\chrome-test\launch_prof"; shutil.rmtree(prof, ignore_errors=True)
            args = [CHROME, f"--user-data-dir={prof}", "--headless=new", "--remote-debugging-port=0", "--start-minimized", "--window-position=-3000,0", "--window-size=800,600", "--no-first-run", "--no-default-browser-check", "about:blank"]
            if os.environ.get("CHROME_METHOD"):  # headed via bench/chrome_headed.py (a / amin / b / c)
                import chrome_headed
                class _P: pass
                p = _P(); p.pid, _port, _path = chrome_headed.launch(prof, os.environ["CHROME_METHOD"])
            elif os.environ.get("CHROME_HEADED") == "1":  # headed, non-minimized, off-screen, launched via WMI (parent = WmiPrvSE, no activation privilege)
                args = [x for x in args if x not in ("--headless=new", "--start-minimized")]
                cmd = " ".join('"%s"' % x if (" " in x or "\\" in x) else x for x in args)
                ps = "(Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; CurrentDirectory='%s'}).ProcessId" % (cmd.replace("'", "''"), ROOT + r"\chrome-test")
                rr = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60); assert rr.stdout.strip(), rr.stderr[:300]
                class _P: pass
                p = _P(); p.pid = int(rr.stdout.split()[-1])
            else:
                si = subprocess.STARTUPINFO(); si.dwFlags |= 1; si.wShowWindow = 7
                p = subprocess.Popen(args, startupinfo=si, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        else:
            d = ROOT + rf"\build\runs\launch_{kind}_{i}_{int(t*1000)}"; os.makedirs(d, exist_ok=True)
            if os.environ.get("LAUNCH_VIA") == "wmi":  # same path as m7_background.NPFixture
                cmd = '"%s" --seed %d --dir "%s" --noact' % (EXE[kind], 900 + i, d)
                ps = "(Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='%s'; CurrentDirectory='%s'}).ProcessId" % (cmd, ROOT + r"\build")
                rr = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=60); assert rr.stdout.strip(), rr.stderr[:300]; pid = int(rr.stdout.split()[-1])
                class _P: pass
                p = _P(); p.pid = pid
            else:
                p = subprocess.Popen([EXE[kind], "--seed", str(900 + i), "--dir", d, "--noact"])
        fgguard.own(p.pid)
        time.sleep(2.5 if kind == "chrome" else 1.2)
        evs = fgguard.EV[ev0:]
        out.write(json.dumps(dict(kind=kind, i=i, fg_events=len(evs), steals=sum(e["steal"] for e in evs), method=os.environ.get('CHROME_METHOD'), ev=[(e['exe'],e['pid'],e.get('attributed'),round(e['input_age_s'],1)) for e in evs], wins=(len(chrome_headed._windows_of(p.pid)) if kind=='chrome' and os.environ.get('CHROME_METHOD') else None))) + "\n"); out.flush()
        subprocess.run(["taskkill", "/PID", str(p.pid), "/T", "/F"], capture_output=True); time.sleep(0.3)
print("launch test finished")
