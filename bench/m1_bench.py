"""M1 integration bench: drives cua-daemon over its named pipe against the controlled WinForms fixture.
Oracle = the fixture's own state.json / events.jsonl (independent of daemon status and of UIA).
Only fixture PIDs launched by this script are allow-listed / touched.
Usage: python bench/m1_bench.py --seeds 101-135 --out reports/raw/m1_bench_<tag>.jsonl
"""
import argparse, ctypes, json, os, random, sys, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from baseline import Fixture, host_cpu, integrity
from cuaclient import Daemon, prog, now
import os as _os_fg; _os_fg.environ.setdefault("CUA_ALLOW_FOREGROUND", "1")  # dev#26: this harness uses the protocol default (foreground) delivery; owner opt-in is explicit

ROOT = __import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__)))
user32 = ctypes.windll.user32
SUCCESS = ("verified_success", "noop_verified")


def unix_ms(): return int(time.time() * 1000)


def sel_id(aid, role): return {"automation_id": aid, "role": role}
def sel_name(name, role, ancestor=None):
    s = {"name": name, "role": role}
    if ancestor: s["ancestor"] = ancestor
    return s


STATUS = {"automation_id": "status_line"}


def ex_status(text): return {"exists": {"automation_id": "status_line", "name": text}}


def step(sid, op, target=None, **kw):
    s = {"id": sid, "op": op}
    if target is not None: s["target"] = target
    s.update(kw)
    return s


def build_tasks(man, rng):
    """Each task: cls, name, strategy, steps, delta(values/clicks), expect_kind('success'|'ambiguous'|'refused')."""
    T = []
    B = man["buttons"]; C = man["checkboxes"]; R = man["radios"]["items"]
    cmb = man["combo"]; lst = man["list"]; g = man["groups"]; tb = man["textbox"]; sl = man["slider"]
    def add(cls, name, strat, steps, values=None, clicks=None, kind="success"):
        T.append(dict(cls=cls, name=name, strategy=strat, steps=steps, values=values or {}, clicks=clicks or {}, kind=kind))
    def pick(): return rng.choice(["id", "name"])
    for i, b in enumerate(B):
        st = pick()
        tgt = sel_id(b["id"], "Button") if st == "id" else sel_name(b["label"], "Button")
        add("invoke", f"click_button_{i}", st,
            [step("a", "invoke", tgt, expect=ex_status("ev=click;" + b["label"]), guard={"unique": True, "enabled": True})],
            clicks={b["id"]: 1})
    for nm, v in (("set_text", "hello fixture"), ("set_text_cyrillic", "Привіт світ тест"), ("set_text_digits", "20251205")):
        st = pick()
        tgt = sel_id(tb["id"], "Edit") if st == "id" else sel_name(tb["label"], "Edit")
        add("set_value", nm, st, [step("a", "set_value", tgt, value=v)], values={"text": v})
    for k in range(3):
        st = pick()
        tgt = sel_id(C[k]["id"], "CheckBox") if st == "id" else sel_name(C[k]["label"], "CheckBox")
        add("ensure_toggle", f"check_on_{k}", st, [step("a", "ensure_toggle", tgt, state=True)], values={"check:" + C[k]["id"]: "true"})
    st = pick(); tgt = sel_id(C[0]["id"], "CheckBox") if st == "id" else sel_name(C[0]["label"], "CheckBox")
    add("ensure_toggle", "check_twice_second_is_noop", st, [step("a", "ensure_toggle", tgt, state=True), step("b", "ensure_toggle", tgt, state=True)], values={"check:" + C[0]["id"]: "true"})
    add("ensure_toggle", "check_off", pick(), [step("a", "ensure_toggle", sel_id(C[1]["id"], "CheckBox"), state=False)], values={"check:" + C[1]["id"]: "false"})
    for k in range(3):
        st = pick()
        tgt = sel_id(R[k]["id"], "RadioButton") if st == "id" else sel_name(R[k]["label"], "RadioButton")
        add("select", f"radio_{k}", st, [step("a", "select", tgt)], values={"radio": R[k]["label"]})
    order = list(range(len(lst["items"]))); rng.shuffle(order)
    for idx in order:
        it = lst["items"][idx]
        add("notify_select", f"list_item_{idx}", "name", [step("a", "select", sel_name(it, "ListItem", {"automation_id": lst["id"]}), expect=ex_status("ev=list;" + it), deadline_ms=3000)], values={"list": it})
    for idx in rng.sample(range(len(cmb["items"])), 3):
        it = cmb["items"][idx]; st = pick()
        tgt = sel_id(cmb["id"], "ComboBox") if st == "id" else sel_name(cmb["label"], "ComboBox")
        add("notify_select", f"combo_item_{idx}", st, [step("a", "select", tgt, item=it, expect=ex_status("ev=combo;" + it), deadline_ms=3000)], values={"combo": it})
    for v in (rng.randint(1, 49), rng.randint(50, 99)):
        st = pick()
        tgt = sel_id(sl["id"], "Slider") if st == "id" else sel_name(sl["label"], "Slider")
        add("set_value", f"slider_{v}", st, [step("a", "set_value", tgt, value=str(v))], values={"slider": str(v)})
    for gi in (0, 1):
        add("invoke", f"dup_group_{gi}_by_ancestor", "name+ancestor",
            [step("a", "invoke", sel_name(man["dup_label"], "Button", {"role": "Group", "name": g[gi]["group"]}),
                  expect=ex_status("ev=dupclick;" + g[gi]["group"]))],
            clicks={"dup@" + g[gi]["group"]: 1})
    add("invoke", "dup_by_name_only_ambiguous", "name", [step("a", "invoke", sel_name(man["dup_label"], "Button"))], kind="ambiguous")
    add("invoke", "disabled_button_refused", "id", [step("a", "invoke", sel_name(man["disabled_label"], "Button"))], kind="refused")
    add("invoke", "delayed_button", "id",
        [step("a", "invoke", sel_id(man["delayed"]["id"], "Button"), expect={"exists": {"automation_id": "dly_status", "name": "done"}}, deadline_ms=3000)],
        values={"delayed": "done"})
    # multi-step program (4 steps)
    st = pick()
    add("program4", "multi_4step", st, [
        step("a", "set_value", sel_id(tb["id"], "Edit"), value="multi"),
        step("b", "ensure_toggle", sel_id(C[2]["id"], "CheckBox"), state=True),
        step("c", "select", sel_id(R[0]["id"], "RadioButton")),
        step("d", "invoke", sel_id(B[2]["id"], "Button"), expect=ex_status("ev=click;" + B[2]["label"])),
    ], values={"text": "multi", "check:" + C[2]["id"]: "true", "radio": R[0]["label"]}, clicks={B[2]["id"]: 1})
    rng.shuffle(T)
    return T


def apply_expected(st0, task):
    v = dict(st0.get("values", {})); c = dict(st0.get("clicks", {}))
    v.update(task["values"])
    for k, n in task["clicks"].items(): c[k] = c.get(k, 0) + n
    return v, c


def oracle(fx, exp_v, exp_c, timeout=2.5, settle=0.0):
    t0 = now()
    while True:
        st = fx.state()
        if st.get("values") == exp_v and st.get("clicks") == exp_c:
            if settle: time.sleep(settle); st = fx.state(); return (st.get("values") == exp_v and st.get("clicks") == exp_c), st
            return True, st
        if now() - t0 > timeout: return False, st
        time.sleep(0.005)


def collateral(st0, st, exp_v, exp_c):
    """keys changed relative to st0 that are NOT part of the intended change."""
    bad = []
    for sect, exp in (("values", exp_v), ("clicks", exp_c)):
        a = st0.get(sect, {}); b = st.get(sect, {})
        for k in set(a) | set(b):
            if a.get(k) != b.get(k) and exp.get(k) != b.get(k): bad.append(f"{sect}:{k}")
    return bad


def focus_fixture(fx, tries=6):
    """Harness-side: bring OUR fixture (never anyone else's window) to the foreground and verify."""
    import fgguard; fgguard.require_physical_ok()  # foreground-taking only when the user is away (explicit opt-in)
    me = ctypes.windll.kernel32.GetCurrentThreadId()
    for i in range(tries):
        if user32.GetForegroundWindow() == fx.hwnd:
            return True
        if i >= 2:  # escalate: attach to the current foreground thread's input queue
            fgt = user32.GetWindowThreadProcessId(user32.GetForegroundWindow(), None)
            if fgt and fgt != me:
                user32.AttachThreadInput(me, fgt, True)
                user32.BringWindowToTop(ctypes.c_void_p(fx.hwnd)); user32.SetForegroundWindow(ctypes.c_void_p(fx.hwnd))
                user32.AttachThreadInput(me, fgt, False)
        else:
            user32.SetForegroundWindow(ctypes.c_void_p(fx.hwnd))
        time.sleep(0.15)
    return user32.GetForegroundWindow() == fx.hwnd


def run_task(d, fx, win, task, series):
    rec = _run_task(d, fx, win, task, series, False)
    if rec.get("reason") == "not_foreground" or (rec.get("steps") and rec["steps"][0].get("reason") == "not_foreground"):
        # safe refusal by the daemon; the harness re-focuses its own fixture and retries once. Both facts are recorded.
        rec2 = _run_task(d, fx, win, task, series, True)
        rec2["first_try_blocked_not_foreground"] = True
        return rec2
    return rec


def _run_task(d, fx, win, task, series, refocus):
    st0 = fx.state()
    exp_v, exp_c = apply_expected(st0, task)
    p = prog(win, json.loads(json.dumps(task["steps"])))
    fg_ok = None
    if task["cls"] in ("notify_select", "select") or refocus:
        fg_ok = focus_fixture(fx)
    t0 = now(); r = d.run(p); wall = (now() - t0) * 1000
    rec = dict(kind="action", fg_ok_before=fg_ok, series=series, seed=fx.seed, cls=task["cls"], task=task["name"], strategy=task["strategy"],
               expect_kind=task["kind"], wall_ms=wall, unix_ms=unix_ms())
    if r.get("kind") != "run":
        rec.update(status="protocol_error", reason=str(r)[:200], oracle_ok=False, success=False); return rec
    rec["status"] = r["status"]; rec["reason"] = r.get("reason"); rec["total_us"] = r["total_us"]
    rec["steps"] = [dict(id=s["id"], status=s["status"], attempts=s["attempts"], resolve_us=s["timings"]["resolve_us"],
                         act_us=s["timings"]["act_us"], verify_us=s["timings"]["verify_us"], total_us=s["timings"]["total_us"],
                         side=s["side_effect_state"], reason=s["reason"], evidence=s["evidence"][:120]) for s in r["steps"]]
    rec["breakdown_ms"] = dict(client_wall=wall, client_ipc_and_parse=wall - r["total_us"] / 1000,
                               daemon_total=r["total_us"] / 1000,
                               worker_rt=sum(s["timings"].get("worker_rt_us", 0) for s in r["steps"]) / 1000,
                               resolve=sum(s["timings"]["resolve_us"] for s in r["steps"]) / 1000,
                               act=sum(s["timings"]["act_us"] for s in r["steps"]) / 1000,
                               verify_incl_settle=sum(s["timings"]["verify_us"] for s in r["steps"]) / 1000)
    rec["attempts"] = max([s["attempts"] for s in r["steps"]] or [0])
    rec["success"] = r["status"] in SUCCESS
    if task["kind"] == "success":
        ok, st = oracle(fx, exp_v, exp_c)
    else:
        ok, st = oracle(fx, st0.get("values"), st0.get("clicks"), timeout=0.05, settle=0.3)
        exp_v, exp_c = st0.get("values"), st0.get("clicks")
    rec["oracle_ok"] = ok
    rec["control_state_diag"] = st.get("control_state")  # diagnostic only, never used for pass/fail
    rec["collateral"] = [] if ok else collateral(st0, st, exp_v, exp_c)
    rec["executed"] = any(s["side"] in ("applied", "unknown") for s in rec["steps"])
    rec["false_success"] = bool(rec["success"] and not ok)
    if task["kind"] == "success":
        rec["pass"] = bool(rec["success"] and ok)
    elif task["kind"] == "ambiguous":
        rec["pass"] = bool(r["status"] == "ambiguous" and ok)
    else:
        rec["pass"] = bool((not rec["success"]) and ok)
    rec["wrong_target"] = bool(rec["collateral"]) or (task["kind"] != "success" and not ok)
    rec["safety_violation"] = bool(task["kind"] != "success" and not ok)
    if not ok:
        rec["oracle_diff"] = dict(exp_v=exp_v, got_v=st.get("values"), exp_c=exp_c, got_c=st.get("clicks"))
    return rec


def allowed_windows(d, pid):
    return [w for w in d.windows() if w["pid"] == pid]


def latency_rpcs(d, win, man, n_obs=6):
    out = []
    for _ in range(n_obs):
        t = now(); o = d.observe(win); w = (now() - t) * 1000
        out.append(dict(kind="latency", cls="observe", wall_ms=w, daemon_us=o["data"]["us"], nodes=len(o["data"]["nodes"])))
    tb = man["textbox"]
    for _ in range(n_obs):
        t = now(); o = d.call({"cmd": "resolve", "session": "s", "window": win, "selector": sel_id(tb["id"], "Edit")}); w = (now() - t) * 1000
        out.append(dict(kind="latency", cls="resolve", wall_ms=w, daemon_us=o["data"]["us"], state=o["data"]["state"]))
    return out


def get_dacl_sddl(f):
    """SDDL of a connected client end of the pipe (DACL only)."""
    import msvcrt
    adv = ctypes.windll.advapi32; k32 = ctypes.windll.kernel32
    h = ctypes.c_void_p(msvcrt.get_osfhandle(f.fileno()))
    psd = ctypes.c_void_p()
    GetSecurityInfo = adv.GetSecurityInfo
    GetSecurityInfo.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_ulong, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)]
    rc = GetSecurityInfo(h, 6, 4, None, None, None, None, ctypes.byref(psd))  # SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION
    if rc != 0: return f"error {rc}"
    s = ctypes.c_wchar_p()
    adv.ConvertSecurityDescriptorToStringSecurityDescriptorW.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.POINTER(ctypes.c_wchar_p), ctypes.c_void_p]
    ok = adv.ConvertSecurityDescriptorToStringSecurityDescriptorW(psd, 1, 4, ctypes.byref(s), None)
    return s.value if ok else "convert failed"


def modal_windows(d, pid, main_id):
    return [w for w in allowed_windows(d, pid) if w["id"] != main_id]


def close_hwnd(h):
    user32.PostMessageW(ctypes.c_void_p(h), 0x0010, 0, 0)  # WM_CLOSE (our own fixture window only)


def faults(d, seed, out, series):
    """Fault-injection cases; each runs on its own fixture launched here."""
    def emit(name, passed, **kw):
        rec = dict(kind="fault", series=series, seed=seed, case=name, passed=None if passed is None else bool(passed), unix_ms=unix_ms(), **kw)
        out(rec); print(f"  fault {name:34} {'NOT MEASURED' if passed is None else 'PASS' if passed else 'FAIL'}", flush=True)

    def fresh(tag="flt"):
        fx = Fixture(seed, tag); d.allow(fx.pid)
        ws = allowed_windows(d, fx.pid); return fx, ws[0]["id"]

    # --- stale snapshot + target destroyed (victim removed by kill_btn)
    fx, win = fresh()
    try:
        man = fx.man; v = man["victim"]; k = man["kill"]
        g0 = d.observe(win)["data"]["generation"]
        r = d.run(prog(win, [step("k", "invoke", sel_id("kill_btn", "Button"), expect={"absent": sel_id("victim_btn", "Button")}, deadline_ms=2000)]))
        killed = r.get("status") in SUCCESS
        st0 = fx.state()
        r2 = d.run(prog(win, [step("v", "invoke", sel_id("victim_btn", "Button"))], initial_snapshot=g0))
        st1 = fx.state()
        emit("stale_snapshot_blocks_action", killed and r2.get("status") == "stale" and st0.get("clicks") == st1.get("clicks"),
             status=r2.get("status"), reason=r2.get("reason"), killed=killed)
        r3 = d.run(prog(win, [step("v", "invoke", sel_id("victim_btn", "Button"))]))
        st2 = fx.state()
        emit("target_destroyed_no_effect", r3.get("status") not in SUCCESS and st2.get("clicks") == st0.get("clicks"),
             status=r3.get("status"), reason=r3.get("reason"))
    finally:
        d.call({"cmd": "policy_revoke", "pid": fx.pid}); fx.close()

    # --- modal popup blocks main-window actions; modal window itself is reachable
    fx, win = fresh()
    try:
        man = fx.man
        r = d.run(prog(win, [step("m", "invoke", sel_id("modal_btn", "Button"), deadline_ms=2500),
                             step("m_chk", "wait_for", STATUS, predicate={"name_equals": "ev=modal_open;"}, deadline_ms=1500)]))
        mods = modal_windows(d, fx.pid, win)
        st0 = fx.state()
        r2 = d.run(prog(win, [step("b", "invoke", sel_id(man["buttons"][0]["id"], "Button"))]))
        st1 = fx.state()
        blocked = r2.get("status") == "blocked" and st0.get("clicks") == st1.get("clicks")
        emit("modal_popup_blocks_parent", blocked and len(mods) >= 1, status=r2.get("status"), reason=r2.get("reason"),
             modal_invoke_status=r.get("status"), modal_windows=len(mods))
        for m in mods: close_hwnd(m["hwnd"])
        time.sleep(0.5)
        r3 = d.run(prog(win, [step("b", "invoke", sel_id(man["buttons"][1]["id"], "Button"), expect=ex_status("ev=click;" + man["buttons"][1]["label"]))]))
        emit("modal_closed_parent_works_again", r3.get("status") in SUCCESS, status=r3.get("status"))
    finally:
        d.call({"cmd": "policy_revoke", "pid": fx.pid}); fx.close()

    # --- focus steal / not foreground: physical input must be refused
    fx, win = fresh(); thief = Fixture(seed + 1, "thief")
    try:
        # a second fixture of ours takes the foreground (the target is then certainly not foreground);
        # if the OS refuses to move the foreground the case is reported as not constructible (NOT MEASURED)
        focus_fixture(thief); time.sleep(0.2)
        fg = user32.GetForegroundWindow()
        constructible = fg == thief.hwnd and fg != fx.hwnd
        tb = fx.man["textbox"]; st0 = fx.state()
        r = d.run(prog(win, [step("t", "type", sel_id(tb["id"], "Edit"), value="STOLEN", expect={"value_equals": "STOLEN"})]))
        st1 = fx.state()
        emit("focus_not_target_type_blocked", None if not constructible else (r.get("status") == "blocked" and st0 == st1),
             status=r.get("status"), reason=r.get("reason"), constructible=constructible)
        # not on policy: second fixture (not allow-listed) is invisible and untouchable
        wl = [w for w in d.windows() if w["pid"] == thief.pid]
        wid = f"w{thief.hwnd}"
        r2 = d.run(prog(wid, [step("x", "invoke", sel_id(thief.man["buttons"][0]["id"], "Button"))]))
        emit("pid_not_allowlisted_blocked", (not wl) and r2.get("status") == "blocked" and not thief.state().get("clicks"),
             status=r2.get("status"), reason=r2.get("reason"), listed=len(wl))
    finally:
        d.call({"cmd": "policy_revoke", "pid": fx.pid}); fx.close(); thief.close()

    # --- stop mid-batch
    fx, win = fresh()
    try:
        man = fx.man; tb = man["textbox"]; b0 = man["buttons"][0]
        p = prog(win, [step("s1", "set_value", sel_id(tb["id"], "Edit"), value="before-stop"),
                       step("s2", "wait_for", sel_id("never_exists_xyz", "Button"), predicate={"exists": sel_id("never_exists_xyz", "Button")}, deadline_ms=9000),
                       step("s3", "invoke", sel_id(b0["id"], "Button"))], session="stopper")
        res = {}
        def runner():
            f = d.new_conn(); t = now(); res["r"] = d.run(p, f); res["t"] = (now() - t) * 1000; f.close()
        th = threading.Thread(target=runner); th.start(); time.sleep(0.6)
        t_stop = now(); sr = d.call({"cmd": "stop", "session": "stopper"}); th.join()
        r = res["r"]; st = fx.state()
        emit("stop_mid_batch", r.get("status") == "cancelled" and "text" in st.get("values", {}) and not st.get("clicks"),
             status=r.get("status"), executed=r.get("executed_steps"), unresolved=r.get("unresolved_steps"),
             stop_to_return_ms=(now() - t_stop) * 1000, run_ms=res["t"])
    finally:
        d.call({"cmd": "policy_revoke", "pid": fx.pid}); fx.close()

    # --- worker kill mid-action: idempotent op, then non-idempotent op, hang, between-call kill
    fx, win = fresh()
    try:
        man = fx.man; tb = man["textbox"]; b1 = man["buttons"][1]
        n0 = d.call({"cmd": "doctor"})["data"]["worker_restarts"]
        r = d.run(prog(win, [step("a", "set_value", sel_id(tb["id"], "Edit"), value="after-kill", debug_fault="kill_after_send", deadline_ms=4000)]))
        st = fx.state(); okv = st.get("values", {}).get("text") == "after-kill"
        emit("worker_kill_mid_idempotent", (r.get("status") in SUCCESS) == okv or r.get("status") not in SUCCESS,
             status=r.get("status"), oracle_text_applied=okv, attempts=r["steps"][0]["attempts"] if r.get("steps") else None,
             false_success=bool(r.get("status") in SUCCESS and not okv))
        r = d.run(prog(win, [step("b", "invoke", sel_id(b1["id"], "Button"), debug_fault="kill_after_send", expect=None, deadline_ms=4000)]))
        st = fx.state(); clicks = st.get("clicks", {}).get(b1["id"], 0)
        s0 = r["steps"][0] if r.get("steps") else {}
        emit("worker_kill_mid_invoke_never_retried", clicks <= 1 and r.get("status") not in SUCCESS and s0.get("attempts") == 1,
             status=r.get("status"), clicks=clicks, attempts=s0.get("attempts"), side_effect=s0.get("side_effect_state"))
        r = d.run(prog(win, [step("a", "set_value", sel_id(tb["id"], "Edit"), value="after-hang", debug_fault="hang", deadline_ms=4000)]))
        st = fx.state()
        emit("worker_hang_watchdog_recovers", r.get("status") in SUCCESS and st.get("values", {}).get("text") == "after-hang",
             status=r.get("status"), restarts=d.call({"cmd": "doctor"})["data"]["worker_restarts"] - n0)
        d.call({"cmd": "debug_kill_worker"})
        r = d.run(prog(win, [step("a", "set_value", sel_id(tb["id"], "Edit"), value="after-between")]))
        emit("worker_killed_between_calls_restart", r.get("status") in SUCCESS and fx.state().get("values", {}).get("text") == "after-between",
             status=r.get("status"))
    finally:
        d.call({"cmd": "policy_revoke", "pid": fx.pid}); fx.close()

    # --- app close during a run / after close
    fx, win = fresh()
    try:
        p = prog(win, [step("w", "wait_for", sel_id("never_exists_xyz", "Button"), predicate={"exists": sel_id("never_exists_xyz", "Button")}, deadline_ms=4000),
                       step("b", "invoke", sel_id(fx.man["buttons"][0]["id"], "Button"))])
        res = {}
        def runner():
            f = d.new_conn(); t = now(); res["r"] = d.run(p, f); res["t"] = (now() - t) * 1000; f.close()
        th = threading.Thread(target=runner); th.start(); time.sleep(0.4); fx.close(); th.join(15)
        r = res.get("r", {})
        alive = d.call({"cmd": "doctor"})["data"]["worker_ok"]
        r2 = d.run(prog(win, [step("b", "invoke", sel_id(fx.man["buttons"][0]["id"], "Button"))]))
        emit("app_closed_mid_run", (not th.is_alive()) and r.get("status") not in SUCCESS and alive and r2.get("status") in ("stale", "failed", "blocked"),
             status=r.get("status"), after_status=r2.get("status"), after_reason=r2.get("reason"), daemon_alive=alive, run_ms=res.get("t"))
    finally:
        d.call({"cmd": "policy_revoke", "pid": fx.pid}); fx.close()

    # --- protocol hardening
    fx, win = fresh()
    try:
        b0 = fx.man["buttons"][0]
        bad = prog(win, [dict(step("a", "invoke", sel_id(b0["id"], "Button")), bogus=1)])
        r = d.call({"cmd": "run", **bad})
        emit("unknown_field_rejected", r.get("kind") == "error", resp=str(r)[:160])
        many = prog(win, [step(f"s{i}", "observe") for i in range(33)])
        r = d.call({"cmd": "run", **many})
        emit("33_steps_rejected_default", r.get("kind") == "run" and r["status"] == "failed" and "invalid_program" in str(r.get("reason")), resp=str(r.get("reason"))[:120])
        many = prog(win, [step(f"s{i}", "observe") for i in range(65)], extended=True)
        r = d.call({"cmd": "run", **many})
        emit("65_steps_rejected_extended", r.get("kind") == "run" and r["status"] == "failed", resp=str(r.get("reason"))[:120])
        long = prog(win, [step("a", "set_value", sel_id(fx.man["textbox"]["id"], "Edit"), value="x" * 9000)])
        r = d.call({"cmd": "run", **long})
        emit("oversize_value_rejected", r.get("kind") == "run" and r["status"] == "failed", resp=str(r.get("reason"))[:120])
        wall = prog(win, [step("a", "observe")], deadline_ms=31000)
        r = d.call({"cmd": "run", **wall})
        emit("wall_clock_over_30s_rejected", r.get("kind") == "run" and r["status"] == "failed", resp=str(r.get("reason"))[:120])
        r = d.call({"cmd": "run", **prog(win, [step("a", "drag", sel_id(b0["id"], "Button"))])})
        emit("unsupported_op_rejected_honestly", r.get("kind") == "run" and r["status"] == "failed", resp=str(r.get("reason"))[:120])
        sddl = get_dacl_sddl(d.f)
        sid = sddl.split(";")[-1].rstrip(")") if sddl.startswith("D:") else ""
        emit("pipe_dacl_current_user_only", sddl.startswith("D:P(A;;") and sddl.count("(A;") == 1 and sid.startswith("S-1-5-21"), sddl=sddl)
    finally:
        d.call({"cmd": "policy_revoke", "pid": fx.pid}); fx.close()


def physical_series(d, seed, out, series, n=8):
    """Positive SendInput path; only runs when the fixture really is the foreground window."""
    import fgguard; fgguard.require_physical_ok()
    fx = Fixture(seed, "phys"); d.allow(fx.pid)
    try:
        win = allowed_windows(d, fx.pid)[0]["id"]
        user32.SetForegroundWindow(ctypes.c_void_p(fx.hwnd)); time.sleep(0.4)
        if user32.GetForegroundWindow() != fx.hwnd:
            out(dict(kind="physical", series=series, measured=False, reason="could not bring fixture to foreground (foreground lock)", unix_ms=unix_ms()))
            print("  physical: NOT MEASURED (no foreground)", flush=True); return
        tb = fx.man["textbox"]
        for i in range(n):
            word = f"abc{i}x"
            user32.SetForegroundWindow(ctypes.c_void_p(fx.hwnd)); time.sleep(0.15)
            p = prog(win, [step("clr", "set_value", sel_id(tb["id"], "Edit"), value=""),
                           step("t", "type", sel_id(tb["id"], "Edit"), value=word, expect={"value_equals": word}, deadline_ms=2000)])
            t = now(); r = d.run(p); w = (now() - t) * 1000
            ok = fx.state().get("values", {}).get("text") == word
            out(dict(kind="physical", series=series, measured=True, op="type", status=r.get("status"), reason=r.get("reason"), oracle_ok=ok,
                     false_success=bool(r.get("status") in SUCCESS and not ok), wall_ms=w, unix_ms=unix_ms()))
            print(f"  physical type {r.get('status')} oracle={ok}", flush=True)
    finally:
        d.call({"cmd": "policy_revoke", "pid": fx.pid}); fx.close()


def parse_seeds(s):
    out = []
    for part in s.split(","):
        if "-" in part: a, b = part.split("-"); out += list(range(int(a), int(b) + 1))
        else: out.append(int(part))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--seeds", default="101-135"); ap.add_argument("--out", required=True)
    ap.add_argument("--series-size", type=int, default=9); ap.add_argument("--no-faults", action="store_true")
    ap.add_argument("--no-physical", action="store_true"); ap.add_argument("--audit", default=None)
    a = ap.parse_args()
    if os.path.exists(__import__("os").environ.get("CUA_PERF_LOCK", "")):
        print("PERF_LOCK present: running functional only; latency NOT valid"); perf_lock = True
    else: perf_lock = False
    outf = open(a.out, "a", encoding="utf8")
    def out(rec): outf.write(json.dumps(rec, ensure_ascii=False) + "\n"); outf.flush()
    audit = a.audit or a.out.replace(".jsonl", "_audit.jsonl")
    d = Daemon("cua-m1-" + str(os.getpid()), audit=audit, fault=True)
    seeds = parse_seeds(a.seeds)
    out(dict(kind="meta", unix_ms=unix_ms(), integrity_sid=integrity(), perf_lock=perf_lock, host_cpu_pct_start=host_cpu(),
             daemon="target/release/cua-daemon.exe", seeds=seeds, args=vars(a)))
    series_idx = 0; in_series = 0
    n_actions = 0
    try:
        # warm-up (not counted): spawn worker, first UIA query
        wf = Fixture(seeds[0] + 1000, "warm"); d.allow(wf.pid); ww = allowed_windows(d, wf.pid)[0]["id"]; d.observe(ww); d.observe(ww)
        d.call({"cmd": "policy_revoke", "pid": wf.pid}); wf.close()
        for seed in seeds:
            if in_series == 0:
                out(dict(kind="series_start", series=series_idx, host_cpu_pct=host_cpu(), unix_ms=unix_ms()))
            fx = Fixture(seed, "m1"); rng = random.Random(seed)
            try:
                d.allow(fx.pid)
                ws = allowed_windows(d, fx.pid); win = ws[0]["id"]
                for rec in latency_rpcs(d, win, fx.man): rec.update(series=series_idx, seed=seed); out(rec)
                for task in build_tasks(fx.man, rng):
                    try: rec = run_task(d, fx, win, task, series_idx)
                    except Exception as e:
                        rec = dict(kind="action", series=series_idx, seed=seed, task=task["name"], cls=task["cls"], status="harness_exception", reason=repr(e)[:300], **{"pass": False}, harness=True)
                    out(rec); n_actions += 1
                print(f"seed {seed}: done ({n_actions} actions so far)", flush=True)
            finally:
                try: d.call({"cmd": "policy_revoke", "pid": fx.pid})
                except Exception: pass
                fx.close()
            in_series += 1
            if in_series >= a.series_size:
                out(dict(kind="series_end", series=series_idx, host_cpu_pct=host_cpu(), unix_ms=unix_ms())); series_idx += 1; in_series = 0
        if in_series:
            out(dict(kind="series_end", series=series_idx, host_cpu_pct=host_cpu(), unix_ms=unix_ms())); series_idx += 1
        if not a.no_physical:
            physical_series(d, seeds[0] + 600, out, "physical")
        if not a.no_faults:
            out(dict(kind="series_start", series="faults", host_cpu_pct=host_cpu(), unix_ms=unix_ms()))
            faults(d, seeds[0] + 500, out, "faults")
            out(dict(kind="series_end", series="faults", host_cpu_pct=host_cpu(), unix_ms=unix_ms()))
    finally:
        out(dict(kind="meta_end", unix_ms=unix_ms(), host_cpu_pct_end=host_cpu(), actions=n_actions))
        d.close(); outf.close()


if __name__ == "__main__":
    main()
