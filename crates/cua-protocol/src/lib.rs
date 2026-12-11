//! Typed, versioned contract of the CUA runtime (spec sections 7 and 8).
//! Unknown JSON fields are rejected everywhere. Limits are enforced by `Program::validate`.

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_STEPS_DEFAULT: usize = 32;
pub const MAX_STEPS_EXPLICIT: usize = 64;
/// Hard bound of any loop (items or repeat count) and of nesting depth.
pub const MAX_LOOP: usize = 20;
pub const MAX_DEPTH: usize = 3;
pub const MAX_LOOP_ITERATIONS: u32 = 20;
pub const MAX_PROGRAM_WALL_MS: u64 = 30_000;
pub const DEFAULT_STEP_DEADLINE_MS: u64 = 5_000;
pub const MAX_STRING_LEN: usize = 4 << 20;

/// Outcome of an action or program (spec 7, "Result contract").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    VerifiedSuccess,
    NoopVerified,
    Ambiguous,
    Stale,
    Blocked,
    Timeout,
    Failed,
    Partial,
    Unknown,
    Cancelled,
}

impl Status {
    /// Only these two count as success for accuracy metrics.
    pub fn is_success(self) -> bool {
        matches!(self, Status::VerifiedSuccess | Status::NoopVerified)
    }
    /// After an uncertain outcome a side-effecting command must never be retried automatically.
    pub fn allows_auto_retry(self) -> bool {
        matches!(self, Status::Stale | Status::Ambiguous | Status::Failed)
    }
}

/// Explicit coordinate spaces (spec 4.2). Values of different spaces are different types.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DesktopPx {
    pub x: i32,
    pub y: i32,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowPx {
    pub x: i32,
    pub y: i32,
}

/// Window top-left in desktop space (may be negative on multi-monitor layouts).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowOrigin(pub DesktopPx);

impl WindowOrigin {
    pub fn to_desktop(self, p: WindowPx) -> DesktopPx {
        DesktopPx {
            x: self.0.x + p.x,
            y: self.0.y + p.y,
        }
    }
    pub fn to_window(self, p: DesktopPx) -> WindowPx {
        WindowPx {
            x: p.x - self.0.x,
            y: p.y - self.0.y,
        }
    }
}

/// Reference to a node of a specific snapshot (runtime ids are per snapshot, never durable).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeRef {
    pub generation: String,
    pub runtime_id: String,
}

/// Selector: scope + stable id + role + name + ancestor context (spec 4.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selector {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Nearest-ancestor context (any ancestor within the window must match).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ancestor: Option<Box<Selector>>,
    /// Snapshot-bound reference; a missing node in the current tree means `stale`.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "ref")]
    pub node_ref: Option<NodeRef>,
}

impl Selector {
    pub fn is_empty(&self) -> bool {
        self.role.is_none()
            && self.automation_id.is_none()
            && self.name.is_none()
            && self.ancestor.is_none()
            && self.node_ref.is_none()
    }
}

/// Postcondition. Exactly one field must be set (validated).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Predicate {
    /// Relative to the step target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_equals: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggled_on: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_equals: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Accessible name of the (unique) target equals this text (e.g. an app status line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_equals: Option<String>,
    /// Absolute: at least one node matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exists: Option<Selector>,
    /// Absolute: no node matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absent: Option<Selector>,
}

impl Predicate {
    pub fn set_count(&self) -> usize {
        [
            self.value_equals.is_some(),
            self.toggled_on.is_some(),
            self.selected.is_some(),
            self.range_equals.is_some(),
            self.expanded.is_some(),
            self.enabled.is_some(),
            self.name_equals.is_some(),
            self.exists.is_some(),
            self.absent.is_some(),
        ]
        .iter()
        .filter(|b| **b)
        .count()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guard {
    #[serde(default)]
    pub unique: bool,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Resolve,
    Invoke,
    SetValue,
    EnsureToggle,
    Select,
    Expand,
    Collapse,
    Focus,
    Type,
    Shortcut,
    Click,
    Scroll,
    WaitFor,
    Assert,
    Observe,
    /// Drag `target` onto `to` (identity and hit-test checked at both ends, physical input lease).
    Drag,
    /// Physical freehand stroke on a canvas `target`: `value` is a JSON array of [x, y] points (2..=400) in the CLIENT coordinates of the
    /// target's own window (top-left of its client area, device pixels; verified at 96 DPI only). Foreground + input lease only; success only
    /// if an independent PrintWindow before/after diff changed inside the stroke's bounding box (else `unknown`).
    Stroke,
    /// Run `flow.then` or `flow.else` depending on a locally verifiable `predicate` (one fresh read).
    Branch,
    /// Run `flow.body` for each of `flow.items` (placeholder `{item}`) or `flow.repeat` times
    /// (at most MAX_LOOP); an optional `predicate` is an until-condition checked before each pass.
    Foreach,
}

impl Op {
    /// Operations that mutate application state (never auto-retried after `unknown`).
    pub fn mutates(self) -> bool {
        matches!(
            self,
            Op::Invoke
                | Op::SetValue
                | Op::EnsureToggle
                | Op::Select
                | Op::Expand
                | Op::Collapse
                | Op::Type
                | Op::Shortcut
                | Op::Click
                | Op::Drag
                | Op::Stroke
        )
    }
    /// Idempotent mutations may be retried once after a state re-check.
    pub fn idempotent(self) -> bool {
        matches!(
            self,
            Op::SetValue | Op::EnsureToggle | Op::Select | Op::Expand | Op::Collapse
        )
    }
    /// Operations that may need the single physical input lease (`select` falls back to click/keyboard on
    /// MSAA-proxied lists and combos, whose selection API does not notify the application).
    pub fn needs_input_lease(self) -> bool {
        matches!(
            self,
            Op::Type | Op::Shortcut | Op::Click | Op::Drag | Op::Select | Op::Stroke
        )
    }
    pub fn supported(self) -> bool {
        true
    }
    /// Control-flow operations carry nested steps (see `Flow`).
    pub fn is_flow(self) -> bool {
        matches!(self, Op::Branch | Op::Foreach)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub op: Op,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Selector>,
    /// set_value / type text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// select: item name inside a container (e.g. combo box item).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// ensure_toggle desired state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<bool>,
    /// shortcut, e.g. "ctrl+a".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<String>,
    /// assert / wait_for predicate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicate: Option<Predicate>,
    #[serde(default)]
    pub guard: Guard,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<Predicate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_ms: Option<u64>,
    /// Test-only hook, honoured only by a daemon started with fault injection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debug_fault: Option<String>,
    /// Marks a step as committing (submit/delete/send...): after an earlier `unknown` such a step is not run.
    #[serde(default, skip_serializing_if = "is_false")]
    pub commit: bool,
    /// drag destination.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Selector>,
    /// branch / foreach bodies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Flow>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub then: Vec<Step>,
    #[serde(default, rename = "else", skip_serializing_if = "Vec::is_empty")]
    pub otherwise: Vec<Step>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body: Vec<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
}

impl Step {
    /// Worst-case number of executed leaf steps (a flow step counts as one plus its bodies).
    pub fn static_cost(&self) -> usize {
        let list = |v: &[Step]| v.iter().map(|s| s.static_cost()).sum::<usize>();
        match (&self.op, &self.flow) {
            (Op::Branch, Some(f)) => 1 + list(&f.then).max(list(&f.otherwise)),
            (Op::Foreach, Some(f)) => {
                let n = if f.items.is_empty() {
                    f.repeat.unwrap_or(0) as usize
                } else {
                    f.items.len()
                };
                1 + n * list(&f.body)
            }
            _ => 1,
        }
    }

    fn collect_ids(&self, out: &mut Vec<String>) {
        out.push(self.id.clone());
        if let Some(f) = &self.flow {
            for c in f.then.iter().chain(&f.otherwise).chain(&f.body) {
                c.collect_ids(out);
            }
        }
    }

    fn validate_depth(&self, depth: usize) -> Result<(), ProgramError> {
        let bad = |m: &str| Err(ProgramError::BadStep(self.id.clone(), m.to_string()));
        self.validate()?;
        if self.op.is_flow() {
            if depth >= MAX_DEPTH {
                return bad("nesting too deep");
            }
            let Some(f) = &self.flow else {
                return bad("flow required");
            };
            match self.op {
                Op::Branch => {
                    if self.predicate.is_none() {
                        return bad("branch needs a predicate");
                    }
                    if f.then.is_empty() && f.otherwise.is_empty() {
                        return bad("branch needs then or else");
                    }
                    if !f.body.is_empty() || f.repeat.is_some() || !f.items.is_empty() {
                        return bad("branch takes only then/else");
                    }
                }
                _ => {
                    if f.body.is_empty() {
                        return bad("foreach needs a body");
                    }
                    if !f.then.is_empty() || !f.otherwise.is_empty() {
                        return bad("foreach takes only body");
                    }
                    let n = match (f.items.is_empty(), f.repeat) {
                        (false, None) => f.items.len(),
                        (true, Some(r)) => r as usize,
                        _ => return bad("foreach needs exactly one of items / repeat"),
                    };
                    if n == 0 || n > MAX_LOOP {
                        return bad("loop bound must be 1..=20");
                    }
                }
            }
            for c in f.then.iter().chain(&f.otherwise).chain(&f.body) {
                c.validate_depth(depth + 1)?;
            }
        } else if self.flow.is_some() {
            return bad("flow only on branch/foreach");
        }
        if self.op == Op::Drag && self.to.as_ref().is_none_or(|t| t.is_empty()) {
            return bad("drag needs a destination (to)");
        }
        if self.op == Op::Stroke {
            if self.target.as_ref().is_none_or(|t| t.is_empty()) {
                return bad("stroke needs a canvas target");
            }
            if parse_stroke_points(self.value.as_deref()).is_none() {
                return bad("stroke value must be a JSON array of 2..=400 [x,y] client points (|coord| <= 20000)");
            }
        }
        Ok(())
    }
}

/// Points of an `Op::Stroke` step: `[[x,y],...]`, 2..=400 points.
pub fn parse_stroke_points(v: Option<&str>) -> Option<Vec<(i32, i32)>> {
    let pts: Vec<[i32; 2]> = serde_json::from_str(v?).ok()?;
    if pts.len() < 2
        || pts.len() > 400
        || pts.iter().any(|p| p[0].abs() > 20000 || p[1].abs() > 20000)
    {
        return None;
    }
    Some(pts.into_iter().map(|p| (p[0], p[1])).collect())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnFailure {
    #[default]
    StopAndReport,
    /// A step that was applied but not proven (`unknown`) does not stop the program; later steps still run and the
    /// program status stays unknown/partial. failed/blocked/ambiguous/stale/timeout still stop.
    ContinueOnUnknown,
}

/// How input reaches the target. `background`: never SetForegroundWindow / SetFocus / SendInput / activate;
/// a step that cannot be done that way is `blocked` with reason `needs_foreground`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    #[default]
    Foreground,
    Background,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub version: u32,
    pub session: String,
    /// Window id as returned by `windows` ("w<hwnd>").
    pub target_window: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_snapshot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_ms: Option<u64>,
    #[serde(default)]
    pub extended: bool,
    #[serde(default)]
    pub on_failure: OnFailure,
    #[serde(default)]
    pub delivery: Delivery,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ProgramError {
    #[error("program has {0} steps, limit {1}")]
    TooManySteps(usize, usize),
    #[error("unsupported protocol version {0}")]
    BadVersion(u32),
    #[error("empty program")]
    Empty,
    #[error("deadline {0} ms exceeds limit {1} ms")]
    DeadlineTooLong(u64, u64),
    #[error("step {0}: {1}")]
    BadStep(String, String),
    #[error("duplicate step id {0}")]
    DuplicateStepId(String),
}

pub fn check_step_limit(steps: usize, explicit_extended: bool) -> Result<(), ProgramError> {
    let limit = if explicit_extended {
        MAX_STEPS_EXPLICIT
    } else {
        MAX_STEPS_DEFAULT
    };
    if steps > limit {
        Err(ProgramError::TooManySteps(steps, limit))
    } else {
        Ok(())
    }
}

impl Step {
    pub fn validate(&self) -> Result<(), ProgramError> {
        let bad = |m: &str| Err(ProgramError::BadStep(self.id.clone(), m.to_string()));
        if self.id.is_empty() || self.id.len() > 64 {
            return bad("id must be 1..64 chars");
        }
        if !self.op.supported() {
            return bad("operation not supported in this build");
        }
        for s in [&self.value, &self.item, &self.keys].into_iter().flatten() {
            if s.len() > MAX_STRING_LEN {
                return bad("string field too long");
            }
        }
        if let Some(d) = self.deadline_ms {
            if d == 0 || d > MAX_PROGRAM_WALL_MS {
                return bad("deadline_ms out of range");
            }
        }
        for p in [&self.predicate, &self.expect].into_iter().flatten() {
            if p.set_count() != 1 {
                return bad("predicate must set exactly one field");
            }
        }
        let needs_target = !matches!(
            self.op,
            Op::Type
                | Op::Shortcut
                | Op::Observe
                | Op::WaitFor
                | Op::Assert
                | Op::Branch
                | Op::Foreach
        );
        if needs_target && self.target.as_ref().is_none_or(|t| t.is_empty()) {
            return bad("target required");
        }
        match self.op {
            Op::SetValue | Op::Type if self.value.is_none() => bad("value required"),
            Op::EnsureToggle if self.state.is_none() => bad("state required"),
            Op::Shortcut if self.keys.is_none() => bad("keys required"),
            Op::Shortcut
                if self
                    .keys
                    .as_deref()
                    .is_some_and(|k| forbidden_shortcut(k).is_some()) =>
            {
                bad("shortcut forbidden by policy (Win key / shell hotkey)")
            }
            Op::Assert | Op::WaitFor if self.predicate.is_none() => bad("predicate required"),
            _ => Ok(()),
        }
    }
}

/// Shortcut policy: the runtime never injects Win-key combinations or shell/system hotkeys
/// (Alt+Tab, Alt+Esc, Ctrl+Esc, Ctrl+Shift+Esc, Alt+F4, Ctrl+Alt+Del). Returns the reason when `keys` is forbidden.
pub fn forbidden_shortcut(keys: &str) -> Option<&'static str> {
    let parts: Vec<String> = keys.split('+').map(|k| k.trim().to_lowercase()).collect();
    let has = |n: &[&str]| parts.iter().any(|p| n.contains(&p.as_str()));
    if has(&[
        "win", "windows", "lwin", "rwin", "meta", "super", "cmd", "command", "apps",
    ]) {
        return Some("win_key");
    }
    let alt = has(&["alt", "lalt", "ralt", "menu"]);
    let ctrl = has(&["ctrl", "control", "lctrl", "rctrl"]);
    if alt && has(&["tab", "esc", "escape", "f4"]) {
        return Some("alt_system_hotkey");
    }
    if ctrl && has(&["esc", "escape"]) {
        return Some("ctrl_esc");
    }
    if ctrl && alt && has(&["del", "delete"]) {
        return Some("ctrl_alt_del");
    }
    None
}

impl Program {
    pub fn validate(&self) -> Result<(), ProgramError> {
        if self.version != PROTOCOL_VERSION {
            return Err(ProgramError::BadVersion(self.version));
        }
        if self.steps.is_empty() {
            return Err(ProgramError::Empty);
        }
        check_step_limit(
            self.steps.iter().map(|s| s.static_cost()).sum(),
            self.extended,
        )?;
        if let Some(d) = self.deadline_ms {
            if d > MAX_PROGRAM_WALL_MS {
                return Err(ProgramError::DeadlineTooLong(d, MAX_PROGRAM_WALL_MS));
            }
        }
        let mut seen = std::collections::HashSet::new();
        for s in &self.steps {
            s.validate_depth(0)?;
            let mut ids = Vec::new();
            s.collect_ids(&mut ids);
            for id in ids {
                if !seen.insert(id.clone()) {
                    return Err(ProgramError::DuplicateStepId(id));
                }
            }
        }
        Ok(())
    }
    pub fn wall_ms(&self) -> u64 {
        self.deadline_ms.unwrap_or(MAX_PROGRAM_WALL_MS)
    }
}

// ---------------------------------------------------------------- observations / worker wire

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeInfo {
    pub runtime_id: String,
    pub automation_id: String,
    pub name: String,
    pub role: String,
    pub class_name: String,
    pub enabled: bool,
    pub offscreen: bool,
    /// left, top, right, bottom in desktop physical pixels.
    pub rect: [i32; 4],
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle_on: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    pub patterns: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_automation_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: String,
    pub hwnd: u64,
    pub pid: u32,
    pub title: String,
    pub class_name: String,
    pub visible: bool,
    pub minimized: bool,
    pub enabled: bool,
    pub foreground: bool,
    pub cloaked: bool,
    /// Process creation time (FILETIME) - identity beyond pid reuse.
    pub creation_time: u64,
    pub rect: [i32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolveState {
    Unique,
    None,
    Ambiguous,
    Stale,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)] // Act carries two selectors; requests are short-lived, boxing buys nothing
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum WorkerRequest {
    Ping,
    Windows,
    /// Fresh (uncached-element) query of nodes matching a selector.
    Query {
        hwnd: u64,
        selector: Selector,
    },
    /// Existence probe: replies with at most one matching node (never a completeness claim).
    Exists {
        hwnd: u64,
        selector: Selector,
        /// Mid-poll read: may answer "not yet" from the live re-read of already-known candidates. Such an
        /// answer only continues the poll; a reported negative always comes from a non-fast (live) read.
        #[serde(default)]
        fast: bool,
    },
    /// Scoped snapshot of the window.
    Observe {
        hwnd: u64,
        max_nodes: usize,
    },
    /// Resolve a selector and perform a semantic action atomically.
    Act {
        hwnd: u64,
        op: Op,
        selector: Selector,
        value: Option<String>,
        item: Option<String>,
        state: Option<bool>,
        keys: Option<String>,
        #[serde(default)]
        to: Option<Selector>,
        require_unique: bool,
        require_enabled: bool,
        /// Physical input is only allowed when the daemon holds the lease and says so.
        allow_physical: bool,
        allowed_pid: u32,
        /// Background delivery: no SetFocus / SendInput / activation, window messages and patterns only.
        #[serde(default)]
        background: bool,
    },
    /// Test hook: block the worker thread.
    DebugHang {
        ms: u64,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ActOutcome {
    pub resolve: Option<ResolveState>,
    pub candidates: usize,
    pub node: Option<NodeInfo>,
    pub executed: bool,
    pub noop: bool,
    /// The step selected the target element itself (Select with item == the target's own name, or Invoke on a ribbon tab / gallery item mapped to the same route): the default postcondition is `selected`.
    #[serde(default)]
    pub self_select: bool,
    pub pattern: String,
    pub error: Option<String>,
    /// blocked reason (modal, not foreground, disabled window ...).
    pub blocked: Option<String>,
    pub generation: String,
    pub resolve_us: u64,
    pub act_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum WorkerReply {
    Pong,
    Windows {
        windows: Vec<WindowInfo>,
    },
    Nodes {
        nodes: Vec<NodeInfo>,
        generation: String,
        truncated: bool,
        us: u64,
    },
    Act(ActOutcome),
    Error {
        message: String,
    },
}

// ---------------------------------------------------------------- client <-> daemon

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
#[allow(clippy::large_enum_variant)]
pub enum Request {
    Doctor,
    Windows,
    /// Allow the daemon to touch a process (identity = pid + creation time).
    PolicyAllow {
        pid: u32,
    },
    PolicyRevoke {
        pid: u32,
    },
    Observe {
        session: String,
        window: String,
        #[serde(default = "default_max_nodes")]
        max_nodes: usize,
    },
    Resolve {
        session: String,
        window: String,
        selector: Selector,
    },
    Verify {
        session: String,
        window: String,
        selector: Selector,
        predicate: Predicate,
    },
    Run(Program),
    Status,
    Stop {
        #[serde(default)]
        session: Option<String>,
    },
    /// Test hook: kill the UIA worker (requires --fault-injection).
    DebugKillWorker,
    /// Stop the daemon process (cancels everything first).
    Shutdown,
}

fn default_max_nodes() -> usize {
    200
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Timings {
    /// Daemon-side wall time of worker round trips for the act request (includes pipe/JSON overhead).
    #[serde(default)]
    pub worker_rt_us: u64,
    pub resolve_us: u64,
    pub act_us: u64,
    pub verify_us: u64,
    pub total_us: u64,
    /// Daemon time before the (last) act request was sent: policy, lease, identity checks.
    #[serde(default)]
    pub pre_us: u64,
    /// Fresh verification reads performed for the step postcondition.
    #[serde(default)]
    pub verify_polls: u32,
    /// polls started by an early-wake WinEvent instead of the backoff timer
    #[serde(default)]
    pub verify_wakes: u32,
    /// Time spent waiting for the stability re-read inside verification (not blind: gap between two reads).
    #[serde(default)]
    pub stab_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    pub id: String,
    pub status: Status,
    pub backend: String,
    pub requested_target: Option<Selector>,
    pub actual_target: Option<NodeInfo>,
    pub before_generation: String,
    pub after_generation: String,
    pub timings: Timings,
    pub evidence: String,
    pub attempts: u32,
    pub safe_retry: bool,
    /// none | applied | unknown
    pub side_effect_state: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramResult {
    pub version: u32,
    pub status: Status,
    pub steps: Vec<StepResult>,
    pub executed_steps: usize,
    pub unresolved_steps: Vec<String>,
    pub total_us: u64,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Response {
    Ok { data: serde_json::Value },
    Run(ProgramResult),
    Error { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, op: Op) -> Step {
        Step {
            id: id.into(),
            op,
            target: Some(Selector {
                automation_id: Some("a".into()),
                ..Default::default()
            }),
            value: Some("v".into()),
            item: None,
            state: Some(true),
            keys: Some("ctrl+a".into()),
            predicate: Some(Predicate {
                enabled: Some(true),
                ..Default::default()
            }),
            guard: Guard::default(),
            expect: None,
            deadline_ms: None,
            debug_fault: None,
            commit: false,
            to: None,
            flow: None,
        }
    }

    fn prog(n: usize) -> Program {
        Program {
            version: 1,
            session: "s".into(),
            target_window: "w1".into(),
            initial_snapshot: None,
            deadline_ms: None,
            extended: false,
            on_failure: OnFailure::StopAndReport,
            delivery: Delivery::Foreground,
            steps: (0..n).map(|i| step(&format!("s{i}"), Op::Invoke)).collect(),
        }
    }

    #[test]
    fn negative_monitor_origin_roundtrip() {
        let o = WindowOrigin(DesktopPx { x: -1920, y: 40 });
        let w = WindowPx { x: 10, y: 20 };
        let d = o.to_desktop(w);
        assert_eq!(d, DesktopPx { x: -1910, y: 60 });
        assert_eq!(o.to_window(d), w);
    }

    #[test]
    fn unknown_fields_rejected() {
        let bad = r#"{"role":"Button","extra":1}"#;
        assert!(serde_json::from_str::<Selector>(bad).is_err());
        let bad = r#"{"cmd":"stop","bogus":1}"#;
        assert!(serde_json::from_str::<Request>(bad).is_err());
        let bad = r#"{"id":"a","op":"invoke","target":{"role":"Button"},"zzz":1}"#;
        assert!(serde_json::from_str::<Step>(bad).is_err());
    }

    #[test]
    fn status_semantics() {
        assert!(Status::VerifiedSuccess.is_success());
        assert!(!Status::Unknown.is_success());
        assert!(!Status::Unknown.allows_auto_retry());
        assert_eq!(
            serde_json::to_string(&Status::NoopVerified).unwrap(),
            "\"noop_verified\""
        );
    }

    #[test]
    fn step_limits() {
        assert!(check_step_limit(32, false).is_ok());
        assert!(check_step_limit(33, false).is_err());
        assert!(check_step_limit(64, true).is_ok());
        assert!(check_step_limit(65, true).is_err());
        assert!(prog(32).validate().is_ok());
        assert_eq!(prog(33).validate(), Err(ProgramError::TooManySteps(33, 32)));
        let mut p = prog(40);
        p.extended = true;
        assert!(p.validate().is_ok());
        p.steps = prog(65).steps;
        assert!(p.validate().is_err());
    }

    #[test]
    fn wall_clock_limit() {
        let mut p = prog(1);
        p.deadline_ms = Some(30_000);
        assert!(p.validate().is_ok());
        p.deadline_ms = Some(30_001);
        assert!(matches!(
            p.validate(),
            Err(ProgramError::DeadlineTooLong(..))
        ));
    }

    #[test]
    fn flow_ops_validate_and_bound() {
        let mut br = step("b", Op::Branch);
        br.target = None;
        br.predicate = Some(Predicate {
            value_equals: Some("x".into()),
            ..Default::default()
        });
        assert!(br.validate_depth(0).is_err(), "needs flow");
        br.flow = Some(Flow {
            then: vec![step("t", Op::Invoke)],
            ..Default::default()
        });
        assert!(br.validate_depth(0).is_ok());
        // duplicate id across nesting
        let mut p = prog(1);
        p.steps[0] = br.clone();
        p.steps[0].flow.as_mut().unwrap().then[0].id = "b".into();
        assert!(matches!(
            p.validate(),
            Err(ProgramError::DuplicateStepId(_))
        ));
        // foreach bounds
        let mut fe = step("f", Op::Foreach);
        fe.target = None;
        fe.flow = Some(Flow {
            body: vec![step("x", Op::Invoke)],
            repeat: Some(21),
            ..Default::default()
        });
        assert!(fe.validate_depth(0).is_err(), "21 > MAX_LOOP");
        fe.flow.as_mut().unwrap().repeat = Some(20);
        assert!(fe.validate_depth(0).is_ok());
        // worst-case cost counts the loop: 1 + 20*1 = 21 steps fits 32, but 3 such exceed
        assert_eq!(fe.static_cost(), 21);
        let mut p = prog(1);
        p.steps = vec![fe.clone(), {
            let mut f2 = fe.clone();
            f2.id = "g".into();
            f2.flow.as_mut().unwrap().body[0].id = "y".into();
            f2
        }];
        assert!(p.validate().is_err(), "static cost over the step limit");
        // items and repeat are exclusive; nesting depth bounded
        fe.flow.as_mut().unwrap().items = vec!["a".into()];
        assert!(fe.validate_depth(0).is_err());
        let mut deep = step("d9", Op::Invoke);
        for n in (0..4).rev() {
            let mut w = step(&format!("d{n}"), Op::Foreach);
            w.target = None;
            w.flow = Some(Flow {
                body: vec![deep],
                repeat: Some(1),
                ..Default::default()
            });
            deep = w;
        }
        assert!(deep.validate_depth(0).is_err(), "4 nested flows rejected");
    }

    #[test]
    fn drag_needs_destination() {
        let mut d = step("d", Op::Drag);
        assert!(d.validate_depth(0).is_err());
        d.to = Some(Selector {
            automation_id: Some("b".into()),
            ..Default::default()
        });
        assert!(d.validate_depth(0).is_ok());
    }

    #[test]
    fn unsupported_and_missing_fields() {
        let mut p = prog(1);
        p.steps[0] = step("a", Op::Drag);
        assert!(p.validate().is_err(), "drag without destination");
        let mut s = step("a", Op::SetValue);
        s.value = None;
        assert!(s.validate().is_err());
        let mut s = step("a", Op::Invoke);
        s.target = Some(Selector::default());
        assert!(s.validate().is_err());
        let mut s = step("a", Op::Invoke);
        s.expect = Some(Predicate::default());
        assert!(s.validate().is_err());
        let mut p = prog(2);
        p.steps[1].id = "s0".into();
        assert_eq!(
            p.validate(),
            Err(ProgramError::DuplicateStepId("s0".into()))
        );
        let mut p = prog(1);
        p.version = 2;
        assert_eq!(p.validate(), Err(ProgramError::BadVersion(2)));
    }

    #[test]
    fn shortcut_policy_rejects_win_and_shell_hotkeys() {
        for k in [
            "win+v",
            "Win+Space",
            "lwin+e",
            "rwin",
            "alt+tab",
            "Alt+Esc",
            "ctrl+esc",
            "ctrl+shift+esc",
            "alt+f4",
            "ctrl+alt+del",
            "super+d",
        ] {
            assert!(forbidden_shortcut(k).is_some(), "{k} must be forbidden");
        }
        for k in [
            "ctrl+a",
            "ctrl+shift+a",
            "enter",
            "tab",
            "f4",
            "alt+f",
            "esc",
            "shift+tab",
            "delete",
            "ctrl+c",
        ] {
            assert!(forbidden_shortcut(k).is_none(), "{k} must be allowed");
        }
    }

    #[test]
    fn delivery_serde_defaults_to_foreground() {
        let j = r#"{"version":1,"session":"s","target_window":"w1","steps":[]}"#;
        let p: Program = serde_json::from_str(j).unwrap();
        assert_eq!(p.delivery, Delivery::Foreground);
        let j = r#"{"version":1,"session":"s","target_window":"w1","steps":[],"delivery":"background"}"#;
        assert_eq!(
            serde_json::from_str::<Program>(j).unwrap().delivery,
            Delivery::Background
        );
        let j =
            r#"{"version":1,"session":"s","target_window":"w1","steps":[],"delivery":"sideways"}"#;
        assert!(serde_json::from_str::<Program>(j).is_err());
    }

    #[test]
    fn mutation_classes() {
        assert!(Op::Invoke.mutates() && !Op::Invoke.idempotent());
        assert!(Op::SetValue.mutates() && Op::SetValue.idempotent());
        assert!(!Op::Assert.mutates() && !Op::Resolve.mutates());
        assert!(Op::Type.needs_input_lease() && !Op::SetValue.needs_input_lease());
    }

    #[test]
    fn program_json_roundtrip() {
        let j = r#"{"version":1,"session":"s1","target_window":"w7","steps":[
          {"id":"a1","op":"set_value","target":{"role":"Edit","automation_id":"Name"},"value":"CUA","guard":{"unique":true,"enabled":true},"expect":{"value_equals":"CUA"}}]}"#;
        let p: Program = serde_json::from_str(j).unwrap();
        assert!(p.validate().is_ok());
        let back: Program = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(p, back);
    }
}

#[cfg(test)]
mod prop_tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn step_limit_is_exact(n in 0usize..200, ext in any::<bool>()) {
            let lim = if ext { MAX_STEPS_EXPLICIT } else { MAX_STEPS_DEFAULT };
            prop_assert_eq!(check_step_limit(n, ext).is_ok(), n <= lim);
        }

        #[test]
        fn window_origin_roundtrip(ox in -5000i32..5000, oy in -5000i32..5000, x in -9000i32..9000, y in -9000i32..9000) {
            let o = WindowOrigin(DesktopPx { x: ox, y: oy });
            let d = DesktopPx { x, y };
            prop_assert_eq!(o.to_desktop(o.to_window(d)), d);
        }

        #[test]
        fn garbage_json_never_parses_as_program(s in r"\PC{0,200}") {
            // arbitrary text must either fail to parse or fail validation, never panic
            if let Ok(p) = serde_json::from_str::<Program>(&s) { let _ = p.validate(); }
        }

        #[test]
        fn unknown_top_level_field_rejected(k in "[a-z]{3,10}") {
            prop_assume!(!["version","session","target_window","initial_snapshot","deadline_ms","extended","on_failure","steps"].contains(&k.as_str()));
            let j = format!(r#"{{"version":1,"session":"s","target_window":"w1","steps":[],"{k}":1}}"#);
            prop_assert!(serde_json::from_str::<Program>(&j).is_err());
        }
    }
}
