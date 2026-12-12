//! Program executor: policy, lease, resolve/act/verify with honest statuses (spec 7, 8).

use crate::changes;
use crate::view::{make_proof, resolve_mark, CaptureFn, Captured, MarkTable, STALE_GENERATION};
use crate::worker::{Backend, Fail};
use cua_protocol::*;
use cua_verify::{verify, Eval, FreshReader};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub type Lookup = Box<dyn Fn(u64) -> Option<WindowInfo> + Send + Sync>;
pub type Ctime = Box<dyn Fn(u32) -> u64 + Send + Sync>;

/// Visible top-level windows of the given processes.
pub type WindowsOf = Box<dyn Fn(&[u32]) -> Vec<WindowInfo> + Send + Sync>;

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
    /// On by default (owner 11.12); the owner turns it off with env `CUA_ALLOW_FOREGROUND=0` of the daemon. When off,
    /// foreground delivery and foreground-only ops (stroke) are `blocked: foreground_not_allowed` before the lease and any worker call.
    pub allow_foreground: bool,
    /// Foreground delivery: bring the target window to the front before an acting step (None in unit tests).
    pub activate: Option<Box<dyn Fn(u64) -> bool + Send + Sync>>,
    pub lookup: Lookup,
    pub ctime: Ctime,
    /// WGC window capture (None in unit tests / when unavailable): `cua_view` and per-step proof.
    pub capture: Option<CaptureFn>,
    /// Latest `cua_view` mark table per window (hwnd).
    pub marks: Mutex<HashMap<u64, MarkTable>>,
    /// Visible top-level windows of the given processes (tests inject a fake list).
    pub windows_of: WindowsOf,
    /// Window list of each process at the end of the last run/view (baseline of the next `cua_view` changes).
    pub win_baseline: Mutex<HashMap<u32, Vec<WinRef>>>,
    /// `on_dialog` rules of the running programs, keyed by the program window.
    dialogs: Mutex<HashMap<u64, ActiveRules>>,
    /// Results of dialog handlers that ran during a step (drained by `run_one`, keyed by the program window).
    dialog_results: Mutex<HashMap<u64, Vec<StepResult>>>,
    /// fgwatch sequence up to which foreground events were already attributed to a step of the running program
    fg_seen: std::sync::atomic::AtomicU64,
    sweeping: Mutex<HashSet<u64>>,
    /// Persistent owner consent (`cua allow --app`): approved executables survive app and daemon restarts.
    pub consent: Mutex<cua_protocol::consent::Store>,
    /// pid -> full image path (None in unit tests: consent never matches).
    pub image_of: Box<dyn Fn(u32) -> Option<String> + Send + Sync>,
    /// pid -> runs at a higher integrity level than this daemon (UIPI blocks access).
    pub elevated: Box<dyn Fn(u32) -> bool + Send + Sync>,
    /// Adaptive layer (capability map, failure memory, recipes). Disabled by default; the daemon binary wires it.
    pub learn: cua_protocol::adaptive::Learn,
    /// Run the safe background probe on first contact with an unknown app (orient observe only).
    pub probe_on_orient: bool,
}

fn changes_clip(s: &str) -> String {
    s.chars().take(40).collect()
}

#[derive(Clone)]
struct ActiveRules {
    pid: u32,
    main: u64,
    session: String,
    bg: bool,
    rules: Vec<DialogRule>,
    wall_end: Instant,
}

/// Window/foreground facts at program start (for the `changes` block).
struct ChangeCtx {
    pid: u32,
    wins: Vec<WinRef>,
    fg: u64,
}

/// Blocked reason / message when the owner has not enabled foreground delivery.
/// Settle window after the last background step in which a late app activation is still attributed to it.
const FG_SETTLE_MS: u64 = 40;
pub const FOREGROUND_NOT_ALLOWED: &str = "foreground_not_allowed";
pub const FOREGROUND_NOT_ALLOWED_MSG: &str =
    "foreground delivery is disabled by the owner (CUA_ALLOW_FOREGROUND=0); report it to the user";

fn parse_window_id(id: &str) -> Option<u64> {
    id.strip_prefix('w')?.parse().ok()
}

/// `capture_unavailable: <backend error>`; the Windows Graphics Capture refusal (E_INVALIDARG 0x80070057 from
/// CreateForWindow) gets a plain-language cause and the way out.
fn capture_error_text(e: &str) -> String {
    let refused = e.contains("0x80070057") || e.contains("CreateForWindow");
    if refused {
        format!(
            "capture_unavailable: {e}; capture refused for this window (e.g. antivirus browser/screen protection, protected content); use cua_observe text instead"
        )
    } else {
        format!("capture_unavailable: {e}")
    }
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
    fn window_count(&mut self, hwnd: u64, sel: &WindowSel) -> Result<usize, String> {
        self.core.find_windows(sel, hwnd).map(|v| v.len())
    }
    fn text_state(
        &mut self,
        hwnd: u64,
        selector: &Selector,
        text: Option<&str>,
        nth: Option<u32>,
    ) -> Result<TextState, String> {
        let req = WorkerRequest::TextRead {
            hwnd,
            selector: selector.clone(),
            text: text.map(String::from),
            nth,
        };
        let r = if self.obs {
            self.core.call_obs(&req, self.timeout)
        } else {
            self.core.call(&req, self.timeout, false)
        };
        match r {
            Ok(WorkerReply::Text(t)) => Ok(t),
            Ok(WorkerReply::Error { message }) => Err(message),
            Ok(_) => Err("unexpected worker reply".into()),
            Err(f) => {
                let m = format!("{f:?}");
                self.fail = Some(f);
                Err(m)
            }
        }
    }
    fn file_ready(&mut self, path: &str) -> Result<bool, String> {
        match std::fs::metadata(path) {
            Ok(m) => Ok(m.is_file() && m.len() > 0),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("file_unreadable:{:?}", e.kind())),
        }
    }
    fn file_written(&mut self, path: &str, within: Duration) -> Result<(bool, String), String> {
        file_written_check(path, within, PROG_START.with(|c| c.get()))
    }
}

/// (window class, node role) whose UIA SetValue is displayed but not committed to the document.
const NON_COMMITTING_CELL_HOSTS: &[(&str, &str)] = &[("XLMAIN", "DataItem")];
const NON_COMMITTING_CELL_REASON: &str = "needs_foreground_typing: this app shows a background cell write but does not store it in the document (the readback would lie). Select the cell (op select), then op type the value and op shortcut Enter with delivery:\"foreground\"; prove the save with expect {file_written:{path}}";

thread_local! {
    /// Wall-clock start of the program running on this connection thread (`file_written` scope).
    static PROG_START: std::cell::Cell<Option<std::time::SystemTime>> = const { std::cell::Cell::new(None) };
}

struct ProgStartGuard(Option<std::time::SystemTime>);
impl Drop for ProgStartGuard {
    fn drop(&mut self) {
        PROG_START.with(|c| c.set(self.0));
    }
}

/// written = regular file, size > 0, mtime >= max(program start, now - within). Never reads the content.
pub(crate) fn file_written_check(
    path: &str,
    within: Duration,
    prog_start: Option<std::time::SystemTime>,
) -> Result<(bool, String), String> {
    let m = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((false, "file_written: missing".into()))
        }
        Err(e) => return Err(format!("file_unreadable:{:?}", e.kind())),
    };
    let mt = m
        .modified()
        .map_err(|e| format!("file_unreadable:{:?}", e.kind()))?;
    let now = std::time::SystemTime::now();
    let floor = now.checked_sub(within).unwrap_or(std::time::UNIX_EPOCH);
    let since = match prog_start {
        Some(p) if p > floor => p,
        _ => floor,
    };
    let ok = m.is_file() && m.len() > 0 && mt >= since;
    let age_ms = now.duration_since(mt).map(|d| d.as_millis()).unwrap_or(0);
    let scope = if prog_start.is_some() {
        "this_program"
    } else {
        "within_s"
    };
    Ok((
        ok,
        format!(
            "file_written: {ok} (size={} age_ms={age_ms} scope={scope})",
            m.len()
        ),
    ))
}

/// Re-read helper for `select` / `set_value`: the control's accessible name often CHANGES with the new selection
/// (ComboBox "Namespace: all" -> "Namespace: Talk"), so the step's own selector no longer matches on the re-read.
/// When the selector matches nothing, look the node up again by what the act resolved: runtime id, then automation
/// id, then (only with an `item` that the node's name/value now contains) the same rectangle. Never guesses between
/// several candidates.
struct Anchored<'a> {
    inner: &'a mut dyn FreshReader,
    anchor: &'a NodeInfo,
    item: Option<&'a str>,
    how: Option<&'static str>,
}

impl Anchored<'_> {
    fn refind(&mut self, hwnd: u64) -> Result<Option<NodeInfo>, String> {
        let sel = Selector {
            role: Some(self.anchor.role.clone()),
            ..Default::default()
        };
        let all = self.inner.query(hwnd, &sel)?;
        let a = self.anchor;
        let uniq = |f: &dyn Fn(&NodeInfo) -> bool| {
            let m: Vec<&NodeInfo> = all.iter().filter(|n| f(n)).collect();
            (m.len() == 1).then(|| m[0].clone())
        };
        if !a.runtime_id.is_empty() {
            if let Some(n) = uniq(&|n| n.runtime_id == a.runtime_id) {
                self.how = Some("runtime_id");
                return Ok(Some(n));
            }
        }
        if !a.automation_id.is_empty() {
            if let Some(n) = uniq(&|n| n.automation_id == a.automation_id) {
                self.how = Some("automation_id");
                return Ok(Some(n));
            }
        }
        if let Some(item) = self.item.filter(|i| !i.is_empty()) {
            let has = |n: &NodeInfo| {
                n.name.contains(item) || n.value.as_deref().is_some_and(|v| v.contains(item))
            };
            if let Some(n) = uniq(&|n| n.rect == a.rect && has(n)) {
                self.how = Some("same_position");
                return Ok(Some(n));
            }
        }
        Ok(None)
    }
}

impl FreshReader for Anchored<'_> {
    fn query(&mut self, hwnd: u64, selector: &Selector) -> Result<Vec<NodeInfo>, String> {
        let v = self.inner.query(hwnd, selector)?;
        if !v.is_empty() {
            return Ok(v);
        }
        Ok(self.refind(hwnd)?.into_iter().collect())
    }
    fn exists(&mut self, hwnd: u64, selector: &Selector) -> Result<Vec<NodeInfo>, String> {
        self.inner.exists(hwnd, selector)
    }
    fn window_count(&mut self, hwnd: u64, sel: &WindowSel) -> Result<usize, String> {
        self.inner.window_count(hwnd, sel)
    }
    fn text_state(
        &mut self,
        hwnd: u64,
        selector: &Selector,
        text: Option<&str>,
        nth: Option<u32>,
    ) -> Result<TextState, String> {
        self.inner.text_state(hwnd, selector, text, nth)
    }
    fn file_ready(&mut self, path: &str) -> Result<bool, String> {
        self.inner.file_ready(path)
    }
    fn file_written(&mut self, path: &str, within: Duration) -> Result<(bool, String), String> {
        self.inner.file_written(path, within)
    }
}

/// Predicate that reads the step target itself (not a window / file / other selector).
fn predicate_is_relative(p: &Predicate) -> bool {
    p.window_exists.is_none()
        && p.window_absent.is_none()
        && p.file_exists.is_none()
        && p.file_written.is_none()
        && p.exists.is_none()
        && p.absent.is_none()
        && p.selection.is_none()
        && p.format.is_none()
}

/// The step's own postcondition is a `file_written` check: the window that carried the commit may legitimately
/// disappear once the file is on disk (Save As / PDF export dialogs). Any other stale stays stale.
fn commit_proves_by_file(step: &Step) -> bool {
    step.expect
        .as_ref()
        .is_some_and(|p| p.file_written.is_some())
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
        Op::SelectText => {
            p.selection = Some(SelectionPred {
                text: step.value.clone()?,
                nth: step.nth,
            })
        }
        Op::SetFormat => p.format = Some(step.format.as_ref()?.as_pred()),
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

#[derive(Debug)]
struct Win {
    hwnd: u64,
    pid: u32,
}

/// Privacy-preserving program shape for the learning loop: structure, selectors, keys, items kept; every free-text value
/// becomes {len, class, h} (class = digits|alpha|alnum|path|text|empty, h = 8-hex FNV hash used only to link equal values).
fn shape_steps(steps: &[Step]) -> serde_json::Value {
    fn fnv(s: &str) -> String {
        let mut h: u32 = 0x811c9dc5;
        for b in s.bytes() {
            h ^= b as u32;
            h = h.wrapping_mul(16777619);
        }
        format!("{h:08x}")
    }
    fn class(s: &str) -> &'static str {
        if s.is_empty() {
            "empty"
        } else if s.chars().all(|c| c.is_ascii_digit()) {
            "digits"
        } else if s.contains(":\\") || s.contains(":/") {
            "path"
        } else if s.chars().all(|c| c.is_alphabetic()) {
            "alpha"
        } else if s.chars().all(|c| c.is_alphanumeric()) {
            "alnum"
        } else {
            "text"
        }
    }
    fn scrub(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::String(s) => *v = json!(format!("h:{}", fnv(s))),
            serde_json::Value::Array(a) => a.iter_mut().for_each(scrub),
            serde_json::Value::Object(o) => o.values_mut().for_each(scrub),
            _ => {}
        }
    }
    let out: Vec<serde_json::Value> = steps
        .iter()
        .map(|st| {
            let mut v = serde_json::to_value(st).unwrap_or_default();
            if let Some(o) = v.as_object_mut() {
                if let Some(val) = st.value.as_ref() {
                    o.insert(
                        "value".into(),
                        json!({"len": val.chars().count(), "class": class(val), "h": fnv(val)}),
                    );
                }
                for k in ["predicate", "expect"] {
                    if let Some(p) = o.get_mut(k) {
                        scrub(p);
                    }
                }
                if let Some(f) = o.get_mut("flow") {
                    if let Some(fo) = f.as_object_mut() {
                        for key in ["then", "else", "body"] {
                            if let Some(a) = fo.get_mut(key).and_then(|x| x.as_array_mut()) {
                                for e in a.iter_mut() {
                                    if let Some(eo) = e.as_object_mut() {
                                        if let Some(sv) = eo.get("value").and_then(|x| x.as_str()).map(String::from) {
                                            eo.insert("value".into(), json!({"len": sv.chars().count(), "class": class(&sv), "h": fnv(&sv)}));
                                        }
                                        for k in ["predicate", "expect"] {
                                            if let Some(p) = eo.get_mut(k) {
                                                scrub(p);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            v
        })
        .collect();
    json!(out)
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
            allow_foreground: false,
            activate: None,
            lookup,
            ctime,
            capture: None,
            marks: Mutex::new(HashMap::new()),
            windows_of: Box::new(cua_uia::winutil::enum_windows_for),
            win_baseline: Mutex::new(HashMap::new()),
            dialogs: Mutex::new(HashMap::new()),
            dialog_results: Mutex::new(HashMap::new()),
            fg_seen: std::sync::atomic::AtomicU64::new(0),
            sweeping: Mutex::new(HashSet::new()),
            consent: Mutex::new(cua_protocol::consent::Store::empty()),
            image_of: Box::new(|_| None),
            elevated: Box::new(|_| false),
            learn: cua_protocol::adaptive::Learn::disabled(),
            probe_on_orient: false,
        }
    }

    /// Enable the adaptive layer (needs `image_of` to identify the app by exe + version stamp).
    pub fn with_learn(mut self, learn: cua_protocol::adaptive::Learn, probe: bool) -> Self {
        self.learn = learn;
        self.probe_on_orient = probe;
        self
    }

    /// App identity for learned data: lowercase exe name + size:mtime stamp of the image (a new version = new stamp).
    fn learn_id(&self, pid: u32) -> Option<cua_protocol::adaptive::AppId> {
        if !self.learn.enabled() {
            return None;
        }
        let img = (self.image_of)(pid)?;
        let exe = cua_protocol::consent::exe_name(&img);
        let stamp = std::fs::metadata(&img)
            .map(|m| {
                let t = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                format!("{}:{t}", m.len())
            })
            .unwrap_or_else(|_| "nostamp".into());
        Some(cua_protocol::adaptive::AppId { exe, stamp })
    }

    /// Safe background probe of an unknown app: expand/collapse and one tab switch (restored), deny-listed names
    /// never touched, background delivery only. Results land in the capability map through the normal step hooks.
    fn probe_app(&self, w: &Win, nodes: &[NodeInfo], id: &cua_protocol::adaptive::AppId) -> usize {
        use cua_protocol::adaptive::plan_probe;
        let mut done = 0;
        for (n, a) in plan_probe(nodes, 4).into_iter().enumerate() {
            let sel = |role: &str, name: &str, aid: &str| {
                let mut o = serde_json::Map::new();
                o.insert("role".into(), json!(role));
                if !aid.is_empty() {
                    o.insert("automation_id".into(), json!(aid));
                } else {
                    o.insert("name".into(), json!(name));
                }
                Value::Object(o)
            };
            let target = sel(&a.role, &a.name, &a.automation_id);
            let steps = if a.kind == "tab" {
                let (r, nm, ai) = a.restore.clone().unwrap_or_default();
                json!([{"id":"p1","op":"select","target":target},
                       {"id":"p2","op":"select","target":sel(&r, &nm, &ai)}])
            } else {
                json!([{"id":"p1","op":"expand","target":target.clone()},
                       {"id":"p2","op":"collapse","target":target}])
            };
            let prog = serde_json::from_value::<Program>(json!({
                "version": PROTOCOL_VERSION, "session": format!("probe{n}"),
                "target_window": format!("w{}", w.hwnd), "delivery": "background",
                "deadline_ms": 4000, "steps": steps}));
            if let Ok(p) = prog {
                self.audit(json!({"ev":"probe","exe":id.exe,"kind":a.kind,"role":a.role}));
                let _ = self.run_program(&p);
                done += 1;
            }
        }
        done
    }

    /// Wire the persistent consent store and the process lookups (the daemon binary; tests inject fakes).
    pub fn with_consent(
        mut self,
        store: cua_protocol::consent::Store,
        image_of: Box<dyn Fn(u32) -> Option<String> + Send + Sync>,
        elevated: Box<dyn Fn(u32) -> bool + Send + Sync>,
    ) -> Self {
        self.consent = Mutex::new(store);
        self.image_of = image_of;
        self.elevated = elevated;
        self
    }

    /// Reason text for a pid that is not allowed: tells the model to ask the OWNER (no grant path in MCP).
    fn not_allowed_reason(&self, pid: u32) -> String {
        match (self.image_of)(pid) {
            Some(img) => {
                if cua_protocol::consent::deny_reason(&img).is_some() {
                    return format!("denied_process: {} is never controlled", cua_protocol::consent::exe_name(&img));
                }
                format!(
                    "pid_not_allowed: ask the user to run `cua allow --app {}` (this runtime has no allow tool)",
                    cua_protocol::consent::exe_name(&img)
                )
            }
            None => "pid_not_allowed: ask the user to run `cua allow --app <exe name of the app>` (this runtime has no allow tool)".into(),
        }
    }

    /// Consent admission: a process that is not in the session policy but whose image is approved in the consent
    /// file joins the session policy (identity = pid + creation time, so a restarted app is admitted afresh).
    /// Ok(true) admitted, Ok(false) not approved, Err(reason) refused (hard deny / elevated).
    fn try_consent(&self, pid: u32, ct: u64) -> Result<bool, String> {
        if ct == 0 || pid == 0 || pid == std::process::id() {
            return Ok(false);
        }
        let Some(img) = (self.image_of)(pid) else {
            return Ok(false);
        };
        if let Some(r) = cua_protocol::consent::deny_reason(&img) {
            return Err(format!("denied_process: {r}"));
        }
        let ok = {
            let mut c = self.consent.lock().unwrap();
            c.reload_if_changed();
            c.matches(&img)
        };
        if !ok {
            return Ok(false);
        }
        if (self.elevated)(pid) {
            return Err("elevated_process".into());
        }
        self.policy.lock().unwrap().insert(pid, ct);
        self.audit(
            json!({"ev":"consent_admit","pid":pid,"exe":cua_protocol::consent::exe_name(&img)}),
        );
        Ok(true)
    }

    pub fn with_windows(mut self, f: WindowsOf) -> Self {
        self.windows_of = f;
        self
    }

    pub fn with_capture(mut self, f: CaptureFn) -> Self {
        self.capture = Some(f);
        self
    }

    pub fn with_foreground(mut self, allow: bool) -> Self {
        self.allow_foreground = allow;
        self
    }

    pub fn with_activate(mut self, f: Box<dyn Fn(u64) -> bool + Send + Sync>) -> Self {
        self.activate = Some(f);
        self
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

    fn changes_begin(&self, win: &Win) -> ChangeCtx {
        ChangeCtx {
            pid: win.pid,
            wins: self.win_refs(win.pid),
            fg: cua_uia::fgwatch::foreground().0,
        }
    }

    /// The `changes` block of one run: windows opened/closed, foreground change + cause, focus, touched values.
    fn changes_end(
        &self,
        prog: &Program,
        win: &Win,
        ctx: &ChangeCtx,
        results: &[StepResult],
    ) -> Option<Changes> {
        let now = self.win_refs(ctx.pid);
        let (opened, closed) = changes::diff_windows(&ctx.wins, &now);
        let mut c = Changes {
            windows_opened: opened,
            windows_closed: closed,
            ..Default::default()
        };
        let (fh, fpid) = cua_uia::fgwatch::foreground();
        if fh != ctx.fg && fh != 0 {
            let allowed = self.policy.lock().unwrap().contains_key(&fpid);
            let to = now
                .iter()
                .find(|w| w.id == format!("w{fh}") || w.pid == fpid && allowed && now.len() == 1)
                .cloned()
                .unwrap_or(WinRef {
                    id: String::new(),
                    title: String::new(),
                    class: String::new(),
                    pid: fpid,
                    owner_pid: None,
                });
            // titles of other processes are never reported
            let to = if allowed {
                to
            } else {
                WinRef {
                    title: String::new(),
                    class: String::new(),
                    ..to
                }
            };
            let runtime = results
                .iter()
                .any(|r| r.fg_cause.as_deref() == Some("runtime"))
                || prog.delivery == Delivery::Foreground && results.iter().any(|r| r.foreground);
            c.foreground = Some(changes::fg_change(to, changes::fg_cause(runtime, allowed)));
        }
        c.focused = self.focus_of(win.hwnd);
        // values of touched controls: pre-act node (ActOutcome.node) vs a fresh read
        let mut seen: HashSet<String> = HashSet::new();
        let mut ops: HashMap<&str, (bool, bool)> = HashMap::new();
        fn walk<'a>(steps: &'a [Step], m: &mut HashMap<&'a str, (bool, bool)>) {
            for s in steps {
                m.insert(&s.id, (s.op.mutates(), s.window.is_some()));
                if let Some(f) = &s.flow {
                    walk(&f.then, m);
                    walk(&f.otherwise, m);
                    walk(&f.body, m);
                }
            }
        }
        walk(&prog.steps, &mut ops);
        for r in results {
            if c.values.len() >= 6 {
                break;
            }
            let (mutates, other_win) = ops.get(r.id.as_str()).copied().unwrap_or((false, true));
            if !mutates || other_win || !r.status.is_success() {
                continue;
            }
            let Some(before) = &r.actual_target else {
                continue;
            };
            if !seen.insert(before.runtime_id.clone()) {
                continue;
            }
            let sel = Selector {
                role: Some(before.role.clone()),
                automation_id: (!before.automation_id.is_empty())
                    .then(|| before.automation_id.clone()),
                name: before.automation_id.is_empty().then(|| before.name.clone()),
                ..Default::default()
            };
            if let Ok(WorkerReply::Nodes { nodes, .. }) = self.call_obs(
                &WorkerRequest::Query {
                    hwnd: win.hwnd,
                    selector: sel,
                },
                Duration::from_millis(1500),
            ) {
                if let [after] = nodes.as_slice() {
                    if let Some(v) = changes::value_change(before, after) {
                        c.values.push(v);
                    }
                }
            }
        }
        self.win_baseline.lock().unwrap().insert(ctx.pid, now);
        changes::finish(c)
    }

    /// `on_dialog`: handle dialogs of the program's process that match an explicit rule. Anything unmatched is left
    /// alone (it shows up in `changes`). Results are queued for `run_one`.
    fn sweep_dialogs(&self, hwnd: u64, cancel: &AtomicBool) {
        let Some(info) = (self.lookup)(hwnd) else {
            return;
        };
        let key = info.pid as u64;
        let rules = match self.dialogs.lock().unwrap().get(&key) {
            Some(r) if r.wall_end > Instant::now() && !r.rules.is_empty() => r.clone(),
            _ => return,
        };
        if !self.sweeping.lock().unwrap().insert(key) {
            return;
        }
        self.sweep_inner(key, &rules, cancel);
        self.sweeping.lock().unwrap().remove(&key);
    }

    fn sweep_inner(&self, key: u64, rules: &ActiveRules, cancel: &AtomicBool) {
        let low = |s: &str| s.to_lowercase();
        for w in self.allowed_windows(rules.pid) {
            if w.hwnd == rules.main {
                continue;
            }
            let is_dialog = w.class_name == "#32770"
                || cua_uia::winutil::owned_by(cua_uia::winutil::hwnd_of(w.hwnd), rules.main);
            if !is_dialog {
                continue;
            }
            let title = low(&w.title);
            let cands: Vec<&DialogRule> = rules
                .rules
                .iter()
                .filter(|r| r.title.split('|').any(|t| title.contains(&low(t))))
                .collect();
            if cands.is_empty() {
                continue;
            }
            let nodes = match self.call_obs(
                &WorkerRequest::Observe {
                    hwnd: w.hwnd,
                    max_nodes: 400,
                },
                Duration::from_millis(1500),
            ) {
                Ok(WorkerReply::Nodes { nodes, .. }) => nodes,
                _ => continue,
            };
            for rule in cands {
                if let Some(t) = &rule.text {
                    let t = low(t);
                    if !nodes
                        .iter()
                        .any(|n| t.split('|').any(|a| low(&n.name).contains(a)))
                    {
                        continue;
                    }
                }
                let Some(btn) = nodes.iter().find(|n| {
                    n.role.eq_ignore_ascii_case("Button") && cua_uia::name_eq(&rule.button, &n.name)
                }) else {
                    continue;
                };
                let n = {
                    let mut q = self.dialog_results.lock().unwrap();
                    q.entry(key).or_default().len() + 1
                };
                let step = Step {
                    id: format!("dlg:{n}"),
                    op: Op::Invoke,
                    target: Some(Selector {
                        role: Some(btn.role.clone()),
                        name: Some(btn.name.clone()),
                        ..Default::default()
                    }),
                    value: None,
                    item: None,
                    state: None,
                    keys: None,
                    predicate: None,
                    guard: Guard::default(),
                    expect: Some(Predicate {
                        window_absent: Some(WindowSel {
                            title_equals: Some(w.title.clone()),
                            class_name: Some(w.class_name.clone()),
                            pid: Some(w.pid),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    deadline_ms: Some(3000),
                    debug_fault: None,
                    commit: false,
                    deferred: false,
                    to: None,
                    flow: None,
                    window: None,
                    nth: None,
                    format: None,
                };
                let dwin = Win {
                    hwnd: w.hwnd,
                    pid: w.pid,
                };
                let mut r = self.exec_step(
                    &rules.session,
                    rules.bg,
                    &dwin,
                    &step,
                    Duration::from_millis(3000),
                    cancel,
                );
                r.backend = "on_dialog".into();
                r.evidence = format!(
                    "dialog '{}' handled by rule (button '{}'): {}",
                    changes_clip(&w.title),
                    changes_clip(&btn.name),
                    r.evidence
                );
                self.audit(
                    json!({"ev":"on_dialog","session":rules.session,"title":w.title,
                    "button":btn.name,"status":r.status}),
                );
                self.dialog_results
                    .lock()
                    .unwrap()
                    .entry(key)
                    .or_default()
                    .push(r);
                break;
            }
        }
    }

    /// Visible windows of one allowed process (identity checked against the policy).
    fn allowed_windows(&self, pid: u32) -> Vec<WindowInfo> {
        let ok = self.policy.lock().unwrap().get(&pid).copied();
        (self.windows_of)(&[pid])
            .into_iter()
            .filter(|w| w.pid == pid && Some(w.creation_time) == ok)
            .collect()
    }

    /// Windows matching `sel` (scope default: the process of `base_hwnd`; only allowed processes are ever visible).
    pub fn find_windows(&self, sel: &WindowSel, base_hwnd: u64) -> Result<Vec<WindowInfo>, String> {
        let pid = match sel.pid {
            Some(p) => p,
            None => (self.lookup)(base_hwnd).ok_or("window_gone")?.pid,
        };
        if !self.policy.lock().unwrap().contains_key(&pid) {
            return Err(self.not_allowed_reason(pid));
        }
        Ok(self
            .allowed_windows(pid)
            .into_iter()
            .filter(|w| sel.matches_text(&w.title, &w.class_name))
            .filter(|w| {
                !sel.owned
                    || cua_uia::winutil::owned_by(cua_uia::winutil::hwnd_of(w.hwnd), base_hwnd)
            })
            .collect())
    }

    /// A step's own `window`: wait (bounded) for exactly one match; never guesses between several.
    fn resolve_step_window(
        &self,
        base: &Win,
        ws: &WindowSel,
        budget: Duration,
        cancel: &AtomicBool,
    ) -> Result<Win, (Status, String)> {
        let t = Instant::now();
        loop {
            match self.find_windows(ws, base.hwnd) {
                Err(e) => return Err((Status::Blocked, e)),
                Ok(v) if v.len() == 1 => {
                    return Ok(Win {
                        hwnd: v[0].hwnd,
                        pid: v[0].pid,
                    })
                }
                Ok(v) if v.len() > 1 => return Err((Status::Ambiguous, "ambiguous_window".into())),
                Ok(_) => {}
            }
            if t.elapsed() >= budget || cancel.load(Ordering::SeqCst) {
                return Err((Status::Failed, "window_not_found".into()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn win_refs(&self, pid: u32) -> Vec<WinRef> {
        self.allowed_windows(pid)
            .iter()
            .map(|w| {
                let o = cua_uia::winutil::owner_of(cua_uia::winutil::hwnd_of(w.hwnd));
                let opid = (o != 0)
                    .then(|| cua_uia::winutil::window_pid(cua_uia::winutil::hwnd_of(o)))
                    .filter(|p| *p != 0);
                changes::win_ref(w, opid)
            })
            .collect()
    }

    /// UIA focus element of the process of `hwnd` (None when another app has the focus or the read failed).
    fn focus_of(&self, hwnd: u64) -> Option<FocusRef> {
        match self.call_obs(
            &WorkerRequest::Focused { hwnd },
            Duration::from_millis(1500),
        ) {
            Ok(WorkerReply::Nodes { nodes, .. }) => nodes.into_iter().next().map(|n| FocusRef {
                role: n.role,
                name: n.name,
                automation_id: n.automation_id,
            }),
            _ => None,
        }
    }

    /// Window must exist, belong to an allowed process and keep its identity.
    fn check_window(&self, id: &str) -> Result<Win, (Status, String)> {
        let h = parse_window_id(id).ok_or((Status::Failed, "bad_window_id".to_string()))?;
        let info = (self.lookup)(h).ok_or((Status::Stale, "window_gone".to_string()))?;
        let cur = self.policy.lock().unwrap().get(&info.pid).copied();
        if cur == Some(info.creation_time) {
            return Ok(Win {
                hwnd: h,
                pid: info.pid,
            });
        }
        match self.try_consent(info.pid, info.creation_time) {
            Ok(true) => Ok(Win {
                hwnd: h,
                pid: info.pid,
            }),
            Ok(false) => Err((Status::Blocked, self.not_allowed_reason(info.pid))),
            Err(r) => Err((Status::Blocked, r)),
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
            // every poll including the first: a modal the step just raised must not wait for a second poll
            self.sweep_dialogs(hwnd, cancel);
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
        let _ps =
            ProgStartGuard(PROG_START.with(|c| c.replace(Some(std::time::SystemTime::now()))));
        let ids: Vec<String> = prog.steps.iter().map(|s| s.id.clone()).collect();
        let finish = |status, steps: Vec<StepResult>, reason: Option<String>| {
            let executed = steps.len();
            let unresolved = ids.iter().skip(executed).cloned().collect();
            let used_foreground = steps.iter().any(|s: &StepResult| s.foreground);
            ProgramResult {
                version: PROTOCOL_VERSION,
                status,
                executed_steps: executed,
                unresolved_steps: unresolved,
                steps,
                total_us: t0.elapsed().as_micros() as u64,
                reason,
                used_foreground,
                changes: None,
                post: None,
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
        let cctx = self.changes_begin(&win);
        self.dialog_results
            .lock()
            .unwrap()
            .remove(&(win.pid as u64));
        if prog.on_dialog.is_empty() {
            self.dialogs.lock().unwrap().remove(&(win.pid as u64));
        } else {
            self.dialogs.lock().unwrap().insert(
                win.pid as u64,
                ActiveRules {
                    pid: win.pid,
                    main: win.hwnd,
                    session: prog.session.clone(),
                    bg: prog.delivery == Delivery::Background,
                    rules: prog.on_dialog.clone(),
                    wall_end: t0 + wall,
                },
            );
        }
        let mut results: Vec<StepResult> = Vec::new();
        self.fg_seen
            .store(cua_uia::fgwatch::mark(), Ordering::SeqCst);
        let mut top_reached = 0usize;
        let mut stop: Option<(Status, String)> = None;
        let mut soft_unknown: Option<String> = None;
        let mut deferred_unknown: Option<String> = None;
        for (i, step) in prog.steps.iter().enumerate() {
            if soft_unknown.is_some() && is_commit(step) && !step.deferred {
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
                // deferred proof: remember the unproven step, a later verified assert/wait_for clears it
                if step.deferred
                    && results.last().is_some_and(|r| r.status == Status::Unknown)
                    && matches!(f.0, Status::Unknown | Status::Partial)
                {
                    if deferred_unknown.is_none() {
                        deferred_unknown = Some(f.1);
                    }
                    top_reached = i + 1;
                    continue;
                }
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
            if matches!(step.op, Op::Assert | Op::WaitFor)
                && results
                    .last()
                    .is_some_and(|r| r.status == Status::VerifiedSuccess)
            {
                deferred_unknown = None;
            }
            top_reached = i + 1;
        }
        if soft_unknown.is_none() {
            soft_unknown = deferred_unknown;
        }
        self.release(&prog.session);
        self.dialogs.lock().unwrap().remove(&(win.pid as u64));
        self.late_fg_sweep(prog, &mut results);
        let chg = self.changes_end(prog, &win, &cctx, &results);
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
        res.changes = chg.map(Box::new);
        if prog.post == ProofMode::Auto {
            res.post = self.post_state(&win).map(Box::new);
        }
        self.audit_program(prog, &res);
        self.learn_program(prog, &win, &res);
        res
    }

    /// Recipe promotion / demotion from a finished program (redacted shape only; never typed values).
    fn learn_program(&self, prog: &Program, win: &Win, res: &ProgramResult) {
        use cua_protocol::adaptive::ProgOutcome;
        if prog.session.starts_with("probe")
            || !prog.steps.iter().any(|s| s.op.mutates() || s.op.is_flow())
        {
            return;
        }
        let Some(id) = self.learn_id(win.pid) else {
            return;
        };
        let out = match res.status {
            Status::VerifiedSuccess | Status::NoopVerified => ProgOutcome::Verified,
            Status::Stale | Status::Failed | Status::Unknown | Status::Partial => {
                ProgOutcome::Drift
            }
            Status::Blocked
                if res
                    .reason
                    .as_deref()
                    .is_some_and(|r| r.contains("learned_route")) =>
            {
                ProgOutcome::Ignore
            }
            Status::Blocked => ProgOutcome::Drift,
            _ => ProgOutcome::Ignore,
        };
        let ops: Vec<String> = prog
            .steps
            .iter()
            .filter_map(|s| {
                serde_json::to_value(s.op)
                    .ok()
                    .and_then(|v| v.as_str().map(String::from))
            })
            .collect();
        self.learn.note_program(
            &id,
            &cua_protocol::adaptive::redact_steps(&prog.steps),
            ops,
            out,
        );
        self.learn.flush();
    }

    /// Open dialogs / secondary windows of the process of `main` with their ranked actionable controls
    /// (newest-opened first is not tracked: window-list order, owned windows first). Read-only, bounded.
    fn dialogs_state(&self, main: &Win, now: &[WinRef]) -> (Vec<DialogState>, bool) {
        let main_id = format!("w{}", main.hwnd);
        let mut cands: Vec<&WinRef> = now.iter().filter(|w| w.id != main_id).collect();
        cands.sort_by_key(|w| (w.owner_pid.is_none(), w.class != "#32770"));
        let mut lost = cands.len() > POST_MAX_DIALOGS;
        let mut out = Vec::new();
        for w in cands.into_iter().take(POST_MAX_DIALOGS) {
            let Some(h) = parse_window_id(&w.id) else {
                continue;
            };
            let mut d = DialogState {
                id: w.id.clone(),
                title: w.title.chars().take(40).collect(),
                controls: vec![],
            };
            if let Ok(WorkerReply::Nodes { nodes, .. }) = self.call_obs(
                &WorkerRequest::Observe {
                    hwnd: h,
                    max_nodes: 200,
                },
                Duration::from_millis(2000),
            ) {
                // system-menu items of a dialog are noise (and invite closing it)
                let nodes: Vec<_> = nodes.into_iter().filter(|n| n.role != "MenuItem").collect();
                let (c, l) = rank_controls(&nodes, POST_DIALOG_CAP);
                d.controls = c;
                lost |= l;
            }
            out.push(d);
        }
        (out, lost)
    }

    /// Compact post-run state (evidence only): ranked controls of the target window + open dialogs.
    fn post_state(&self, win: &Win) -> Option<PostState> {
        let nodes = match self.call_obs(
            &WorkerRequest::Observe {
                hwnd: win.hwnd,
                max_nodes: 400,
            },
            Duration::from_millis(3000),
        ) {
            Ok(WorkerReply::Nodes { nodes, .. }) => nodes,
            _ => return None,
        };
        let (controls, mut truncated) = rank_controls(&nodes, POST_MAIN_CAP);
        let now = self.win_refs(win.pid);
        let (dialogs, l) = self.dialogs_state(win, &now);
        truncated |= l;
        Some(PostState {
            controls,
            dialogs,
            truncated,
        })
    }

    /// Replace `{mark, generation}` targets by the exact node of that view (see view::resolve_mark).
    fn resolve_step_marks(&self, hwnd: u64, step: &Step) -> Result<Step, (Status, &'static str)> {
        let tables = self.marks.lock().unwrap();
        let table = tables.get(&hwnd);
        let mut out = step.clone();
        for sel in [&mut out.target, &mut out.to].into_iter().flatten() {
            if let Some(m) = sel.mark {
                let g = sel.generation.clone().unwrap_or_default();
                match resolve_mark(table, m, &g) {
                    Ok(s) => *sel = s,
                    Err(r) => {
                        let st = if r == STALE_GENERATION {
                            Status::Stale
                        } else {
                            Status::Failed
                        };
                        return Err((st, r));
                    }
                }
            }
        }
        Ok(out)
    }

    /// Capture after a step and build the proof. Skipped when the step applied nothing. Never touches `status`.
    fn proof_after(
        &self,
        hwnd: u64,
        before: Result<Captured, String>,
        r: &StepResult,
        results: &[StepResult],
    ) -> Option<StepProof> {
        if r.side_effect_state == "none" {
            return None;
        }
        let unavailable = |why: String| StepProof {
            changed: false,
            note: format!("proof unavailable: {why}"),
            region: None,
            changed_fraction: 0.0,
            png_b64: None,
        };
        let before = match before {
            Ok(b) => b,
            Err(e) => return Some(unavailable(e)),
        };
        let after = match self.capture.as_ref()?(hwnd, true) {
            Ok(a) => a,
            Err(e) => return Some(unavailable(e)),
        };
        let used = results
            .iter()
            .filter(|x| x.proof.as_ref().is_some_and(|p| p.png_b64.is_some()))
            .count();
        let mut budget = cua_vision::view::ProofBudget {
            left: cua_vision::view::PROOF_MAX_IMAGES.saturating_sub(used),
        };
        let first = make_proof(&before.image, &after.image, &mut budget);
        if first.changed {
            return Some(first);
        }
        // An unchanged picture may be a frame delivered before the app painted the result (cursor blink, partial
        // paint): look once more before reporting "no visible change".
        std::thread::sleep(std::time::Duration::from_millis(40));
        let again = match self.capture.as_ref()?(hwnd, true) {
            Ok(a) => a,
            Err(_) => return Some(first),
        };
        Some(make_proof(&before.image, &again.image, &mut budget))
    }

    /// `cua_view`: image of one window (WGC, no activation) + numbered marks of one UIA snapshot.
    fn view(&self, window: &str, region: Option<[i32; 4]>, marks: bool) -> Response {
        use cua_vision::view::{
            base64_encode, draw_marks, encode_png, looks_blank, prepare_view, MarkBox,
        };
        let err = |m: String| Response::Error { message: m };
        let w = match self.check_window(window) {
            Ok(w) => w,
            Err((s, r)) => return err(format!("{s:?}: {r}")),
        };
        let Some(cap) = self.capture.as_ref() else {
            return err("capture_unavailable: no capture backend in this daemon".into());
        };
        let info = match (self.lookup)(w.hwnd) {
            Some(i) => i,
            None => return err("Stale: window_gone".into()),
        };
        if info.minimized {
            return err(
                "capture_unavailable: window is minimized (no frame to capture; restore it first)"
                    .into(),
            );
        }
        if info.cloaked {
            return err(
                "capture_unavailable: window is cloaked (on another virtual desktop or hidden)"
                    .into(),
            );
        }
        let cap_img = match cap(w.hwnd, true) {
            Ok(c) => c,
            Err(e) => return err(capture_error_text(&e.to_string())),
        };
        if looks_blank(&cap_img.image) {
            return err("capture_unavailable: the frame is blank (protected content, or the window has not rendered)".into());
        }
        let (mut generation, mut table) = (String::new(), MarkTable::default());
        if marks {
            match self.call_obs(
                &WorkerRequest::Observe {
                    hwnd: w.hwnd,
                    max_nodes: 4000,
                },
                Duration::from_secs(5),
            ) {
                Ok(WorkerReply::Nodes {
                    nodes,
                    generation: g,
                    ..
                }) => {
                    table = MarkTable {
                        marks: crate::view::build_marks(
                            &nodes,
                            cap_img.origin,
                            (cap_img.image.w as i32, cap_img.image.h as i32),
                        ),
                        generation: g.clone(),
                    };
                    generation = g;
                }
                Ok(WorkerReply::Error { message }) => return err(message),
                Ok(_) => return err("unexpected worker reply".into()),
                Err(f) => return err(format!("worker {f:?}")),
            }
        }
        let rect = region.map(|r| cua_vision::geom::Rect::new(r[0], r[1], r[2], r[3]));
        let mut prep = match prepare_view(&cap_img.image, rect) {
            Ok(p) => p,
            Err(e) => return err(format!("bad_region: {e}")),
        };
        let mut shown = Vec::new();
        if marks {
            let boxes: Vec<MarkBox> = table
                .marks
                .iter()
                .filter_map(|m| prep.to_out(&m.rect).map(|r| MarkBox { n: m.n, rect: r }))
                .collect();
            shown = boxes.iter().map(|b| b.n).collect();
            draw_marks(&mut prep.image, &boxes);
        }
        let png = match encode_png(&prep.image) {
            Ok(p) => p,
            Err(e) => return err(format!("encode_failed: {e}")),
        };
        let legend_marks: Vec<_> = table
            .marks
            .iter()
            .filter(|m| shown.contains(&m.n))
            .cloned()
            .collect();
        let marks_json: Vec<_> = legend_marks
            .iter()
            .map(|m| json!({"n":m.n,"role":m.node.role,"name":m.node.name,"automation_id":m.node.automation_id,
                "rect":[m.rect.x,m.rect.y,m.rect.w,m.rect.h]}))
            .collect();
        let out = json!({
            "backend": cap_img.backend,
            "window_rect": [cap_img.origin.0, cap_img.origin.1, cap_img.image.w, cap_img.image.h],
            "window_title": info.title,
            "capture_size": [cap_img.image.w, cap_img.image.h],
            "image_size": [prep.image.w, prep.image.h],
            "scale": prep.scale,
            "crop": [prep.crop.x, prep.crop.y, prep.crop.w, prep.crop.h],
            "generation": generation,
            "marks": marks_json,
            "legend": crate::view::legend(&legend_marks),
            "png_b64": base64_encode(&png),
        });
        if marks {
            let mut t = self.marks.lock().unwrap();
            if t.len() >= 32 && !t.contains_key(&w.hwnd) {
                // bounded: forget an arbitrary other window (a stale table only ever answers stale_generation)
                if let Some(k) = t.keys().next().copied() {
                    t.remove(&k);
                }
            }
            t.insert(w.hwnd, table);
        }
        self.audit(json!({"ev":"view","window":window,"marks":marks,"generation":generation,"bytes":png.len()}));
        // state push: windows that opened/closed since the last run/view of this process, and the focused element
        let mut out = out;
        let now = self.win_refs(w.pid);
        let prev = self.win_baseline.lock().unwrap().insert(w.pid, now.clone());
        let (opened, closed) = prev
            .map(|p| changes::diff_windows(&p, &now))
            .unwrap_or_default();
        let chg = changes::finish(Changes {
            windows_opened: opened,
            windows_closed: closed,
            focused: self.focus_of(w.hwnd),
            ..Default::default()
        });
        if let Some(c) = chg {
            out["changes"] = serde_json::to_value(c).unwrap_or_default();
        }
        Response::Ok { data: out }
    }

    /// A background step returns as soon as its message is posted; the app may take the foreground a few ms
    /// later (seen: PostMessage VK_DOWN to a multiline WinForms TextBox). After the last step, wait one short
    /// settle window and declare any foreground event of an allowed pid that no step has claimed on the last
    /// background step that did not already declare one (never hidden).
    fn late_fg_sweep(&self, prog: &Program, results: &mut [StepResult]) {
        if prog.delivery != Delivery::Background || results.is_empty() {
            return;
        }
        let seen = self.fg_seen.load(Ordering::SeqCst);
        let hit = |s: &Self| {
            let pol = s.policy.lock().unwrap();
            cua_uia::fgwatch::since(seen)
                .iter()
                .any(|e| pol.contains_key(&e.pid))
        };
        let deadline = Instant::now() + Duration::from_millis(FG_SETTLE_MS);
        let mut found = hit(self);
        while !found && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            found = hit(self);
        }
        if !found {
            return;
        }
        if let Some(r) = results
            .iter_mut()
            .rev()
            .find(|r| !r.foreground && !r.id.starts_with("dlg:"))
        {
            r.foreground = true;
            r.fg_cause = Some("app_activated".into());
            let id = r.id.clone();
            self.audit(
                json!({"ev":"foreground_app_activated","session":prog.session,
                "step":id,"window":prog.target_window,"by":"late_event"}),
            );
        }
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
        // a step may target a window that appeared during the run (dialog by title/class/owner)
        let ov_win;
        let win = match &step.window {
            None => win,
            Some(ws) => {
                let budget =
                    Duration::from_millis(step.deadline_ms.unwrap_or(DEFAULT_STEP_DEADLINE_MS))
                        .min(wall.saturating_sub(el));
                match self.resolve_step_window(win, ws, budget, cancel) {
                    Ok(w) => {
                        ov_win = w;
                        &ov_win
                    }
                    Err((status, reason)) => {
                        let r = StepResult {
                            id: step.id.clone(),
                            status,
                            backend: "window".into(),
                            requested_target: step.target.clone(),
                            actual_target: None,
                            before_generation: String::new(),
                            after_generation: String::new(),
                            timings: Timings::default(),
                            evidence: "the step's `window` did not resolve to exactly one window of an allowed process"
                                .into(),
                            attempts: 0,
                            safe_retry: true,
                            side_effect_state: "none".into(),
                            reason: Some(reason),
                            foreground: false,
                            fg_cause: None,
                            proof: None,
                        };
                        self.audit(json!({"ev":"step","session":prog.session,"step":r.id,
                            "status":r.status,"reason":r.reason}));
                        let st = r.status;
                        results.push(r);
                        return Some((
                            fail_status(st, results.len()),
                            format!("step {}: {:?}", step.id, st),
                        ));
                    }
                }
            }
        };
        // set-of-marks targets: resolved against the latest cua_view of this window before anything runs
        let resolved;
        let step = if step.target.as_ref().is_some_and(|t| t.mark.is_some())
            || step.to.as_ref().is_some_and(|t| t.mark.is_some())
        {
            match self.resolve_step_marks(win.hwnd, step) {
                Ok(s) => {
                    resolved = s;
                    &resolved
                }
                Err((status, reason)) => {
                    let r = StepResult {
                        id: step.id.clone(),
                        status,
                        backend: "marks".into(),
                        requested_target: step.target.clone(),
                        actual_target: None,
                        before_generation: String::new(),
                        after_generation: String::new(),
                        timings: Timings::default(),
                        evidence: if reason == STALE_GENERATION {
                            "the view this mark belongs to is not the latest one: call cua_view again and use its new generation"
                                .into()
                        } else {
                            "that mark number was not drawn in the view with this generation".into()
                        },
                        attempts: 0,
                        safe_retry: true,
                        side_effect_state: "none".into(),
                        reason: Some(reason.to_string()),
                        foreground: false,
                        fg_cause: None,
                        proof: None,
                    };
                    self.audit(
                        json!({"ev":"step","session":prog.session,"window":prog.target_window,
                        "step":r.id,"status":r.status,"reason":r.reason,"target":step.target}),
                    );
                    let st = r.status;
                    results.push(r);
                    return Some((
                        fail_status(st, results.len()),
                        format!("step {}: {:?}", step.id, st),
                    ));
                }
            }
        } else {
            step
        };
        if step.op.is_flow() {
            return self.run_flow(prog, win, step, t0, wall, cancel, results);
        }
        // visual proof (evidence only): window before the step, window after it
        let proof_on = prog.proof == ProofMode::Auto && step.op.mutates() && self.capture.is_some();
        let before = if proof_on {
            self.capture.as_ref().map(|c| c(win.hwnd, false))
        } else {
            None
        };
        let lid = if step.op.mutates() {
            self.learn_id(win.pid)
        } else {
            None
        };
        let lrole = step.target.as_ref().and_then(|t| t.role.clone());
        let lop = serde_json::to_value(step.op)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        let want_bg = prog.delivery == Delivery::Background;
        if let (Some(id), Some(role)) = (&lid, &lrole) {
            if let Some(why) = self.learn.should_skip(id, role, &lop, want_bg) {
                let r = StepResult {
                    id: step.id.clone(),
                    status: Status::Blocked,
                    backend: "learned".into(),
                    requested_target: step.target.clone(),
                    actual_target: None,
                    before_generation: String::new(),
                    after_generation: String::new(),
                    timings: Timings::default(),
                    evidence: format!(
                        "skipped without acting: {why}. Try another delivery (foreground) or another control; \
                         `cua-skill learn wipe` clears this memory"
                    ),
                    attempts: 0,
                    safe_retry: true,
                    side_effect_state: "none".into(),
                    reason: Some("learned_route_failure".into()),
                    foreground: false,
                    fg_cause: None,
                    proof: None,
                };
                self.audit(
                    json!({"ev":"learned_skip","session":prog.session,"step":r.id,"why":why}),
                );
                let st = r.status;
                results.push(r);
                return Some((
                    fail_status(st, results.len()),
                    format!("step {}: learned_route_failure", step.id),
                ));
            }
        }
        let fgm = cua_uia::fgwatch::mark();
        let fg0 = cua_uia::fgwatch::foreground();
        let mut r = self.exec_step(
            &prog.session,
            prog.delivery == Delivery::Background,
            win,
            step,
            wall - el,
            cancel,
        );
        if r.foreground && r.fg_cause.is_none() {
            r.fg_cause = Some("runtime".into());
        }
        if let (Some(id), Some(role)) = (&lid, &lrole) {
            let out = cua_protocol::adaptive::classify(r.status, r.reason.as_deref());
            self.learn
                .note_step(id, role, &lop, want_bg && !r.foreground, &out);
        }
        // undeclared steal: the app itself activated one of its windows during a background step. Two
        // independent witnesses: the WinEvent log and the live foreground window (the hook thread delivers
        // out of context, so its event can still be in flight when the step returns).
        if !r.foreground && prog.delivery == Delivery::Background {
            let pol = self.policy.lock().unwrap();
            let by_event = cua_uia::fgwatch::since(fgm)
                .iter()
                .any(|e| pol.contains_key(&e.pid));
            let fg1 = cua_uia::fgwatch::foreground();
            let by_state = fg1.0 != fg0.0 && fg1.0 != 0 && pol.contains_key(&fg1.1);
            drop(pol);
            if by_event || by_state {
                r.foreground = true;
                r.fg_cause = Some("app_activated".into());
                self.audit(
                    json!({"ev":"foreground_app_activated","session":prog.session,
                    "step":r.id,"window":prog.target_window,"by":if by_event {"event"} else {"state"}}),
                );
            }
        }
        self.fg_seen
            .store(cua_uia::fgwatch::mark(), Ordering::SeqCst);
        let handled = self
            .dialog_results
            .lock()
            .unwrap()
            .remove(&(win.pid as u64))
            .unwrap_or_default();
        results.extend(handled);
        if let Some(before) = before {
            r.proof = self.proof_after(win.hwnd, before, &r, results);
        }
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
            foreground: false,
            fg_cause: None,
            proof: None,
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

    /// Release 1.0 (set D, D-xl-01): some grid providers accept UIA SetValue on a cell and echo it back on
    /// read, but never store it in the document (Excel: the saved workbook stayed empty while the readback
    /// "verified"). The readback is therefore no proof there: refuse BEFORE acting, so nothing half-applied.
    fn non_committing_cell(&self, win: &Win, selector: &Selector) -> bool {
        let Some(class) = (self.lookup)(win.hwnd).map(|i| i.class_name) else {
            return false;
        };
        if !NON_COMMITTING_CELL_HOSTS.iter().any(|(c, _)| *c == class) {
            return false;
        }
        let mut rd = Reader {
            core: self,
            timeout: Duration::from_secs(3),
            fail: None,
            fast: false,
            obs: true,
        };
        rd.query(win.hwnd, selector).is_ok_and(|ns| {
            ns.iter().any(|n| {
                NON_COMMITTING_CELL_HOSTS
                    .iter()
                    .any(|(c, role)| *c == class && n.role == *role)
            })
        })
    }

    fn audit_program(&self, prog: &Program, res: &ProgramResult) {
        self.audit(
            json!({"ev":"program","session":prog.session,"window":prog.target_window,
            "status":res.status,"executed":res.executed_steps,"reason":res.reason,
            "total_us":res.total_us,
            "class":prog.target_window.trim_start_matches('w').parse::<u64>().ok()
                .and_then(|h| (self.lookup)(h)).map(|i| i.class_name),
            "shape":shape_steps(&prog.steps),
            "verified":res.status==Status::VerifiedSuccess}),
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
            foreground: false,
            fg_cause: None,
            proof: None,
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
        // Owner opt-in gate: nothing is acquired, focused or sent to a worker before this check.
        if !self.allow_foreground && (!bg || step.op == Op::Stroke) {
            r.status = Status::Blocked;
            r.reason = Some(FOREGROUND_NOT_ALLOWED.into());
            r.evidence = FOREGROUND_NOT_ALLOWED_MSG.into();
            self.audit(json!({"ev":"foreground_blocked","session":session,"step":step.id}));
            return done(r, t0);
        }
        if !bg || step.op == Op::Stroke {
            // owner rule 11.12: allowed when needed, always marked (result + audit)
            r.foreground = true;
            self.audit(json!({"ev":"foreground_used","session":session,"step":step.id}));
        }
        let need_lease = step.op.needs_input_lease() && !bg;
        if need_lease {
            if let Err(e) = self.acquire(session) {
                r.status = Status::Blocked;
                r.reason = Some(e);
                return done(r, t0);
            }
        }
        // Foreground delivery: activate the target only after the lease is ours (marked above).
        if r.foreground {
            if let Some(act) = &self.activate {
                if !act(win.hwnd) {
                    self.release(session);
                    r.status = Status::Blocked;
                    r.reason = Some("activate_failed".into());
                    r.evidence = "foreground delivery: Windows refused to bring the target window to the front".into();
                    return done(r, t0);
                }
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
        if step.op == Op::SetValue && self.non_committing_cell(win, &selector) {
            r.status = Status::Blocked;
            r.reason = Some(NON_COMMITTING_CELL_REASON.into());
            return done(r, t0);
        }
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
                nth: step.nth,
                format: step.format.clone(),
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
                        // no verify poll will run: still honour the explicit on_dialog rules for a dialog this step raised
                        self.sweep_dialogs(win.hwnd, cancel);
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
                    let (mut ev, fail, ps) =
                        self.verify_poll(win.hwnd, step.target.as_ref(), &exp, budget, cancel);
                    // the control may have been renamed by the very change we made: re-find it by identity
                    if !ev.ok
                        && fail.is_none()
                        && matches!(step.op, Op::Select | Op::SetValue)
                        && predicate_is_relative(&exp)
                    {
                        if let (Some(anchor), Some(t)) = (&o.node, step.target.as_ref()) {
                            let mut rd = Reader {
                                core: self,
                                timeout: Duration::from_millis(3000),
                                fail: None,
                                fast: false,
                                obs: false,
                            };
                            let mut an = Anchored {
                                inner: &mut rd,
                                anchor,
                                item: step.item.as_deref(),
                                how: None,
                            };
                            let ev2 = verify(&mut an, win.hwnd, Some(t), &exp);
                            if let (true, Some(how)) = (ev2.ok, an.how) {
                                ev = Eval {
                                    ok: true,
                                    evidence: format!(
                                        "{} (control re-found by {how}: its name changed after the {})",
                                        ev2.evidence,
                                        if step.op == Op::Select { "selection" } else { "write" }
                                    ),
                                };
                            }
                        }
                    }
                    r.timings.verify_us += tv.elapsed().as_micros() as u64;
                    r.timings.verify_polls += ps.polls;
                    r.timings.verify_wakes += ps.early_wakes;
                    r.timings.stab_us += ps.stab_us;
                    r.evidence = ev.evidence.clone();
                    if matches!(step.op, Op::SelectText | Op::SetFormat) {
                        // the route that wrote the selection (TextPattern.Select / bg:EM_EXSETSEL / bg:EM_SETSEL)
                        r.evidence = format!("{} via {}", r.evidence, o.pattern);
                    }
                    if ev.ok {
                        // app identity must be unchanged when the postcondition is accepted
                        let window_gone = (self.lookup)(win.hwnd).is_none();
                        if let Err((s, why)) = self.recheck_identity_for(win, step) {
                            r.status = s;
                            r.reason = Some(why);
                            return done(r, t0);
                        }
                        if window_gone && commit_proves_by_file(step) {
                            // Save As / PDF export: the dialog closes itself once the file is written
                            r.evidence = format!("{}; window closed after commit", r.evidence);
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

    /// Like `recheck_identity`, but a step that expects its own window to vanish (a dialog button, or a commit proved
    /// by `file_written`: Save As / PDF export closes its dialog once the file is on disk) only needs the
    /// process identity to be unchanged once the window is gone.
    fn recheck_identity_for(&self, win: &Win, step: &Step) -> Result<(), (Status, String)> {
        let closing = step
            .expect
            .as_ref()
            .is_some_and(|p| p.window_absent.is_some())
            || commit_proves_by_file(step);
        if closing && (self.lookup)(win.hwnd).is_none() {
            let ct = (self.ctime)(win.pid);
            return match self.policy.lock().unwrap().get(&win.pid) {
                Some(c) if *c == ct => Ok(()),
                _ => Err((Status::Blocked, "identity_changed".to_string())),
            };
        }
        self.recheck_identity(win)
    }

    /// Reason for a vanished window: `app_exited` when the whole process is gone too (crash or the app quit),
    /// otherwise `window_gone`. The status stays Stale either way: a vanished app proves nothing.
    fn gone_reason(&self, pid: u32) -> String {
        if (self.ctime)(pid) == 0 {
            "app_exited".to_string()
        } else {
            "window_gone".to_string()
        }
    }

    fn recheck_identity(&self, win: &Win) -> Result<(), (Status, String)> {
        let info = (self.lookup)(win.hwnd).ok_or_else(|| (Status::Stale, self.gone_reason(win.pid)))?;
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
                let allowed_apps = {
                    let mut c = self.consent.lock().unwrap();
                    c.reload_if_changed();
                    c.entries().iter().map(|e| e.exe.clone()).collect::<Vec<_>>()
                };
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
                    "allow_foreground": self.allow_foreground,
                    "allow_foreground_hint": if self.allow_foreground { "foreground delivery enabled by the owner (lease + human-activity pause still apply)" } else { FOREGROUND_NOT_ALLOWED_MSG },
                    // pids admitted in this daemon session (consent admits lazily, so this can be empty right after start)
                    "allowed": self.policy.lock().unwrap().keys().collect::<Vec<_>>(),
                    // programs the owner approved persistently (`cua allow --app`, consent.json): exe file names
                    "allowed_apps": allowed_apps,
                }))
            }
            Request::Windows => {
                match self.call_obs(&WorkerRequest::Windows, Duration::from_secs(5)) {
                    Ok(WorkerReply::Windows { windows }) => {
                        // consent admission for windows of approved executables not yet in the session policy
                        let mut seen: Vec<u32> = Vec::new();
                        for w in &windows {
                            let known =
                                self.policy.lock().unwrap().get(&w.pid) == Some(&w.creation_time);
                            if !known && !seen.contains(&w.pid) {
                                seen.push(w.pid);
                                let _ = self.try_consent(w.pid, w.creation_time);
                            }
                        }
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
                if let Some(img) = (self.image_of)(pid) {
                    if let Some(r) = cua_protocol::consent::deny_reason(&img) {
                        return err(&format!("denied_process: {r}"));
                    }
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
                orient,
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
                    }) => {
                        let mut out = json!({"generation":generation,"truncated":truncated,"us":us,"nodes":nodes});
                        if orient {
                            let now = self.win_refs(w.pid);
                            let (dialogs, _) = self.dialogs_state(&w, &now);
                            let main_id = format!("w{}", w.hwnd);
                            out["focused"] = json!(self.focus_of(w.hwnd));
                            out["windows"] = json!(now
                                .iter()
                                .filter(|x| x.id != main_id)
                                .map(|x| json!({"id":x.id,"title":x.title,"owned":x.owner_pid.is_some()}))
                                .take(6)
                                .collect::<Vec<_>>());
                            out["dialogs"] = json!(dialogs);
                            if let Some(id) = self.learn_id(w.pid) {
                                let cls = (self.lookup)(w.hwnd)
                                    .map(|i| i.class_name)
                                    .unwrap_or_default();
                                let classes: Vec<&str> =
                                    nodes.iter().map(|n| n.class_name.as_str()).collect();
                                let area = nodes
                                    .first()
                                    .map(|n| {
                                        (n.rect[2] - n.rect[0]).max(0) as i64
                                            * (n.rect[3] - n.rect[1]).max(0) as i64
                                    })
                                    .unwrap_or(0);
                                let fw = cua_protocol::adaptive::fingerprint(
                                    &cls,
                                    &classes,
                                    nodes.len(),
                                    area,
                                );
                                self.learn.set_framework(&id, fw);
                                let probe = self.probe_on_orient
                                    && dialogs.is_empty()
                                    && fw != cua_protocol::adaptive::Framework::SelfDrawn
                                    && self.learn.needs_probe(&id);
                                if probe {
                                    // mark first: a probe never re-enters, and a crash mid-probe is not repeated
                                    self.learn.mark_probed(&id);
                                    let n = self.probe_app(&w, &nodes, &id);
                                    self.audit(json!({"ev":"probe_done","exe":id.exe,"actions":n}));
                                    self.learn.flush();
                                }
                                out["adaptive"] = self.learn.state(&id, 0);
                            }
                        }
                        ok(out)
                    }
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
            Request::View {
                session: _,
                window,
                region,
                marks,
            } => self.view(&window, region, marks),
            Request::Status => {
                let flags: Vec<String> = self.cancel.lock().unwrap().keys().cloned().collect();
                let restarts = self.backend.lock().unwrap().restarts();
                ok(json!({
                    "sessions": flags,
                    "lease": *self.lease.lock().unwrap(),
                    "worker_restarts": restarts,
                    "allow_foreground": self.allow_foreground,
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
        dlg: Option<Arc<AtomicBool>>,
        open_on_observe: bool,
        fg_on_observe: bool,
        fg_late_on_observe: bool,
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
                    if let Some(d) = &self.dlg {
                        d.store(false, Ordering::SeqCst);
                    }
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
                WorkerRequest::Observe { .. } => {
                    if self.fg_on_observe {
                        cua_uia::fgwatch::record_event(5, 7);
                    }
                    if self.fg_late_on_observe {
                        std::thread::spawn(|| {
                            std::thread::sleep(Duration::from_millis(15));
                            cua_uia::fgwatch::record_event(5, 7);
                        });
                    }
                    if let (true, Some(d)) = (self.open_on_observe, &self.dlg) {
                        d.store(true, Ordering::SeqCst);
                    }
                    Ok(WorkerReply::Nodes {
                        nodes: self.tree.clone(),
                        generation: "g1".into(),
                        truncated: false,
                        us: 1,
                    })
                }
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
            dlg: None,
            open_on_observe: false,
            fg_on_observe: false,
            fg_late_on_observe: false,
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
        )
        .with_foreground(true);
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
            proof: ProofMode::Off,
            post: ProofMode::Off,
            on_dialog: vec![],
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
                deferred: false,
                to: None,
                flow: None,
                window: None,
                nth: None,
                format: None,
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
    fn post_state_is_evidence_only_and_off_by_default() {
        // a failing program keeps its non-success status although the post-state shows the wanted value
        let c = core(vec![act_ok("Value"), act_ok("Value")], "something else");
        let mut p = prog(Op::SetValue);
        p.post = ProofMode::Auto;
        p.steps[0].value = Some("something else".into());
        let ok = c.run_program(&p);
        assert!(ok.post.is_some());
        let post = ok.post.unwrap();
        assert!(
            post.controls.iter().any(|l| l.contains("something else")),
            "{:?}",
            post.controls
        );
        // unproven step stays unproven even though the post-state shows the requested value
        let c = core(vec![act_ok("Value"), act_ok("Value")], "hello");
        let mut p = prog(Op::SetValue);
        p.post = ProofMode::Auto;
        p.steps[0].value = Some("zzz".into());
        let r = c.run_program(&p);
        assert!(!r.status.is_success());
        assert!(r.post.is_some());
        // default (Off) = no post-state, gates/benches unchanged
        let c = core(vec![act_ok("Value")], "hello");
        let r = c.run_program(&prog(Op::SetValue));
        assert!(r.post.is_none());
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
    fn deferred_unknown_is_cleared_only_by_a_later_verified_assert() {
        let build = |with_assert: bool| {
            let mut p = prog(Op::Drag);
            p.steps[0].value = None;
            p.steps[0].to = Some(Selector {
                automation_id: Some("b".into()),
                ..Default::default()
            });
            p.steps[0].deferred = true;
            let mut s2 = p.steps[0].clone();
            s2.id = "s2".into();
            s2.op = Op::Invoke;
            s2.to = None;
            p.steps.push(s2);
            if with_assert {
                let mut s3 = p.steps[0].clone();
                s3.id = "s3".into();
                s3.op = Op::Assert;
                s3.to = None;
                s3.deferred = false;
                s3.predicate = eq("x");
                p.steps.push(s3);
            }
            let c = core(
                vec![act_ok("SendInput:drag"), act_ok("x"), act_ok("x")],
                "x",
            );
            c.run_program(&p)
        };
        // deferred unknown steps do not stop the following commit step, and a verified assert proves the outcome
        let r = build(true);
        assert_eq!(r.steps.len(), 3, "{r:?}");
        assert_eq!(r.status, Status::VerifiedSuccess, "{r:?}");
        // without a proving step the program is never success
        let r = build(false);
        assert_eq!(r.steps.len(), 2);
        assert_ne!(r.status, Status::VerifiedSuccess);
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
            dlg: None,
            open_on_observe: false,
            fg_on_observe: false,
            fg_late_on_observe: false,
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

    fn learn_core(
        acts: Vec<Result<WorkerReply, Fail>>,
        tree: &str,
        name: &str,
    ) -> (Core<Mock>, std::path::PathBuf) {
        let d = std::env::temp_dir().join(format!("cua-core-learn-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let c = core(acts, tree).with_consent(
            cua_protocol::consent::Store::empty(),
            Box::new(|_| Some(r"C:\Apps\foo.exe".to_string())),
            Box::new(|_| false),
        );
        (
            c.with_learn(cua_protocol::adaptive::Learn::at(&d), false),
            d,
        )
    }

    fn role_prog(op: Op) -> Program {
        let mut p = prog(op);
        p.steps[0].target.as_mut().unwrap().role = Some("Edit".into());
        p
    }

    #[test]
    fn failed_route_is_remembered_skipped_and_never_upgraded() {
        // the background route is structurally refused (needs foreground), twice -> remembered
        // (unverified / timeout results are neutral since release 1.0: they never feed failure memory)
        let blocked = || {
            Ok(WorkerReply::Act(ActOutcome {
                resolve: Some(ResolveState::Unique),
                candidates: 1,
                node: Some(node("x")),
                executed: false,
                blocked: Some("needs_foreground".into()),
                ..Default::default()
            }))
        };
        let acts: Vec<_> = (0..12).map(|_| blocked()).collect();
        let (c, d) = learn_core(acts, "something else", "fail");
        for _ in 0..2 {
            let r = c.run_program(&role_prog(Op::SetValue));
            assert!(!r.status.is_success());
        }
        let calls = c.backend.lock().unwrap().act_calls;
        let r = c.run_program(&role_prog(Op::SetValue));
        assert_eq!(r.status, Status::Blocked, "{:?}", r.reason);
        assert!(r.reason.clone().unwrap().contains("learned_route"));
        assert_eq!(
            c.backend.lock().unwrap().act_calls,
            calls,
            "skipped without acting"
        );
        // a different control kind is not affected
        let mut p = role_prog(Op::SetValue);
        p.steps[0].target.as_mut().unwrap().role = Some("ComboBox".into());
        assert_ne!(
            c.run_program(&p).reason.unwrap_or_default(),
            "step s1: learned_route_failure"
        );
        // a new Core on the same store (daemon restart) still remembers it
        let (c2, _) = {
            let c2 = core(vec![], "x")
                .with_consent(
                    cua_protocol::consent::Store::empty(),
                    Box::new(|_| Some(r"C:\Apps\foo.exe".to_string())),
                    Box::new(|_| false),
                )
                .with_learn(cua_protocol::adaptive::Learn::at(&d), false);
            (c2, ())
        };
        let r = c2.run_program(&role_prog(Op::SetValue));
        assert!(r.reason.unwrap_or_default().contains("learned_route"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn recipe_trusted_after_three_verified_runs_without_audit_and_without_values() {
        let acts: Vec<_> = (0..6).map(|_| act_ok("Value")).collect();
        let (c, d) = learn_core(acts, "hello", "recipe");
        for _ in 0..3 {
            assert_eq!(
                c.run_program(&role_prog(Op::SetValue)).status,
                Status::VerifiedSuccess
            );
        }
        let id = c.learn_id(7).unwrap();
        assert_eq!(c.learn.state(&id, 0)["trusted_recipes"], 1);
        let txt = std::fs::read_to_string(d.join("foo.exe.json")).unwrap();
        assert!(!txt.contains("hello"), "typed value leaked: {txt}");
        assert_eq!(c.learn.wipe(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn consent_file(name: &str) -> std::path::PathBuf {
        let d =
            std::env::temp_dir().join(format!("cua-core-consent-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("consent.json")
    }

    fn with_image(
        c: Core<Mock>,
        store: cua_protocol::consent::Store,
        img: &'static str,
        elev: bool,
    ) -> Core<Mock> {
        c.policy.lock().unwrap().clear();
        c.with_consent(
            store,
            Box::new(move |_| Some(img.to_string())),
            Box::new(move |_| elev),
        )
    }

    #[test]
    fn consent_admits_approved_exe_and_survives_daemon_restart() {
        let f = consent_file("admit");
        let mut cli = cua_protocol::consent::Store::at(&f);
        // not approved yet: blocked, and the reason tells the model to ask the owner
        let c = with_image(
            core(vec![], "x"),
            cua_protocol::consent::Store::at(&f),
            r"C:\Apps\foo.exe",
            false,
        );
        let r = c.run_program(&prog(Op::Invoke));
        assert_eq!(r.status, Status::Blocked);
        let why = r.reason.clone().unwrap();
        assert!(why.contains("cua allow --app foo.exe"), "{why}");
        // the owner approves (CLI writes the file); the running daemon reloads it by mtime
        cli.add(r"C:\Apps\foo.exe").unwrap();
        let r = c.run_program(&prog(Op::Invoke));
        assert_ne!(
            r.reason.as_deref().unwrap_or("").split(':').next(),
            Some("pid_not_allowed")
        );
        assert!(c.policy.lock().unwrap().contains_key(&7));
        // daemon restart: a brand new Core reads the same file; the app (new creation time) is admitted again
        let c2 = with_image(
            core(vec![], "x"),
            cua_protocol::consent::Store::at(&f),
            r"C:\Apps\foo.exe",
            false,
        );
        assert!(c2.check_window("w5").is_ok());
        // revoke: a fresh daemon refuses again
        cli.remove("foo.exe").unwrap();
        let c3 = with_image(
            core(vec![], "x"),
            cua_protocol::consent::Store::at(&f),
            r"C:\Apps\foo.exe",
            false,
        );
        assert!(c3.check_window("w5").is_err());
    }

    #[test]
    fn doctor_lists_persistent_consent_apps() {
        let f = consent_file("doctor");
        let mut cli = cua_protocol::consent::Store::at(&f);
        cli.add(r"C:\Apps\foo.exe").unwrap();
        cli.add("bar.exe").unwrap();
        let c = with_image(
            core(vec![], "x"),
            cua_protocol::consent::Store::at(&f),
            r"C:\Apps\foo.exe",
            false,
        );
        let r = c.handle(Request::Doctor);
        let v = serde_json::to_value(&r).unwrap();
        let s = v.to_string();
        assert!(s.contains("\"allowed_apps\":[\"foo.exe\",\"bar.exe\"]"), "{s}");
        assert!(s.contains("\"allowed\":[]"), "{s}");
        cli.remove("bar.exe").unwrap();
        let s2 = serde_json::to_value(&c.handle(Request::Doctor)).unwrap().to_string();
        assert!(s2.contains("\"allowed_apps\":[\"foo.exe\"]"), "{s2}");
    }

    #[test]
    fn consent_never_admits_denied_or_elevated() {
        let f = consent_file("deny");
        // hand-edited file listing a denied exe
        std::fs::write(&f, r#"{"version":1,"entries":[{"path":"C:\\Windows\\explorer.exe","exe":"explorer.exe","added":"x"}]}"#).unwrap();
        let c = with_image(
            core(vec![], "x"),
            cua_protocol::consent::Store::at(&f),
            r"C:\Windows\explorer.exe",
            false,
        );
        let e = c.check_window("w5").unwrap_err();
        assert!(e.1.starts_with("denied_process"), "{e:?}");
        // session allow of a denied exe is refused too
        let c = with_image(
            core(vec![], "x"),
            cua_protocol::consent::Store::empty(),
            r"C:\Windows\System32\cmd.exe",
            false,
        );
        match c.handle(Request::PolicyAllow { pid: 4242 }) {
            Response::Error { message } => assert!(message.contains("denied_process"), "{message}"),
            _ => panic!("cmd.exe must be refused"),
        }
        // elevated approved app: honest blocked
        let g = consent_file("elev");
        cua_protocol::consent::Store::at(&g)
            .add(r"C:\Apps\adm.exe")
            .unwrap();
        let c = with_image(
            core(vec![], "x"),
            cua_protocol::consent::Store::at(&g),
            r"C:\Apps\adm.exe",
            true,
        );
        assert_eq!(c.check_window("w5").unwrap_err().1, "elevated_process");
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

    fn shot(v: u8, patch: bool) -> crate::view::Captured {
        let (w, h) = (200usize, 150usize);
        let mut bgra = vec![v; w * h * 4];
        if patch {
            for y in 40..70 {
                for x in 60..120 {
                    for c in 0..3 {
                        bgra[(y * w + x) * 4 + c] = 255 - v;
                    }
                }
            }
        }
        crate::view::Captured {
            image: cua_vision::capture::Image { w, h, bgra },
            origin: (0, 0),
            backend: "mock",
        }
    }

    fn big_node() -> NodeInfo {
        let mut n = node("v");
        n.rect = [10, 10, 90, 40];
        n.runtime_id = "42".into();
        n
    }

    #[test]
    fn view_marks_resolve_to_exact_node_and_stale_generation_blocks_act() {
        let mut c = core(vec![act_ok("Invoke")], "x");
        c.backend.lock().unwrap().tree = vec![big_node()];
        c = c.with_capture(Box::new(|_, _| Ok(shot(10, false))));
        // blank-looking frames are refused, so draw something: patch makes it non-uniform
        c = c.with_capture(Box::new(|_, _| Ok(shot(10, true))));
        let v = c.view("w5", None, true);
        let Response::Ok { data } = v else {
            panic!("{v:?}")
        };
        let gen = data["generation"].as_str().unwrap().to_string();
        assert_eq!(gen, "g1");
        assert!(data["png_b64"].as_str().unwrap().len() > 50);
        assert_eq!(data["marks"].as_array().unwrap().len(), 1);
        // stale generation: nothing is executed, status Stale, reason stale_generation
        let mut p = prog(Op::Invoke);
        p.steps[0].target = Some(Selector {
            mark: Some(1),
            generation: Some("old".into()),
            ..Default::default()
        });
        let r = c.run_program(&p);
        assert_eq!(r.status, Status::Stale);
        assert_eq!(r.steps[0].reason.as_deref(), Some("stale_generation"));
        assert_eq!(c.backend.lock().unwrap().act_calls, 0);
        // unknown mark number
        p.steps[0].target = Some(Selector {
            mark: Some(9),
            generation: Some(gen.clone()),
            ..Default::default()
        });
        let r = c.run_program(&p);
        assert_eq!(r.steps[0].reason.as_deref(), Some("unknown_mark"));
        assert_eq!(c.backend.lock().unwrap().act_calls, 0);
        // right generation: executes on the pinned node
        p.steps[0].target = Some(Selector {
            mark: Some(1),
            generation: Some(gen),
            ..Default::default()
        });
        let r = c.run_program(&p);
        assert_eq!(c.backend.lock().unwrap().act_calls, 1);
        assert_ne!(r.steps[0].reason.as_deref(), Some("stale_generation"));
    }

    #[test]
    fn view_without_capture_or_with_blank_frame_is_capture_unavailable() {
        let c = core(vec![], "x");
        match c.view("w5", None, true) {
            Response::Error { message } => assert!(message.starts_with("capture_unavailable")),
            r => panic!("{r:?}"),
        }
        let c = core(vec![], "x").with_capture(Box::new(|_, _| Ok(shot(0, false))));
        match c.view("w5", None, false) {
            Response::Error { message } => assert!(message.starts_with("capture_unavailable")),
            r => panic!("{r:?}"),
        }
    }

    #[test]
    fn proof_is_evidence_only_never_changes_status_and_budget_is_3() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;
        let n = Arc::new(AtomicU32::new(0));
        let n2 = n.clone();
        // odd calls = before (plain), even calls = after (changed region)
        let cap: crate::view::CaptureFn = Box::new(move |_, _| {
            let k = n2.fetch_add(1, Ordering::SeqCst);
            Ok(shot(10, k % 2 == 1))
        });
        let acts: Vec<_> = (0..5).map(|_| act_ok("x")).collect();
        let c = core(acts, "x").with_capture(cap);
        let mut p = prog(Op::Invoke);
        p.steps[0].expect = eq("x");
        let st = p.steps[0].clone();
        p.steps = (0..5)
            .map(|i| {
                let mut s = st.clone();
                s.id = format!("s{i}");
                s
            })
            .collect();
        // baseline without proof
        let base = c.run_program(&p);
        assert!(base.steps.iter().all(|s| s.proof.is_none()));
        let base_status: Vec<_> = base.steps.iter().map(|s| s.status).collect();
        n.store(0, Ordering::SeqCst);
        c.backend.lock().unwrap().acts = (0..5).map(|_| act_ok("x")).collect();
        p.proof = ProofMode::Auto;
        let r = c.run_program(&p);
        let with: Vec<_> = r.steps.iter().map(|s| s.status).collect();
        assert_eq!(with, base_status, "proof must not change any status");
        let imgs = r
            .steps
            .iter()
            .filter(|s| s.proof.as_ref().is_some_and(|x| x.png_b64.is_some()))
            .count();
        assert_eq!(imgs, 3, "budget: at most 3 images per call");
        let p4 = r.steps[4].proof.as_ref().unwrap();
        assert!(p4.changed && p4.png_b64.is_none() && p4.note.contains("budget"));
    }

    #[test]
    fn proof_unchanged_window_says_no_visible_change() {
        let c = core(vec![act_ok("Invoke")], "x").with_capture(Box::new(|_, _| Ok(shot(10, true))));
        let mut p = prog(Op::Invoke);
        p.proof = ProofMode::Auto;
        let r = c.run_program(&p);
        let pr = r.steps[0].proof.as_ref().unwrap();
        assert!(!pr.changed && pr.png_b64.is_none() && pr.note == "no visible change");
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
    fn foreground_off_blocks_without_worker_call_or_lease() {
        let mut c = core(vec![act_ok("Value")], "hello");
        c.allow_foreground = false;
        let r = c.run_program(&prog(Op::SetValue));
        assert_eq!(r.status, Status::Blocked);
        assert_eq!(r.steps[0].reason.as_deref(), Some("foreground_not_allowed"));
        assert!(r.steps[0].evidence.contains("CUA_ALLOW_FOREGROUND=0"));
        assert_eq!(c.backend.lock().unwrap().act_calls, 0);
        assert!(c.lease.lock().unwrap().is_none());
        // physical op in foreground delivery: same, and no worker call
        let mut c = core(vec![act_ok("Invoke")], "hello");
        c.allow_foreground = false;
        let r = c.run_program(&prog(Op::Click));
        assert_eq!(r.steps[0].reason.as_deref(), Some("foreground_not_allowed"));
        assert_eq!(c.backend.lock().unwrap().act_calls, 0);
    }

    #[test]
    fn foreground_off_blocks_stroke_even_in_background_delivery() {
        let mut c = core(vec![act_ok("Stroke")], "hello");
        c.allow_foreground = false;
        let mut p = prog(Op::Stroke);
        p.steps[0].value = Some("[[1,1],[5,5]]".into());
        p.delivery = Delivery::Background;
        let r = c.run_program(&p);
        assert_eq!(r.status, Status::Blocked);
        assert_eq!(r.steps[0].reason.as_deref(), Some("foreground_not_allowed"));
        assert_eq!(c.backend.lock().unwrap().act_calls, 0);
    }

    #[test]
    fn foreground_off_leaves_background_delivery_unchanged() {
        let mut c = core(vec![act_ok("Value")], "hello");
        c.allow_foreground = false;
        let mut p = prog(Op::SetValue);
        p.delivery = Delivery::Background;
        let r = c.run_program(&p);
        assert_eq!(r.status, Status::VerifiedSuccess);
        assert_eq!(c.backend.lock().unwrap().act_calls, 1);
    }

    #[test]
    fn foreground_on_unchanged_and_reported() {
        let c = core(vec![act_ok("Value")], "hello");
        let r = c.run_program(&prog(Op::SetValue));
        assert_eq!(r.status, Status::VerifiedSuccess);
        assert_eq!(c.backend.lock().unwrap().act_calls, 1);
        let off = Core::new(
            Mock {
                acts: Default::default(),
                tree: vec![],
                act_calls: 0,
                kills: 0,
                dlg: None,
                open_on_observe: false,
                fg_on_observe: false,
                fg_late_on_observe: false,
            },
            false,
            Box::new(|_| None),
            Box::new(|_| 0),
        );
        assert!(!off.allow_foreground, "default is OFF");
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

    // ---- round 1: one-call scenarios, window override, undeclared steals, changes block ----
    fn btn(name: &str) -> NodeInfo {
        NodeInfo {
            role: "Button".into(),
            name: name.into(),
            automation_id: String::new(),
            value: None,
            ..node("")
        }
    }

    fn text(name: &str) -> NodeInfo {
        NodeInfo {
            role: "Text".into(),
            name: name.into(),
            automation_id: String::new(),
            value: None,
            ..node("")
        }
    }

    /// Core whose window list has the main window w5 and, while `dlg` is set, a dialog w9.
    fn core_dlg(dlg: Arc<AtomicBool>, title: &'static str) -> Core<Mock> {
        let c = core(vec![act_ok("invoke")], "v");
        {
            let mut b = c.backend.lock().unwrap();
            b.dlg = Some(dlg.clone());
            b.tree = vec![text("File already exists"), btn("Yes"), btn("No")];
        }
        c.with_windows(Box::new(move |_| {
            let mk = |id: u64, t: &str, class: &str| WindowInfo {
                id: format!("w{id}"),
                hwnd: id,
                pid: 7,
                title: t.into(),
                class_name: class.into(),
                visible: true,
                minimized: false,
                enabled: true,
                foreground: false,
                cloaked: false,
                creation_time: 99,
                rect: [0, 0, 10, 10],
            };
            let mut v = vec![mk(5, "Main", "Frame")];
            if dlg.load(Ordering::SeqCst) {
                v.push(mk(9, title, "#32770"));
            }
            v
        }))
    }

    fn observe_step(id: &str) -> Step {
        let mut s = prog(Op::Observe).steps.remove(0);
        s.id = id.into();
        s.target = None;
        s.value = None;
        s
    }

    #[test]
    fn step_window_resolves_dialog_and_missing_window_fails_cleanly() {
        let dlg = Arc::new(AtomicBool::new(true));
        let c = core_dlg(dlg, "Replace?");
        let mut p = prog(Op::Observe);
        let mut s = observe_step("o1");
        s.window = Some(WindowSel {
            title: Some("replace".into()),
            ..Default::default()
        });
        p.steps = vec![s];
        let r = c.run_program(&p);
        assert_eq!(r.status, Status::VerifiedSuccess, "{:?}", r.reason);
        let mut p2 = prog(Op::Observe);
        let mut s2 = observe_step("o2");
        s2.deadline_ms = Some(60);
        s2.window = Some(WindowSel {
            title: Some("nonexistent".into()),
            ..Default::default()
        });
        p2.steps = vec![s2];
        let r2 = c.run_program(&p2);
        assert_eq!(r2.status, Status::Failed);
        assert_eq!(r2.steps[0].reason.as_deref(), Some("window_not_found"));
    }

    #[test]
    fn on_dialog_presses_only_the_explicitly_named_button_and_reports_it() {
        let dlg = Arc::new(AtomicBool::new(true));
        let c = core_dlg(dlg, "Confirm Save As");
        let mut p = prog(Op::WaitFor);
        p.on_dialog = vec![DialogRule {
            title: "save as".into(),
            text: Some("already exists".into()),
            button: "yes".into(),
        }];
        let mut w = observe_step("w1");
        w.op = Op::WaitFor;
        w.predicate = Some(Predicate {
            window_absent: Some(WindowSel {
                title: Some("Save As".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        w.deadline_ms = Some(2000);
        p.steps = vec![w];
        let r = c.run_program(&p);
        let dbg: Vec<_> = r
            .steps
            .iter()
            .map(|s| (s.id.clone(), s.status, s.reason.clone()))
            .collect();
        assert_eq!(
            r.status,
            Status::VerifiedSuccess,
            "{:?} {:?}",
            r.reason,
            dbg
        );
        assert_eq!(r.steps[0].id, "dlg:1");
        assert_eq!(r.steps[0].backend, "on_dialog");
        assert_eq!(c.backend.lock().unwrap().act_calls, 1);
    }

    #[test]
    fn on_dialog_leaves_unmatched_dialogs_alone_and_changes_reports_them() {
        let dlg = Arc::new(AtomicBool::new(false));
        let c = core_dlg(dlg, "Delete everything?");
        c.backend.lock().unwrap().open_on_observe = true;
        let mut p = prog(Op::Observe);
        p.on_dialog = vec![DialogRule {
            title: "save as".into(),
            text: None,
            button: "yes".into(),
        }];
        p.steps = vec![observe_step("o1")];
        let r = c.run_program(&p);
        assert_eq!(
            c.backend.lock().unwrap().act_calls,
            0,
            "unmatched dialog must not be touched"
        );
        let ch = r.changes.expect("changes");
        assert_eq!(ch.windows_opened.len(), 1);
        assert_eq!(ch.windows_opened[0].title, "Delete everything?");
        let n = serde_json::to_string(&ch).unwrap().chars().count();
        assert!(n <= MAX_CHANGES_CHARS);
    }

    #[test]
    fn app_activated_foreground_in_a_background_step_is_declared() {
        let c = core(vec![], "v");
        c.backend.lock().unwrap().fg_on_observe = true;
        let mut p = prog(Op::Observe);
        p.delivery = Delivery::Background;
        p.steps = vec![observe_step("o1")];
        let r = c.run_program(&p);
        assert!(r.steps[0].foreground);
        assert_eq!(r.steps[0].fg_cause.as_deref(), Some("app_activated"));
        assert!(r.used_foreground);
        c.backend.lock().unwrap().fg_on_observe = false;
        let r2 = c.run_program(&p);
        assert!(!r2.steps[0].foreground);
        assert!(r2.steps[0].fg_cause.is_none());
    }

    #[test]
    fn late_app_activation_after_the_step_returned_is_declared() {
        // regression (R2 hidden steal): the activation event arrives after exec_step returned
        let c = core(vec![], "v");
        c.backend.lock().unwrap().fg_late_on_observe = true;
        let mut p = prog(Op::Observe);
        p.delivery = Delivery::Background;
        p.steps = vec![observe_step("o1")];
        let r = c.run_program(&p);
        assert!(r.steps[0].foreground, "late activation must be declared");
        assert_eq!(r.steps[0].fg_cause.as_deref(), Some("app_activated"));
        assert!(r.used_foreground);
        c.backend.lock().unwrap().fg_late_on_observe = false;
        std::thread::sleep(Duration::from_millis(60));
        let r2 = c.run_program(&p);
        assert!(!r2.steps[0].foreground);
    }
    #[test]
    fn file_written_needs_a_write_inside_the_program_scope() {
        let dir = std::env::temp_dir().join(format!("cua_fw_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("book.xlsx");
        let p = f.to_str().unwrap();
        let w = Duration::from_secs(60);
        assert!(
            !file_written_check(p, w, None).unwrap().0,
            "missing file is not written"
        );
        std::fs::write(&f, b"x").unwrap();
        assert!(
            file_written_check(p, w, None).unwrap().0,
            "fresh write within 60 s"
        );
        // program started after the write: the old write does not count
        let later = std::time::SystemTime::now() + Duration::from_millis(50);
        let (ok, ev) = file_written_check(p, w, Some(later)).unwrap();
        assert!(!ok && ev.contains("this_program"), "{ev}");
        // program started before the write: counts
        let earlier = std::time::SystemTime::now() - Duration::from_secs(5);
        std::fs::write(&f, b"xy").unwrap();
        assert!(file_written_check(p, w, Some(earlier)).unwrap().0);
        // empty file never proves a save
        std::fs::write(&f, b"").unwrap();
        assert!(!file_written_check(p, w, Some(earlier)).unwrap().0);
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// Core whose target window disappears as soon as the (mock) act ran: a dialog closing itself after a commit.
    fn core_window_closes_on_act(expect: Predicate) -> (Core<Mock>, Program) {
        let mut c = core(vec![act_ok("Invoke")], "x");
        let alive = Arc::new(AtomicBool::new(true));
        c.backend.lock().unwrap().dlg = Some(alive.clone());
        let old = std::mem::replace(&mut c.lookup, Box::new(|_| None));
        c.lookup = Box::new(move |h| {
            if alive.load(Ordering::SeqCst) {
                old(h)
            } else {
                None
            }
        });
        let mut p = prog(Op::Invoke);
        p.steps[0].expect = Some(expect);
        (c, p)
    }

    #[test]
    fn vanished_window_with_a_dead_process_is_app_exited_never_success() {
        let (mut c, p) = core_window_closes_on_act(Predicate {
            file_exists: Some(std::env::current_exe().unwrap().to_str().unwrap().into()),
            ..Default::default()
        });
        // the process is gone too (GetProcessTimes fails -> 0)
        c.ctime = Box::new(|_| 0);
        let r = c.run_program(&p);
        assert_eq!(r.steps[0].status, Status::Stale);
        assert_eq!(r.steps[0].reason.as_deref(), Some("app_exited"));
        assert!(!r.status.is_success());
    }

    #[test]
    fn window_closing_after_a_proven_file_write_is_success_with_a_note() {
        let dir = std::env::temp_dir().join(format!("cua_fw_gone_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("out.pdf");
        std::fs::write(&f, b"x").unwrap();
        // mtime in the future of the program start: "written during this program"
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(std::time::SystemTime::now() + Duration::from_secs(30))
            .unwrap();
        let (c, p) = core_window_closes_on_act(Predicate {
            file_written: Some(FileWritten {
                path: f.to_str().unwrap().into(),
                within_s: None,
            }),
            ..Default::default()
        });
        let r = c.run_program(&p);
        assert_eq!(r.status, Status::VerifiedSuccess, "{:?} {:?}", r.reason, r.steps);
        assert!(
            r.steps[0].evidence.contains("window closed after commit"),
            "{}",
            r.steps[0].evidence
        );
        // any other postcondition with a vanished window stays stale
        let (c, p) = core_window_closes_on_act(Predicate {
            file_exists: Some(f.to_str().unwrap().into()),
            ..Default::default()
        });
        let r = c.run_program(&p);
        assert_eq!(r.steps[0].status, Status::Stale);
        assert_eq!(r.steps[0].reason.as_deref(), Some("window_gone"));
        // a file_written that is NOT true never turns into success
        let (c, p) = core_window_closes_on_act(Predicate {
            file_written: Some(FileWritten {
                path: dir.join("missing.pdf").to_str().unwrap().into(),
                within_s: None,
            }),
            ..Default::default()
        });
        let r = c.run_program(&p);
        assert!(!r.status.is_success(), "{:?}", r.status);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fake reader: the combobox was renamed by the selection, so its old name matches nothing.
    struct Renamed {
        nodes: Vec<NodeInfo>,
    }
    impl FreshReader for Renamed {
        fn query(&mut self, _h: u64, sel: &Selector) -> Result<Vec<NodeInfo>, String> {
            Ok(self
                .nodes
                .iter()
                .filter(|n| sel.role.as_ref().is_none_or(|r| *r == n.role))
                .filter(|n| sel.name.as_ref().is_none_or(|x| *x == n.name))
                .filter(|n| sel.automation_id.as_ref().is_none_or(|x| *x == n.automation_id))
                .cloned()
                .collect())
        }
    }

    #[test]
    fn renamed_combobox_is_refound_by_identity_after_select() {
        let mut combo = node("");
        combo.role = "ComboBox".into();
        combo.name = "Namespace: all".into();
        combo.runtime_id = "42".into();
        combo.automation_id = String::new();
        combo.selected = Some(true);
        let anchor = combo.clone(); // what the act resolved (before the change)
        let mut after = combo.clone();
        after.name = "Namespace: Talk".into();
        let target = Selector {
            role: Some("ComboBox".into()),
            name: Some("Namespace: all".into()),
            ..Default::default()
        };
        let want = Predicate {
            selected: Some(true),
            ..Default::default()
        };
        // plain verify: the old name matches nothing -> not ok (the reported bug)
        let mut rd = Renamed { nodes: vec![after.clone()] };
        let plain = verify(&mut rd, 1, Some(&target), &want);
        assert!(!plain.ok, "{}", plain.evidence);
        // anchored by runtime id
        let mut rd = Renamed { nodes: vec![after.clone()] };
        let mut an = Anchored { inner: &mut rd, anchor: &anchor, item: Some("Talk"), how: None };
        assert!(verify(&mut an, 1, Some(&target), &want).ok);
        assert_eq!(an.how, Some("runtime_id"));
        // runtime id changed too: same rectangle AND the new name contains the item
        let mut moved = after.clone();
        moved.runtime_id = "43".into();
        let mut rd = Renamed { nodes: vec![moved.clone()] };
        let mut an = Anchored { inner: &mut rd, anchor: &anchor, item: Some("Talk"), how: None };
        assert!(verify(&mut an, 1, Some(&target), &want).ok);
        assert_eq!(an.how, Some("same_position"));
        // ... but without the item in the name the position alone is not trusted
        let mut rd = Renamed { nodes: vec![moved.clone()] };
        let mut an = Anchored { inner: &mut rd, anchor: &anchor, item: Some("Other"), how: None };
        assert!(!verify(&mut an, 1, Some(&target), &want).ok);
        // two look-alikes: never guesses
        let mut twin = after.clone();
        twin.runtime_id = "99".into();
        let mut rd = Renamed { nodes: vec![after.clone(), after.clone(), twin] };
        let mut an = Anchored { inner: &mut rd, anchor: &anchor, item: None, how: None };
        assert!(!verify(&mut an, 1, Some(&target), &want).ok);
    }

    #[test]
    fn excel_cell_set_value_is_refused_before_acting() {
        let as_excel = |c: &mut Core<Mock>| {
            let old = std::mem::replace(&mut c.lookup, Box::new(|_| None));
            c.lookup = Box::new(move |h| {
                old(h).map(|mut i| {
                    i.class_name = "XLMAIN".into();
                    i
                })
            });
        };
        let mut c = core(vec![], "x");
        as_excel(&mut c);
        c.backend.lock().unwrap().tree[0].role = "DataItem".into();
        let r = c.run_program(&prog(Op::SetValue));
        assert_eq!(r.steps[0].status, Status::Blocked);
        assert!(r.steps[0]
            .reason
            .as_deref()
            .unwrap_or("")
            .starts_with("needs_foreground_typing"));
        assert_eq!(
            c.backend.lock().unwrap().act_calls,
            0,
            "nothing may be sent to the app"
        );
        // an Edit in the same app (Name Box, formula bar) is not a grid cell: not refused
        let mut c2 = core(vec![], "x");
        as_excel(&mut c2);
        let r2 = c2.run_program(&prog(Op::SetValue));
        assert_ne!(
            r2.steps[0].reason.as_deref().unwrap_or(""),
            NON_COMMITTING_CELL_REASON
        );
    }
}
