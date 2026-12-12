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
pub mod adaptive;
pub mod consent;
pub const MAX_STRING_LEN: usize = 4 << 20;
pub const MAX_DIALOG_RULES: usize = 8;
/// Hard bound of the serialized `changes` block (chars).
pub const MAX_CHANGES_CHARS: usize = 600;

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
    /// Set-of-marks target: the number drawn on a `cua_view` image. Needs `generation` (the view's generation);
    /// the daemon resolves it to the exact node of that view or answers `stale_generation` (never a guess).
    /// Only valid as a step `target` / `to` (rejected inside predicates and ancestors).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<String>,
}

impl Selector {
    pub fn is_empty(&self) -> bool {
        self.role.is_none()
            && self.automation_id.is_none()
            && self.name.is_none()
            && self.ancestor.is_none()
            && self.node_ref.is_none()
            && self.mark.is_none()
    }
    /// True when this selector (or a nested ancestor) uses a mark.
    pub fn has_mark(&self) -> bool {
        self.mark.is_some() || self.ancestor.as_ref().is_some_and(|a| a.has_mark())
    }
}

/// `file_written` predicate: see [`Predicate::file_written`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileWritten {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_s: Option<u32>,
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
    /// Relative: the target's value contains this text (case-sensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_contains: Option<String>,
    /// Absolute: a visible window of an allowed process matches (e.g. a dialog appeared).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_exists: Option<WindowSel>,
    /// Absolute: no visible window of an allowed process matches (e.g. the dialog closed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_absent: Option<WindowSel>,
    /// Absolute: this file exists and has size > 0 (metadata only, the content is never read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_exists: Option<String>,
    /// Absolute: this file exists, has size > 0 and was written DURING this program (inside `cua_run`; also no
    /// older than `within_s`), or within the last `within_s` seconds (standalone `cua_verify`, default 60, max
    /// 3600). Proves a Save really reached the disk. Metadata only, the content is never read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_written: Option<FileWritten>,
    /// Relative (text controls): the control's current selection is exactly the `nth` occurrence of `text` (read back
    /// through UIA TextPattern, or the rich-edit messages when the control has no TextPattern).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<SelectionPred>,
    /// Relative (text controls): character formatting of the current selection (or of the `nth` occurrence of
    /// `text`) equals every given attribute; a mixed attribute never matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<FormatPred>,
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
            self.value_contains.is_some(),
            self.window_exists.is_some(),
            self.window_absent.is_some(),
            self.file_exists.is_some(),
            self.file_written.is_some(),
            self.selection.is_some(),
            self.format.is_some(),
            self.exists.is_some(),
            self.absent.is_some(),
        ]
        .iter()
        .filter(|b| **b)
        .count()
    }
}

/// `selection` predicate: the selection equals the `nth` (1-based, default 1) occurrence of `text` in the document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionPred {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nth: Option<u32>,
}

/// Character attributes written by `set_format` to the current selection (at least one required).
/// `color` is "RRGGBB"; `font_size` is in points.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormatSet {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl FormatSet {
    pub fn is_empty(&self) -> bool {
        self.bold.is_none()
            && self.italic.is_none()
            && self.underline.is_none()
            && self.strikethrough.is_none()
            && self.font_name.is_none()
            && self.font_size.is_none()
            && self.color.is_none()
    }
    /// Same attributes as a `format` predicate over the current selection (the read-back that verifies the write).
    pub fn as_pred(&self) -> FormatPred {
        FormatPred {
            text: None,
            nth: None,
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            strikethrough: self.strikethrough,
            font_name: self.font_name.clone(),
            font_size: self.font_size,
            color: self.color.clone(),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.is_empty() {
            return Err("format needs at least one attribute".into());
        }
        if let Some(c) = &self.color {
            if c.len() != 6 || !c.chars().all(|x| x.is_ascii_hexdigit()) {
                return Err("format color must be RRGGBB".into());
            }
        }
        if self.font_size.is_some_and(|z| !(1.0..=1638.0).contains(&z)) {
            return Err("font_size out of range".into());
        }
        if self
            .font_name
            .as_deref()
            .is_some_and(|n| n.is_empty() || n.chars().count() > 31)
        {
            return Err("font_name must be 1..31 chars".into());
        }
        Ok(())
    }
}

/// `format` predicate. `text`/`nth` choose the range to inspect (default: the current selection). At least one
/// attribute is required. `color` is "RRGGBB" (hex, case-insensitive); `font_size` is in points.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormatPred {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nth: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl FormatPred {
    pub fn attr_count(&self) -> usize {
        [
            self.bold.is_some(),
            self.italic.is_some(),
            self.underline.is_some(),
            self.strikethrough.is_some(),
            self.font_name.is_some(),
            self.font_size.is_some(),
            self.color.is_some(),
        ]
        .iter()
        .filter(|b| **b)
        .count()
    }
}

/// What the worker read from a text control (TextPattern or rich-edit messages). Every attribute is `None` when it
/// is mixed over the range or not exposed; the reader never guesses.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TextState {
    /// "uia_text" | "richedit".
    pub route: String,
    /// The requested `text` occurrence exists (None when no text was requested).
    pub occurrence_found: Option<bool>,
    /// Current selection text (single selection only; None when there is none / several).
    pub selection: Option<String>,
    /// The current selection spans exactly the requested occurrence (None when no text was requested).
    pub selection_is_occurrence: Option<bool>,
    /// Attributes of the inspected range (the occurrence when `text` was given, else the selection).
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    pub font_name: Option<String>,
    pub font_size: Option<f64>,
    /// "RRGGBB".
    pub color: Option<String>,
    pub error: Option<String>,
}

/// Selects a top-level window of an allowed process (dialogs, windows that appear during a run).
/// All given fields must match; at least one is required. Default scope = the process of the program's window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowSel {
    /// Case-insensitive substring of the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Exact title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_equals: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
    /// Only windows owned (GW_OWNER chain) by the program's target window.
    #[serde(default, skip_serializing_if = "is_false")]
    pub owned: bool,
    /// Process id (must be an allowed process); default: the program window's process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

impl WindowSel {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.title_equals.is_none()
            && self.class_name.is_none()
            && !self.owned
            && self.pid.is_none()
    }
    /// Field match on a window's title/class (scope: pid / ownership is checked by the caller).
    pub fn matches_text(&self, title: &str, class_name: &str) -> bool {
        self.title
            .as_ref()
            .is_none_or(|t| title.to_lowercase().contains(&t.to_lowercase()))
            && self.title_equals.as_ref().is_none_or(|t| t == title)
            && self.class_name.as_ref().is_none_or(|c| c == class_name)
    }
}

/// `on_dialog` rule: when a window matching `title` (and showing `text`, if given) of the program's process
/// appears, press `button` in it. A dialog no rule names explicitly is never touched (it is only reported in `changes`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DialogRule {
    /// Case-insensitive substring of the dialog title (required: rules must be explicit).
    pub title: String,
    /// Case-insensitive substring that must appear in the dialog's text (e.g. "already exists").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Accessible name of the button to press (exact, case-insensitive).
    pub button: String,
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
    /// Select the `nth` (default 1) exact occurrence of `value` inside the text control `target` (UIA TextPattern, or the
    /// rich-edit messages EM_FINDTEXTEXW / EM_EXSETSEL when the control has no TextPattern). Background: no focus change.
    SelectText,
    /// Apply `format` to the current selection of the rich-edit control `target` with EM_SETCHARFORMAT (SCF_SELECTION);
    /// background, no focus change. Controls without a message route (WPF) return blocked needs_foreground.
    SetFormat,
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
    /// JSON name `branch`; `if` is accepted as an alias.
    #[serde(alias = "if")]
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
                | Op::SelectText
                | Op::SetFormat
                | Op::Click
                | Op::Drag
                | Op::Stroke
        )
    }
    /// Idempotent mutations may be retried once after a state re-check.
    pub fn idempotent(self) -> bool {
        matches!(
            self,
            Op::SetValue
                | Op::EnsureToggle
                | Op::Select
                | Op::SelectText
                | Op::SetFormat
                | Op::Expand
                | Op::Collapse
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
    /// shortcut: one chord ("ctrl+a") or a space-separated sequence ("Right Right shift+End"); F1..F24 are valid keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<String>,
    /// select_text: which occurrence of `value` (1-based, default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nth: Option<u32>,
    /// set_format: attributes to apply to the current selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<FormatSet>,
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
    /// Deferred proof: an `unknown` result of this step neither stops later commit steps nor needs `continue_on_unknown`,
    /// but the program can only end `verified_success` if a LATER `assert`/`wait_for` step of the same program is
    /// verified (e.g. calculator keys proven by the final display). Never hides failed/blocked/stale.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deferred: bool,
    /// drag destination.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Selector>,
    /// branch / foreach bodies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Flow>,
    /// Run this step against another window of an allowed process (a dialog that appeared during the run)
    /// instead of the program window; resolved when the step starts (fails `window_not_found` / `ambiguous_window`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowSel>,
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
    /// Per-step visual proof crops (evidence only, never changes a status). Protocol default `off` so programs sent
    /// straight to the daemon (gates, benches) are unchanged; the MCP front end defaults it to `auto`.
    #[serde(default)]
    pub proof: ProofMode,
    /// Post-state of the window after the program (evidence only). Protocol default `off`; the MCP front end defaults to `auto`.
    #[serde(default)]
    pub post: ProofMode,
    /// Explicit dialog handlers (max 8), checked after every mutating step and while a `wait_for` polls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_dialog: Vec<DialogRule>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofMode {
    #[default]
    Off,
    Auto,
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
        if let Some(t) = &self.target {
            if t.mark.is_some() != t.generation.is_some() {
                return bad("mark and generation must be given together");
            }
        }
        if let Some(t) = &self.to {
            if t.mark.is_some() != t.generation.is_some() {
                return bad("mark and generation must be given together");
            }
        }
        for p in [&self.predicate, &self.expect].into_iter().flatten() {
            for s in [&p.exists, &p.absent].into_iter().flatten() {
                if s.has_mark() {
                    return bad("mark is only valid as step target/to");
                }
            }
        }
        if self
            .target
            .as_ref()
            .is_some_and(|t| t.ancestor.as_ref().is_some_and(|a| a.has_mark()))
        {
            return bad("mark is only valid as step target/to");
        }
        for w in [&self.window].into_iter().flatten().chain(
            [&self.predicate, &self.expect]
                .into_iter()
                .flatten()
                .flat_map(|p| [&p.window_exists, &p.window_absent].into_iter().flatten()),
        ) {
            if w.is_empty() {
                return bad("window selector is empty");
            }
        }
        for p in [&self.predicate, &self.expect].into_iter().flatten() {
            if let Some(f) = &p.file_exists {
                if f.is_empty() || f.len() > 1024 || f.contains('\0') {
                    return bad("file_exists needs a path (1..1024 chars)");
                }
            }
            if let Some(f) = &p.file_written {
                if f.path.is_empty() || f.path.len() > 1024 || f.path.contains('\0') {
                    return bad("file_written needs a path (1..1024 chars)");
                }
                if matches!(f.within_s, Some(s) if s == 0 || s > 3600) {
                    return bad("file_written.within_s must be 1..3600");
                }
            }
        }
        for p in [&self.predicate, &self.expect].into_iter().flatten() {
            if let Some(f) = &p.format {
                if f.attr_count() == 0 {
                    return bad("format predicate needs at least one attribute");
                }
                if f.nth == Some(0) {
                    return bad("nth is 1-based");
                }
                if f.nth.is_some() && f.text.is_none() {
                    return bad("format nth needs text");
                }
                if f.color.as_deref().is_some_and(|c| {
                    let c = c.trim_start_matches('#');
                    c.len() != 6 || !c.chars().all(|x| x.is_ascii_hexdigit())
                }) {
                    return bad("format color must be RRGGBB");
                }
            }
            if p.selection
                .as_ref()
                .is_some_and(|s| s.text.is_empty() || s.nth == Some(0))
            {
                return bad("selection needs text (nth is 1-based)");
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
            Op::SelectText if self.value.as_deref().is_none_or(str::is_empty) => {
                bad("select_text needs a non-empty value (the text to select)")
            }
            Op::SelectText if self.nth == Some(0) => bad("nth is 1-based"),
            Op::SetFormat => match self.format.as_ref().map(|f| f.validate()) {
                Some(Ok(())) => Ok(()),
                Some(Err(e)) => bad(&e),
                None => bad("set_format needs format:{bold?,italic?,underline?,strikethrough?,font_name?,font_size?,color?}"),
            },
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
    // a sequence is checked chord by chord
    let mut it = keys.split_whitespace();
    let first = it.next();
    let rest: Vec<&str> = it.collect();
    if !rest.is_empty() {
        return std::iter::once(first.unwrap_or(""))
            .chain(rest)
            .find_map(forbidden_shortcut);
    }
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
        if self.on_dialog.len() > MAX_DIALOG_RULES {
            return Err(ProgramError::BadStep(
                "on_dialog".into(),
                format!("at most {MAX_DIALOG_RULES} rules"),
            ));
        }
        for r in &self.on_dialog {
            if r.title.trim().is_empty() || r.button.trim().is_empty() {
                return Err(ProgramError::BadStep(
                    "on_dialog".into(),
                    "a rule needs an explicit title and button".into(),
                ));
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
    /// UIA keyboard-focus element if it belongs to the process of `hwnd` (zero or one node).
    Focused {
        hwnd: u64,
    },
    /// Read selection / character formatting of a text control (TextPattern or rich-edit messages).
    TextRead {
        hwnd: u64,
        selector: Selector,
        /// Inspect the `nth` occurrence of this text instead of the selection.
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        nth: Option<u32>,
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
        /// select_text occurrence (1-based).
        #[serde(default)]
        nth: Option<u32>,
        /// set_format attributes.
        #[serde(default)]
        format: Option<FormatSet>,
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
    Text(TextState),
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
        /// Orientation bundle: also return the focused element, the other windows of the app and the open
        /// dialogs with their ranked controls (read-only).
        #[serde(default)]
        orient: bool,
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
    /// Image of ONE window (WGC, no activation) + numbered marks of the same snapshot generation.
    View {
        session: String,
        window: String,
        /// Window-relative crop [x, y, w, h] in image px (native scale; tiny crops are upscaled x2).
        #[serde(default)]
        region: Option<[i32; 4]>,
        #[serde(default = "default_true")]
        marks: bool,
    },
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

fn default_true() -> bool {
    true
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
    /// Owner rule (11.12): foreground is allowed when a task needs it, but every use is marked.
    /// true = this step passed the foreground gate and was delivered in the foreground (focus/real input).
    #[serde(default, skip_serializing_if = "is_false")]
    pub foreground: bool,
    /// Why `foreground` is set when the runtime did not take the foreground itself: `app_activated` = the target
    /// application activated its own window/dialog during a background step (audit event `foreground_app_activated`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg_cause: Option<String>,
    /// Visual evidence for the model (never a verifier: it cannot change `status`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<StepProof>,
}

/// Before/after window capture evidence of one step. EVIDENCE ONLY.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StepProof {
    pub changed: bool,
    /// "no visible change" | "changed region attached" | "changed (image omitted: budget)" | "proof unavailable: ..."
    pub note: String,
    /// Changed region, window-relative image px [x, y, w, h].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<[i32; 4]>,
    pub changed_fraction: f64,
    /// PNG of the (padded, capped) changed region, base64. Converted to an image content block by the MCP layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png_b64: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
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
    /// Marker: at least one step of this program was delivered in the foreground (see StepResult::foreground).
    #[serde(default, skip_serializing_if = "is_false")]
    pub used_foreground: bool,
    /// What changed on the desktop (allowed processes only) while the program ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Box<Changes>>,
    /// Compact state of the window (and of open dialogs) after the program: enough to plan the next program.
    /// EVIDENCE ONLY: it never changes a step or program status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post: Option<Box<PostState>>,
}

/// Post-run / orientation state: ranked actionable controls as one-line strings (see `ctl_line`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostState {
    pub controls: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialogs: Vec<DialogState>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogState {
    pub id: String,
    pub title: String,
    pub controls: Vec<String>,
}

pub const POST_MAIN_CAP: usize = 24;
pub const POST_DIALOG_CAP: usize = 10;
pub const POST_MAX_DIALOGS: usize = 2;

/// One control as a short line: `Role "name" #id =value [on|off|sel|disabled]`. Strings are clipped.
pub fn ctl_line(n: &NodeInfo) -> String {
    let mut s = n.role.clone();
    if !n.name.is_empty() {
        s.push_str(&format!(" {:?}", clip(&n.name, 40)));
    }
    if !n.automation_id.is_empty() {
        s.push_str(&format!(" #{}", clip(&n.automation_id, 30)));
    }
    if let Some(v) = &n.value {
        if !v.is_empty() {
            s.push_str(&format!(" ={:?}", clip(&v.replace(['\r', '\n'], " "), 40)));
        }
    }
    if let Some(t) = n.toggle_on {
        s.push_str(if t { " on" } else { " off" });
    }
    if n.selected == Some(true) {
        s.push_str(" sel");
    }
    if let Some(e) = n.expanded {
        s.push_str(if e { " expanded" } else { " collapsed" });
    }
    if !n.enabled {
        s.push_str(" disabled");
    }
    s
}

fn ctl_class(n: &NodeInfo) -> Option<u8> {
    match n.role.as_str() {
        "Edit" | "Document" | "ComboBox" | "CheckBox" | "RadioButton" | "Slider" | "Spinner" => {
            Some(0)
        }
        "Button" | "SplitButton" | "ToggleButton" | "MenuItem" | "Hyperlink" | "TabItem"
        | "ListItem" | "TreeItem" | "DataItem" => Some(1),
        // static text carries results and prompts (display, labels): only when it says something
        "Text" if !n.name.is_empty() || n.value.as_deref().is_some_and(|v| !v.is_empty()) => {
            Some(2)
        }
        _ => None,
    }
}

/// Rank (inputs, then buttons/tabs/items, then text; document order kept inside a class), drop off-screen and
/// non-actionable nodes and duplicates, cap at `cap`. Deterministic. Returns (lines, something_was_dropped).
pub fn rank_controls(nodes: &[NodeInfo], cap: usize) -> (Vec<String>, bool) {
    let mut v: Vec<(u8, usize, String)> = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        if n.offscreen {
            continue;
        }
        if let Some(c) = ctl_class(n) {
            v.push((c, i, ctl_line(n)));
        }
    }
    v.sort_by_key(|(c, i, _)| (*c, *i));
    let mut seen = std::collections::HashSet::new();
    v.retain(|(_, _, l)| seen.insert(l.clone()));
    let lost = v.len() > cap;
    (v.into_iter().take(cap).map(|(_, _, l)| l).collect(), lost)
}

/// One window in a `changes` block.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WinRef {
    pub id: String,
    pub title: String,
    pub class: String,
    pub pid: u32,
    /// pid of the owner window's process (dialogs), when the window has an owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_pid: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FgChange {
    /// Window that became foreground. `title` is empty for processes the runtime may not touch (only a pid is told).
    pub to: WinRef,
    /// `runtime` (a step delivered in the foreground) | `app_activated` (an allowed app took it during the run)
    /// | `other` (a process outside the policy: not caused by this run).
    pub cause: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusRef {
    pub role: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub automation_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueChange {
    pub name: String,
    pub before: String,
    pub after: String,
}

/// Compact state push: computed by the daemon from the window list, the foreground hook and UIA reads of the
/// controls the program touched. Deterministic and bounded (`compact` keeps it under MAX_CHANGES_CHARS).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows_opened: Vec<WinRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows_closed: Vec<WinRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<FgChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<FocusRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<ValueChange>,
    /// Something was dropped to stay inside the size bound.
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
        t.push('\u{2026}');
        t
    }
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.windows_opened.is_empty()
            && self.windows_closed.is_empty()
            && self.foreground.is_none()
            && self.focused.is_none()
            && self.values.is_empty()
    }

    /// Deterministic bound: clip strings, cap list lengths, then drop the least valuable parts (values, closed
    /// windows, focus) until the JSON fits MAX_CHANGES_CHARS. Sets `truncated` when anything was lost.
    pub fn compact(&mut self) {
        let mut lost = false;
        let cap = |v: &mut Vec<WinRef>, n: usize, lost: &mut bool| {
            if v.len() > n {
                v.truncate(n);
                *lost = true;
            }
            for w in v.iter_mut() {
                w.title = clip(&w.title, 40);
                w.class = clip(&w.class, 24);
            }
        };
        cap(&mut self.windows_opened, 4, &mut lost);
        cap(&mut self.windows_closed, 4, &mut lost);
        if let Some(f) = &mut self.foreground {
            f.to.title = clip(&f.to.title, 40);
            f.to.class = clip(&f.to.class, 24);
        }
        if let Some(f) = &mut self.focused {
            f.name = clip(&f.name, 40);
            f.automation_id = clip(&f.automation_id, 30);
        }
        if self.values.len() > 4 {
            self.values.truncate(4);
            lost = true;
        }
        for v in &mut self.values {
            v.name = clip(&v.name, 30);
            v.before = clip(&v.before, 40);
            v.after = clip(&v.after, 40);
        }
        self.truncated = lost;
        let size = |c: &Changes| {
            serde_json::to_string(c)
                .map(|s| s.chars().count())
                .unwrap_or(0)
        };
        // drop order: oldest information first
        while size(self) > MAX_CHANGES_CHARS {
            self.truncated = true;
            if self.values.pop().is_some() {
                continue;
            }
            if self.windows_closed.pop().is_some() {
                continue;
            }
            if self.windows_opened.len() > 1 {
                self.windows_opened.pop();
                continue;
            }
            if self.focused.take().is_some() {
                continue;
            }
            if self.windows_opened.pop().is_some() {
                continue;
            }
            self.foreground = None;
            break;
        }
    }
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

    fn nd(role: &str, name: &str, id: &str, value: Option<&str>) -> NodeInfo {
        NodeInfo {
            runtime_id: "r".into(),
            automation_id: id.into(),
            name: name.into(),
            role: role.into(),
            class_name: String::new(),
            enabled: true,
            offscreen: false,
            rect: [0, 0, 1, 1],
            pid: 1,
            value: value.map(String::from),
            toggle_on: None,
            selected: None,
            range: None,
            expanded: None,
            patterns: vec![],
            parent_automation_id: None,
        }
    }

    #[test]
    fn rank_controls_orders_inputs_first_caps_and_is_deterministic() {
        let mut off = nd("Button", "Hidden", "h", None);
        off.offscreen = true;
        let nodes = vec![
            nd("Button", "OK", "ok", None),
            nd("Pane", "chrome", "p", None),
            nd("Text", "", "", None),
            nd("Edit", "Name", "n", Some("abc")),
            nd("Text", "Result", "", Some("42")),
            off,
            nd("Button", "OK", "ok", None),
            nd("CheckBox", "Agree", "c", None),
        ];
        let (l, lost) = rank_controls(&nodes, 10);
        assert!(!lost);
        assert_eq!(l[0], "Edit \"Name\" #n =\"abc\"");
        assert!(l[1].starts_with("CheckBox"));
        assert_eq!(l.iter().filter(|x| x.starts_with("Button")).count(), 1);
        assert!(l.last().unwrap().starts_with("Text \"Result\""));
        assert!(!l.iter().any(|x| x.contains("Hidden") || x.contains("Pane")));
        let (c, lost) = rank_controls(&nodes, 2);
        assert!(lost && c.len() == 2);
        assert_eq!(rank_controls(&nodes, 10).0, l);
    }

    #[test]
    fn ctl_line_marks_state_and_clips() {
        let mut n = nd("CheckBox", &"x".repeat(80), "", None);
        n.toggle_on = Some(true);
        n.enabled = false;
        let l = ctl_line(&n);
        assert!(l.ends_with(" on disabled"), "{l}");
        assert!(l.chars().count() < 70, "{l}");
    }

    #[test]
    fn forbidden_shortcut_checks_every_chord_of_a_sequence() {
        assert!(forbidden_shortcut("Right Right shift+End").is_none());
        assert!(forbidden_shortcut("Right alt+tab End").is_some());
        assert!(forbidden_shortcut("F1 F24").is_none());
    }

    #[test]
    fn select_text_and_format_predicates_validate() {
        let mut s = step("t", Op::SelectText);
        s.value = Some("abc".into());
        s.nth = Some(2);
        assert!(s.validate().is_ok());
        s.value = Some(String::new());
        assert!(s.validate().is_err());
        s.value = Some("abc".into());
        s.nth = Some(0);
        assert!(s.validate().is_err());
        let mut a = step("a", Op::Assert);
        a.predicate = Some(Predicate {
            format: Some(FormatPred {
                bold: Some(true),
                color: Some("zz".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert!(a.validate().is_err());
        a.predicate = Some(Predicate {
            format: Some(FormatPred {
                bold: Some(true),
                color: Some("FF0000".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert!(a.validate().is_ok());
        a.predicate = Some(Predicate {
            format: Some(FormatPred::default()),
            ..Default::default()
        });
        assert!(a.validate().is_err());
    }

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
            deferred: false,
            to: None,
            flow: None,
            window: None,
            nth: None,
            format: None,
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
            proof: ProofMode::Off,
            post: ProofMode::Off,
            on_dialog: vec![],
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
    fn set_format_validation() {
        let ok = FormatSet {
            bold: Some(true),
            color: Some("FF00aa".into()),
            font_size: Some(12.5),
            ..Default::default()
        };
        assert!(ok.validate().is_ok());
        assert_eq!(ok.as_pred().bold, Some(true));
        assert!(FormatSet::default()
            .validate()
            .unwrap_err()
            .contains("at least one"));
        for bad in [
            FormatSet {
                color: Some("red".into()),
                ..Default::default()
            },
            FormatSet {
                color: Some("#FF0000".into()),
                ..Default::default()
            },
            FormatSet {
                font_size: Some(0.0),
                ..Default::default()
            },
            FormatSet {
                font_size: Some(5000.0),
                ..Default::default()
            },
            FormatSet {
                font_name: Some(String::new()),
                ..Default::default()
            },
            FormatSet {
                font_name: Some("x".repeat(32)),
                ..Default::default()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        // as a program step: a set_format step without a format is refused, with one it is accepted
        let mut p = prog(1);
        p.steps[0].op = Op::SetFormat;
        assert!(p.validate().is_err());
        p.steps[0].format = Some(ok);
        assert!(p.validate().is_ok(), "{:?}", p.validate());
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

    #[test]
    fn scenario_fields_parse_and_validate() {
        let js = r#"{"version":1,"session":"s","target_window":"w1","on_dialog":[{"title":"Confirm","text":"exists","button":"Yes"}],
          "steps":[{"id":"a","op":"if","predicate":{"window_exists":{"title":"Save"}},"flow":{"then":[{"id":"b","op":"observe","window":{"title":"Save","owned":true}}]}},
                   {"id":"c","op":"wait_for","predicate":{"file_exists":"C:/t/out.txt"}}]}"#;
        let p: Program = serde_json::from_str(js).expect("parses");
        assert_eq!(p.steps[0].op, Op::Branch);
        assert_eq!(p.on_dialog.len(), 1);
        p.validate().expect("valid");
        let bad = js.replace(
            r#""window":{"title":"Save","owned":true}"#,
            r#""window":{}"#,
        );
        let p2: Program = serde_json::from_str(&bad).unwrap();
        assert!(
            p2.validate().is_err(),
            "empty window selector must be rejected"
        );
        let bad2 = js.replace(r#""button":"Yes""#, r#""button":"Yes","x":1"#);
        assert!(serde_json::from_str::<Program>(&bad2).is_err());
    }
    #[test]
    fn file_written_predicate_parses_and_validates() {
        let ok = r#"{"cmd":"verify","session":"s","window":"w1","selector":{},"predicate":{"file_written":{"path":"C:/t/a.xlsx","within_s":30}}}"#;
        let r: Request = serde_json::from_str(ok).unwrap();
        if let Request::Verify { predicate, .. } = r {
            assert_eq!(predicate.set_count(), 1);
            assert_eq!(predicate.file_written.unwrap().within_s, Some(30));
        } else {
            panic!("not verify");
        }
        let bad = r#"{"version":1,"session":"s","target_window":"w1","steps":[{"id":"a","op":"wait_for","predicate":{"file_written":{"path":"C:/t/a","within_s":0}}}]}"#;
        let p: Program = serde_json::from_str(bad).unwrap();
        assert!(p.validate().is_err());
    }
}
