"""OCR bench (no input): capture a CanvasFixture window n times; full-window vs search-ROI. Raw -> reports/raw/m6_ocr.jsonl"""
import json, os, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from m3_vision import hwnd_of, ROOT, EXE, VIS
out = open(os.path.join(ROOT, "reports", "raw", "m6_ocr.jsonl"), "w", encoding="utf8")
for seed in (111, 112, 113):
    d = os.path.join(ROOT, "build", "runs", f"ocr_s{seed}_{int(time.time()*1000)}"); os.makedirs(d, exist_ok=True)
    p = subprocess.Popen([EXE, "--seed", str(seed), "--dir", d])
    for _ in range(100):
        if os.path.exists(d + r"\manifest.json") and hwnd_of(p.pid): break
        time.sleep(0.1)
    time.sleep(0.4); man = json.load(open(d + r"\manifest.json", encoding="utf8")); h = hwnd_of(p.pid)
    label = [b["label"] for b in man["buttons"] if b["enabled"]][0]
    for mode, extra in (("full", []), ("roi", ["--search-roi-frac", "0,0,1,0.8"])):
        r = subprocess.run([VIS, "bench-ocr", str(h), label, "--n", "40"] + extra, capture_output=True, text=True, timeout=300)
        try: res = json.loads(r.stdout)
        except Exception: res = {"err": r.stderr[-300:]}
        out.write(json.dumps({"seed": seed, "mode": mode, "label": label, **res}) + "\n"); out.flush(); print(seed, mode, res)
    p.terminate()
