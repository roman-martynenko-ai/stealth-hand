import sys, os, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__))); os.environ["CUA_FG_ABORT"]="0"
import fgguard, baseline as B
from cuaclient import Daemon
now=time.perf_counter
if fgguard.user_idle_s()<120: print("idle", fgguard.user_idle_s()); sys.exit()
d=Daemon("r1prof%d"%os.getpid())
B.FIXTURE=(__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\Fixture.exe")
fx=B.Fixture(7,"r1prof")
try:
    d.allow(fx.pid); wid="w%d"%fx.hwnd
    def t(req,n=15):
        v=[]
        for _ in range(n):
            a=now(); r=d.call(req); v.append((now()-a)*1000)
        v.sort(); return round(v[len(v)//2],1), r
    p,r=t({"cmd":"view","session":"s","window":wid,"marks":False,"region":[0,0,16,16]}); print("view tiny region no marks p50",p, str(r)[:80])
    p,r=t({"cmd":"view","session":"s","window":wid,"marks":False}); print("view full no marks p50",p)
    p,r=t({"cmd":"view","session":"s","window":wid,"marks":True}); print("view full marks p50",p)
    p,r=t({"cmd":"observe","session":"s","window":wid,"max_nodes":4000}); print("observe p50",p)
finally:
    fx.close(); d.close()
