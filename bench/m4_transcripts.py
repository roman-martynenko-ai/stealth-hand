"""Summarise claude -p transcripts of the m4 runs: per task, the ordered list of tool calls (name + short arg digest) and sizes of tool results."""
import json, glob, os, sys
D = os.path.expanduser("~/.claude-orchestrator/projects/E--CUA-Runtime-build-m4-cwd/")
rows = [json.loads(l) for l in open(sys.argv[1], encoding="utf8")]
detail = len(sys.argv) > 2
for r in rows:
    f = D + r["session_id"] + ".jsonl"
    if not os.path.exists(f): print(r["task"], "no transcript"); continue
    calls = []; sizes = {}
    for l in open(f, encoding="utf8"):
        d = json.loads(l); m = d.get("message") or {}; c = m.get("content")
        if not isinstance(c, list): continue
        for b in c:
            if b.get("type") == "tool_use":
                inp = b["input"]; nm = b["name"].replace("mcp__cua__", "")
                dig = inp.get("action") or inp.get("op") or ""
                if nm == "cua_run":
                    prog = inp.get("program") or inp
                    steps = prog.get("steps") if isinstance(prog, dict) else None
                    dig = "steps=" + ",".join(s.get("op", "?") for s in (steps or []))
                calls.append((nm, dig, b["id"]))
            elif b.get("type") == "tool_result":
                cc = b.get("content"); n = len(json.dumps(cc)) if cc is not None else 0; sizes[b.get("tool_use_id")] = n
    if detail: print(r["task"], r["kind"], "turns", r["num_turns"], [(n, d, sizes.get(i)) for n, d, i in calls])
    else:
        from collections import Counter
        print(r["task"], r["kind"], "turns", r["num_turns"], "wall", r["wall_s"], dict(Counter(n for n, _, _ in calls)), "res_bytes", sum(sizes.values()))
