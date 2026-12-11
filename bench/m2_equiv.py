"""Equivalence gate: fast/cached resolve path == slow full walk, randomised, on WinForms and WPF fixtures
(state mutated between resolves by the runtime's own actions). Usage: m2_equiv.py <out.jsonl> [iters_per_seed] [seeds]"""
import json, subprocess, sys, time
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import baseline as B

out = sys.argv[1]; iters = int(sys.argv[2]) if len(sys.argv) > 2 else 150; seeds = [int(x) for x in (sys.argv[3] if len(sys.argv) > 3 else "501,502,503,504").split(",")]
summ = []
import os
TK = os.environ.get("EQ_TOOLKITS", "winforms,wpf").split(",")
def tkf(*t): return [x for x in t if x[0] in TK]
for name, exe in tkf(("winforms", (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\Fixture.exe")), ("wpf", (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\FixtureWpf.exe"))):
    B.FIXTURE = exe
    for seed in seeds:
        fx = B.Fixture(seed, "eq" + name)
        try:
            f = f"{out}.{name}.{seed}.tmp"
            r = subprocess.run([(__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\equiv\cua-uia-equiv.exe"), str(fx.hwnd), str(iters), str(seed), f], capture_output=True, timeout=1200).stdout.decode().strip()
            res = json.loads(r); rows = [json.loads(l) for l in open(f, encoding="utf8")]
            res.update(toolkit=name, seed=seed, resolves=len(rows), errors=sum("error" in x for x in rows),
                       by_kind={k: sum(1 for x in rows if x.get("kind") == k) for k in sorted({x.get("kind") for x in rows})})
            summ.append(res); print(res, flush=True)
            with open(out, "a", encoding="utf8") as o:
                for x in rows:
                    if not x.get("same", True) or "error" in x: o.write(json.dumps(dict(x, toolkit=name, seed=seed)) + "\n")
        finally:
            fx.close()
tot = sum(s["resolves"] for s in summ); mis = sum(s["mismatches"] for s in summ)
with open(out + ".summary.json", "w") as o: json.dump(dict(total_resolves=tot, mismatches=mis, hits=sum(s["hits"] for s in summ), misses=sum(s["misses"] for s in summ), runs=summ), o, indent=1)
print("TOTAL resolves", tot, "mismatches", mis)
