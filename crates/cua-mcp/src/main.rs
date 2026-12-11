//! MCP stdio front end (JSON-RPC 2.0, newline-delimited) bridging to the cua-daemon named pipe.
//! Protocol layer = rmcp 3.12.1 (official modelcontextprotocol/rust-sdk, Apache-2.0, pinned `=`; see reports/DEPS.md).
//! 9 compact tools (spec 7), replies capped at 8 KiB.
//! Security: policy allow/revoke and daemon shutdown are NOT exposed to the model; the user does that via `cua`.

use cua_protocol::Request;
use rmcp::{
    model::*, service::RequestContext, ErrorData as McpError, RoleServer, ServerHandler, ServiceExt,
};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_REPLY: usize = 8 * 1024;
const PIPE: &str = r"\\.\pipe\cua-runtime-v2";

fn pipe_name() -> String {
    std::env::var("CUA_PIPE")
        .map(|p| {
            if p.starts_with(r"\\.\pipe\") {
                p
            } else {
                format!(r"\\.\pipe\{p}")
            }
        })
        .unwrap_or(PIPE.into())
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_default()
}

fn open_pipe(p: &str) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().read(true).write(true).open(p)
}

/// Connect, starting a detached daemon next to this binary when the pipe does not exist yet.
fn connect() -> Result<std::fs::File, String> {
    let p = pipe_name();
    if let Ok(f) = open_pipe(&p) {
        return Ok(f);
    }
    let d = exe_dir().join("cua-daemon.exe");
    if d.exists() && std::env::var_os("CUA_NO_AUTOSTART").is_none() {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new(d)
            .args(["--pipe", &p])
            .creation_flags(0x0000_0008 | 0x0800_0000) // DETACHED_PROCESS | CREATE_NO_WINDOW
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    let t = Instant::now();
    loop {
        match open_pipe(&p) {
            Ok(f) => return Ok(f),
            Err(e) if t.elapsed() > Duration::from_secs(5) => {
                return Err(format!("daemon not reachable at {p}: {e}"))
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn daemon(req: &Request) -> Result<Value, String> {
    let mut f = connect()?;
    writeln!(f, "{}", serde_json::to_string(req).unwrap()).map_err(|e| e.to_string())?;
    f.flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(f)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    serde_json::from_str(line.trim()).map_err(|e| format!("bad daemon reply: {e}"))
}

fn skills_dir() -> PathBuf {
    std::env::var("CUA_SKILLS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| exe_dir().join("skills"))
}

fn safe_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn tool_defs() -> Value {
    let obj = |props: Value, req: Vec<&str>| json!({"type":"object","properties":props,"required":req,"additionalProperties":true});
    json!([
      {"name":"cua_doctor","description":"Capabilities, backend health, security boundaries. Call first.","inputSchema":obj(json!({}),vec![])},
      {"name":"cua_windows","description":"List top-level windows (handle w<hwnd>, title, pid, allowed?). Only windows of allowed processes can be acted on.","inputSchema":obj(json!({}),vec![])},
      {"name":"cua_observe","description":"Compact UI snapshot of one window: actionable nodes with role/name/automation_id/value and a generation. Prefer this to screenshots.","inputSchema":obj(json!({"session":{"type":"string"},"window":{"type":"string"},"window_title":{"type":"string"},"max_nodes":{"type":"integer"}}),vec![])},
      {"name":"cua_resolve","description":"Resolve a selector to candidates without acting (ambiguity check).","inputSchema":obj(json!({"session":{"type":"string"},"window":{"type":"string"},"window_title":{"type":"string"},"selector":{"type":"object"}}),vec!["selector"])},
      {"name":"cua_run","description":"Do the whole task in ONE call: steps run in order, each is verified by an independent re-read, a failing step stops the rest. Address the window with window_title (substring of its title) or target_window (id). session/version/delivery are optional (delivery defaults to background = never steals focus). Step = {op, target:{name,role?,automation_id?}, value?, item?, state?}. ops: set_value (value=string; text box, slider number), ensure_toggle (state=true|false; checkbox), select (combo box/list: target=the container, item=text of the option; tab, ribbon tab, gallery item: target={role:TabItem|ListItem,name:<its visible name>} and NO item), invoke (button), type, shortcut, click, expand, collapse, assert/wait_for (predicate). Example: {window_title:\"My App\",steps:[{op:\"set_value\",target:{name:\"Name\"},value:\"abc\"},{op:\"ensure_toggle\",target:{name:\"Agree\"},state:true},{op:\"select\",target:{name:\"Color\"},item:\"Red\"},{op:\"invoke\",target:{name:\"OK\"}}]}. Target by the visible name you were given; call cua_observe only if a name is ambiguous. Statuses: verified_success (trust it: do not re-read or repeat), blocked (needs_foreground: report it, do not retry), ambiguous/stale (observe, then retry once), unknown (effect applied but NOT proven: never repeat it; later non-committing steps (set_value/toggle/select/expand/assert) still run, but the program STOPS before any invoke/click/shortcut/Enter step with reason stopped_before_commit_after_unknown: verify the unknown step with cua_verify, then re-send the remaining committing steps), failed/partial (read reason; unresolved_steps lists steps NOT run: send only those). When the UI shows a visible result of a select/invoke, add expect:{exists:{name:\"text shown\"}} to prove it.","inputSchema":obj(json!({"version":{"type":"integer"},"session":{"type":"string"},"target_window":{"type":"string"},"window_title":{"type":"string"},"steps":{"type":"array"},"deadline_ms":{"type":"integer"},"delivery":{"type":"string","enum":["foreground","background"],"description":"background: never steal focus, never use the real mouse/keyboard; ops that need the foreground return blocked needs_foreground"}}),vec!["steps"])},
      {"name":"cua_verify","description":"Read-only predicate check on a selector (value_equals, toggled_on, selected, exists, absent, ...).","inputSchema":obj(json!({"session":{"type":"string"},"window":{"type":"string"},"window_title":{"type":"string"},"selector":{"type":"object"},"predicate":{"type":"object"}}),vec!["selector","predicate"])},
      {"name":"cua_status","description":"Daemon status: sessions, leases, last results.","inputSchema":obj(json!({}),vec![])},
      {"name":"cua_stop","description":"Cancel a session (or everything) and release its lease.","inputSchema":obj(json!({"session":{"type":"string"}}),vec![])},
      {"name":"cua_skill","description":"Validated reusable workflows. action=list|show|save|run; run executes the saved program in ONE call (pass window_title or target_window) and returns the verified result: no extra verification calls are needed. save stores a program under name.","inputSchema":obj(json!({"action":{"type":"string","enum":["list","show","save","run"]},"name":{"type":"string"},"program":{"type":"object"},"session":{"type":"string"},"target_window":{"type":"string"},"window_title":{"type":"string"}}),vec!["action"])}
    ])
}

fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

fn with_cmd(cmd: &str, mut a: Value) -> Value {
    if let Some(o) = a.as_object_mut() {
        o.insert("cmd".into(), json!(cmd));
    }
    a
}

/// Lenient front-end normalisation (never changes the meaning of a step, only fixes spelling the model keeps
/// getting wrong): op aliases, boolean/number `value` -> string, "on"/"off" `state`, `select` with `value` -> `item`,
/// auto step ids, default session, default delivery=background (the safe mode).
fn normalize_program(a: &mut Value) {
    let Some(o) = a.as_object_mut() else { return };
    o.entry("session").or_insert(json!("s"));
    o.entry("version").or_insert(json!(1));
    o.entry("delivery").or_insert(json!("background"));
    // an applied-but-unproven step must not hide the independent steps after it (status stays unknown/partial, never success)
    o.entry("on_failure")
        .or_insert(json!("continue_on_unknown"));
    let Some(steps) = o.get_mut("steps").and_then(|s| s.as_array_mut()) else {
        return;
    };
    for (i, st) in steps.iter_mut().enumerate() {
        let Some(so) = st.as_object_mut() else {
            continue;
        };
        so.entry("id").or_insert(json!(format!("s{}", i + 1)));
        let op = so
            .get("op")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let (real, default_state) = match op.as_str() {
            "toggle" | "check" | "tick" | "set_toggle" => ("ensure_toggle", Some(true)),
            "uncheck" | "untick" => ("ensure_toggle", Some(false)),
            "set" | "setvalue" | "set_text" | "fill" => ("set_value", None),
            "choose" | "pick" | "select_item" => ("select", None),
            "press" | "push" => ("invoke", None),
            _ => ("", None),
        };
        if !real.is_empty() {
            so.insert("op".into(), json!(real));
            if let Some(d) = default_state {
                so.entry("state").or_insert(json!(d));
            }
        }
        if let Some(v) = so.get("value").cloned() {
            if v.is_boolean() || v.is_number() {
                so.insert("value".into(), json!(v.to_string()));
            }
        }
        if let Some(Value::String(t)) = so.get("state").cloned() {
            let on = matches!(
                t.to_ascii_lowercase().as_str(),
                "on" | "true" | "checked" | "yes" | "1"
            );
            let off = matches!(
                t.to_ascii_lowercase().as_str(),
                "off" | "false" | "unchecked" | "no" | "0"
            );
            if on || off {
                so.insert("state".into(), json!(on));
            }
        }
        // select: the item to choose is `item`; models often send it as `value`
        if so.get("op").and_then(|v| v.as_str()) == Some("select")
            && !so.contains_key("item")
            && so.get("value").is_some_and(|v| v.is_string())
        {
            if let Some(v) = so.remove("value") {
                so.insert("item".into(), v);
            }
        }
    }
}

/// `window_title` (case-insensitive substring) -> window id, so one call can address a window by the title the
/// user named. Exactly one match is required; otherwise the candidates are listed (never a guess).
fn resolve_title(a: &mut Value, key: &str) -> Result<(), String> {
    let Some(t) = a
        .as_object_mut()
        .and_then(|o| o.remove("window_title"))
        .and_then(|v| v.as_str().map(String::from))
    else {
        return Ok(());
    };
    let w = daemon(&Request::Windows)?;
    let list = w["data"]["windows"].as_array().cloned().unwrap_or_default();
    let tl = t.to_lowercase();
    let hits: Vec<&Value> = list
        .iter()
        .filter(|x| {
            x["title"]
                .as_str()
                .is_some_and(|s| s.to_lowercase().contains(&tl))
        })
        .collect();
    match hits.len() {
        1 => {
            a[key] = hits[0]["id"].clone();
            Ok(())
        }
        0 => Err(format!("no window title contains {t:?}; call cua_windows")),
        n => Err(format!(
            "{n} windows match {t:?}: {}",
            hits.iter()
                .map(|h| format!("{} {:?}", h["id"], h["title"]))
                .collect::<Vec<_>>()
                .join("; ")
        )),
    }
}

fn shrink(mut v: Value) -> Value {
    if std::env::var_os("CUA_FULL_RESULTS").is_none() {
        compact_run(&mut v);
    }
    v
}

/// Compact run result for the model: statuses, reasons and the evidence it needs; drops timings, runtime ids,
/// class names, rects, generations (the full record stays in the daemon audit log).
fn compact_run(v: &mut Value) {
    if v.get("kind").and_then(|k| k.as_str()) != Some("run") {
        return;
    }
    if let Some(o) = v.as_object_mut() {
        o.remove("total_us");
        if o.get("unresolved_steps")
            .is_some_and(|u| u.as_array().is_some_and(|a| a.is_empty()))
        {
            o.remove("unresolved_steps");
        }
    }
    let mut all_ok = v["status"] == "verified_success" || v["status"] == "noop_verified";
    if let Some(steps) = v.get_mut("steps").and_then(|s| s.as_array_mut()) {
        for st in steps.iter_mut() {
            let keep = ["id", "status", "reason", "evidence", "side_effect_state"];
            let mut n = serde_json::Map::new();
            for k in keep {
                if let Some(x) = st.get(k) {
                    let skip = x.is_null()
                        || x.as_str().is_some_and(|s| s.is_empty())
                        || (k == "side_effect_state"
                            && x == "applied"
                            && st["status"] == "verified_success");
                    if !skip {
                        n.insert(k.into(), x.clone());
                    }
                }
            }
            if let Some(t) = st.get("actual_target") {
                n.insert(
                    "target".into(),
                    json!({"name": t["name"], "role": t["role"], "id": t["automation_id"]}),
                );
            }
            *st = Value::Object(n);
        }
    }
    if all_ok {
        v["note"] = json!("every step independently verified; do not re-read or repeat");
    } else if v["status"] == "unknown" || v["status"] == "partial" {
        all_ok = false;
        let un: Vec<String> = v
            .get("unresolved_steps")
            .and_then(|u| u.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let why = v["reason"].as_str().unwrap_or("").to_string();
        v["note"] = if why == "stopped_before_commit_after_unknown" {
            json!(format!(
                "an earlier step is applied but NOT proven, so committing steps {} were NOT run: verify that step with cua_verify, then send ONLY those steps. Never resend the unproven step",
                un.join(",")
            ))
        } else if un.is_empty() {
            json!("unknown = effect applied but NOT proven (the other steps still ran): do NOT repeat it; confirm with cua_verify or report it as unconfirmed")
        } else {
            json!(format!(
                "program STOPPED ({why}). Steps {} were NOT run: send ONLY those next, in one cua_run. An unproven step is never resent",
                un.join(",")
            ))
        };
    }
    let _ = all_ok;
}

fn call_tool(name: &str, args: Value) -> Result<Value, String> {
    let args = if args.is_null() { json!({}) } else { args };
    let req: Request = match name {
        "cua_doctor" => Request::Doctor,
        "cua_windows" => Request::Windows,
        "cua_status" => Request::Status,
        "cua_stop" => parse(with_cmd("stop", args))?,
        "cua_observe" | "cua_resolve" | "cua_verify" => {
            let mut a = args;
            resolve_title(&mut a, "window")?;
            a.as_object_mut()
                .map(|o| o.entry("session").or_insert(json!("s")));
            let cmd = &name["cua_".len()..];
            parse(with_cmd(cmd, a))?
        }
        "cua_run" => {
            let mut a = args;
            resolve_title(&mut a, "target_window")?;
            normalize_program(&mut a);
            parse(with_cmd("run", a))?
        }
        "cua_skill" => return skill(args),
        other => return Err(format!("unknown tool {other}")),
    };
    daemon(&req).map(shrink)
}

fn skill(a: Value) -> Result<Value, String> {
    let dir = skills_dir();
    let action = a["action"].as_str().unwrap_or("");
    let name = a["name"].as_str().unwrap_or("");
    match action {
        "list" => {
            let mut v = Vec::new();
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for e in rd.flatten() {
                    if let Some(n) = e.path().file_stem().and_then(|s| s.to_str()) {
                        if e.path().extension().is_some_and(|x| x == "json") {
                            v.push(n.to_string());
                        }
                    }
                }
            }
            v.sort();
            Ok(json!({"skills": v}))
        }
        "show" | "run" | "save" => {
            if !safe_name(name) {
                return Err("name must be [A-Za-z0-9_-]{1,64}".into());
            }
            let path = dir.join(format!("{name}.json"));
            match action {
                "show" => Ok(serde_json::from_str(
                    &std::fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))?,
                )
                .map_err(|e| e.to_string())?),
                "save" => {
                    // validated before storing: must parse as a Run request (unknown fields rejected)
                    let _: Request = parse(with_cmd("run", a["program"].clone()))?;
                    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    std::fs::write(&path, serde_json::to_string_pretty(&a["program"]).unwrap())
                        .map_err(|e| e.to_string())?;
                    Ok(json!({"saved": name}))
                }
                _ => {
                    let mut p: Value = serde_json::from_str(
                        &std::fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))?,
                    )
                    .map_err(|e| e.to_string())?;
                    let mut a = a.clone();
                    resolve_title(&mut a, "target_window")?;
                    for k in ["session", "target_window"] {
                        if !a[k].is_null() {
                            p[k] = a[k].clone();
                        }
                    }
                    let req: Request = parse(with_cmd("run", p))?;
                    daemon(&req).map(shrink)
                }
            }
        }
        _ => Err("action must be list|show|save|run".into()),
    }
}

fn compact(v: &Value) -> String {
    let s = serde_json::to_string(v).unwrap();
    if s.len() <= MAX_REPLY {
        return s;
    }
    let mut cut = MAX_REPLY;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!(
        "{}... [truncated {} of {} bytes; narrow the request: lower max_nodes or add a selector]",
        &s[..cut],
        s.len() - cut,
        s.len()
    )
}

fn tools() -> Vec<Tool> {
    tool_defs()
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            let schema = t["inputSchema"].as_object().cloned().unwrap_or_default();
            Tool::new(
                t["name"].as_str().unwrap().to_string(),
                t["description"].as_str().unwrap().to_string(),
                Arc::new(schema),
            )
        })
        .collect()
}

fn run_tool(name: &str, args: Value) -> CallToolResult {
    match call_tool(name, args) {
        Ok(v) => {
            let is_err =
                v.get("kind").and_then(|k| k.as_str()) == Some("error") || v.get("error").is_some();
            let c = vec![ContentBlock::text(compact(&v))];
            if is_err {
                CallToolResult::error(c)
            } else {
                CallToolResult::success(c)
            }
        }
        Err(e) => CallToolResult::error(vec![ContentBlock::text(format!("error: {e}"))]),
    }
}

#[derive(Clone)]
struct Cua;

impl ServerHandler for Cua {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("cua", env!("CARGO_PKG_VERSION")))
            .with_instructions("Windows UI automation, every step independently verified. Fewest calls: one cua_run with window_title and ALL steps (targets by visible name). Trust verified_success; never re-read or repeat verified steps. cua_observe/cua_windows only when a name is ambiguous or unknown. A saved skill = one cua_skill run call.")
    }

    async fn list_tools(
        &self,
        _r: Option<PaginatedRequestParams>,
        _c: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(tools()))
    }

    async fn call_tool(
        &self,
        req: CallToolRequestParams,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let name = req.name.to_string();
        if !tool_defs()
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == name.as_str())
        {
            return Err(McpError::invalid_params(
                format!("unknown tool {name}"),
                None,
            ));
        }
        let args = req.arguments.map(Value::Object).unwrap_or(Value::Null);
        let session = args
            .get("session")
            .and_then(|s| s.as_str())
            .map(String::from);
        let n2 = name.clone();
        let mut job = tokio::task::spawn_blocking(move || run_tool(&n2, args));
        tokio::select! {
            r = &mut job => Ok(r.map_err(|e| McpError::internal_error(e.to_string(), None))?.into()),
            _ = ctx.ct.cancelled() => {
                // client cancelled: stop the daemon-side session so the action does not keep running unobserved
                if let (Some(sess), true) = (session, name == "cua_run" || name == "cua_skill") {
                    let _ = tokio::task::spawn_blocking(move || -> Result<(), String> {
                        // never auto-start a daemon just to cancel
                        let mut f = open_pipe(&pipe_name()).map_err(|e| e.to_string())?;
                        writeln!(f, "{}", serde_json::to_string(&Request::Stop { session: Some(sess) }).unwrap()).map_err(|e| e.to_string())
                    }).await;
                }
                Ok(CallToolResult::error(vec![ContentBlock::text("cancelled")]).into())
            }
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args()
        .nth(1)
        .is_some_and(|a| a == "--version" || a == "-V")
    {
        println!("cua-mcp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let svc = Cua.serve(rmcp::transport::stdio()).await?;
    svc.waiting().await?;
    // a daemon call may still be blocked in a worker thread: do not let runtime teardown wait for it
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nine_tools_no_admin_ops() {
        let t = tools();
        assert_eq!(t.len(), 9);
        for n in t.iter().map(|t| t.name.to_string()) {
            assert!(
                !n.contains("allow") && !n.contains("revoke") && !n.contains("shutdown"),
                "{n}"
            );
        }
    }
    #[test]
    fn normalize_fixes_common_model_mistakes() {
        let mut a = json!({"window_title":"x","steps":[
            {"op":"toggle","target":{"name":"A"}},
            {"op":"uncheck","target":{"name":"B"}},
            {"op":"select","target":{"name":"C"},"value":"Red"},
            {"op":"set_value","target":{"name":"D"},"value":true},
            {"op":"ensure_toggle","target":{"name":"E"},"state":"on"}]});
        normalize_program(&mut a);
        let s = &a["steps"];
        assert_eq!(s[0]["op"], "ensure_toggle");
        assert_eq!(s[0]["state"], true);
        assert_eq!(s[1]["state"], false);
        assert_eq!(s[2]["item"], "Red");
        assert!(s[2].get("value").is_none());
        assert_eq!(s[3]["value"], "true");
        assert_eq!(s[4]["state"], true);
        assert_eq!(s[0]["id"], "s1");
        assert_eq!(a["delivery"], "background");
        assert_eq!(a["session"], "s");
        // parses as a real program once the title is resolved
        a.as_object_mut().unwrap().remove("window_title");
        a["target_window"] = json!("w1");
        let r: Request = parse(with_cmd("run", a)).unwrap();
        assert!(matches!(r, Request::Run(_)));
    }
    #[test]
    fn compact_run_keeps_statuses_drops_noise() {
        let mut v = json!({"kind":"run","status":"unknown","total_us":5,"unresolved_steps":[],"steps":[
          {"id":"s1","status":"unknown","reason":"no_postcondition_to_verify","evidence":"","side_effect_state":"applied",
           "timings":{"a":1},"actual_target":{"name":"OK","role":"Button","automation_id":"b","rect":[1,2,3,4]}}]});
        compact_run(&mut v);
        assert!(v["steps"][0].get("timings").is_none());
        assert_eq!(v["steps"][0]["reason"], "no_postcondition_to_verify");
        assert_eq!(v["steps"][0]["target"]["name"], "OK");
        assert!(v["note"].as_str().unwrap().contains("NOT proven"));
    }
    #[test]
    fn reply_cap_8k() {
        let big = json!({"x": "a".repeat(20000)});
        let c = compact(&big);
        assert!(c.len() < MAX_REPLY + 200 && c.contains("truncated"));
    }
}
