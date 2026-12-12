"""dev#18 item 4b: FLOWER SHOWCASE. Claude (claude -p --model claude-opus-5-5) draws a flower in Paint through OUR MCP only (cua_*), foreground physical route (Op::Stroke).
No scripted art here: the prompt states the goal and the tool facts, Claude plans the shapes. Presence rule: attempt starts only when user idle >= 180 s (the daemon also pauses strokes on human activity).
Usage: python bench/r18_flower.py --attempt N [--idle 180]   -> reports/showcase/flower_N.png + flower_N.transcript.jsonl + flower_N.meta.json"""
import sys, os, json, time, subprocess, shutil, argparse
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
import fgguard, cuaclient as C, m10_holdout_v2 as V
import m16_paint_draw_lib as L
import r18_stroke_gate as G
ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))); SCR = ROOT + r"\build\r18"
TOOLS = ",".join("mcp__cua__" + t for t in ["cua_doctor", "cua_windows", "cua_observe", "cua_resolve", "cua_run", "cua_verify", "cua_status", "cua_stop", "cua_skill"])

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--attempt", type=int, required=True); ap.add_argument("--idle", type=int, default=180); ap.add_argument("--model", default="claude-opus-5-5"); ap.add_argument("--ref", default="")
    ap.add_argument("--max-turns", type=int, default=80); ap.add_argument("--timeout", type=int, default=3600); a = ap.parse_args()
    os.environ["CUA_ALLOW_PHYSICAL"] = "1"; os.environ["CUA_ALLOW_FOREGROUND"] = "1"; os.environ["CUA_FG_ABORT"] = "0"
    G.wait_user_idle("flower%d:start" % a.attempt, a.idle); fgguard.require_physical_ok(min(a.idle, 120))
    os.makedirs(SCR + r"\cwd\.claude\skills\cua", exist_ok=True); shutil.copy(ROOT + r"\.claude\skills\cua\SKILL.md", SCR + r"\cwd\.claude\skills\cua\SKILL.md")
    REFP = SCR + "/cwd/ref.jpg"
    if a.ref: shutil.copy(a.ref, REFP)
    pipe = "r18fl%d" % os.getpid(); mcp = SCR + r"\mcp_flower.json"
    json.dump({"mcpServers": {"cua": {"command": ROOT.replace("\\", "/") + "/target/release/cua-mcp.exe", "args": [], "env": {"CUA_PIPE": pipe, "CUA_SKILLS": (SCR + r"\skills").replace("\\", "/"), "CUA_NO_AUTOSTART": "1"}}}}, open(mcp, "w"))
    d = C.Daemon(pipe, fault=False)
    pid = V.wmi_launch("mspaint.exe", 4); fgguard.own(pid); time.sleep(3); d.allow(pid)
    meta = dict(attempt=a.attempt, model=a.model, pid=pid)
    try:
        win = [w for w in d.windows() if w["pid"] == pid][0]["id"]
        th = G.top_hwnd(pid); meta["front"] = G.bring_front(th)
        import ctypes; ctypes.windll.user32.ShowWindow(ctypes.c_void_p(th), 3); time.sleep(1.2); ctypes.windll.user32.SetForegroundWindow(ctypes.c_void_p(th)); time.sleep(0.5); meta["front"] = ctypes.windll.user32.GetForegroundWindow() == th; meta["maximized"] = bool(ctypes.windll.user32.IsZoomed(ctypes.c_void_p(th)))   # setup parker: maximise ONCE before Claude starts
        cv = L.canvas_hwnd(pid); cw, chh = cv[3]
        prompt = ("You control Microsoft Paint through the cua MCP tools only (cua_windows, cua_observe, cua_run, cua_verify, cua_skill ...). The target is the Paint window (process id %d, window id %s). "
                  "Paint is the FOREGROUND window and the user has approved foreground input for this task: use delivery \"foreground\" for physical operations (stroke, click on the canvas, drag) and \"background\" for ribbon buttons where possible. "
                  "The canvas is about %d x %d pixels (client coordinates, (0,0) = canvas top-left). Read the cua skill (cua_skill) for the `stroke` operation and the program format. "
                  "TASK: draw a BEAUTIFUL, DETAILED flower on the canvas. You plan the artwork yourself: stem, leaves, layered petals with curves, a centre, several colours, and fills where it helps (Paint's tools: choose colours and brushes from the ribbon, fill with the bucket tool). " +
                  (("FIRST read the reference image file %s with your file/image reading ability (use the Read tool if available; if you cannot open it, say so in RESULT). Then reproduce that picture in Paint as faithfully as you can: same flowers, petal shapes, colours, spots, stamens, outlines, leaves and background. Build petal curves from many short strokes, use the fill tool for colour areas, then add spots and stamens on top. " % REFP) if a.ref else "") +
                  "WINDOW GEOMETRY: Paint is already maximized by the setup. NEVER use Maximize-Restore, Minimize, Close, move or resize on any window during the drawing. "
                  "FAITHFUL REPRODUCTION METHOD: (1) after reading the reference, measure its proportions (flower centres, petal tip positions, stem curves, leaf sizes as fractions of its width/height) and map them onto the canvas coordinates, using the whole canvas; (2) draw the black outlines first (petals as curves built from many short strokes, stems, leaves); (3) then fill colour areas with the bucket tool (orange petals with a darker orange/red-brown near the centre, green leaves, white background stays white); (4) then add the dark red-brown spots/stripes near the centres and the long dark stamens; (5) observe the canvas, compare it with the reference, and correct the differences. " +
                  "HUMAN ACTIVITY: the owner is at the PC and may touch the mouse or keyboard now and then. When a stroke is refused with human_activity (nothing was drawn), do NOT give up: wait about 5 seconds (re-observe the canvas), then repeat the SAME step; keep retrying for several minutes before concluding FAILED. After any interruption, observe the canvas to see how far the last stroke got. " +
                  "QUALITY: draw petals as smooth, gracefully curved tiger-lily petals (pointed tips, slightly recurved), join every stem to the base of its flower so nothing floats, put several fine dark stripes and spots near the centre and 5-6 long thin stamens with small anthers, add a darker orange shade on the petals beside the centre if you can (second fill or short hatching), and finish ALL parts before concluding. " +
                  "CANVAS EDGE WARNING: the outermost 12 pixels of the canvas are the window/canvas resize handles; a stroke point there resizes the Paint window and ruins the run. Keep EVERY stroke point at least 15 px inside all four canvas edges, never resize or move the window, and if a stroke returns unknown or the canvas size changes, stop and re-check the size via cua_observe before continuing. " +
                  "COMPOSITION: the canvas is wide, so use all of it: centre the main flower horizontally, make it large (more than two thirds of the canvas height), let the background (sky, ground) span the full width, and add secondary details of your own choosing (petal veins/shading, leaf veins, a second flower or bud, small elements) so no large area is left empty. Prefer smooth curves with many points over straight segments, and use fills for colour. "
                  "Use as many strokes and as much care as you need, look at the result (cua_observe / verify) and improve it. Do not touch any other window. "
                  "Finish with one line: RESULT: DONE <one sentence describing what you drew> or RESULT: FAILED <reason>.") % (pid, win, cw, chh)
        if a.ref:
            import numpy as np
            g0 = L.grab(cv[0]); wm = np.all(g0 == 255, axis=2); ys_, xs_ = np.where(wm)
            pg = (int(xs_.min()), int(ys_.min()), int(xs_.max()), int(ys_.max())) if len(xs_) else (0, 0, cw - 1, chh - 1); meta["white_page_bbox"] = pg
            txt = open(ROOT + r"/bench/r18_flower_ref_prompt.txt", encoding="utf8").read()
            prompt = txt.replace("{PID}", str(pid)).replace("{WIN}", str(win)).replace("{REF}", SCR + "/cwd/ref.jpg").replace("{CW}", str(cw)).replace("{CH}", str(chh))
            prompt += chr(10) + "MEASURED BY THE SETUP: the white drawable picture area inside the canvas is x from %d to %d, y from %d to %d (client coordinates); the area to the right of it is just grey window background, strokes there draw nothing. Fit your drawing into that white area." % pg
        cmd = [shutil.which("claude"), "-p", "--model", a.model, "--setting-sources", "project", "--tools", ("Read" if a.ref else ""), "--strict-mcp-config", "--mcp-config", mcp, "--allowedTools", TOOLS + (",Read" if a.ref else ""), "--max-turns", str(a.max_turns), "--output-format", "stream-json", "--verbose"]
        t0 = time.time()
        try:
            r = subprocess.run(cmd, input=prompt, capture_output=True, text=True, encoding="utf8", cwd=SCR + r"\cwd", timeout=a.timeout, creationflags=0x08000000); out, rc = r.stdout, r.returncode
        except subprocess.TimeoutExpired as e:
            out, rc = (e.stdout.decode("utf8", "replace") if isinstance(e.stdout, bytes) else (e.stdout or "")), -1
        meta.update(wall_s=round(time.time() - t0, 1), rc=rc, user_idle_end_s=round(fgguard.user_idle_s(), 1), canvas=[cw, chh])
        open(ROOT + r"\reports\showcase\flower_%d.transcript.jsonl" % a.attempt, "w", encoding="utf8").write(out)
        n_stroke = out.count('\\"op\\":\\"stroke\\"') + out.count('"op": "stroke"') + out.count('"op":"stroke"'); meta["stroke_mentions"] = n_stroke
        img = L.grab(cv[0])
        if img is not None:
            from PIL import Image
            Image.fromarray(img).save(ROOT + r"\reports\showcase\flower_%d.png" % a.attempt); meta["png"] = True
        res = None
        for l in out.splitlines():
            try: j = json.loads(l)
            except Exception: continue
            if j.get("type") == "result": res = j
        meta["result"] = (res or {}).get("result", "")[-400:]; meta["turns"] = (res or {}).get("num_turns"); meta["cost_usd"] = (res or {}).get("total_cost_usd")
    finally:
        json.dump(meta, open(ROOT + r"\reports\showcase\flower_%d.meta.json" % a.attempt, "w"), indent=1)
        d.close(); subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True)   # close the Paint window we opened

if __name__ == "__main__": main()
