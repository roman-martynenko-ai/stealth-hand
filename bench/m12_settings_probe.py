"""dev#12: Settings via IApplicationActivationManager (AUMID) under the fg monitor (steal aborts = recorded result)."""
import subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard; fgguard.start()
r = subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\bench\m12_uwp_launch.ps1"), "-Aumid", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", "-Secs", "4"], capture_output=True, text=True)
print(r.stdout[-300:], flush=True); time.sleep(1)
print([(e["exe"], e["cls"], e["steal"], e["title"]) for e in fgguard.EV])
