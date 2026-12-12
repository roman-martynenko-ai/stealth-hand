//! Adaptive layer: framework fingerprint, destructive-name deny-list, safe-probe planning, per-app capability map,
//! failure memory and recipe promotion. Everything here is ADVISORY and local:
//! * it never upgrades a step/program status (unknown stays unknown, learned data is never evidence);
//! * it never stores typed text values (selectors, routes and value classes only);
//! * the store is a directory of small JSON files (default `%LOCALAPPDATA%\cua-runtime\learn`), independent of the
//!   audit log; `CUA_LEARN=0` disables it, `Learn::wipe` (`cua-skill learn wipe`) removes it;
//! * every record is bound to the app's exe + version stamp and is reset when the stamp changes.

use crate::{NodeInfo, Status, Step};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

/// A candidate recipe becomes trusted after this many consecutive verified runs.
pub const TRUST_AFTER: u32 = 3;
/// A route is remembered as failed after this many failures without a success in between.
pub const FAIL_AFTER: u32 = 2;
/// Every Nth skip lets the attempt through again (so a fixed app is noticed).
pub const RETEST_EVERY: u32 = 5;
/// Failure memory entries older than this are ignored (seconds).
pub const FAIL_TTL_SECS: u64 = 7 * 86400;
const MAX_RECIPES: usize = 64;

// ------------------------------------------------------------------ deny-list

/// Stems (lowercase word prefixes) of destructive / committing / state-leaving words: EN, RU, UK.
const DENY_STEMS: &[&str] = &[
    // EN
    "delet",
    "remov",
    "eras",
    "send",
    "pay",
    "buy",
    "purchas",
    "submit",
    "uninstall",
    "format",
    "kill",
    "terminat",
    "close",
    "exit",
    "quit",
    "signout",
    "logoff",
    "shut",
    "restart",
    "reboot",
    "reset",
    "clear",
    "discard",
    "overwrit",
    "wipe",
    "empty",
    "publish",
    "transfer",
    "disable",
    "stop",
    "revert",
    "restore",
    "subscri",
    "confirm",
    "accept",
    "agree",
    "apply",
    "save",
    "print",
    "download",
    "upload",
    "unlock",
    "password",
    // RU
    "удал",
    "стер",
    "очист",
    "отправ",
    "оплат",
    "купи",
    "купл",
    "заказ",
    "подтверд",
    "формат",
    "заверш",
    "снять",
    "закры",
    "выход",
    "выйт",
    "сброс",
    "отключ",
    "останов",
    "установ",
    "перезагруз",
    "выключ",
    "замен",
    "перезапис",
    "опубликов",
    "принят",
    "соглас",
    "примен",
    "сохран",
    "печат",
    "скача",
    "загруз",
    "разблок",
    "парол",
    // UK
    "видал",
    "очищ",
    "надісл",
    "надисл",
    "відправ",
    "сплат",
    "замовл",
    "підтверд",
    "форматув",
    "закри",
    "вийти",
    "вихід",
    "скин",
    "вимк",
    "зупин",
    "встанов",
    "перезавантаж",
    "заміни",
    "замін",
    "опублік",
    "прийня",
    "погодж",
    "застос",
    "збереж",
    "друк",
    "завантаж",
    "розблок",
    "пароль",
    "зняти",
];

/// Whole-word confirming words: harmless as menu names, committing as buttons of an unknown dialog.
const DENY_WORDS: &[&str] = &[
    "ok",
    "yes",
    "да",
    "ок",
    "так",
    "y",
    "готово",
    "done",
    "finish",
    "continue",
    "next",
    "далее",
    "продолжить",
    "продовжити",
    "далі",
    "install",
    "go",
    "sign",
    "login",
    "end",
];

/// True when a control name must never be touched by the background probe (any of RU/UK/EN).
pub fn is_destructive_name(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    if n.is_empty() {
        return false;
    }
    n.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .any(|w| DENY_STEMS.iter().any(|s| w.starts_with(s)) || DENY_WORDS.contains(&w))
}

// ------------------------------------------------------------------ framework fingerprint

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Framework {
    Win32,
    WinForms,
    Wpf,
    Uwp,
    Electron,
    Qt,
    Office,
    SelfDrawn,
    Unknown,
}

impl Framework {
    pub fn name(self) -> &'static str {
        match self {
            Framework::Win32 => "win32",
            Framework::WinForms => "winforms",
            Framework::Wpf => "wpf",
            Framework::Uwp => "uwp",
            Framework::Electron => "electron",
            Framework::Qt => "qt",
            Framework::Office => "office",
            Framework::SelfDrawn => "self_drawn",
            Framework::Unknown => "unknown",
        }
    }

    pub fn from_name(s: &str) -> Framework {
        [
            Framework::Win32,
            Framework::WinForms,
            Framework::Wpf,
            Framework::Uwp,
            Framework::Electron,
            Framework::Qt,
            Framework::Office,
            Framework::SelfDrawn,
        ]
        .into_iter()
        .find(|f| f.name() == s)
        .unwrap_or(Framework::Unknown)
    }

    /// Default route order (first = try first). Advisory: shown to the model and used as the prior of the
    /// capability map; the verified/blocked statuses of the real steps stay the only truth.
    pub fn route_order(self) -> &'static [&'static str] {
        match self {
            Framework::Win32 | Framework::WinForms => &[
                "uia_pattern",
                "bg_message",
                "keys",
                "vision_marks",
                "foreground",
            ],
            Framework::Wpf | Framework::Uwp => {
                &["uia_pattern", "keys", "vision_marks", "foreground"]
            }
            Framework::Office => &["uia_pattern", "keys", "foreground", "vision_marks"],
            Framework::Electron | Framework::Qt => {
                &["uia_pattern", "vision_marks", "keys", "foreground"]
            }
            Framework::SelfDrawn => &["vision_marks", "foreground"],
            Framework::Unknown => &["uia_pattern", "keys", "vision_marks", "foreground"],
        }
    }
}

/// Fingerprint from the top-level window class, the class names of the observed nodes, the node count and the window
/// area (px^2). Pure; no app names.
pub fn fingerprint(
    window_class: &str,
    node_classes: &[&str],
    node_count: usize,
    area: i64,
) -> Framework {
    let any = |p: &dyn Fn(&str) -> bool| node_classes.iter().any(|c| p(c));
    let wc = window_class;
    if wc == "ApplicationFrameWindow"
        || wc == "Windows.UI.Core.CoreWindow"
        || any(&|c| {
            c == "Windows.UI.Core.CoreWindow"
                || c == "ApplicationFrameInputSinkWindow"
                || c.starts_with("Microsoft.UI.Content.")
                || c.starts_with("Windows.UI.Composition.")
        })
    {
        return Framework::Uwp;
    }
    if wc.starts_with("Chrome_WidgetWin_") || any(&|c| c.starts_with("Chrome_RenderWidgetHost")) {
        return Framework::Electron;
    }
    if wc.starts_with("Qt")
        || any(&|c| c.starts_with("Qt5") || c.starts_with("Qt6") || c.starts_with("QWidget"))
    {
        return Framework::Qt;
    }
    if wc == "OpusApp"
        || wc == "PPTFrameClass"
        || any(&|c| {
            c == "NetUIHWND" || c == "MsoCommandBar" || c == "NUIDialog" || c.starts_with("Mso")
        })
    {
        return Framework::Office;
    }
    if wc.starts_with("WindowsForms10.") || any(&|c| c.starts_with("WindowsForms10.")) {
        return Framework::WinForms;
    }
    if wc.starts_with("HwndWrapper[") || any(&|c| c.starts_with("HwndWrapper[")) {
        return Framework::Wpf;
    }
    if wc == "#32770"
        || any(&|c| {
            matches!(
                c,
                "Edit"
                    | "Button"
                    | "ListBox"
                    | "ComboBox"
                    | "SysListView32"
                    | "SysTreeView32"
                    | "SysTabControl32"
                    | "ToolbarWindow32"
                    | "RichEdit20W"
                    | "RICHEDIT50W"
                    | "Static"
            ) || c.starts_with("msctls_")
        })
    {
        return Framework::Win32;
    }
    if node_count <= 3 && area >= 200 * 200 {
        return Framework::SelfDrawn;
    }
    Framework::Unknown
}

// ------------------------------------------------------------------ probe planning

#[derive(Debug, Clone, PartialEq)]
pub struct ProbeAction {
    /// "expand" (then collapse back) | "tab" (select, then re-select the original)
    pub kind: &'static str,
    pub role: String,
    pub name: String,
    pub automation_id: String,
    /// control to restore to (tab: the originally selected tab): (role, name, automation_id)
    pub restore: Option<(String, String, String)>,
}

/// Plan a SAFE background probe: expand/collapse of collapsed expandable controls and one tab switch (restored after),
/// never anything whose name matches the deny-list, never offscreen/disabled controls. At most `max` actions.
pub fn plan_probe(nodes: &[NodeInfo], max: usize) -> Vec<ProbeAction> {
    let ok = |n: &NodeInfo| {
        n.enabled
            && !n.offscreen
            && !is_destructive_name(&n.name)
            && !is_destructive_name(&n.automation_id)
            && (!n.name.is_empty() || !n.automation_id.is_empty())
    };
    let mut out = Vec::new();
    if let Some(cur) = nodes
        .iter()
        .find(|n| n.role == "TabItem" && n.selected == Some(true) && ok(n))
    {
        if let Some(t) = nodes.iter().find(|n| {
            n.role == "TabItem"
                && n.selected == Some(false)
                && n.patterns.iter().any(|p| p == "SelectionItem")
                && ok(n)
        }) {
            out.push(ProbeAction {
                kind: "tab",
                role: t.role.clone(),
                name: t.name.clone(),
                automation_id: t.automation_id.clone(),
                restore: Some((
                    cur.role.clone(),
                    cur.name.clone(),
                    cur.automation_id.clone(),
                )),
            });
        }
    }
    for n in nodes.iter().filter(|n| {
        n.expanded == Some(false)
            && n.patterns.iter().any(|p| p == "ExpandCollapse")
            // release 1.0 (reviewer): only in-place expanders. ComboBox / SplitButton / MenuItem / Button open popup
            // windows on the user's screen, so the unattended probe never touches them.
            && matches!(n.role.as_str(), "TreeItem" | "Group" | "DataItem" | "ListItem")
            && ok(n)
    }) {
        if out.len() >= max.min(3) {
            break;
        }
        out.push(ProbeAction {
            kind: "expand",
            role: n.role.clone(),
            name: n.name.clone(),
            automation_id: n.automation_id.clone(),
            restore: None,
        });
    }
    out.truncate(max);
    out
}

// ------------------------------------------------------------------ outcomes

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Verified,
    /// The route itself failed here: blocked (needs foreground / unsupported / no pattern).
    RouteFailed(String),
    /// Anything else (stale, ambiguous, target missing, timeout, cancelled, policy): says nothing about the route.
    Neutral,
}

pub fn classify(status: Status, reason: Option<&str>) -> Outcome {
    let r = reason.unwrap_or("");
    match status {
        Status::VerifiedSuccess | Status::NoopVerified => Outcome::Verified,
        Status::Blocked => {
            if r.contains("needs_foreground")
                || r.contains("unsupported")
                || r.contains("no_pattern")
            {
                Outcome::RouteFailed("needs_foreground".into())
            } else {
                Outcome::Neutral
            }
        }
        // release 1.0 (reviewer): unknown / timeout are NOT route failures. They usually mean a missing or wrong
        // expectation, a slow app or a wrong control, not that the delivery route cannot work here; counting them
        // would let a learned skip block a later correct attempt. Only a structural "cannot do this in background" counts.
        _ => Outcome::Neutral,
    }
}

// ------------------------------------------------------------------ redaction

fn fnv64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn value_class(s: &str) -> &'static str {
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

fn len_bucket(n: usize) -> &'static str {
    match n {
        0 => "0",
        1..=8 => "1-8",
        9..=64 => "9-64",
        _ => "65+",
    }
}

const KEY_NAMES: &[&str] = &[
    "ctrl",
    "control",
    "alt",
    "shift",
    "enter",
    "return",
    "tab",
    "esc",
    "escape",
    "space",
    "backspace",
    "delete",
    "del",
    "home",
    "end",
    "pageup",
    "pagedown",
    "up",
    "down",
    "left",
    "right",
    "insert",
];

fn is_key_part(p: &str) -> bool {
    KEY_NAMES.contains(&p)
        || (p.len() == 1 && p.chars().all(|c| c.is_ascii_alphabetic()))
        || (p.len() >= 2
            && p.starts_with('f')
            && p[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)))
}

/// A key sequence made only of chord parts (ctrl+s, Right, F5) is not text and may be kept; a single letter alone
/// ("h") could be typed text, so only chords with a modifier or named keys of length > 1 are kept.
fn is_key_token(t: &str) -> bool {
    let t = t.to_lowercase();
    if !t.split('+').all(is_key_part) {
        return false;
    }
    t.contains('+') || t.len() > 1
}

fn redact_sel(s: &crate::Selector) -> Value {
    let mut o = serde_json::Map::new();
    if let Some(r) = &s.role {
        o.insert("role".into(), json!(r));
    }
    if let Some(a) = &s.automation_id {
        o.insert(
            "automation_id".into(),
            json!(a.chars().take(60).collect::<String>()),
        );
    }
    if let Some(n) = &s.name {
        // a long or path-like name can carry document content: keep only its class
        if n.chars().count() <= 40 && !n.contains(":\\") && !n.contains(":/") {
            o.insert("name".into(), json!(n));
        } else {
            o.insert("name_class".into(), json!(value_class(n)));
        }
    }
    Value::Object(o)
}

/// Privacy-preserving shape of a step list: ops, selectors, key chords, value classes and length buckets.
/// Typed text, items, predicate operands and window titles are never kept.
pub fn redact_steps(steps: &[Step]) -> Value {
    let v: Vec<Value> = steps
        .iter()
        .map(|st| {
            let mut o = serde_json::Map::new();
            o.insert(
                "op".into(),
                serde_json::to_value(st.op).unwrap_or(Value::Null),
            );
            if let Some(t) = &st.target {
                o.insert("target".into(), redact_sel(t));
            }
            if let Some(v) = &st.value {
                o.insert(
                    "value".into(),
                    json!({"class": value_class(v), "len": len_bucket(v.chars().count())}),
                );
            }
            if let Some(i) = &st.item {
                o.insert("item".into(), json!({"class": value_class(i)}));
            }
            if let Some(k) = &st.keys {
                if k.split_whitespace().all(is_key_token) {
                    o.insert("keys".into(), json!(k));
                } else {
                    o.insert("keys".into(), json!({"class": value_class(k)}));
                }
            }
            if let Some(s) = st.state {
                o.insert("state".into(), json!(s));
            }
            for (name, p) in [("predicate", &st.predicate), ("expect", &st.expect)] {
                if let Some(p) = p {
                    let keys: Vec<String> = serde_json::to_value(p)
                        .ok()
                        .and_then(|v| v.as_object().map(|m| m.keys().cloned().collect()))
                        .unwrap_or_default();
                    o.insert(name.into(), json!({ "fields": keys }));
                }
            }
            if let Some(f) = &st.flow {
                let mut fo = serde_json::Map::new();
                for (k, l) in [("then", &f.then), ("else", &f.otherwise), ("body", &f.body)] {
                    if !l.is_empty() {
                        fo.insert(k.into(), redact_steps(l));
                    }
                }
                o.insert("flow".into(), Value::Object(fo));
            }
            Value::Object(o)
        })
        .collect();
    Value::Array(v)
}

// ------------------------------------------------------------------ store

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppId {
    pub exe: String,
    /// Version stamp of the executable (size:mtime) - a changed stamp resets what was learned.
    pub stamp: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Cap {
    pub ok: u32,
    pub bad: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Fail {
    pub n: u32,
    pub class: String,
    pub skips: u32,
    pub ts: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Recipe {
    pub ops: Vec<String>,
    pub shape: Value,
    /// consecutive verified runs
    pub verified: u32,
    pub runs: u32,
    pub trusted: bool,
    pub demotions: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppRec {
    pub exe: String,
    pub stamp: String,
    #[serde(default)]
    pub framework: String,
    #[serde(default)]
    pub probed: bool,
    /// number of times the version stamp changed (records were reset)
    #[serde(default)]
    pub expired: u32,
    #[serde(default)]
    pub cap: BTreeMap<String, Cap>,
    #[serde(default)]
    pub fail: BTreeMap<String, Fail>,
    #[serde(default)]
    pub recipes: BTreeMap<String, Recipe>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgOutcome {
    Verified,
    /// target missing / verify failed
    Drift,
    /// environment, policy or user cancelled: says nothing about the recipe
    Ignore,
}

pub fn route_key(role: &str, op: &str, bg: bool) -> String {
    format!("{role}|{op}|{}", if bg { "bg" } else { "fg" })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn safe_file(exe: &str) -> String {
    exe.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect()
}

#[derive(Default)]
pub struct Learn {
    dir: Option<PathBuf>,
    apps: Mutex<HashMap<String, (AppRec, bool)>>,
}

impl Learn {
    pub fn disabled() -> Learn {
        Learn::default()
    }

    pub fn at(dir: impl Into<PathBuf>) -> Learn {
        Learn {
            dir: Some(dir.into()),
            apps: Mutex::new(HashMap::new()),
        }
    }

    /// `CUA_LEARN=0|off|false` disables; `CUA_LEARN_DIR` overrides `%LOCALAPPDATA%\cua-runtime\learn`.
    pub fn from_env() -> Learn {
        if std::env::var("CUA_LEARN")
            .is_ok_and(|v| matches!(v.trim().to_lowercase().as_str(), "0" | "off" | "false"))
        {
            return Learn::disabled();
        }
        if let Some(d) = std::env::var_os("CUA_LEARN_DIR") {
            return Learn::at(d);
        }
        match std::env::var_os("LOCALAPPDATA") {
            Some(l) => Learn::at(PathBuf::from(l).join("cua-runtime").join("learn")),
            None => Learn::disabled(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.dir.is_some()
    }

    pub fn dir(&self) -> Option<&std::path::Path> {
        self.dir.as_deref()
    }

    fn file_of(&self, exe: &str) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(format!("{}.json", safe_file(exe))))
    }

    /// Run `f` on the (loaded, version-checked) record of the app; marks it dirty. None when learning is disabled.
    fn with_app<R>(&self, id: &AppId, f: impl FnOnce(&mut AppRec) -> R) -> Option<R> {
        let path = self.file_of(&id.exe)?;
        let mut g = self.apps.lock().unwrap();
        let ent = g.entry(id.exe.clone()).or_insert_with(|| {
            let rec = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str::<AppRec>(&t).ok())
                .unwrap_or_else(|| AppRec {
                    exe: id.exe.clone(),
                    stamp: id.stamp.clone(),
                    ..AppRec::default()
                });
            (rec, false)
        });
        if ent.0.stamp != id.stamp {
            // the app changed (update): what was learned about routes is void; recipes must be re-earned
            let r = &mut ent.0;
            r.stamp = id.stamp.clone();
            r.expired += 1;
            r.cap.clear();
            r.fail.clear();
            r.probed = false;
            r.framework.clear();
            for rc in r.recipes.values_mut() {
                rc.trusted = false;
                rc.verified = 0;
            }
            ent.1 = true;
        }
        Some(f(&mut ent.0))
    }

    fn mark_dirty(&self, exe: &str) {
        if let Some(e) = self.apps.lock().unwrap().get_mut(exe) {
            e.1 = true;
        }
    }

    /// Write every changed record (atomic tmp + rename). Cheap no-op when nothing changed.
    pub fn flush(&self) {
        let Some(dir) = &self.dir else { return };
        let mut g = self.apps.lock().unwrap();
        for (exe, (rec, dirty)) in g.iter_mut() {
            if !*dirty {
                continue;
            }
            let Some(p) = self.file_of(exe) else { continue };
            let _ = std::fs::create_dir_all(dir);
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, serde_json::to_string(rec).unwrap_or_default()).is_ok()
                && std::fs::rename(&tmp, &p).is_ok()
            {
                *dirty = false;
            }
        }
    }

    pub fn set_framework(&self, id: &AppId, fw: Framework) {
        let changed = self
            .with_app(id, |r| {
                let c = r.framework != fw.name();
                r.framework = fw.name().to_string();
                c
            })
            .unwrap_or(false);
        if changed {
            self.mark_dirty(&id.exe);
        }
    }

    pub fn framework(&self, id: &AppId) -> Framework {
        self.with_app(id, |r| Framework::from_name(&r.framework))
            .unwrap_or(Framework::Unknown)
    }

    /// First contact with this app version = no probe recorded yet.
    pub fn needs_probe(&self, id: &AppId) -> bool {
        self.with_app(id, |r| !r.probed).unwrap_or(false)
    }

    pub fn mark_probed(&self, id: &AppId) {
        self.with_app(id, |r| r.probed = true);
        self.mark_dirty(&id.exe);
        self.flush();
    }

    /// Record the result of one mutating step (capability map + failure memory).
    pub fn note_step(&self, id: &AppId, role: &str, op: &str, bg: bool, out: &Outcome) {
        if matches!(out, Outcome::Neutral) {
            return;
        }
        let key = route_key(role, op, bg);
        self.with_app(id, |r| {
            let c = r.cap.entry(key.clone()).or_default();
            match out {
                Outcome::Verified => {
                    c.ok += 1;
                    r.fail.remove(&key);
                }
                Outcome::RouteFailed(class) => {
                    c.bad += 1;
                    let f = r.fail.entry(key.clone()).or_default();
                    f.n += 1;
                    f.class = class.clone();
                    f.ts = now_secs();
                }
                Outcome::Neutral => {}
            }
        });
        self.mark_dirty(&id.exe);
    }

    /// Failure memory: Some(reason) when this route already failed `FAIL_AFTER`+ times here (and not expired).
    /// Every `RETEST_EVERY`th consecutive query lets the attempt through. The caller turns a hit into an honest
    /// `blocked`; this never produces a success.
    pub fn should_skip(&self, id: &AppId, role: &str, op: &str, bg: bool) -> Option<String> {
        let key = route_key(role, op, bg);
        let hit = self
            .with_app(id, |r| {
                let f = r.fail.get_mut(&key)?;
                if f.n < FAIL_AFTER || now_secs().saturating_sub(f.ts) > FAIL_TTL_SECS {
                    return None;
                }
                f.skips += 1;
                if f.skips % RETEST_EVERY == 0 {
                    return None;
                }
                Some(format!(
                    "{} failed {}x on {role} {op} ({}) in this app version",
                    if bg {
                        "background route"
                    } else {
                        "foreground route"
                    },
                    f.n,
                    f.class
                ))
            })
            .flatten();
        if hit.is_some() {
            self.mark_dirty(&id.exe);
        }
        hit
    }

    /// Recipe promotion / demotion for a finished program (shape already redacted).
    pub fn note_program(&self, id: &AppId, shape: &Value, ops: Vec<String>, out: ProgOutcome) {
        if out == ProgOutcome::Ignore {
            return;
        }
        let rid = format!("r{:016x}", fnv64(&shape.to_string()));
        self.with_app(id, |r| {
            if !r.recipes.contains_key(&rid) && r.recipes.len() >= MAX_RECIPES {
                if let Some(k) = r
                    .recipes
                    .iter()
                    .filter(|(_, v)| !v.trusted)
                    .min_by_key(|(_, v)| v.runs)
                    .map(|(k, _)| k.clone())
                {
                    r.recipes.remove(&k);
                } else {
                    return;
                }
            }
            let rc = r.recipes.entry(rid.clone()).or_insert_with(|| Recipe {
                ops,
                shape: shape.clone(),
                ..Recipe::default()
            });
            rc.runs += 1;
            if out == ProgOutcome::Verified {
                rc.verified += 1;
                if rc.verified >= TRUST_AFTER {
                    rc.trusted = true;
                }
            } else {
                rc.verified = 0;
                if rc.trusted {
                    rc.trusted = false;
                    rc.demotions += 1;
                }
            }
        });
        self.mark_dirty(&id.exe);
    }

    /// Honest state for the model: what is known about this app, never a success claim.
    pub fn state(&self, id: &AppId, skills: usize) -> Value {
        if !self.enabled() {
            return json!({"learning": "off", "skills": skills});
        }
        self.with_app(id, |r| {
            let trusted = r.recipes.values().filter(|x| x.trusted).count();
            let cand = r.recipes.len() - trusted;
            let routes_ok: Vec<&str> = r
                .cap
                .iter()
                .filter(|(_, c)| c.ok > 0 && c.bad == 0)
                .map(|(k, _)| k.as_str())
                .take(8)
                .collect();
            let remembered: Vec<String> = r
                .fail
                .iter()
                .filter(|(_, f)| f.n >= FAIL_AFTER)
                .map(|(k, f)| format!("{k}:{}", f.class))
                .take(8)
                .collect();
            let known = skills > 0 || trusted > 0 || !r.cap.is_empty();
            let line = if known {
                format!("known app (skills {skills}, trusted recipes {trusted})")
            } else if r.probed {
                "new app: probed, nothing proven yet".to_string()
            } else {
                "new app: probing".to_string()
            };
            let fw = Framework::from_name(&r.framework);
            let mut o = json!({
                "line": line, "skills": skills, "trusted_recipes": trusted, "candidate_recipes": cand,
                "framework": fw.name(), "route_order_hint": fw.route_order(), "probed": r.probed,
                "note": "learned data is advisory; it never changes a step status"
            });
            if !routes_ok.is_empty() {
                o["routes_ok"] = json!(routes_ok);
            }
            if !remembered.is_empty() {
                o["remembered_failures"] = json!(remembered);
            }
            if fw == Framework::SelfDrawn {
                o["hint"] = json!("self-drawn UI: use cua_view marks and verified clicks");
            }
            o
        })
        .unwrap_or(json!({}))
    }

    /// Delete the whole store. Returns the number of files removed.
    pub fn wipe(&self) -> usize {
        self.apps.lock().unwrap().clear();
        let Some(dir) = &self.dir else { return 0 };
        let mut n = 0;
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "json" || x == "tmp")
                    && std::fs::remove_file(&p).is_ok()
                {
                    n += 1;
                }
            }
        }
        n
    }

    /// Summary of every stored app (`cua-skill learn status`).
    pub fn summary(&self) -> Vec<Value> {
        let Some(dir) = &self.dir else { return vec![] };
        let mut v = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                if let Some(r) = std::fs::read_to_string(e.path())
                    .ok()
                    .and_then(|t| serde_json::from_str::<AppRec>(&t).ok())
                {
                    v.push(json!({
                        "exe": r.exe, "framework": r.framework, "probed": r.probed,
                        "routes": r.cap.len(), "remembered_failures": r.fail.len(),
                        "recipes": r.recipes.len(),
                        "trusted": r.recipes.values().filter(|x| x.trusted).count(),
                    }));
                }
            }
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cua-learn-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn id(v: &str) -> AppId {
        AppId {
            exe: "foo.exe".into(),
            stamp: v.into(),
        }
    }

    #[test]
    fn deny_list_covers_en_ru_uk_and_spares_neutral_names() {
        for n in [
            "Delete",
            "Remove item",
            "Send",
            "Pay now",
            "Buy",
            "Submit",
            "OK",
            "Uninstall",
            "Format disk",
            "End task",
            "Удалить",
            "Отправить",
            "Оплатить",
            "Купить",
            "Подтвердить",
            "Форматировать",
            "Снять задачу",
            "ОК",
            "Видалити",
            "Надіслати",
            "Сплатити",
            "Підтвердити",
            "Зняти завдання",
            "Так",
            "Close",
            "Закрыть",
        ] {
            assert!(is_destructive_name(n), "{n}");
        }
        for n in [
            "Performance",
            "Processes",
            "Details",
            "Вкладки",
            "Процессы",
            "Подробности",
            "Services",
            "Tab 1",
            "",
        ] {
            assert!(!is_destructive_name(n), "{n}");
        }
    }

    #[test]
    fn fingerprint_by_class_names() {
        assert_eq!(
            fingerprint("ApplicationFrameWindow", &[], 40, 1),
            Framework::Uwp
        );
        assert_eq!(
            fingerprint("Chrome_WidgetWin_1", &[], 40, 1),
            Framework::Electron
        );
        assert_eq!(
            fingerprint("OpusApp", &["NetUIHWND"], 90, 1),
            Framework::Office
        );
        assert_eq!(
            fingerprint("WindowsForms10.Window.8.app", &[], 9, 1),
            Framework::WinForms
        );
        assert_eq!(fingerprint("HwndWrapper[x;;1]", &[], 9, 1), Framework::Wpf);
        assert_eq!(fingerprint("Qt5152QWindowIcon", &[], 9, 1), Framework::Qt);
        assert_eq!(fingerprint("Notepad", &["Edit"], 9, 1), Framework::Win32);
        assert_eq!(fingerprint("Foo", &[], 2, 800 * 600), Framework::SelfDrawn);
        assert_eq!(fingerprint("Foo", &[], 40, 800 * 600), Framework::Unknown);
        assert_eq!(Framework::SelfDrawn.route_order()[0], "vision_marks");
    }

    fn node(
        role: &str,
        name: &str,
        selected: Option<bool>,
        expanded: Option<bool>,
        pats: &[&str],
    ) -> NodeInfo {
        NodeInfo {
            runtime_id: String::new(),
            automation_id: String::new(),
            name: name.into(),
            role: role.into(),
            class_name: String::new(),
            enabled: true,
            offscreen: false,
            rect: [0; 4],
            pid: 1,
            value: None,
            toggle_on: None,
            selected,
            range: None,
            expanded,
            patterns: pats.iter().map(|s| s.to_string()).collect(),
            parent_automation_id: None,
        }
    }

    #[test]
    fn probe_plan_is_safe_and_restores() {
        let nodes = vec![
            node("TabItem", "Processes", Some(true), None, &["SelectionItem"]),
            node(
                "TabItem",
                "Performance",
                Some(false),
                None,
                &["SelectionItem"],
            ),
            node(
                "TreeItem",
                "Hardware",
                None,
                Some(false),
                &["ExpandCollapse"],
            ),
            node(
                "TreeItem",
                "Delete all",
                None,
                Some(false),
                &["ExpandCollapse"],
            ),
            node(
                "TreeItem",
                "Удалить",
                None,
                Some(false),
                &["ExpandCollapse"],
            ),
            node("Button", "OK", None, None, &["Invoke"]),
            node("ComboBox", "Font", None, Some(false), &["ExpandCollapse"]),
            node(
                "SplitButton",
                "Paste",
                None,
                Some(false),
                &["ExpandCollapse"],
            ),
        ];
        let p = plan_probe(&nodes, 6);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].kind, "tab");
        assert_eq!(p[0].restore.as_ref().unwrap().1, "Processes");
        assert_eq!(p[1].name, "Hardware");
        assert!(p.iter().all(|a| !is_destructive_name(&a.name)));
    }

    #[test]
    fn failure_memory_skips_then_retests_and_expires_on_version_change() {
        let l = Learn::at(tmpdir("fail"));
        let a = id("1:1");
        let bad = Outcome::RouteFailed("needs_foreground".into());
        l.note_step(&a, "ComboBox", "select", true, &bad);
        assert!(
            l.should_skip(&a, "ComboBox", "select", true).is_none(),
            "one failure is not enough"
        );
        l.note_step(&a, "ComboBox", "select", true, &bad);
        assert!(l.should_skip(&a, "ComboBox", "select", true).is_some());
        // other route / other control kind unaffected
        assert!(l.should_skip(&a, "ComboBox", "select", false).is_none());
        assert!(l.should_skip(&a, "Edit", "set_value", true).is_none());
        // every 5th query is let through (skips counter is at 1 now)
        let mut passed = 0;
        for _ in 0..9 {
            if l.should_skip(&a, "ComboBox", "select", true).is_none() {
                passed += 1;
            }
        }
        assert_eq!(passed, 2, "skips 2..10: the 5th and 10th retest");
        // a verified success clears the memory
        l.note_step(&a, "ComboBox", "select", true, &Outcome::Verified);
        assert!(l.should_skip(&a, "ComboBox", "select", true).is_none());
        l.note_step(&a, "ComboBox", "select", true, &bad);
        l.note_step(&a, "ComboBox", "select", true, &bad);
        assert!(l.should_skip(&a, "ComboBox", "select", true).is_some());
        // app updated: forgotten
        assert!(l
            .should_skip(&id("2:2"), "ComboBox", "select", true)
            .is_none());
    }

    #[test]
    fn neutral_outcomes_never_become_failures() {
        assert_eq!(classify(Status::Stale, None), Outcome::Neutral);
        assert_eq!(
            classify(Status::Failed, Some("no_target")),
            Outcome::Neutral
        );
        assert_eq!(
            classify(Status::Blocked, Some("pid_not_allowed")),
            Outcome::Neutral
        );
        assert_eq!(
            classify(Status::Blocked, Some("blocked:needs_foreground")),
            Outcome::RouteFailed("needs_foreground".into())
        );
        assert_eq!(
            classify(Status::Unknown, Some("no_postcondition_to_verify")),
            Outcome::Neutral
        );
        assert_eq!(
            classify(Status::Unknown, Some("set_value: x")),
            Outcome::Neutral
        );
        assert_eq!(
            classify(Status::Timeout, Some("step deadline")),
            Outcome::Neutral
        );
        assert_eq!(classify(Status::VerifiedSuccess, None), Outcome::Verified);
    }

    #[test]
    fn recipe_trusted_after_three_then_demoted_on_drift() {
        let l = Learn::at(tmpdir("rec"));
        let a = id("1:1");
        let shape = json!([{"op":"set_value"}]);
        for i in 1..=2 {
            l.note_program(&a, &shape, vec!["set_value".into()], ProgOutcome::Verified);
            assert_eq!(l.state(&a, 0)["trusted_recipes"], 0, "after {i}");
        }
        l.note_program(&a, &shape, vec!["set_value".into()], ProgOutcome::Ignore);
        l.note_program(&a, &shape, vec!["set_value".into()], ProgOutcome::Verified);
        assert_eq!(l.state(&a, 0)["trusted_recipes"], 1);
        l.note_program(&a, &shape, vec!["set_value".into()], ProgOutcome::Drift);
        let s = l.state(&a, 0);
        assert_eq!(s["trusted_recipes"], 0);
        assert_eq!(s["candidate_recipes"], 1);
        // must be re-earned
        l.note_program(&a, &shape, vec![], ProgOutcome::Verified);
        assert_eq!(l.state(&a, 0)["trusted_recipes"], 0);
    }

    #[test]
    fn store_persists_wipes_and_never_holds_typed_text() {
        let d = tmpdir("persist");
        let l = Learn::at(&d);
        let a = id("1:1");
        let steps: Vec<Step> = serde_json::from_value(json!([
            {"id":"s1","op":"set_value","target":{"role":"Edit","automation_id":"txt"},"value":"hunter2-SECRET-text"},
            {"id":"s2","op":"shortcut","keys":"hunter2"},
            {"id":"s3","op":"shortcut","keys":"ctrl+s"}
        ]))
        .unwrap();
        let shape = redact_steps(&steps);
        l.note_program(&a, &shape, vec!["set_value".into()], ProgOutcome::Verified);
        l.note_step(&a, "Edit", "set_value", true, &Outcome::Verified);
        l.flush();
        let files: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().collect();
        assert_eq!(files.len(), 1);
        let txt = std::fs::read_to_string(files[0].path()).unwrap();
        assert!(!txt.contains("hunter2") && !txt.contains("SECRET"), "{txt}");
        assert!(txt.contains("ctrl+s") && txt.contains("\"txt\""));
        // a new process (new Learn) sees it
        let l2 = Learn::at(&d);
        assert_eq!(l2.state(&a, 0)["candidate_recipes"], 1);
        assert_eq!(l2.wipe(), 1);
        assert!(std::fs::read_dir(&d).unwrap().next().is_none());
        // disabled store: no files, honest state
        let off = Learn::disabled();
        off.note_step(&a, "Edit", "set_value", true, &Outcome::Verified);
        assert_eq!(off.state(&a, 2)["learning"], "off");
    }

    #[test]
    fn state_line_new_vs_known() {
        let l = Learn::at(tmpdir("state"));
        let a = id("1:1");
        assert_eq!(l.state(&a, 0)["line"], "new app: probing");
        l.mark_probed(&a);
        assert_eq!(
            l.state(&a, 0)["line"],
            "new app: probed, nothing proven yet"
        );
        assert_eq!(
            l.state(&a, 3)["line"],
            "known app (skills 3, trusted recipes 0)"
        );
    }
}
