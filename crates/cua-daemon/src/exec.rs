//! Program executor: policy, lease, resolve/act/verify with honest statuses (spec 7, 8).

use crate::worker::{Backend, Fail};
use cua_protocol::*;
use cua_verify::{verify, Eval, FreshReader};
use serde_json::json;
use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub type Lookup = Box<dyn Fn(u64) -> Option<WindowInfo> + Send + Sync>;
pub type Ctime = Box<dyn Fn(u32) -> u64 + Send + Sync>;

pub struct Core<B: Backend> {
    pub backend: Mutex<B>,
    /// Read-only observer worker (own process, own engine): client observe/resolve/verify/windows run here
    /// next to the single mutation/input owner, so observations never queue behind a long act.
    pub observer: Option<Mutex<B>>,
    /// pid -> process creation time (identity beyond pid reuse).
    pub policy: Mutex<HashMap<u32, u64>>,
    pub lease: Mutex<Option<String>>,
    pub cancel: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub audit: Mutex<Option<std::fs::File>>,
    pub fault_injection: bool,
    pub lookup: Lookup,
    pub ctime: Ctime,
}

fn parse_window_id(id: &str) -> Option<u64> {
    id.strip_prefix('w')?.parse().ok()
}

fn is_exec_error(e: &str) -> bool {
    [
        "invoke:",
        "toggle:",
        "set_value:",
        "select:",
        "range_set:",
        "expand",
        "focus:",
        "scroll_into_view:",
    ]
    .iter()
    .any(|p| e.starts_with(p))
}

struct Reader<'a, B: Backend> {
    core: &'a Core<B>,
    timeout: Duration,
    fail: Option<Fail>,
    obs: bool,
    fast: bool,
}

impl<B: Backend> FreshReader for Reader<'_, B> {
    fn query(&mut self, hwnd: u64, selector: &Selector) -> Result<Vec<NodeInfo>, String> {
        self.ask(WorkerRequest::Query {
            hwnd,
            selector: selector.clone(),
        })
    }
    fn exists(&mut self, hwnd: u64, selector: &Selector) -> Result<Vec<NodeInfo>, String> {
        self.ask(WorkerRequest::Exists {
            hwnd,
            selector: selector.clone(),
            fast: self.fast,
        })
    }
}

impl<B: Backend> Reader<'_, B> {
    fn ask(&mut self, req: WorkerRequest) -> Result<Vec<NodeInfo>, String> {
        let r = if self.obs {
            self.core.call_obs(&req, self.timeout)
        } else {
            self.core.call(&req, self.timeout, false)
        };
        match r {
            Ok(WorkerReply::Nodes { nodes, .. }) => Ok(nodes),
            Ok(WorkerReply::Error { message }) => Err(message),
            Ok(_) => Err("unexpected worker reply".into()),
            Err(f) => {
                let m = format!("{f:?}");
                self.fail = Some(f);
                Err(m)
            }
        }
    }
}

fn default_expect(step: &Step, pattern: &str, self_select: bool) -> Option<Predicate> {
    let mut p = Predicate::default();
    match step.op {
        Op::SetValue => {
            let v = step.value.clone()?;
            if pattern == "RangeValue" {
                p.range_equals = Some(v.trim().parse().ok()?);
            } else {
                p.value_equals = Some(v);
            }
        }
        Op::EnsureToggle => p.toggled_on = step.state,
        Op::Expand => p.expanded = Some(true),
        Op::Collapse => p.expanded = Some(false),
        Op::Select if step.item.is_none() || self_select => p.selected = Some(true),
        Op::Invoke if self_select => p.selected = Some(true),
        _ => return None,
    }
    Some(p)
}

/// A failing step is the program's status when it is the first executed one, else `partial`
/// (cancel stays cancel).
#[derive(Default, Clone, Copy)]
struct PollStats {
    polls: u32,
    stab_us: u64,
    early_wakes: u32,
}

/// Committing steps (submit/delete/send...) never run after an earlier unproven (`unknown`) step.
fn is_commit(s: &Step) -> bool {
    let enter = |x: &Option<String>| {
        x.as_ref().is_some_and(|v| {
            let l = v.to_lowercase();
            l.contains('\n') || l.contains('\r') || l.contains("enter") || l.contains("return")
        })
    };
    s.commit
        || matches!(
            s.op,
            Op::Invoke
                | Op::Click
                | Op::Shortcut
                | Op::Drag
                | Op::Stroke
                | Op::Branch
                | Op::Foreach
        )
        || (s.op == Op::Type && (enter(&s.value) || enter(&s.keys)))
}

fn fail_status(st: Status, executed: usize) -> Status {
    if st == Status::Cancelled || executed <= 1 {
        st
    } else {
        Status::Partial
    }
}

/// Replace `{item}` in every string a body step can carry (nested flows recursively).
fn subst_step(s: &Step, item: &str) -> Step {
    let f = |x: &Option<String>| x.as_ref().map(|v| v.replace("{item}", item));
    let sel = |x: &Option<Selector>| x.as_ref().map(|t| subst_sel(t, item));
    let pred = |x: &Option<Predicate>| {
        x.as_ref().map(|p| Predicate {
            value_equals: f(&p.value_equals),
            name_equals: f(&p.name_equals),
            exists: sel(&p.exists),
            absent: sel(&p.absent),
            ..p.clone()
        })
    };
    let mut o = s.clone();
    o.value = f(&s.value);
    o.item = f(&s.item);
    o.keys = f(&s.keys);
    o.target = sel(&s.target);
    o.to = sel(&s.to);
    o.predicate = pred(&s.predicate);
    o.expect = pred(&s.expect);
    if let Some(fl) = &s.flow {
        let l = |v: &[Step]| v.iter().map(|c| subst_step(c, item)).collect::<Vec<_>>();
        o.flow = Some(Flow {
            then: l(&fl.then),
            otherwise: l(&fl.otherwise),
            body: l(&fl.body),
            ..fl.clone()
        });
    }
    o
}

fn subst_sel(t: &Selector, item: &str) -> Selector {
    Selector {
        name: t.name.as_ref().map(|v| v.replace("{item}", item)),
        automation_id: t.automation_id.as_ref().map(|v| v.replace("{item}", item)),
        ancestor: t.ancestor.as_ref().map(|a| Box::new(subst_sel(a, item))),
        ..t.clone()
    }
}

struct Win {
    hwnd: u64,
    pid: u32,
}

impl<B: Backend> Core<B> {
    pub fn new(backend: B, fault_injection: bool, lookup: Lookup, ctime: Ctime) -> Self {
        Core {
            backend: Mutex::new(backend),
            observer: None,
            policy: Mutex::new(HashMap::new()),
            lease: Mutex::new(None),
            cancel: Mutex::new(HashMap::new()),
            audit: Mutex::new(None),
            fault_injection,
            lookup,
            ctime,
        }
    }

    pub fn with_observer(mut self, observer: B) -> Self {
        self.observer = Some(Mutex::new(observer));
        self
    }

    /// Read-only requests only (Query / Exists / Observe / Windows / Ping). Falls back to the owner
    /// worker when no observer is configured. A failing observer is killed (respawned on next use).
    pub fn call_obs(&self, req: &WorkerRequest, timeout: Duration) -> Result<WorkerReply, Fail> {
        debug_assert!(!matches!(req, WorkerRequest::Act { .. }));
        match &self.observer {
            Some(o) => o.lock().unwrap().call(req, timeout, false),
            None => self.call(req, timeout, false),
        }
    }

    pub fn call(
        &self,
        req: &WorkerRequest,
        timeout: Duration,
        kill_after: bool,
    ) -> Result<WorkerReply, Fail> {
        self.backend.lock().unwrap().call(req, timeout, kill_after)
    }

    pub fn audit(&self, mut v: serde_json::Value) {
        if let Some(f) = self.audit.lock().unwrap().as_mut() {
            v["ts_ms"] = json!(SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0));
            let _ = writeln!(f, "{v}");
        }
    }

    fn cancel_flag(&self, session: &str) -> Arc<AtomicBool> {
        self.cancel
            .lock()
            .unwrap()
            .entry(session.to_string())
            .or_default()
            .clone()
    }

    fn acquire(&self, session: &str) -> Result<(), String> {
        let mut l = self.lease.lock().unwrap();
        match l.as_deref() {
            None => {
                *l = Some(session.to_string());
                Ok(())
            }
            Some(s) if s == session => Ok(()),
            Some(s) => Err(format!("lease_held_by:{s}")),
        }
    }

    fn release(&self, session: &str) {
        let mut l = self.lease.lock().unwrap();
        if l.as_deref() == Some(session) {
            *l = None;
        }
    }

    /// Window must exist, belong to an allowed process and keep its identity.
    fn check_window(&self, id: &str) -> Result<Win, (Status, String)> {
        let h = parse_window_id(id).ok_or((Status::Failed, "bad_window_id".to_string()))?;
        let info = (self.lookup)(h).ok_or((Status::Stale, "window_gone".to_string()))?;
        match self.policy.lock().unwrap().get(&info.pid) {
            Some(ct) if *ct == info.creation_time => Ok(Win {
                hwnd: h,
                pid: info.pid,
            }),
            _ => Err((Status::Blocked, "pid_not_allowed".to_string())),
        }
    }

    /// Postcondition-driven wait: check immediately, then poll with 1, 2, 4, 8, 16 ms backoff (capped)
    /// up to `budget`. Success needs the predicate to hold on two consecutive fresh reads at least
    /// `STAB_GAP` apart (stability). No blind sleep: every wait is the gap between two reads.
    fn verify_poll(
        &self,
        hwnd: u64,
        target: Option<&Selector>,
        p: &Predicate,
        budget: Duration,
        cancel: &AtomicBool,
    ) -> (Eval, Option<Fail>, PollStats) {
        const STAB_GAP: Duration = Duration::from_millis(5);
        let t = Instant::now();
        let mut st = PollStats::default();
        let mut backoff = 1u64;
        let mut last_ok: Option<Instant> = None;
        let mut final_live = false;
        // early wake: a VALUE/NAME/SELECTION/STATE event of the target process ends the backoff sleep at once
        // (the daemon runs its own out-of-context hook; stability stays two fresh reads >= STAB_GAP apart)
        let pev = if std::env::var_os("CUA_NO_EARLY_WAKE").is_some() {
            None
        } else {
            (self.lookup)(hwnd).and_then(|i| cua_uia::winevents::events_for(i.pid))
        };
        loop {
            let seen = pev.as_ref().map(|p| p.wake_seq()).unwrap_or(0);
            let mut r = Reader {
                core: self,
                timeout: Duration::from_millis(3000),
                fail: None,
                obs: false,
                // first and final reads are live; mid-poll reads may use the fast re-read of known candidates
                fast: st.polls > 0 && !final_live,
            };
            let ev = verify(&mut r, hwnd, target, p);
            st.polls += 1;
            if r.fail.is_some() || cancel.load(Ordering::SeqCst) {
                return (ev, r.fail, st);
            }
            if ev.ok {
                match last_ok {
                    Some(t0) if t0.elapsed() >= STAB_GAP => return (ev, None, st),
                    Some(_) => {}
                    None => last_ok = Some(Instant::now()),
                }
                // stability re-read: wait only the remainder of the gap since the first passing read
                let wait =
                    STAB_GAP.saturating_sub(last_ok.map(|x| x.elapsed()).unwrap_or_default());
                if !wait.is_zero() {
                    st.stab_us += wait.as_micros() as u64;
                    std::thread::sleep(wait);
                }
                continue;
            }
            last_ok = None; // a failing read resets stability
            if t.elapsed() >= budget {
                if st.polls > 1 && !final_live {
                    final_live = true; // the reported negative must come from a live read
                    continue;
                }
                return (ev, None, st);
            }
            let step = Duration::from_millis(backoff).min(budget.saturating_sub(t.elapsed()));
            match &pev {
                Some(p) => {
                    if p.wait_wake(seen, step) {
                        st.early_wakes += 1;
                        std::thread::sleep(Duration::from_micros(300)); // let the app finish the change it announced
                    }
                }
                None => std::thread::sleep(step),
            }
            backoff = (backoff * 2).min(16);
        }
    }

    // ------------------------------------------------------------------ program
    pub fn run_program(&self, prog: &Program) -> ProgramResult {
        let t0 = Instant::now();
        let ids: Vec<String> = prog.steps.iter().map(|s| s.id.clone()).collect();
        let finish = |status, steps: Vec<StepResult>, reason: Option<String>| {
            let executed = steps.len();
            let unresolved = ids.iter().skip(executed).cloned().collect();
            ProgramResult {
                version: PROTOCOL_VERSION,
                status,
                executed_steps: executed,
                unresolved_steps: unresolved,
                steps,
                total_us: t0.elapsed().as_micros() as u64,
                reason,
            }
        };
        if let Err(e) = prog.validate() {
            return finish(
                Status::Failed,
                vec![],
                Some(format!("invalid_program: {e}")),
            );
        }
        let cancel = self.cancel_flag(&prog.session);
        cancel.store(false, Ordering::SeqCst);
        let win = match self.check_window(&prog.target_window) {
            Ok(w) => w,
            Err((s, r)) => {
                let res = finish(s, vec![], Some(r));
                self.audit_program(prog, &res);
                return res;
            }
        };
        if let Some(g) = &prog.initial_snapshot {
            let req = WorkerRequest::Observe {
                hwnd: win.hwnd,
                max_nodes: 4000,
            };
            let reason = match self.call(&req, Duration::from_millis(5000), false) {
                Ok(WorkerReply::Nodes { generation, .. }) if generation == *g => None,
                Ok(WorkerReply::Nodes { .. }) => Some("snapshot_generation_mismatch".to_string()),
                Ok(_) => Some("observe_failed".to_string()),
                Err(f) => Some(format!("observe_{f:?}")),
            };
            if let Some(r) = reason {
                let res = finish(Status::Stale, vec![], Some(r));
                self.audit_program(prog, &res);
                return res;
            }
        }
        let wall = Duration::from_millis(prog.wall_ms());
        let mut results: Vec<StepResult> = Vec::new();
        let mut top_reached = 0usize;
        let mut stop: Option<(Status, String)> = None;
        let mut soft_unknown: Option<String> = None;
        for (i, step) in prog.steps.iter().enumerate() {
            if soft_unknown.is_some() && is_commit(step) {
                stop = Some((
                    Status::Unknown,
                    "stopped_before_commit_after_unknown".into(),
                ));
                break;
            }
            let before = results.len();
            let f = self.run_one(prog, &win, step, t0, wall, &cancel, &mut results);
            top_reached = if results.len() > before { i + 1 } else { i };
            if let Some(f) = f {
                let soft = prog.on_failure == OnFailure::ContinueOnUnknown
                    && results.last().is_some_and(|r| r.status == Status::Unknown)
                    && matches!(f.0, Status::Unknown | Status::Partial);
                if !soft {
                    stop = Some(f);
                    break;
                }
                if soft_unknown.is_none() {
                    soft_unknown = Some(f.1);
                }
            }
            top_reached = i + 1;
        }
        self.release(&prog.session);
        let (final_status, reason) = match (stop, soft_unknown) {
            (Some((st, why)), _) => (Some(st), Some(why)),
            (None, Some(why)) => {
                // unproven steps were skipped over: never success, partial when something else was proven
                let st = if results.iter().any(|r| r.status == Status::VerifiedSuccess) {
                    Status::Partial
                } else {
                    Status::Unknown
                };
                (Some(st), Some(why))
            }
            (None, None) => (None, None),
        };
        let status = final_status.unwrap_or_else(|| {
            if results.iter().any(|r| r.status == Status::VerifiedSuccess) {
                Status::VerifiedSuccess
            } else {
                Status::NoopVerified
            }
        });
        let unresolved: Vec<String> = ids.iter().skip(top_reached).cloned().collect();
        let mut res = finish(status, results, reason);
        res.unresolved_steps = unresolved;
        self.audit_program(prog, &res);
        res
    }

    /// Run one step (flow steps recurse). Some((status, reason)) = stop the whole program.
    #[allow(clippy::too_many_arguments)]
    fn run_one(
        &self,
        prog: &Program,
        win: &Win,
        step: &Step,
        t0: Instant,
        wall: Duration,
        cancel: &AtomicBool,
        results: &mut Vec<StepResult>,
    ) -> Option<(Status, String)> {
        if cancel.load(Ordering::SeqCst) {
            return Some((Status::Cancelled, "stopped".into()));
        }
        let el = t0.elapsed();
        if el >= wall {
            return Some((Status::Timeout, "program_wall_clock".into()));
        }
        if step.op.is_flow() {
            return self.run_flow(prog, win, step, t0, wall, cancel, results);
        }
        let r = self.exec_step(
            &prog.session,
            prog.delivery == Delivery::Background,
            win,
            step,
            wall - el,
            cancel,
        );
        self.audit(json!({
            "ev":"step","session":prog.session,"window":prog.target_window,
            "step":r.id,"op":format!("{:?}",step.op),"status":r.status,
            "reason":r.reason,"attempts":r.attempts,"side_effect":r.side_effect_state,
            "value_len":step.value.as_ref().map(|v| v.len()),
            "target":step.target,
        }));
        let st = r.status;
        results.push(r);
        if !st.is_success() {
            return Some((
                fail_status(st, results.len()),
                format!("step {}: {:?}", step.id, st),
            ));
        }
        None
    }

    /// One fresh read of a locally verifiable predicate (no polling): Ok(true/false) or a failure.
    fn eval_local(&self, win: &Win, step: &Step) -> Result<(bool, String), String> {
        let p = step.predicate.as_ref().ok_or("no predicate")?;
        let mut r = Reader {
            core: self,
            timeout: Duration::from_millis(3000),
            fail: None,
            fast: false,
            obs: false,
        };
        let ev = verify(&mut r, win.hwnd, step.target.as_ref(), p);
        if let Some(f) = r.fail {
            return Err(format!("predicate_read_failed:{f:?}"));
        }
        Ok((ev.ok, ev.evidence))
    }

    #[allow(clippy::too_many_arguments)]
    fn run_flow(
        &self,
        prog: &Program,
        win: &Win,
        step: &Step,
        t0: Instant,
        wall: Duration,
        cancel: &AtomicBool,
        results: &mut Vec<StepResult>,
    ) -> Option<(Status, String)> {
        let tf = Instant::now();
        let flow = step.flow.as_ref()?;
        let mk = |status: Status, evidence: String, reason: Option<String>| StepResult {
            id: step.id.clone(),
            status,
            backend: "flow".into(),
            requested_target: step.target.clone(),
            actual_target: None,
            before_generation: String::new(),
            after_generation: String::new(),
            timings: Timings {
                total_us: tf.elapsed().as_micros() as u64,
                ..Timings::default()
            },
            evidence,
            attempts: 1,
            safe_retry: false,
            side_effect_state: "none".into(),
            reason,
        };
        if step.op == Op::Branch {
            let (took_then, ev) = match self.eval_local(win, step) {
                Ok(v) => v,
                Err(e) => {
                    results.push(mk(Status::Failed, String::new(), Some(e.clone())));
                    return Some((
                        fail_status(Status::Failed, results.len()),
                        format!("step {}: {e}", step.id),
                    ));
                }
            };
            results.push(mk(
                Status::VerifiedSuccess,
                format!("branch={} ({ev})", if took_then { "then" } else { "else" }),
                None,
            ));
            let list = if took_then {
                &flow.then
            } else {
                &flow.otherwise
            };
            for c in list {
                if let Some(f) = self.run_one(prog, win, c, t0, wall, cancel, results) {
                    return Some(f);
                }
            }
            return None;
        }
        // foreach: items (with {item}) or a bounded repeat count, optional until-predicate
        let n = if flow.items.is_empty() {
            flow.repeat.unwrap_or(0) as usize
        } else {
            flow.items.len()
        };
        let mut passes = 0usize;
        let mut why = "bound reached".to_string();
        for i in 0..n.min(MAX_LOOP) {
            if step.predicate.is_some() {
                match self.eval_local(win, step) {
                    Ok((true, ev)) => {
                        why = format!("until true ({ev})");
                        break;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        results.push(mk(Status::Failed, String::new(), Some(e.clone())));
                        return Some((
                            fail_status(Status::Failed, results.len()),
                            format!("step {}: {e}", step.id),
                        ));
                    }
                }
            }
            passes += 1;
            let item = flow.items.get(i).cloned().unwrap_or_default();
            for c in &flow.body {
                let mut c2 = subst_step(c, &item);
                c2.id = format!("{}#{}/{}", step.id, i, c.id);
                if let Some(f) = self.run_one(prog, win, &c2, t0, wall, cancel, results) {
                    return Some(f);
                }
            }
        }
        results.push(mk(
            Status::VerifiedSuccess,
            format!("foreach passes={passes} ({why})"),
            None,
        ));
        None
    }

    fn audit_program(&self, prog: &Program, res: &ProgramResult) {
        self.audit(
            json!({"ev":"program","session":prog.session,"window":prog.target_window,
            "status":res.status,"executed":res.executed_steps,"reason":res.reason,
            "total_us":res.total_us}),
        );
    }

    // ------------------------------------------------------------------ step
    fn exec_step(
        &self,
        session: &str,
        bg: bool,
        win: &Win,
        step: &Step,
        wall_left: Duration,
        cancel: &AtomicBool,
    ) -> StepResult {
        let t0 = Instant::now();
        let base_dl = Duration::from_millis(step.deadline_ms.unwrap_or(DEFAULT_STEP_DEADLINE_MS))
            .min(wall_left);
        let mut step_dl = base_dl;
        let mut r = StepResult {
            id: step.id.clone(),
            status: Status::Failed,
            backend: "uia".into(),
            requested_target: step.target.clone(),
            actual_target: None,
            before_generation: String::new(),
            after_generation: String::new(),
            timings: Timings::default(),
            evidence: String::new(),
            attempts: 0,
            safe_retry: false,
            side_effect_state: "none".into(),
            reason: None,
        };
        let done = |mut r: StepResult, t0: Instant| {
            r.timings.total_us = t0.elapsed().as_micros() as u64;
            r.safe_retry = r.status.allows_auto_retry()
                || (r.side_effect_state == "none" && r.status != Status::Cancelled);
            r
        };
        match step.op {
            Op::Assert | Op::WaitFor => {
                let p = step.predicate.as_ref().unwrap();
                let budget = if step.op == Op::WaitFor {
                    step_dl
                } else {
                    Duration::ZERO
                };
                let tv = Instant::now();
                let (ev, fail, ps) =
                    self.verify_poll(win.hwnd, step.target.as_ref(), p, budget, cancel);
                r.timings.verify_us = tv.elapsed().as_micros() as u64;
                r.timings.verify_polls += ps.polls;
                r.timings.verify_wakes += ps.early_wakes;
                r.timings.stab_us += ps.stab_us;
                r.evidence = ev.evidence;
                r.attempts = 1;
                r.status = if ev.ok {
                    Status::VerifiedSuccess
                } else if cancel.load(Ordering::SeqCst) {
                    Status::Cancelled
                } else if fail.is_some() {
                    Status::Failed
                } else if step.op == Op::WaitFor {
                    Status::Timeout
                } else {
                    Status::Failed
                };
                if !ev.ok {
                    r.reason = Some("predicate_false".into());
                }
                return done(r, t0);
            }
            Op::Observe => {
                let req = WorkerRequest::Observe {
                    hwnd: win.hwnd,
                    max_nodes: 4000,
                };
                r.attempts = 1;
                match self.call(&req, step_dl, false) {
                    Ok(WorkerReply::Nodes {
                        nodes,
                        generation,
                        truncated,
                        us,
                    }) => {
                        r.status = Status::VerifiedSuccess;
                        r.after_generation = generation.clone();
                        r.before_generation = generation;
                        r.timings.resolve_us = us;
                        r.evidence = format!("nodes={} truncated={}", nodes.len(), truncated);
                    }
                    Ok(_) => r.reason = Some("unexpected_reply".into()),
                    Err(f) => {
                        r.status = Status::Timeout;
                        r.reason = Some(format!("{f:?}"));
                    }
                }
                return done(r, t0);
            }
            Op::Resolve => {
                let req = WorkerRequest::Query {
                    hwnd: win.hwnd,
                    selector: step.target.clone().unwrap_or_default(),
                };
                r.attempts = 1;
                match self.call(&req, step_dl, false) {
                    Ok(WorkerReply::Nodes { mut nodes, us, .. }) => {
                        r.timings.resolve_us = us;
                        match nodes.len() {
                            1 => {
                                r.status = Status::VerifiedSuccess;
                                r.actual_target = nodes.pop();
                            }
                            0 => r.reason = Some("no_target".into()),
                            n => {
                                r.status = Status::Ambiguous;
                                r.evidence = format!("{n} candidates");
                            }
                        }
                    }
                    Ok(_) => r.reason = Some("unexpected_reply".into()),
                    Err(f) => {
                        r.status = Status::Timeout;
                        r.reason = Some(format!("{f:?}"));
                    }
                }
                return done(r, t0);
            }
            _ => {}
        }

        // ---- acting step
        let need_lease = step.op.needs_input_lease() && !bg;
        if need_lease {
            if let Err(e) = self.acquire(session) {
                r.status = Status::Blocked;
                r.reason = Some(e);
                return done(r, t0);
            }
        }
        // Background: hold WS_EX_NOACTIVATE on the target root until verification + settle are done.
        let _noact = bg.then(|| HeldNoAct::new(win.hwnd));
        let fault = if self.fault_injection {
            step.debug_fault.as_deref()
        } else {
            None
        };
        if fault == Some("kill_before") {
            self.backend.lock().unwrap().kill();
        }
        if fault == Some("hang") {
            let _ = self.call(
                &WorkerRequest::DebugHang { ms: 600_000 },
                Duration::from_millis(300),
                false,
            );
        }
        let selector = step.target.clone().unwrap_or_default();
        let max_attempts = if step.op.idempotent() { 2 } else { 1 };
        loop {
            r.attempts += 1;
            if cancel.load(Ordering::SeqCst) {
                r.status = Status::Cancelled;
                r.reason = Some("stopped".into());
                return done(r, t0);
            }
            // identity re-check right before acting
            if let Err((s, why)) = self.recheck_identity(win) {
                r.status = s;
                r.reason = Some(why);
                return done(r, t0);
            }
            let left = step_dl.saturating_sub(t0.elapsed());
            if left.is_zero() {
                r.status = Status::Timeout;
                r.reason = Some("step_deadline".into());
                r.side_effect_state = if r.attempts > 1 { "unknown" } else { "none" }.into();
                return done(r, t0);
            }
            let req = WorkerRequest::Act {
                hwnd: win.hwnd,
                op: step.op,
                selector: selector.clone(),
                value: step.value.clone(),
                item: step.item.clone(),
                state: step.state,
                keys: step.keys.clone(),
                to: step.to.clone(),
                require_unique: true,
                require_enabled: step.guard.enabled || step.op.mutates(),
                allow_physical: need_lease,
                allowed_pid: win.pid,
                background: bg,
            };
            let kill_after = fault == Some("kill_after_send") && r.attempts == 1;
            let t_rt = Instant::now();
            r.timings.pre_us = t0.elapsed().as_micros() as u64;
            let reply = self.call(&req, left, kill_after);
            r.timings.worker_rt_us += t_rt.elapsed().as_micros() as u64;
            match reply {
                Ok(WorkerReply::Act(o)) => {
                    r.timings.resolve_us += o.resolve_us;
                    r.timings.act_us += o.act_us;
                    if let Some(n) = &o.node {
                        r.actual_target = Some(n.clone());
                    }
                    if let Some(b) = &o.blocked {
                        r.status = Status::Blocked;
                        r.reason = Some(b.clone());
                        return done(r, t0);
                    }
                    match o.resolve {
                        Some(ResolveState::Stale) => {
                            r.status = Status::Stale;
                            r.reason = o.error.clone();
                            return done(r, t0);
                        }
                        Some(ResolveState::None) => {
                            r.status = Status::Failed;
                            r.reason = Some("no_target".into());
                            return done(r, t0);
                        }
                        Some(ResolveState::Ambiguous) => {
                            r.status = Status::Ambiguous;
                            r.evidence = format!("{} candidates", o.candidates);
                            r.reason = Some("ambiguous_target".into());
                            return done(r, t0);
                        }
                        _ => {}
                    }
                    if let (Op::Stroke, Some(e)) = (step.op, &o.error) {
                        if e.starts_with("stroke_") {
                            r.reason = Some(e.clone());
                            r.status = Status::Unknown;
                            r.side_effect_state = "unknown".into();
                            return done(r, t0);
                        }
                    }
                    if let Some(e) = &o.error {
                        r.reason = Some(e.clone());
                        if is_exec_error(e) && !step.op.idempotent() {
                            r.status = Status::Unknown;
                            r.side_effect_state = "unknown".into();
                        } else if is_exec_error(e) {
                            r.side_effect_state = "unknown".into();
                            if r.attempts < max_attempts {
                                continue;
                            }
                        }
                        return done(r, t0);
                    }
                    if !(o.executed || o.noop) {
                        r.reason = Some("nothing_executed".into());
                        return done(r, t0);
                    }
                    r.side_effect_state = if o.executed { "applied" } else { "none" }.into();
                    // A default (display-only) postcondition never proves that the app was notified of a
                    // selection: SetValue on a ComboBox needs an explicit app-level expectation, else unknown.
                    let display_only_combo = step.op == Op::SetValue
                        && o.node.as_ref().is_some_and(|n| n.role == "ComboBox");
                    let expect = step.expect.clone().or_else(|| {
                        if display_only_combo {
                            None
                        } else {
                            default_expect(step, &o.pattern, o.self_select)
                        }
                    });
                    if step.op == Op::Stroke && o.executed {
                        // the worker already proved the stroke by an independent PrintWindow diff inside the bbox
                        r.evidence = o.pattern.clone();
                        r.status = Status::VerifiedSuccess;
                        return done(r, t0);
                    }
                    let Some(exp) = expect else {
                        r.status = Status::Unknown;
                        r.reason = Some("no_postcondition_to_verify".into());
                        return done(r, t0);
                    };
                    // Re-selecting an already selected item dispatches no action, so an app-level event
                    // expectation (status line) can never be produced. One zero-budget read of the explicit
                    // expectation; if unmet, the target STATE (selected) is verified instead and the step is
                    // reported noop_verified with a reason that says the explicit expectation was not evaluated.
                    let mut noop_note: Option<&str> = None;
                    let mut exp = exp;
                    if o.noop && !o.executed && step.op == Op::Select && step.expect.is_some() {
                        if let Some(state_exp) = default_expect(step, &o.pattern, o.self_select) {
                            let (qev, qfail, _) = self.verify_poll(
                                win.hwnd,
                                step.target.as_ref(),
                                &exp,
                                Duration::ZERO,
                                cancel,
                            );
                            if !qev.ok && qfail.is_none() {
                                exp = state_exp;
                                noop_note = Some("noop_state_holds_expect_not_evaluated");
                            }
                        }
                    }
                    let tv = Instant::now();
                    let budget = Duration::from_millis(step.deadline_ms.unwrap_or(1000))
                        .min(step_dl.saturating_sub(t0.elapsed()));
                    let (ev, fail, ps) =
                        self.verify_poll(win.hwnd, step.target.as_ref(), &exp, budget, cancel);
                    r.timings.verify_us += tv.elapsed().as_micros() as u64;
                    r.timings.verify_polls += ps.polls;
                    r.timings.verify_wakes += ps.early_wakes;
                    r.timings.stab_us += ps.stab_us;
                    r.evidence = ev.evidence.clone();
                    if ev.ok {
                        // app identity must be unchanged when the postcondition is accepted
                        if let Err((s, why)) = self.recheck_identity(win) {
                            r.status = s;
                            r.reason = Some(why);
                            return done(r, t0);
                        }
                        if let (true, Some(n)) = (o.noop && !o.executed, noop_note) {
                            r.reason = Some(n.into());
                        }
                        r.status = if o.noop && !o.executed {
                            Status::NoopVerified
                        } else {
                            Status::VerifiedSuccess
                        };
                        return done(r, t0);
                    }
                    if fail.is_some() {
                        r.status = Status::Unknown;
                        r.side_effect_state = "unknown".into();
                        r.reason = Some("verifier_unavailable".into());
                        return done(r, t0);
                    }
                    r.reason = Some("postcondition_not_met".into());
                    if step.op.idempotent() && r.attempts < max_attempts {
                        continue;
                    }
                    r.status = if step.op.idempotent() {
                        Status::Failed
                    } else {
                        Status::Unknown
                    };
                    r.side_effect_state = "unknown".into();
                    return done(r, t0);
                }
                Ok(WorkerReply::Error { message }) => {
                    r.reason = Some(message);
                    return done(r, t0);
                }
                Ok(_) => {
                    r.reason = Some("unexpected_reply".into());
                    return done(r, t0);
                }
                Err(fail) => {
                    // Worker lost (hang / crash) possibly mid-action: state is unknown.
                    r.side_effect_state = "unknown".into();
                    r.reason = Some(format!("worker_{fail:?}"));
                    r.status = if fail == Fail::Timeout {
                        Status::Timeout
                    } else {
                        Status::Unknown
                    };
                    if step.op.idempotent() && r.attempts < max_attempts {
                        // re-check state with a fresh worker before any retry
                        if let Some(exp) = step
                            .expect
                            .clone()
                            .or_else(|| default_expect(step, "", false))
                        {
                            let (ev, _, _) = self.verify_poll(
                                win.hwnd,
                                step.target.as_ref(),
                                &exp,
                                Duration::from_millis(300),
                                cancel,
                            );
                            if ev.ok {
                                r.status = Status::VerifiedSuccess;
                                r.evidence = format!("after worker restart: {}", ev.evidence);
                                return done(r, t0);
                            }
                        }
                        // the retry gets its own deadline window (one retry only)
                        step_dl = t0.elapsed() + base_dl;
                        continue;
                    }
                    return done(r, t0);
                }
            }
        }
    }

    fn recheck_identity(&self, win: &Win) -> Result<(), (Status, String)> {
        let info = (self.lookup)(win.hwnd).ok_or((Status::Stale, "window_gone".to_string()))?;
        match self.policy.lock().unwrap().get(&info.pid) {
            Some(ct) if *ct == info.creation_time && info.pid == win.pid => Ok(()),
            _ => Err((Status::Blocked, "identity_changed".to_string())),
        }
    }

    // ------------------------------------------------------------------ requests
    pub fn handle(&self, req: Request) -> Response {
        let ok = |data: serde_json::Value| Response::Ok { data };
        let err = |m: &str| Response::Error { message: m.into() };
        match req {
            Request::Doctor => {
                let t = Instant::now();
                let ping = self.call(&WorkerRequest::Ping, Duration::from_secs(5), false);
                let restarts = self.backend.lock().unwrap().restarts();
                ok(json!({
                    "protocol": PROTOCOL_VERSION,
                    "worker_ok": matches!(ping, Ok(WorkerReply::Pong)),
                    "worker_ping_us": t.elapsed().as_micros() as u64,
                    "worker_restarts": restarts,
                    "observer": self.observer.is_some(),
                    "observer_ok": self.observer.as_ref().map(|o| matches!(
                        o.lock().unwrap().call(&WorkerRequest::Ping, Duration::from_secs(5), false),
                        Ok(WorkerReply::Pong))),
                    "fault_injection": self.fault_injection,
                    "allowed": self.policy.lock().unwrap().keys().collect::<Vec<_>>(),
                }))
            }
            Request::Windows => {
                match self.call_obs(&WorkerRequest::Windows, Duration::from_secs(5)) {
                    Ok(WorkerReply::Windows { windows }) => {
                        let pol = self.policy.lock().unwrap();
                        let v: Vec<_> = windows
                            .into_iter()
                            .filter(|w| pol.get(&w.pid) == Some(&w.creation_time))
                            .collect();
                        ok(json!({ "windows": v }))
                    }
                    Ok(_) => err("unexpected worker reply"),
                    Err(f) => err(&format!("worker {f:?}")),
                }
            }
            Request::PolicyAllow { pid } => {
                if pid == std::process::id() || pid == 0 || pid == 4 {
                    return err("pid not allowed");
                }
                let ct = (self.ctime)(pid);
                if ct == 0 {
                    return err("cannot read process identity");
                }
                self.policy.lock().unwrap().insert(pid, ct);
                self.audit(json!({"ev":"policy_allow","pid":pid}));
                ok(json!({"pid":pid,"creation_time":ct}))
            }
            Request::PolicyRevoke { pid } => {
                let had = self.policy.lock().unwrap().remove(&pid).is_some();
                self.audit(json!({"ev":"policy_revoke","pid":pid}));
                ok(json!({"revoked":had}))
            }
            Request::Observe {
                session: _,
                window,
                max_nodes,
            } => {
                let w = match self.check_window(&window) {
                    Ok(w) => w,
                    Err((s, r)) => return err(&format!("{s:?}: {r}")),
                };
                match self.call_obs(
                    &WorkerRequest::Observe {
                        hwnd: w.hwnd,
                        max_nodes: max_nodes.min(4000),
                    },
                    Duration::from_secs(5),
                ) {
                    Ok(WorkerReply::Nodes {
                        nodes,
                        generation,
                        truncated,
                        us,
                    }) => ok(
                        json!({"generation":generation,"truncated":truncated,"us":us,"nodes":nodes}),
                    ),
                    Ok(WorkerReply::Error { message }) => err(&message),
                    Ok(_) => err("unexpected worker reply"),
                    Err(f) => err(&format!("worker {f:?}")),
                }
            }
            Request::Resolve {
                session: _,
                window,
                selector,
            } => {
                let w = match self.check_window(&window) {
                    Ok(w) => w,
                    Err((s, r)) => return err(&format!("{s:?}: {r}")),
                };
                match self.call_obs(
                    &WorkerRequest::Query {
                        hwnd: w.hwnd,
                        selector,
                    },
                    Duration::from_secs(5),
                ) {
                    Ok(WorkerReply::Nodes { nodes, us, .. }) => {
                        let state = match nodes.len() {
                            0 => "none",
                            1 => "unique",
                            _ => "ambiguous",
                        };
                        ok(json!({"state":state,"us":us,"nodes":nodes}))
                    }
                    Ok(WorkerReply::Error { message }) => err(&message),
                    Ok(_) => err("unexpected worker reply"),
                    Err(f) => err(&format!("worker {f:?}")),
                }
            }
            Request::Verify {
                session: _,
                window,
                selector,
                predicate,
            } => {
                let w = match self.check_window(&window) {
                    Ok(w) => w,
                    Err((s, r)) => return err(&format!("{s:?}: {r}")),
                };
                if predicate.set_count() != 1 {
                    return err("predicate must set exactly one field");
                }
                let mut rd = Reader {
                    core: self,
                    timeout: Duration::from_secs(5),
                    fail: None,
                    fast: false,
                    obs: true,
                };
                let ev = verify(&mut rd, w.hwnd, Some(&selector), &predicate);
                ok(json!({"ok":ev.ok,"evidence":ev.evidence}))
            }
            Request::Run(p) => Response::Run(self.run_program(&p)),
            Request::Status => {
                let flags: Vec<String> = self.cancel.lock().unwrap().keys().cloned().collect();
                let restarts = self.backend.lock().unwrap().restarts();
                ok(json!({
                    "sessions": flags,
                    "lease": *self.lease.lock().unwrap(),
                    "worker_restarts": restarts,
                }))
            }
            Request::Stop { session } => {
                let c = self.cancel.lock().unwrap();
                for (k, f) in c.iter() {
                    if session.as_ref().is_none_or(|s| s == k) {
                        f.store(true, Ordering::SeqCst);
                    }
                }
                drop(c);
                if session.is_none() {
                    *self.lease.lock().unwrap() = None;
                }
                self.audit(json!({"ev":"stop","session":session}));
                ok(json!({"stopped":true}))
            }
            Request::DebugKillWorker => {
                if !self.fault_injection {
                    return err("fault injection disabled");
                }
                self.backend.lock().unwrap().kill();
                ok(json!({"killed":true}))
            }
            Request::Shutdown => {
                if let Ok(c) = self.cancel.lock() {
                    for f in c.values() {
                        f.store(true, Ordering::SeqCst);
                    }
                }
                self.backend.lock().unwrap().kill();
                if let Some(o) = &self.observer {
                    o.lock().unwrap().kill();
                }
                ok(json!({"shutdown":true}))
            }
        }
    }
}

/// Daemon-side hold of the no-activate style for a whole step; keeps it through a short settle so a delayed
/// activation after the restore cannot slip through. Holding in the daemon (not the worker) means a killed
/// worker cannot strand the style.
struct HeldNoAct(Option<cua_uia::bgmsg::NoActivateGuard>);
impl HeldNoAct {
    fn new(hwnd: u64) -> Self {
        Self(Some(cua_uia::bgmsg::NoActivateGuard::new(
            cua_uia::winutil::hwnd_of(hwnd),
        )))
    }
}
impl Drop for HeldNoAct {
    fn drop(&mut self) {
        // The settle hold is released off the reply path: the client is not made to wait for it.
        if let Some(g) = self.0.take() {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                drop(g);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Scripted backend: replies are popped in order; Query replies are served from `tree`.
    struct Mock {
        acts: VecDeque<Result<WorkerReply, Fail>>,
        tree: Vec<NodeInfo>,
        act_calls: u32,
        kills: u32,
    }

    impl Backend for Mock {
        fn call(
            &mut self,
            req: &WorkerRequest,
            _t: Duration,
            _k: bool,
        ) -> Result<WorkerReply, Fail> {
            match req {
                WorkerRequest::Act { .. } => {
                    self.act_calls += 1;
                    self.acts
                        .pop_front()
                        .unwrap_or(Err(Fail::Died("empty".into())))
                }
                WorkerRequest::Query { .. } | WorkerRequest::Exists { .. } => {
                    Ok(WorkerReply::Nodes {
                        nodes: self.tree.clone(),
                        generation: "g".into(),
                        truncated: false,
                        us: 1,
                    })
                }
                WorkerRequest::Observe { .. } => Ok(WorkerReply::Nodes {
                    nodes: self.tree.clone(),
                    generation: "g1".into(),
                    truncated: false,
                    us: 1,
                }),
                _ => Ok(WorkerReply::Pong),
            }
        }
        fn kill(&mut self) {
            self.kills += 1;
        }
        fn restarts(&self) -> u32 {
            self.kills
        }
    }

    fn node(v: &str) -> NodeInfo {
        NodeInfo {
            runtime_id: "1".into(),
            automation_id: "a".into(),
            name: "n".into(),
            role: "Edit".into(),
            class_name: String::new(),
            enabled: true,
            offscreen: false,
            rect: [0, 0, 1, 1],
            pid: 7,
            value: Some(v.into()),
            toggle_on: None,
            selected: None,
            range: None,
            expanded: None,
            patterns: vec![],
            parent_automation_id: None,
        }
    }

    fn core(acts: Vec<Result<WorkerReply, Fail>>, tree_value: &str) -> Core<Mock> {
        let m = Mock {
            acts: acts.into(),
            tree: vec![node(tree_value)],
            act_calls: 0,
            kills: 0,
        };
        let c = Core::new(
            m,
            true,
            Box::new(|h| {
                Some(WindowInfo {
                    id: format!("w{h}"),
                    hwnd: h,
                    pid: 7,
                    title: String::new(),
                    class_name: String::new(),
                    visible: true,
                    minimized: false,
                    enabled: true,
                    foreground: true,
                    cloaked: false,
                    creation_time: 99,
                    rect: [0, 0, 10, 10],
                })
            }),
            Box::new(|_| 99),
        );
        c.policy.lock().unwrap().insert(7, 99);
        c
    }

    fn act_ok(pattern: &str) -> Result<WorkerReply, Fail> {
        Ok(WorkerReply::Act(ActOutcome {
            resolve: Some(ResolveState::Unique),
            candidates: 1,
            node: Some(node("x")),
            executed: true,
            pattern: pattern.into(),
            ..Default::default()
        }))
    }

    fn prog(op: Op) -> Program {
        Program {
            version: PROTOCOL_VERSION,
            session: "s".into(),
            target_window: "w5".into(),
            initial_snapshot: None,
            deadline_ms: None,
            extended: false,
            on_failure: OnFailure::StopAndReport,
            delivery: Delivery::Foreground,
            steps: vec![Step {
                id: "s1".into(),
                op,
                target: Some(Selector {
                    automation_id: Some("a".into()),
                    ..Default::default()
                }),
                value: Some("hello".into()),
                item: None,
                state: None,
                keys: None,
                predicate: None,
                guard: Guard::default(),
                expect: None,
                deadline_ms: Some(300),
                debug_fault: None,
                commit: false,
                to: None,
                flow: None,
            }],
        }
    }

    #[test]
    fn success_requires_independent_verification() {
        // executor claims success but the fresh read disagrees -> never verified_success
        let c = core(vec![act_ok("Value"), act_ok("Value")], "something else");
        let r = c.run_program(&prog(Op::SetValue));
        assert_ne!(r.status, Status::VerifiedSuccess);
        assert!(!r.status.is_success());
        // fresh read agrees -> success
        let c = core(vec![act_ok("Value")], "hello");
        let r = c.run_program(&prog(Op::SetValue));
        assert_eq!(r.status, Status::VerifiedSuccess);
    }

    #[test]
    fn setvalue_on_combobox_never_verified_by_display_alone() {
        // P1 (M4 task 7): the combo shows the value but the app never got a selection event.
        let combo = |v: &str| {
            let mut n = node(v);
            n.role = "ComboBox".into();
            n
        };
        let reply = Ok(WorkerReply::Act(ActOutcome {
            resolve: Some(ResolveState::Unique),
            candidates: 1,
            node: Some(combo("x")),
            executed: true,
            pattern: "Value".into(),
            ..Default::default()
        }));
        let c = core(vec![reply], "hello");
        let r = c.run_program(&prog(Op::SetValue));
        assert_eq!(r.status, Status::Unknown);
        assert!(!r.status.is_success());
    }

    fn flow_prog(op: Op, flow: Flow, pred: Option<Predicate>) -> Program {
        let mut p = prog(op);
        p.steps[0].target = None;
        p.steps[0].value = None;
        p.steps[0].predicate = pred;
        p.steps[0].flow = Some(flow);
        p
    }

    fn setv(id: &str, v: &str) -> Step {
        let mut st = prog(Op::SetValue).steps.remove(0);
        st.id = id.into();
        st.value = Some(v.into());
        st
    }

    fn eq(v: &str) -> Option<Predicate> {
        Some(Predicate {
            value_equals: Some(v.into()),
            ..Default::default()
        })
    }

    fn branch_target(mut p: Program) -> Program {
        p.steps[0].target = Some(Selector {
            automation_id: Some("a".into()),
            ..Default::default()
        });
        p
    }

    #[test]
    fn branch_takes_then_or_else_on_a_fresh_read() {
        let fl = || Flow {
            then: vec![setv("t", "hello")],
            otherwise: vec![setv("e", "hello")],
            ..Default::default()
        };
        // tree value is "hello": predicate true -> then runs (1 act); false -> else (1 act)
        for (want, branch) in [("hello", "then"), ("nope", "else")] {
            let c = core(vec![act_ok("Value")], "hello");
            let r = c.run_program(&branch_target(flow_prog(Op::Branch, fl(), eq(want))));
            assert_eq!(r.status, Status::VerifiedSuccess, "{branch}");
            assert!(r.steps[0].evidence.contains(&format!("branch={branch}")));
            assert_eq!(r.steps[1].id, if branch == "then" { "t" } else { "e" });
            assert_eq!(c.backend.lock().unwrap().act_calls, 1);
        }
    }

    #[test]
    fn branch_failure_inside_stops_the_program() {
        let c = core(vec![act_ok("Value")], "other");
        let fl = Flow {
            then: vec![setv("t", "hello")],
            ..Default::default()
        };
        let r = c.run_program(&branch_target(flow_prog(Op::Branch, fl, eq("other"))));
        assert!(!r.status.is_success());
    }

    #[test]
    fn foreach_substitutes_item_and_is_bounded() {
        let fl = Flow {
            body: vec![setv("b", "{item}")],
            items: vec!["hello".into(), "hello".into(), "hello".into()],
            ..Default::default()
        };
        let c = core(
            vec![act_ok("Value"), act_ok("Value"), act_ok("Value")],
            "hello",
        );
        let r = c.run_program(&flow_prog(Op::Foreach, fl, None));
        assert_eq!(r.status, Status::VerifiedSuccess);
        assert_eq!(c.backend.lock().unwrap().act_calls, 3);
        assert!(r.steps.iter().any(|s| s.id == "s1#2/b"));
        // a failing pass stops the loop
        let fl = Flow {
            body: vec![setv("b", "{item}")],
            items: vec!["hello".into(), "zzz".into(), "hello".into()],
            ..Default::default()
        };
        let c = core(
            vec![act_ok("Value"), act_ok("Value"), act_ok("Value")],
            "hello",
        );
        let r = c.run_program(&flow_prog(Op::Foreach, fl, None));
        assert!(!r.status.is_success());
        assert!(c.backend.lock().unwrap().act_calls <= 3);
        assert!(!r.steps.iter().any(|s| s.id == "s1#2/b"));
    }

    #[test]
    fn foreach_until_predicate_stops_early() {
        let fl = Flow {
            body: vec![setv("b", "hello")],
            repeat: Some(5),
            ..Default::default()
        };
        // until value_equals hello: tree already "hello" -> zero passes, zero acts
        let c = core(vec![], "hello");
        let r = c.run_program(&branch_target(flow_prog(Op::Foreach, fl, eq("hello"))));
        assert_eq!(r.status, Status::VerifiedSuccess);
        assert_eq!(c.backend.lock().unwrap().act_calls, 0);
        assert!(r.steps[0].evidence.contains("passes=0"));
    }

    fn unknown_then(op: Op, keys: Option<&str>, soft: bool) -> (ProgramResult, usize) {
        let mut p = prog(Op::Drag);
        p.steps[0].value = None;
        p.steps[0].to = Some(Selector {
            automation_id: Some("b".into()),
            ..Default::default()
        });
        let mut s2 = p.steps[0].clone();
        s2.id = "s2".into();
        s2.op = op;
        s2.to = None;
        s2.keys = keys.map(String::from);
        s2.value = if op == Op::SetValue {
            Some("x".into())
        } else {
            None
        };
        p.steps.push(s2);
        if soft {
            p.on_failure = OnFailure::ContinueOnUnknown;
        }
        let c = core(
            vec![act_ok("SendInput:drag"), act_ok("x"), act_ok("x")],
            "x",
        );
        let r = c.run_program(&p);
        let n = r.steps.len();
        (r, n)
    }

    #[test]
    fn continue_on_unknown_skips_noncommitting_but_stops_before_commit() {
        // unknown -> set_value continues (never success)
        let (r, n) = unknown_then(Op::SetValue, None, true);
        assert_eq!(n, 2);
        assert!(r.unresolved_steps.is_empty());
        assert_ne!(r.status, Status::VerifiedSuccess);
        // unknown -> invoke stops, reason + unresolved
        let (r, n) = unknown_then(Op::Invoke, None, true);
        assert_eq!(n, 1);
        assert_eq!(r.status, Status::Unknown);
        assert_eq!(r.unresolved_steps, vec!["s2".to_string()]);
        assert_eq!(
            r.reason.as_deref(),
            Some("stopped_before_commit_after_unknown")
        );
        // unknown -> shortcut enter stops
        let (r, n) = unknown_then(Op::Shortcut, Some("enter"), true);
        assert_eq!(n, 1);
        assert_eq!(
            r.reason.as_deref(),
            Some("stopped_before_commit_after_unknown")
        );
        // default mode: first unknown stops anyway
        let (r, _) = unknown_then(Op::SetValue, None, false);
        assert_eq!(r.unresolved_steps, vec!["s2".to_string()]);
    }

    #[test]
    fn invoke_runs_when_no_unknown_before_it() {
        let mut p = prog(Op::Invoke);
        p.on_failure = OnFailure::ContinueOnUnknown;
        p.steps[0].expect = eq("x");
        let mut s2 = p.steps[0].clone();
        s2.id = "s2".into();
        p.steps.push(s2);
        let c = core(vec![act_ok("x"), act_ok("x")], "x");
        let r = c.run_program(&p);
        assert_eq!(r.steps.len(), 2);
        assert!(r.unresolved_steps.is_empty());
    }

    #[test]
    fn drag_runs_through_the_worker_and_needs_verification() {
        let mut p = prog(Op::Drag);
        p.steps[0].value = None;
        p.steps[0].to = Some(Selector {
            automation_id: Some("b".into()),
            ..Default::default()
        });
        // no postcondition -> executed but unknown, never success
        let c = core(vec![act_ok("SendInput:drag")], "x");
        let r = c.run_program(&p);
        assert_eq!(r.status, Status::Unknown);
        p.steps[0].expect = eq("x");
        let c = core(vec![act_ok("SendInput:drag")], "x");
        assert_eq!(c.run_program(&p).status, Status::VerifiedSuccess);
    }

    #[test]
    fn observer_serves_reads_while_owner_stays_the_mutator() {
        let owner = core(vec![act_ok("Value")], "from-owner");
        let obs = Mock {
            acts: VecDeque::new(),
            tree: vec![node("from-observer")],
            act_calls: 0,
            kills: 0,
        };
        let c = owner.with_observer(obs);
        // a client resolve is answered by the observer worker
        let r = c.handle(Request::Resolve {
            session: "o".into(),
            window: "w5".into(),
            selector: Selector {
                automation_id: Some("a".into()),
                ..Default::default()
            },
        });
        match r {
            Response::Ok { data } => assert_eq!(data["nodes"][0]["value"], "from-observer"),
            other => panic!("{other:?}"),
        }
        // while a program mutates and verifies on the owner worker (fresh read = owner's tree)
        let r = c.run_program(&prog(Op::SetValue));
        assert!(
            !r.status.is_success(),
            "verify reads the owner tree ('from-owner' != 'hello')"
        );
        assert_eq!(c.backend.lock().unwrap().act_calls, 1);
        assert_eq!(c.observer.as_ref().unwrap().lock().unwrap().act_calls, 0);
    }

    #[test]
    fn invoke_without_postcondition_is_unknown() {
        let c = core(vec![act_ok("Invoke")], "x");
        let r = c.run_program(&prog(Op::Invoke));
        assert_eq!(r.status, Status::Unknown);
    }

    #[test]
    fn ambiguous_is_reported_not_guessed() {
        let o = ActOutcome {
            resolve: Some(ResolveState::Ambiguous),
            candidates: 2,
            ..Default::default()
        };
        let c = core(vec![Ok(WorkerReply::Act(o))], "x");
        let r = c.run_program(&prog(Op::Invoke));
        assert_eq!(r.status, Status::Ambiguous);
        assert_eq!(c.backend.lock().unwrap().act_calls, 1);
    }

    #[test]
    fn unknown_is_never_auto_retried_for_side_effecting_op() {
        let c = core(vec![Err(Fail::Died("crash".into())), act_ok("Invoke")], "x");
        let mut p = prog(Op::Invoke);
        p.steps[0].expect = Some(Predicate {
            value_equals: Some("zzz".into()),
            ..Default::default()
        });
        let r = c.run_program(&p);
        assert_eq!(r.status, Status::Unknown);
        assert_eq!(c.backend.lock().unwrap().act_calls, 1);
        assert_eq!(r.steps[0].side_effect_state, "unknown");
    }

    #[test]
    fn idempotent_op_retries_once_after_recheck() {
        let c = core(
            vec![Err(Fail::Died("crash".into())), act_ok("Value")],
            "hello",
        );
        let r = c.run_program(&prog(Op::SetValue));
        // post-restart re-check sees the postcondition already holds -> no second act
        assert_eq!(r.status, Status::VerifiedSuccess);
        assert_eq!(c.backend.lock().unwrap().act_calls, 1);
        let c = core(vec![Err(Fail::Died("crash".into())), act_ok("Value")], "no");
        let r = c.run_program(&prog(Op::SetValue));
        assert_eq!(c.backend.lock().unwrap().act_calls, 2);
        assert!(!r.status.is_success());
    }

    #[test]
    fn disallowed_pid_is_blocked() {
        let c = core(vec![], "x");
        c.policy.lock().unwrap().clear();
        let r = c.run_program(&prog(Op::Invoke));
        assert_eq!(r.status, Status::Blocked);
        assert_eq!(c.backend.lock().unwrap().act_calls, 0);
    }

    #[test]
    fn identity_change_blocks() {
        let c = core(vec![act_ok("Invoke")], "x");
        c.policy.lock().unwrap().insert(7, 12345); // creation time differs
        let r = c.run_program(&prog(Op::Invoke));
        assert_eq!(r.status, Status::Blocked);
    }

    #[test]
    fn stale_snapshot_blocks_before_any_action() {
        let c = core(vec![act_ok("Value")], "hello");
        let mut p = prog(Op::SetValue);
        p.initial_snapshot = Some("old".into());
        let r = c.run_program(&p);
        assert_eq!(r.status, Status::Stale);
        assert_eq!(c.backend.lock().unwrap().act_calls, 0);
        assert_eq!(r.unresolved_steps, vec!["s1".to_string()]);
    }

    #[test]
    fn stop_cancels_remaining_steps() {
        let c = core(vec![act_ok("Value")], "hello");
        let mut p = prog(Op::SetValue);
        let mut s2 = p.steps[0].clone();
        s2.id = "s2".into();
        p.steps.push(s2);
        c.cancel_flag("s").store(false, Ordering::SeqCst);
        // pre-set cancel is cleared at program start, so cancel between steps via a hook:
        // emulate by running one step then flagging
        let r1 = c.run_program(&Program {
            steps: vec![p.steps[0].clone()],
            ..p.clone()
        });
        assert_eq!(r1.status, Status::VerifiedSuccess);
        let _ = c.handle(Request::Stop { session: None });
        assert!(c.cancel_flag("s").load(Ordering::SeqCst));
    }

    #[test]
    fn lease_is_single_owner() {
        let c = core(vec![], "x");
        assert!(c.acquire("a").is_ok());
        assert!(c.acquire("a").is_ok());
        assert!(c.acquire("b").is_err());
        c.release("a");
        assert!(c.acquire("b").is_ok());
    }

    #[test]
    fn debug_kill_requires_fault_injection() {
        let mut c = core(vec![], "x");
        c.fault_injection = false;
        assert!(matches!(
            c.handle(Request::DebugKillWorker),
            Response::Error { .. }
        ));
    }
}
