import sys, json; sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__))); sys.argv += ["x"]
from r3_lib import *
SK = ROOT + r"\target\release\cua-skill.exe"
aud = ROOT + r"\build\r3\learn_audit.jsonl"
if os.path.exists(aud): os.remove(aud)
wait_idle()
d = Daemon("r3n%d" % os.getpid(), audit=aud, fault=False); pids = []
try:
    pid = launch(APPS["wordpad"]); pids.append(pid); time.sleep(3.5); d.allow(pid)
    pipe = d.pipe.split("\\")[-1]
    def run(action, prm):
        subprocess.run([SK, "run", "--app", "wordpad", "--action", action, "--params", json.dumps(prm), "--window-title", "WordPad", "--pipe", pipe, "--dir", ROOT + r"\skills"], capture_output=True)
    for t in ["alpha beta gamma", "red green blue", "one two three", "north south east"]:
        run("set_text", {"text": t})
        w = t.split()[1]
        run("format_text", {"text": w, "bold": True})
        run("format_text", {"text": w, "italic": True})
    p = subprocess.run([ROOT + r"\target\release\cua-learn.exe", "--audit", aud, "--out", ROOT + r"\skills\candidates", "--replay", "--pipe", pipe, "--scratch", ROOT + r"\build\learn"], capture_output=True, text=True, encoding="utf-8")
    print(p.stdout[-1500:], p.stderr[-600:])
finally:
    for q in pids: subprocess.run(["taskkill", "/PID", str(q), "/T", "/F"], capture_output=True)
    d.close()
