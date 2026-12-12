import sys, os, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__))); os.environ["CUA_FG_ABORT"]="0"
import fgguard, baseline as B
from cuaclient import Daemon, prog
if fgguard.user_idle_s()<120: print("idle"); sys.exit()
d=Daemon("r1pc%d"%os.getpid()); fx=B.Fixture(9,"r1pc")
try:
    d.allow(fx.pid); wid="w%d"%fx.hwnd; tb=fx.man["textbox"]
    ch=0; n=12
    for i in range(n):
        pass
        r=d.run(prog(wid,[{"id":"s1","op":"set_value","target":{"automation_id":tb["id"]},"value":"pc%d"%i,"expect":{"value_equals":"pc%d"%i}}],proof="auto",delivery="background"))
        st=(r.get("steps") or r.get("results") or [{}])[0]; p=st.get("proof")
        if p and p.get("changed"): ch+=1
        else: print("miss",i,p)
        if i==0: print(str(p)[:200])
    print("proof changed",ch,"of",n,"steals",sum(1 for e in fgguard.EV if e.get("steal")))
finally:
    fx.close(); d.close()
