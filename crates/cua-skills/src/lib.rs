//! App skills ("pult"): per-app versioned JSON files (`skills/apps/<app>.json`) with named, parameterised actions.
//! An action = params + preconditions + a step program (any cua_run feature: wait_for / if / on_dialog / select_text /
//! set_format ...) + a verifier. `render` turns (action, params) into ONE `Run` program; the daemon verifies every step,
//! the preconditions run as leading `assert` steps (nothing is mutated when one fails) and `verify` steps run last.
//! Candidate files (`skills/candidates/<app>.json`, written by cua-explore / cua-learn) use the same schema plus
//! provenance fields; they are never loaded by `cua_skill run`.

use cua_protocol::{Program, Request};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

pub const SCHEMA: u32 = 1;
pub const DEFAULT_PIPE: &str = r"\\.\pipe\cua-runtime-v2";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSkill {
    pub schema: u32,
    pub app: String,
    pub version: u32,
    #[serde(default)]
    pub description: String,
    pub window: WindowMatch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    pub actions: BTreeMap<String, Action>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowMatch {
    /// Substring of the main window title (cua_run window_title).
    pub title_contains: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub intent: String,
    #[serde(default)]
    pub params: BTreeMap<String, Param>,
    /// `background` (default) or `foreground`; a step the app cannot take in background returns blocked needs_foreground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<String>,
    /// stop_and_report (default for skills) | continue_on_unknown (steps without a local postcondition may stay `unknown`
    /// as long as the verifier proves the outcome).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_failure: Option<String>,
    /// [{target?, predicate, window?}]: rendered as leading `assert` steps (fail before anything is mutated).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preconditions: Vec<Value>,
    /// Lookup tables for the `chars|map:NAME` array expansion (e.g. calculator key -> automation id).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tables: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_dialog: Vec<Value>,
    pub steps: Vec<Value>,
    /// Steps appended last (assert / wait_for) that prove the end state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verify: Vec<Value>,
    /// Provenance / evidence (candidates only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
    /// Candidates: true only after a 100 % verified replay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promotable: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Param {
    /// string | int | bool | enum | path
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", rename = "enum")]
    pub values: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_len: Option<usize>,
    /// Value used by `cua-skill check` / tests to render the action (needed for optional params that an action cannot do without).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<Value>,
    #[serde(default)]
    pub description: String,
}

impl AppSkill {
    pub fn parse(text: &str) -> Result<AppSkill, String> {
        let s: AppSkill = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if s.schema != SCHEMA {
            return Err(format!("unsupported skill schema {}", s.schema));
        }
        if !safe_name(&s.app) {
            return Err("app must be [A-Za-z0-9_-]{1,64}".into());
        }
        for (n, a) in &s.actions {
            if !safe_name(n) {
                return Err(format!("action name {n:?} must be [A-Za-z0-9_-]{{1,64}}"));
            }
            for (pn, p) in &a.params {
                if !safe_name(pn) {
                    return Err(format!("{n}: param name {pn:?} invalid"));
                }
                if !matches!(p.ty.as_str(), "string" | "int" | "bool" | "enum" | "path") {
                    return Err(format!("{n}.{pn}: unknown type {}", p.ty));
                }
                if p.ty == "enum" && p.values.is_empty() {
                    return Err(format!("{n}.{pn}: enum without values"));
                }
            }
        }
        Ok(s)
    }

    /// Every action must render into a valid Program with its own `sample`/default params; returns one message per failure.
    pub fn check_all(&self) -> Vec<String> {
        let mut bad = Vec::new();
        for (name, act) in &self.actions {
            let mut p = Map::new();
            for (pn, sp) in &act.params {
                if let Some(x) = &sp.sample {
                    p.insert(pn.clone(), x.clone());
                } else if sp.required && sp.default.is_none() {
                    p.insert(
                        pn.clone(),
                        match sp.ty.as_str() {
                            "path" => json!("C:/tmp/x.txt"),
                            "int" => json!(sp.min.unwrap_or(1)),
                            "bool" => json!(true),
                            "enum" => json!(sp.values.first()),
                            _ => json!("sample"),
                        },
                    );
                }
            }
            if let Err(e) = self.render(name, &Value::Object(p)) {
                bad.push(format!("{}.{name}: {e}", self.app));
            }
        }
        bad
    }

    /// (action, params) -> the Run program body (no session / target_window yet).
    pub fn render(&self, action: &str, params: &Value) -> Result<Value, String> {
        let a = self
            .actions
            .get(action)
            .ok_or_else(|| format!("unknown action {action:?} (see list)"))?;
        let vals = bind_params(a, params)?;
        let mut steps: Vec<Value> = Vec::new();
        for (i, pre) in a.preconditions.iter().enumerate() {
            let mut st = Map::new();
            st.insert("id".into(), json!(format!("pre{}", i + 1)));
            st.insert("op".into(), json!("assert"));
            for (k, v) in pre.as_object().ok_or("precondition must be an object")? {
                st.insert(k.clone(), v.clone());
            }
            steps.push(Value::Object(st));
        }
        steps.extend(a.steps.iter().cloned());
        let mut vfy: Vec<Value> = a.verify.clone();
        steps.append(&mut vfy);
        for (i, s) in steps.iter_mut().enumerate() {
            if let Some(o) = s.as_object_mut() {
                o.entry("id").or_insert(json!(format!("a{}", i + 1)));
            }
        }
        let mut prog = Map::new();
        prog.insert("version".into(), json!(1));
        prog.insert(
            "delivery".into(),
            json!(a.delivery.clone().unwrap_or_else(|| "background".into())),
        );
        if let Some(of) = &a.on_failure {
            prog.insert("on_failure".into(), json!(of));
        }
        prog.insert("steps".into(), Value::Array(steps));
        if !a.on_dialog.is_empty() {
            prog.insert("on_dialog".into(), Value::Array(a.on_dialog.clone()));
        }
        let mut prog = Value::Object(prog);
        if let Some(arr) = prog.get_mut("steps").and_then(Value::as_array_mut) {
            *arr = expand_each_char(std::mem::take(arr), &vals, &a.tables)?;
        }
        subst(&mut prog, &vals, &a.tables)?;
        validate_program(&prog)?;
        Ok(prog)
    }

    /// Compact action listing: name, intent, params.
    pub fn summary(&self) -> Value {
        let acts: Vec<Value> = self
            .actions
            .iter()
            .map(|(n, a)| {
                let ps: Vec<Value> = a
                    .params
                    .iter()
                    .map(|(pn, p)| {
                        let mut o = json!({"name": pn, "type": p.ty});
                        if p.required {
                            o["required"] = json!(true);
                        }
                        if !p.values.is_empty() {
                            o["enum"] = json!(p.values);
                        }
                        if let Some(d) = &p.default {
                            o["default"] = d.clone();
                        }
                        o
                    })
                    .collect();
                json!({"action": n, "intent": a.intent, "params": ps})
            })
            .collect();
        json!({"app": self.app, "version": self.version, "window_title": self.window.title_contains, "actions": acts})
    }
}

/// Typed parse of the rendered program (session / window are filled by the caller at run time).
pub fn validate_program(prog: &Value) -> Result<(), String> {
    let mut p = prog.clone();
    p["session"] = json!("s");
    p["target_window"] = json!("w0");
    let req: Request = serde_json::from_value({
        let mut o = p.as_object().cloned().unwrap_or_default();
        o.insert("cmd".into(), json!("run"));
        Value::Object(o)
    })
    .map_err(|e| format!("program invalid: {e}"))?;
    if let Request::Run(pr) = req {
        pr_check(&pr)?;
    }
    Ok(())
}

fn pr_check(p: &Program) -> Result<(), String> {
    p.validate().map_err(|e| format!("program invalid: {e}"))
}

pub fn safe_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

type Tables = BTreeMap<String, BTreeMap<String, String>>;

/// `{"id":"k","each_char":{"param":"p","table":"T"},"step":{..."{key}"...}}` becomes one flat step per character of
/// param p (ids k_1, k_2, ...; `{key}` = table lookup of the character, a character missing from the table refuses the call).
fn expand_each_char(
    steps: Vec<Value>,
    vals: &BTreeMap<String, Value>,
    tables: &Tables,
) -> Result<Vec<Value>, String> {
    fn put(v: &mut Value, key: &str) {
        match v {
            Value::String(s) => *s = s.replace("{key}", key),
            Value::Array(a) => a.iter_mut().for_each(|x| put(x, key)),
            Value::Object(o) => o.values_mut().for_each(|x| put(x, key)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for st in steps {
        let Some(ec) = st.get("each_char") else {
            out.push(st);
            continue;
        };
        let pn = ec
            .get("param")
            .and_then(Value::as_str)
            .ok_or("each_char needs param")?;
        let tn = ec
            .get("table")
            .and_then(Value::as_str)
            .ok_or("each_char needs table")?;
        let tmpl = st.get("step").ok_or("each_char needs step")?;
        let id = st.get("id").and_then(Value::as_str).unwrap_or("e");
        let text = vals
            .get(pn)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("param {pn} has no string value"))?;
        let table = tables
            .get(tn)
            .ok_or_else(|| format!("unknown table {tn}"))?;
        for (i, ch) in text.chars().enumerate() {
            let key = table
                .get(&ch.to_string())
                .ok_or_else(|| format!("character {ch:?} is not allowed here (table {tn})"))?;
            let mut s = tmpl.clone();
            put(&mut s, key);
            s["id"] = json!(format!("{id}_{}", i + 1));
            out.push(s);
        }
    }
    Ok(out)
}

fn bind_params(a: &Action, given: &Value) -> Result<BTreeMap<String, Value>, String> {
    let empty = Map::new();
    let g = match given {
        Value::Null => &empty,
        Value::Object(m) => m,
        _ => return Err("params must be an object".into()),
    };
    for k in g.keys() {
        if !a.params.contains_key(k) {
            return Err(format!(
                "unknown param {k:?} (allowed: {})",
                a.params.keys().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    let mut out = BTreeMap::new();
    for (n, p) in &a.params {
        let v = match g.get(n).or(p.default.as_ref()) {
            Some(v) => v.clone(),
            None if p.required => return Err(format!("missing required param {n:?}")),
            None => continue,
        };
        out.insert(n.clone(), check_param(n, p, &v)?);
    }
    Ok(out)
}

fn check_param(n: &str, p: &Param, v: &Value) -> Result<Value, String> {
    let bad = |m: &str| Err(format!("param {n:?}: {m}"));
    match p.ty.as_str() {
        "string" | "path" | "enum" => {
            let Some(s) = v.as_str() else {
                return bad("must be a string");
            };
            // text params may carry line breaks (Windows edits store CRLF) and tabs; paths/enums never do
            let ok = |c: char| p.ty == "string" && matches!(c, '\n' | '\r' | '\t');
            if s.chars().any(|c| c.is_control() && !ok(c)) {
                return bad("control characters are not allowed");
            }
            if s.chars().count() > p.max_len.unwrap_or(4000) {
                return bad("too long");
            }
            if p.ty == "enum" && !p.values.iter().any(|x| x == s) {
                return bad(&format!("must be one of {:?}", p.values));
            }
            if p.ty == "path" {
                let b = s.as_bytes();
                let abs = b.len() > 3
                    && b[1] == b':'
                    && (b[2] == b'\\' || b[2] == b'/')
                    && b[0].is_ascii_alphabetic();
                if !abs {
                    return bad("must be an absolute drive path like C:/dir/file.txt");
                }
                if s.contains("..") || s.contains(['<', '>', '|', '?', '*', '"']) || s.len() > 259 {
                    return bad("path contains .. or forbidden characters or is too long");
                }
            }
            Ok(json!(s))
        }
        "int" => {
            let Some(i) = v.as_i64() else {
                return bad("must be an integer");
            };
            if p.min.is_some_and(|m| i < m) || p.max.is_some_and(|m| i > m) {
                return bad("out of range");
            }
            Ok(json!(i))
        }
        "bool" => v
            .as_bool()
            .map(|b| json!(b))
            .ok_or_else(|| format!("param {n:?}: must be a boolean")),
        _ => bad("unknown type"),
    }
}

fn apply_transform(v: &Value, t: &str) -> Result<String, String> {
    let s = match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    Ok(match t {
        "" => s,
        "dir" => s
            .rsplit_once(['/', '\\'])
            .map(|x| x.0.to_string())
            .unwrap_or_default(),
        "base" => s
            .rsplit_once(['/', '\\'])
            .map(|x| x.1.to_string())
            .unwrap_or(s),
        "win" => s.replace('/', "\\"),
        "fwd" => s.replace('\\', "/"),
        other => return Err(format!("unknown transform {other:?}")),
    })
}

/// Replace `{{name}}` / `{{name|dir|base|win|fwd}}` in every string. A string that is exactly one placeholder of an
/// int / bool param keeps its JSON type.
fn subst(v: &mut Value, vals: &BTreeMap<String, Value>, tables: &Tables) -> Result<(), String> {
    match v {
        Value::String(s) => {
            if !s.contains("{{") {
                return Ok(());
            }
            let t = s.trim();
            if t.starts_with("{{") && t.ends_with("}}") && t.matches("{{").count() == 1 {
                let inner = &t[2..t.len() - 2];
                if !inner.contains('|') {
                    if let Some(x) = vals.get(inner.trim()) {
                        if !x.is_string() {
                            *v = x.clone();
                            return Ok(());
                        }
                    }
                }
            }
            let mut out = String::new();
            let mut rest = s.as_str();
            while let Some(i) = rest.find("{{") {
                out.push_str(&rest[..i]);
                let Some(j) = rest[i..].find("}}") else {
                    return Err("unclosed {{".into());
                };
                let inner = &rest[i + 2..i + j];
                let mut it = inner.split('|');
                let name = it.next().unwrap_or("").trim();
                let Some(val) = vals.get(name) else {
                    return Err(format!("placeholder {{{{{name}}}}} has no value"));
                };
                let mut cur = match val {
                    Value::String(s) => s.clone(),
                    o => o.to_string(),
                };
                for tr in it {
                    cur = apply_transform(&json!(cur), tr.trim())?;
                }
                out.push_str(&cur);
                rest = &rest[i + j + 2..];
            }
            out.push_str(rest);
            *s = out;
        }
        Value::Array(a) => {
            // "{{p|chars|map:T}}" as an array element expands to one element per character of p (looked up in table T;
            // a character missing from the table refuses the whole call, which also bounds the allowed alphabet)
            let mut out: Vec<Value> = Vec::new();
            for mut x in std::mem::take(a) {
                let spec = x
                    .as_str()
                    .map(str::trim)
                    .filter(|t| t.starts_with("{{") && t.ends_with("}}") && t.contains("|chars"))
                    .map(|t| t[2..t.len() - 2].to_string());
                if let Some(inner) = spec {
                    let mut it = inner.split('|');
                    let name = it.next().unwrap_or("").trim();
                    let val = vals
                        .get(name)
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| format!("placeholder {name} has no string value"))?;
                    let rest: Vec<&str> = it.map(str::trim).filter(|t| *t != "chars").collect();
                    for ch in val.chars() {
                        let mut cur = ch.to_string();
                        for t in &rest {
                            if let Some(tn) = t.strip_prefix("map:") {
                                cur = tables
                                    .get(tn)
                                    .and_then(|m| m.get(&cur))
                                    .cloned()
                                    .ok_or_else(|| {
                                        format!("character {ch:?} is not allowed here (table {tn})")
                                    })?;
                            }
                        }
                        out.push(json!(cur));
                    }
                } else {
                    subst(&mut x, vals, tables)?;
                    out.push(x);
                }
            }
            *a = out;
        }
        Value::Object(o) => {
            // an object field whose whole value is the placeholder of an UNSET optional param is dropped
            // (missing required params were already refused by bind_params)
            o.retain(|_, x| {
                let Some(t) = x.as_str().map(str::trim) else {
                    return true;
                };
                let one = t.starts_with("{{") && t.ends_with("}}") && t.matches("{{").count() == 1;
                !(one && !t.contains('|') && !vals.contains_key(t[2..t.len() - 2].trim()))
            });
            for (_, x) in o.iter_mut() {
                subst(x, vals, tables)?;
            }
        }
        _ => {}
    }
    Ok(())
}

// ------------------------------------------------------------------ files

/// Directory holding `apps/` and `candidates/`: CUA_SKILLS, else `<exe dir>/skills`, else the nearest ancestor of the
/// executable that has `skills/apps`.
pub fn skills_root(exe_dir: &Path) -> PathBuf {
    if let Ok(p) = std::env::var("CUA_SKILLS") {
        return PathBuf::from(p);
    }
    let direct = exe_dir.join("skills");
    if direct.join("apps").is_dir() || has_json(&direct) {
        return direct;
    }
    let mut cur = Some(exe_dir);
    for _ in 0..6 {
        let Some(d) = cur else { break };
        if d.join("skills").join("apps").is_dir() {
            return d.join("skills");
        }
        cur = d.parent();
    }
    direct
}

fn has_json(d: &Path) -> bool {
    std::fs::read_dir(d).is_ok_and(|rd| {
        rd.flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "json"))
    })
}

/// Folder with the app skill files: `<root>\apps`, or `<root>` itself for the flat layout that releases 1.0.0-1.0.2
/// shipped by mistake (`skills\*.json`) when `<root>\apps` does not exist.
pub fn apps_dir(root: &Path) -> PathBuf {
    let a = root.join("apps");
    if !a.is_dir() && has_json(root) {
        root.to_path_buf()
    } else {
        a
    }
}

pub fn load_app(root: &Path, app: &str) -> Result<AppSkill, String> {
    if !safe_name(app) {
        return Err("app must be [A-Za-z0-9_-]{1,64}".into());
    }
    let p = apps_dir(root).join(format!("{app}.json"));
    let t = std::fs::read_to_string(&p).map_err(|e| format!("app skill {app}: {e}"))?;
    AppSkill::parse(&t).map_err(|e| format!("{}: {e}", p.display()))
}

pub fn list_apps(root: &Path) -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(apps_dir(root)) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json") {
                if let Some(n) = p.file_stem().and_then(|s| s.to_str()) {
                    v.push(n.to_string());
                }
            }
        }
    }
    v.sort();
    v
}

// ------------------------------------------------------------------ daemon client (explore / learn)

pub struct Client {
    pipe: String,
}

impl Client {
    pub fn new(pipe: &str) -> Client {
        let pipe = if pipe.starts_with(r"\\.\pipe\") {
            pipe.to_string()
        } else {
            format!(r"\\.\pipe\{pipe}")
        };
        Client { pipe }
    }
    pub fn call(&self, req: &Value) -> Result<Value, String> {
        let mut f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.pipe)
            .map_err(|e| format!("daemon not reachable at {}: {e}", self.pipe))?;
        writeln!(f, "{req}").map_err(|e| e.to_string())?;
        f.flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        BufReader::new(f)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        serde_json::from_str(line.trim()).map_err(|e| format!("bad daemon reply: {e}"))
    }
    pub fn windows(&self) -> Result<Vec<Value>, String> {
        let r = self.call(&json!({"cmd":"windows"}))?;
        Ok(r["data"]["windows"].as_array().cloned().unwrap_or_default())
    }
    /// Run a rendered program body against a window id.
    pub fn run(&self, window: &str, session: &str, body: &Value) -> Result<Value, String> {
        let mut o = body.as_object().cloned().unwrap_or_default();
        o.insert("cmd".into(), json!("run"));
        o.insert("session".into(), json!(session));
        o.insert("target_window".into(), json!(window));
        self.call(&Value::Object(o))
    }
}

/// Window id ("w<hwnd>") of the visible top-level window whose title contains `needle` (case-insensitive).
pub fn find_window(c: &Client, needle: &str) -> Result<Value, String> {
    let n = needle.to_lowercase();
    let ws: Vec<Value> = c
        .windows()?
        .into_iter()
        .filter(|w| {
            w["title"]
                .as_str()
                .is_some_and(|t| t.to_lowercase().contains(&n))
                && w["visible"].as_bool().unwrap_or(true)
        })
        .collect();
    match ws.len() {
        1 => Ok(ws[0].clone()),
        0 => Err(format!(
            "no window with title containing {needle:?} (is it running and allowed?)"
        )),
        k => Err(format!("{k} windows match {needle:?}; use a longer title")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill() -> AppSkill {
        AppSkill::parse(
            r#"{"schema":1,"app":"demo","version":1,"window":{"title_contains":"Demo"},
            "actions":{
              "set_name":{"intent":"set the name","params":{
                 "text":{"type":"string","required":true},
                 "n":{"type":"int","min":1,"max":9,"default":2},
                 "mode":{"type":"enum","enum":["a","b"],"default":"a"},
                 "path":{"type":"path"}},
               "preconditions":[{"target":{"name":"Name"},"predicate":{"enabled":true}}],
               "steps":[{"op":"set_value","target":{"name":"Name"},"value":"{{text}}-{{n}}"},
                        {"op":"select_text","target":{"role":"Edit"},"value":"x","nth":"{{n}}"}],
               "verify":[{"op":"assert","target":{"name":"Name"},"predicate":{"value_equals":"{{text}}-{{n}}"}}]}}}"#,
        )
        .unwrap()
    }

    #[test]
    fn renders_typed_and_inline_placeholders() {
        let p = skill().render("set_name", &json!({"text":"hi"})).unwrap();
        let st = p["steps"].as_array().unwrap();
        assert_eq!(st.len(), 4);
        assert_eq!(st[0]["id"], "pre1");
        assert_eq!(st[1]["value"], "hi-2");
        assert_eq!(
            st[2]["nth"], 2,
            "whole-string int placeholder keeps its type"
        );
        assert_eq!(st[3]["predicate"]["value_equals"], "hi-2");
        assert_eq!(p["delivery"], "background");
    }

    #[test]
    fn rejects_bad_params() {
        let s = skill();
        assert!(s
            .render("set_name", &json!({}))
            .unwrap_err()
            .contains("missing"));
        assert!(s
            .render("set_name", &json!({"text":"a","zzz":1}))
            .unwrap_err()
            .contains("unknown param"));
        assert!(s
            .render("set_name", &json!({"text":"a","n":10}))
            .unwrap_err()
            .contains("out of range"));
        assert!(s
            .render("set_name", &json!({"text":"a","mode":"c"}))
            .unwrap_err()
            .contains("one of"));
        assert!(s
            .render("set_name", &json!({"text":"a\u{1}"}))
            .unwrap_err()
            .contains("control"));
        // multi-line text (CRLF, as Windows edits store it) is a normal text param (12.12 set C regression)
        assert!(s
            .render("set_name", &json!({"text":"Coffee beans\r\nOat milk\tx"}))
            .is_ok());
        assert!(s
            .render("nope", &json!({}))
            .unwrap_err()
            .contains("unknown action"));
        for p in ["rel/x.txt", "C:/a/../b.txt", "C:/a/b*.txt"] {
            assert!(
                s.render("set_name", &json!({"text":"a","path":p})).is_err(),
                "{p}"
            );
        }
        assert!(s
            .render("set_name", &json!({"text":"a","path":"C:/a/b.txt"}))
            .is_ok());
    }

    #[test]
    fn path_transforms() {
        let v = BTreeMap::from([("p".to_string(), json!("C:/d/e/f.txt"))]);
        let mut x = json!(["{{p|dir}}", "{{p|base}}", "{{p|win}}"]);
        subst(&mut x, &v, &Tables::new()).unwrap();
        assert_eq!(x, json!(["C:/d/e", "f.txt", "C:\\d\\e\\f.txt"]));
    }

    #[test]
    fn unset_optional_placeholder_field_is_dropped() {
        let mut v = json!({"a":"{{x}}","b":"k {{y}}","c":{"d":"{{z}}"}});
        let vals: BTreeMap<String, Value> = [("y".to_string(), json!("1"))].into();
        subst(&mut v, &vals, &Tables::new()).unwrap();
        assert_eq!(v, json!({"b":"k 1","c":{}}));
    }

    #[test]
    fn invalid_program_is_refused_at_render() {
        let mut s = skill();
        s.actions.get_mut("set_name").unwrap().steps =
            vec![json!({"op":"set_value","target":{"name":"x"}})];
        assert!(s
            .render("set_name", &json!({"text":"a"}))
            .unwrap_err()
            .contains("program invalid"));
    }

    #[test]
    fn each_char_expands_to_flat_steps_and_refuses_unknown_chars() {
        let sk = AppSkill::parse(r#"{"schema":1,"app":"c","version":1,"window":{"title_contains":"C"},"actions":{"k":{"intent":"i",
          "params":{"e":{"type":"string","required":true,"max_len":9,"sample":"1+2"}},
          "tables":{"t":{"1":"131","2":"132","+":"93"}},
          "steps":[{"id":"k","each_char":{"param":"e","table":"t"},"step":{"op":"invoke","deferred":true,"target":{"role":"Button","automation_id":"{key}"}}}]}}}"#).unwrap();
        let p = sk.render("k", &json!({"e": "1+2"})).unwrap();
        let st = p["steps"].as_array().unwrap();
        assert_eq!(st.len(), 3);
        assert_eq!(st[1]["target"]["automation_id"], "93");
        assert_eq!(st[2]["id"], "k_3");
        assert!(sk
            .render("k", &json!({"e": "1x"}))
            .unwrap_err()
            .contains("not allowed"));
    }

    #[test]
    fn every_shipped_skill_renders_with_its_sample_params() {
        let root = skills_root(
            &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/release"),
        );
        let apps = list_apps(&root);
        assert!(
            apps.len() >= 4,
            "expected the shipped app skills in {}",
            root.display()
        );
        for a in apps {
            let sk = load_app(&root, &a).unwrap();
            assert_eq!(sk.check_all(), Vec::<String>::new(), "{a}");
        }
    }

    #[test]
    fn flat_layout_is_tolerated() {
        let tmp = std::env::temp_dir().join(format!("cua_flat_skills_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../skills/apps/notepad.json");
        std::fs::copy(&src, tmp.join("notepad.json")).unwrap();
        assert_eq!(list_apps(&tmp), vec!["notepad".to_string()]);
        assert!(load_app(&tmp, "notepad").is_ok());
        // proper layout wins when both exist
        std::fs::create_dir_all(tmp.join("apps")).unwrap();
        assert!(list_apps(&tmp).is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
