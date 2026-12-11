import fgguard
import json, os, shutil, subprocess, sys, time
from websockets.sync.client import connect
ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))); CHROME = r"C:\Program Files\Google\Chrome\Application\chrome.exe"
prof = ROOT + r"\chrome-test\launch_prof"; shutil.rmtree(prof, ignore_errors=True)
args = [CHROME, f"--user-data-dir={prof}", "--remote-debugging-port=0", "--no-startup-window", "--window-position=-3000,0", "--window-size=800,600", "--force-renderer-accessibility", "--no-first-run", "--no-default-browser-check"]
si = subprocess.STARTUPINFO(); si.dwFlags |= 1; si.wShowWindow = 7
p = subprocess.Popen(args, startupinfo=si, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); fgguard.own(p.pid)
f = prof + r"\DevToolsActivePort"; t = time.time()
while time.time() - t < 30 and not os.path.exists(f): time.sleep(0.2)
port, path = open(f).read().split()[:2]; time.sleep(1.0)
print("process up, events:", len(fgguard.EV), flush=True)
ws = connect(f"ws://127.0.0.1:{port}{path}")
ws.send(json.dumps(dict(id=1, method="Target.createTarget", params=dict(url="about:blank", newWindow=True, background=True, left=-3000, top=0, width=800, height=600))))
print(ws.recv()[:200], flush=True); time.sleep(2.5)
print("after window, events:", fgguard.EV, flush=True)
subprocess.run(["taskkill", "/PID", str(p.pid), "/T", "/F"], capture_output=True)
