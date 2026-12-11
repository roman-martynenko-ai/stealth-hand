"""Minimal MCP stdio client (newline-delimited JSON-RPC). Used by the baseline harness only."""
import fgguard  # noqa: F401
import json, subprocess, threading, time, queue

class MCP:
    def __init__(self, cmd, env=None):
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env, bufsize=0)
        self.q = queue.Queue(); self.id = 0
        self.err = []
        threading.Thread(target=self._rd, daemon=True).start()
        threading.Thread(target=self._re, daemon=True).start()
    def _rd(self):
        for line in iter(self.p.stdout.readline, b''):
            try: self.q.put(json.loads(line))
            except Exception: self.err.append(('badjson', line[:200]))
    def _re(self):
        for line in iter(self.p.stderr.readline, b''):
            self.err.append(line.decode('utf8', 'replace')[:300])
    def _send(self, o):
        self.p.stdin.write((json.dumps(o) + "\n").encode()); self.p.stdin.flush()
    def request(self, method, params=None, timeout=60):
        self.id += 1; i = self.id
        self._send({"jsonrpc": "2.0", "id": i, "method": method, "params": params or {}})
        end = time.time() + timeout
        while time.time() < end:
            try: m = self.q.get(timeout=0.5)
            except queue.Empty: continue
            if m.get('id') == i: return m
        raise TimeoutError(method)
    def init(self):
        r = self.request("initialize", {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "cua-m0-baseline", "version": "0"}})
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        return r
    def tools(self):
        return self.request("tools/list")['result']['tools']
    def call(self, name, args, timeout=60):
        return self.request("tools/call", {"name": name, "arguments": args}, timeout)
    def close(self):
        try: self.p.stdin.close()
        except Exception: pass
        try: self.p.terminate()
        except Exception: pass
