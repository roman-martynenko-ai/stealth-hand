"""Python client for the CUA daemon (named pipe, JSON lines) + daemon process management."""
import json, os, subprocess, time
import os as _o, sys as _s; _s.path.insert(0, _o.path.dirname(_o.path.abspath(__file__))); import fgguard

ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__)))
REL = ROOT + r"\target\release"
now = time.perf_counter


class Daemon:
    def __init__(self, name, audit=None, fault=True, exe=None):
        self.pipe = r"\\.\pipe\\" + name
        self.audit = audit
        args = [exe or REL + r"\cua-daemon.exe", "--pipe", name]
        if audit:
            args += ["--audit", audit]
        if fault:
            args += ["--fault-injection"]
        self.p = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.f = None
        t = now()
        while now() - t < 5:
            try:
                self.f = open(self.pipe, "r+b", buffering=0)
                break
            except OSError:
                time.sleep(0.05)
        if self.f is None:
            raise RuntimeError("daemon pipe not available")

    def call(self, req, f=None):
        f = f or self.f
        f.write((json.dumps(req) + "\n").encode())
        buf = b""
        while not buf.endswith(b"\n"):
            c = f.read(65536)
            if not c:
                raise RuntimeError("pipe closed")
            buf += c
        return json.loads(buf)

    def new_conn(self):
        return open(self.pipe, "r+b", buffering=0)

    def close(self):
        try:
            if self.f:
                self.call({"cmd": "shutdown"})
        except Exception:
            pass
        try:
            self.p.wait(5)
        except Exception:
            self.p.kill()

    # convenience
    def allow(self, pid):
        return self.call({"cmd": "policy_allow", "pid": pid})

    def windows(self):
        return self.call({"cmd": "windows"})["data"]["windows"]

    def observe(self, win, n=4000):
        return self.call({"cmd": "observe", "session": "s", "window": win, "max_nodes": n})

    def run(self, prog, f=None):
        r = self.call({"cmd": "run", **prog}, f)
        return r


def prog(win, steps, session="s", **kw):
    p = {"version": 1, "session": session, "target_window": win, "steps": steps}
    p.update(kw)
    return p
