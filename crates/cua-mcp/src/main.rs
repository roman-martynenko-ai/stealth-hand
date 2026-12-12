//! MCP stdio front end (JSON-RPC 2.0, newline-delimited) bridging to the cua-daemon named pipe.
//! Protocol layer = rmcp 3.12.1 (official modelcontextprotocol/rust-sdk, Apache-2.0, pinned `=`; see reports/DEPS.md).
//! 10 compact tools (spec 7), text replies capped at 8 KiB; `cua_view` and per-step proof return MCP image blocks.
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
    cua_skills::skills_root(&exe_dir())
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
      {"name":"cua_observe","description":"ORIENTATION IN ONE CALL (use as the first call on a window; window_title is enough). Returns: window identity, ranked actionable controls as short lines (Role \"name\" #automation_id =value on/off disabled), the focused element, open dialogs WITH their controls, other windows of the app, and (first call per window) the app's skills as name(params*) intent: no separate skills/windows call needed. Then do the job with ONE cua_skill run or ONE cua_run program with expect on its steps. find:[\"Save\",\"Name\"] answers several lookups in one call (matches per query). raw:true = the full node list (role/name/automation_id/value/rect, generation) for ambiguity or geometry. Prefer this to screenshots.","inputSchema":obj(json!({"session":{"type":"string"},"window":{"type":"string"},"window_title":{"type":"string"},"max_nodes":{"type":"integer"},"find":{"type":"array","items":{"type":"string"},"description":"several lookups in one call: controls whose name/id/value contains each string"},"raw":{"type":"boolean","description":"full node list instead of the orientation bundle"},"skills":{"type":"boolean","description":"list the app skills again"}}),vec![])},
      {"name":"cua_resolve","description":"Resolve a selector to candidates without acting (ambiguity check). BATCH: selectors:[{name:\"A\"},{role:\"Edit\"},...] (up to 12) answers all in ONE call (state, count, matching controls with value/state per query): use it to read several values or find several targets instead of one call each.","inputSchema":obj(json!({"session":{"type":"string"},"window":{"type":"string"},"window_title":{"type":"string"},"selector":{"type":"object"},"selectors":{"type":"array","items":{"type":"object"},"description":"batch of selectors, up to 12"}}),vec![])},
      {"name":"cua_view","description":"SEE one window like a human: returns a PNG image of that single window (captured in the background via WGC: works when it is covered by other windows, does NOT activate or move it, never captures the rest of the desktop) plus text metadata (window rect, scale, generation, backend). With marks:true (default) actionable UI Automation nodes of the same snapshot are boxed and numbered in the image and listed in a legend `N -> role \"name\" (automation_id)`; then act with cua_run steps whose target is {\"mark\":N,\"generation\":\"<generation from this call>\"}: the daemon resolves it to the exact node of that view or answers stale_generation (call cua_view again), never a guess. Prefer marks over pixel coordinates. Use it when the layout is unclear, for text formatting, canvases and custom-drawn UI, or when a result is unknown/unverified and you need to look; for plain forms cua_observe/cua_run by name is cheaper. Optional region {x,y,w,h} (window-relative image px) returns a crop at native scale (tiny crops are upscaled x2) for a closer look; the full view is capped at ~1400 px on its long side. Token cost of an image is about width*height/750. A minimized, cloaked, black or protected window returns the error capture_unavailable (no fake image). The image shows what the window looks like; it is evidence for you, not a verification: keep reporting honestly. The reply may carry `changes` (windows that opened/closed since the last run/view, focused element).","inputSchema":obj(json!({"session":{"type":"string"},"window":{"type":"string"},"window_title":{"type":"string"},"marks":{"type":"boolean","description":"number the actionable nodes (default true)"},"region":{"type":"object","description":"window-relative crop {x,y,w,h} in image px"}}),vec![])},
      {"name":"cua_run","description":"Do the whole task in ONE call (orient once with cua_observe, then ONE program with expect:{..} on every step whose result you must be sure of; no separate cua_verify). Steps run in order, each is verified by an independent re-read, a failing step stops the rest. Address the window with window_title (substring of its title) or target_window (id). session/version/delivery are optional (delivery defaults to background = never steals focus). Step = {op, target:{name,role?,automation_id?}, value?, item?, state?}. ops: set_value (value=string; text box, slider number), ensure_toggle (state=true|false; checkbox), select (combo box/list: target=the container, item=text of the option; tab, ribbon tab, gallery item: target={role:TabItem|ListItem,name:<its visible name>} and NO item), invoke (button), type, shortcut, click, expand, collapse, assert/wait_for (predicate). Example: {window_title:\"My App\",steps:[{op:\"set_value\",target:{name:\"Name\"},value:\"abc\"},{op:\"ensure_toggle\",target:{name:\"Agree\"},state:true},{op:\"select\",target:{name:\"Color\"},item:\"Red\"},{op:\"invoke\",target:{name:\"OK\"}}]}. Target by the visible name you were given; call cua_observe only if a name is ambiguous. Statuses: verified_success (trust it: do not re-read or repeat), blocked (needs_foreground: the step cannot be done in the background; re-send the steps that were not done with delivery:\"foreground\" (allowed; the result is marked used_foreground:true and the user is told); foreground_not_allowed: the owner turned foreground off, report it, do not retry), ambiguous/stale (observe, then retry once), unknown (effect applied but NOT proven: never repeat it; later non-committing steps (set_value/toggle/select/expand/assert) still run, but the program STOPS before any invoke/click/shortcut/Enter step with reason stopped_before_commit_after_unknown: verify the unknown step with cua_verify, then re-send the remaining committing steps), failed/partial (read reason; unresolved_steps lists steps NOT run: send only those). When the UI shows a visible result of a select/invoke, add expect:{exists:{name:\"text shown\"}} to prove it. A step target may also be {\"mark\":N,\"generation\":\"<gen from cua_view>\"} (set-of-marks; stale_generation = view again). Visual proof: with proof:\"auto\" (default) every state-changing step that changed the window gets ONE cropped image of the changed region (max 3 images per call) or the note \"no visible change\"; it is evidence for you to look at, NOT a verifier: statuses (verified_success/unknown/...) are decided exactly as without it and an unknown step stays unknown. proof:\"off\" disables it. ONE-CALL SCENARIOS (prefer one cua_run over many small calls): wait_for waits (up to deadline_ms, default per step) for a predicate: {exists|absent:{name..}} (needs target), {value_equals|value_contains:\"..\"} (needs target), {window_exists|window_absent:{title?,title_equals?,class_name?,owned?,pid?}} (a window or dialog of the app appeared/closed), {file_exists:\"C:/path\"} (exists with size>0). {op:\"if\",predicate:{...},flow:{then:[steps],else:[steps]}} branches on a fresh read (use window_exists to branch on a dialog). A step may carry window:{title:\"Save As\"} (title substring, or title_equals/class_name/owned:true) to act inside a window/dialog that appeared during the run; it must resolve to exactly one window of the allowed process (window_not_found/ambiguous_window otherwise). Program field on_dialog:[{title:\"Confirm Save As\",text:\"already exists\",button:\"Yes\"}] presses that exact button only when a dialog matching BOTH title and visible text appears; other dialogs are never touched and are listed in changes. Handled dialogs appear as steps dlg:N (backend on_dialog). POST-STATE: every result ends with `post` {controls:[short lines of the window's actionable controls after the run], dialogs:[{id,title,controls}] for dialogs/windows that are open}: plan the next program from it without cua_observe. It is evidence only: it never turns an unverified step into a success. Result also says `verified:\"n/m\"` and `unverified:[ids]`; a step with verified:false is NOT proven. post:\"off\" disables it. CHANGES: every result carries `changes` (<=600 chars) computed by the daemon: windows_opened/windows_closed (title, class, pid, owner_pid), foreground {to, cause: runtime|app_activated|other}, focused element, values {name,before,after} of controls you touched: read it instead of calling cua_observe/cua_windows again. If the app activated its own window during a background step, that step shows foreground:true, fg_cause:\"app_activated\" (declared, never hidden). TEXT OPS (any rich edit / TextPattern control: WordPad, Notepad, WinForms RichTextBox/TextBox, WPF RichTextBox/TextBox; background, no focus change): {op:\"select_text\",target:{role:Document|Edit..},value:\"exact text\",nth?:2} selects the nth (default 1) case-sensitive occurrence and is verified by reading the selection back (UIA TextPattern; rich-edit messages EM_FINDTEXTEXW/EM_EXSETSEL when the control has no TextPattern). Predicates on a text target (use as expect/assert/wait_for): {selection:{text:\"..\",nth?}} (selection is exactly that occurrence), {format:{text?:\"..\",nth?,bold?,italic?,underline?,strikethrough?,font_name?,font_size?(pt),color?:\"RRGGBB\"}} (attributes of the selection, or of that text occurrence when text is given; mixed or unreadable attributes never match). Typical: select_text then {op:\"set_format\",target,format:{bold?,italic?,underline?,strikethrough?,font_name?,font_size?,color?:\"RRGGBB\"}} (background, rich edits: WordPad, WinForms RichTextBox; verified by read-back; WPF/plain Edit -> blocked needs_foreground, then ctrl+b via shortcut in foreground) and assert format. Selector names accept alternatives \"Save|Сохранить\". Step flag deferred:true = unproven now, a later verified assert/wait_for proves it. shortcut keys: one chord (ctrl+shift+end) or a space-separated sequence in ONE step (\"Right Right shift+End\"), F1..F24, PageUp/PageDown/Insert supported; background delivery posts only unmodified keys (a sequence containing a modified chord returns blocked needs_foreground before anything is sent).","inputSchema":obj(json!({"on_dialog":{"type":"array","description":"[{title,text?,button}] explicit dialog handlers"},"version":{"type":"integer"},"session":{"type":"string"},"target_window":{"type":"string"},"window_title":{"type":"string"},"steps":{"type":"array"},"deadline_ms":{"type":"integer"},"post":{"type":"string","enum":["auto","off"],"description":"compact post-state of the window and its dialogs (default auto)"},"proof":{"type":"string","enum":["auto","off"],"description":"per-step changed-region image evidence (default auto)"},"delivery":{"type":"string","enum":["foreground","background"],"description":"background: never steal focus, never use the real mouse/keyboard; ops that need the foreground return blocked needs_foreground; foreground: focuses the window and may use the real mouse/keyboard; use it only after needs_foreground; every foreground step is marked foreground:true and the program used_foreground:true"}}),vec!["steps"])},
      {"name":"cua_verify","description":"Read-only predicate check on a selector (value_equals, toggled_on, selected, exists, absent, ...; file_written:{path,within_s?} = the file was really written to disk in the last within_s seconds (default 60): THE proof for a Save that came back unknown); checks:[{selector,predicate},..] (up to 12) in one call. Only for read-only checks: after an action put expect:{..} on the cua_run step instead (inline, same call, result says verified/unverified per step).","inputSchema":obj(json!({"session":{"type":"string"},"window":{"type":"string"},"window_title":{"type":"string"},"selector":{"type":"object"},"predicate":{"type":"object"},"checks":{"type":"array","items":{"type":"object"}}}),vec![])},
      {"name":"cua_status","description":"Daemon status: sessions, leases, last results.","inputSchema":obj(json!({}),vec![])},
      {"name":"cua_stop","description":"Cancel a session (or everything) and release its lease.","inputSchema":obj(json!({"session":{"type":"string"}}),vec![])},
      {"name":"cua_skill","description":"APP SKILLS = the fastest path: ONE call does a whole job in a known app. The app's skills (name + params) are already in the first cua_observe/cua_view of its window; use {action:\"list\", window_title:\"WordPad\"} (or app:\"wordpad\") only for details. Then {action:\"run\", app:\"wordpad\", name:\"<action>\", params:{...}} runs it as ONE verified program (preconditions, steps, dialogs, verifier included; background by default; same statuses/changes as cua_run: trust verified_success). Prefer one skill call over many cua_run steps; if the app has no skill for the job, use cua_run. Other: list (no args) = all apps; show {app, name?} = the action program; legacy flat skills: show/run/save {name, program}. Result adds skill:{app,action,steps}. Unknown/blocked/failed: read reason, do not repeat blindly. Optional: window_title/target_window (override), session.","inputSchema":obj(json!({"action":{"type":"string","enum":["list","show","save","run"]},"app":{"type":"string","description":"app skill id, e.g. wordpad, notepad, paint, calculator"},"name":{"type":"string","description":"action name of the app skill, or legacy flat skill name"},"params":{"type":"object","description":"action parameters (see list)"},"program":{"type":"object"},"session":{"type":"string"},"target_window":{"type":"string"},"window_title":{"type":"string"}}),vec!["action"])},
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
    o.entry("proof").or_insert(json!("auto"));
    // compact post-state of the window after the run (evidence only); post:"off" disables it
    o.entry("post").or_insert(json!("auto"));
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
            "verify" => ("assert", None),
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
    // per-step and program-level verified / unverified (the independent re-read decides; post-state never does)
    if let Some(steps) = v.get("steps").and_then(|s| s.as_array()) {
        let total = steps.len();
        let un: Vec<String> = steps
            .iter()
            .filter(|s| s["status"] != "verified_success" && s["status"] != "noop_verified")
            .filter_map(|s| s["id"].as_str().map(String::from))
            .collect();
        if total > 0 {
            v["verified"] = json!(format!("{}/{}", total - un.len(), total));
            if !un.is_empty() {
                v["unverified"] = json!(un);
            }
        }
    }
    if let Some(steps) = v.get_mut("steps").and_then(|s| s.as_array_mut()) {
        for st in steps.iter_mut() {
            let keep = [
                "id",
                "status",
                "reason",
                "evidence",
                "side_effect_state",
                "foreground",
                "fg_cause",
                "proof",
            ];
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
            if st["status"] != "verified_success" && st["status"] != "noop_verified" {
                n.insert("verified".into(), json!(false));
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
            json!("unknown = effect applied but NOT proven (the other steps still ran): do NOT repeat it. Prove it with cua_verify (a Save: predicate {file_written:{path:\"<full file path>\"}}) or tell the user it is NOT confirmed: never report an unproven step as done")
        } else {
            json!(format!(
                "program STOPPED ({why}). Steps {} were NOT run: send ONLY those next, in one cua_run. An unproven step is never resent",
                un.join(",")
            ))
        };
    }
    let _ = all_ok;
}

/// Move base64 PNGs out of a daemon reply into `images` (they become MCP image blocks, never text) and leave a
/// compact textual trace: view -> `image: "attached"`, step proof -> `{image:k,region,note}` or a short string.
fn extract_images(v: &mut Value) -> Vec<String> {
    let mut images = Vec::new();
    // cua_view reply
    if let Some(d) = v.get_mut("data").and_then(|d| d.as_object_mut()) {
        if let Some(Value::String(b)) = d.remove("png_b64") {
            images.push(b);
            d.insert("image".into(), json!("attached (1st image block)"));
            let (w, h) = (
                d["image_size"][0].as_u64().unwrap_or(0),
                d["image_size"][1].as_u64().unwrap_or(0),
            );
            d.insert("tokens_est".into(), json!(w * h / 750));
            d.remove("marks"); // the legend carries role/name/id; per-mark rects stay daemon-side
        }
    }
    // cua_run / cua_skill reply
    if let Some(steps) = v.get_mut("steps").and_then(|s| s.as_array_mut()) {
        for st in steps.iter_mut() {
            let Some(p) = st.get_mut("proof") else {
                continue;
            };
            let png = p.as_object_mut().and_then(|o| o.remove("png_b64"));
            let changed = p["changed"].as_bool().unwrap_or(false);
            let note = p["note"].as_str().unwrap_or("").to_string();
            *p = if let Some(Value::String(b)) = png {
                images.push(b);
                json!({"image": images.len(), "region": p["region"], "note": note})
            } else if changed {
                json!({"region": p["region"], "note": note})
            } else {
                json!(note)
            };
        }
    }
    images
}

/// `region` as the model writes it ({x,y,w,h} or [x,y,w,h]) -> [x,y,w,h].
fn normalize_view(a: &mut Value) {
    let Some(o) = a.as_object_mut() else { return };
    o.entry("session").or_insert(json!("s"));
    if let Some(r) = o.get("region").cloned() {
        let arr = match &r {
            Value::Object(m) => ["x", "y", "w", "h"]
                .iter()
                .map(|k| m.get(*k).cloned().unwrap_or(Value::Null))
                .collect::<Vec<_>>(),
            Value::Array(v) => v.clone(),
            _ => vec![],
        };
        o.insert("region".into(), Value::Array(arr));
    }
}

const ORIENT_CAP: usize = 40;
const FIND_CAP: usize = 20;

/// Windows whose skills were already listed in this MCP session (skills are static: sent once per window).
static ORIENTED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn first_orientation(window: &str, force: bool) -> bool {
    let mut g = ORIENTED.lock().unwrap();
    if force || !g.iter().any(|w| w == window) {
        if !g.iter().any(|w| w == window) {
            g.push(window.to_string());
        }
        true
    } else {
        false
    }
}

fn clip_str(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
        t.push('\u{2026}');
        t
    }
}

/// Skills of the app whose window title matches: `name(param*,param) intent` strings (name + params, short).
fn skills_for_title(title: &str) -> Option<Value> {
    let dir = skills_dir();
    let tl = title.to_lowercase();
    for n in cua_skills::list_apps(&dir) {
        let Ok(s) = cua_skills::load_app(&dir, &n) else {
            continue;
        };
        if !s
            .window
            .title_contains
            .to_lowercase()
            .split('|')
            .any(|alt| !alt.is_empty() && tl.contains(alt))
        {
            continue;
        }
        let sm = s.summary();
        let acts: Vec<String> = sm["actions"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|x| {
                        let ps: Vec<String> = x["params"]
                            .as_array()
                            .map(|p| {
                                p.iter()
                                    .map(|q| {
                                        let nm = q["name"].as_str().unwrap_or("?");
                                        if q["required"] == true {
                                            format!("{nm}*")
                                        } else {
                                            nm.to_string()
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        format!(
                            "{}({}) {}",
                            x["action"].as_str().unwrap_or("?"),
                            ps.join(","),
                            clip_str(x["intent"].as_str().unwrap_or(""), 60)
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        return Some(
            json!({"app": s.app, "run": "cua_skill {action:\"run\", app, name, params}", "actions": acts}),
        );
    }
    None
}

/// Window identity from the daemon window list: {id,title,pid}.
fn window_ident(id: &str) -> Value {
    daemon(&Request::Windows)
        .ok()
        .and_then(|w| {
            w["data"]["windows"]
                .as_array()
                .and_then(|l| l.iter().find(|x| x["id"] == id).cloned())
        })
        .map(|x| json!({"id": x["id"], "title": x["title"], "pid": x["pid"]}))
        .unwrap_or_else(|| json!({"id": id}))
}

fn node_from(v: &Value) -> Option<cua_protocol::NodeInfo> {
    serde_json::from_value(v.clone()).ok()
}

fn focus_line(f: &Value) -> Value {
    if f.is_null() {
        return Value::Null;
    }
    let mut s = f["role"].as_str().unwrap_or("").to_string();
    if let Some(n) = f["name"].as_str().filter(|n| !n.is_empty()) {
        s.push_str(&format!(" {:?}", clip_str(n, 40)));
    }
    if let Some(n) = f["automation_id"].as_str().filter(|n| !n.is_empty()) {
        s.push_str(&format!(" #{}", clip_str(n, 30)));
    }
    json!(s)
}

/// Compact orientation reply from the raw daemon Observe(orient) data.
fn orient_reply(ident: Value, d: &Value, find: &[String], with_skills: bool) -> Value {
    let nodes: Vec<cua_protocol::NodeInfo> = d["nodes"]
        .as_array()
        .map(|a| a.iter().filter_map(node_from).collect())
        .unwrap_or_default();
    let mut out = serde_json::Map::new();
    out.insert("window".into(), ident.clone());
    out.insert("generation".into(), d["generation"].clone());
    if find.is_empty() {
        let (c, lost) = cua_protocol::rank_controls(&nodes, ORIENT_CAP);
        out.insert("controls".into(), json!(c));
        if lost || d["truncated"] == true {
            out.insert("truncated".into(), json!(true));
        }
    } else {
        // batch read: every query returns its own matches (name / automation id / value contains, case-insensitive)
        let mut res = serde_json::Map::new();
        for q in find {
            let ql = q.to_lowercase();
            let m: Vec<String> = nodes
                .iter()
                .filter(|n| {
                    n.name.to_lowercase().contains(&ql)
                        || n.automation_id.to_lowercase().contains(&ql)
                        || n.value
                            .as_deref()
                            .is_some_and(|v| v.to_lowercase().contains(&ql))
                })
                .take(FIND_CAP)
                .map(cua_protocol::ctl_line)
                .collect();
            res.insert(q.clone(), json!(m));
        }
        out.insert("found".into(), Value::Object(res));
    }
    if !d["focused"].is_null() {
        out.insert("focused".into(), focus_line(&d["focused"]));
    }
    if d["dialogs"].as_array().is_some_and(|a| !a.is_empty()) {
        out.insert("dialogs".into(), d["dialogs"].clone());
    }
    if d["windows"].as_array().is_some_and(|a| !a.is_empty()) {
        out.insert("windows".into(), d["windows"].clone());
    }
    let sk = ident["title"].as_str().and_then(skills_for_title);
    if d["adaptive"].is_object() {
        let n = sk
            .as_ref()
            .and_then(|s| s["actions"].as_array())
            .map_or(0, |a| a.len());
        out.insert("app_state".into(), app_state(&d["adaptive"], n));
    }
    if with_skills {
        if let Some(sk) = sk {
            out.insert("skills".into(), sk);
        }
    }
    Value::Object(out)
}

/// Honest app state for the model: what the runtime knows about this app. Learned data is advisory and never a
/// success claim; `skills` is the number of curated actions of a matching app skill.
fn app_state(adaptive: &Value, skills: usize) -> Value {
    let mut a = adaptive.clone();
    if a["learning"] == "off" {
        return a;
    }
    let trusted = a["trusted_recipes"].as_u64().unwrap_or(0);
    a["skills"] = json!(skills);
    if skills > 0 || trusted > 0 {
        a["line"] = json!(format!(
            "known app (skills {skills}, trusted recipes {trusted})"
        ));
    }
    a
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => vec![],
    }
}

/// cua_observe: orientation bundle by default; `raw:true` = the full node list (old behaviour).
fn observe(mut a: Value) -> Result<Value, String> {
    resolve_title(&mut a, "window")?;
    let o = a.as_object_mut().ok_or("bad arguments")?;
    o.entry("session").or_insert(json!("s"));
    let raw = o.remove("raw").and_then(|v| v.as_bool()).unwrap_or(false);
    let mut find = str_list(o.remove("find").as_ref());
    find.extend(str_list(o.remove("queries").as_ref()));
    let force_skills = o
        .remove("skills")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let window = o
        .get("window")
        .and_then(|w| w.as_str())
        .unwrap_or("")
        .to_string();
    if !raw {
        o.insert("orient".into(), json!(true));
        if !o.contains_key("max_nodes") {
            o.insert("max_nodes".into(), json!(400));
        }
    }
    let req: Request = parse(with_cmd("observe", a))?;
    let r = daemon(&req)?;
    if raw || r.get("kind").and_then(|k| k.as_str()) == Some("error") {
        return Ok(r);
    }
    let with_skills = first_orientation(&window, force_skills);
    Ok(orient_reply(
        window_ident(&window),
        &r["data"],
        &find,
        with_skills,
    ))
}

/// cua_resolve: one `selector` (raw reply) or a list in `selectors` / `queries` (one compact reply for all).
fn resolve(mut a: Value) -> Result<Value, String> {
    resolve_title(&mut a, "window")?;
    let o = a.as_object_mut().ok_or("bad arguments")?;
    o.entry("session").or_insert(json!("s"));
    let list = o
        .remove("selectors")
        .or_else(|| o.remove("queries"))
        .or_else(|| o.get("selector").filter(|s| s.is_array()).cloned());
    let Some(Value::Array(list)) = list else {
        return daemon(&parse::<Request>(with_cmd("resolve", a))?);
    };
    if list.is_empty() || list.len() > 12 {
        return Err("selectors: 1..12 selectors per call".into());
    }
    let mut results = Vec::new();
    for sel in list {
        let mut one = a.clone();
        one["selector"] = sel.clone();
        let r = daemon(&parse::<Request>(with_cmd("resolve", one))?)?;
        if r.get("kind").and_then(|k| k.as_str()) == Some("error") {
            results.push(json!({"selector": sel, "error": r["message"]}));
            continue;
        }
        let nodes: Vec<cua_protocol::NodeInfo> = r["data"]["nodes"]
            .as_array()
            .map(|n| n.iter().filter_map(node_from).collect())
            .unwrap_or_default();
        let lines: Vec<String> = nodes.iter().take(8).map(cua_protocol::ctl_line).collect();
        results.push(json!({"selector": sel, "state": r["data"]["state"], "matches": lines, "count": nodes.len()}));
    }
    Ok(json!({"kind": "ok", "data": {"results": results}}))
}

/// cua_verify: one check (selector+predicate) or `checks:[{selector,predicate}]` in one call.
fn verify(mut a: Value) -> Result<Value, String> {
    resolve_title(&mut a, "window")?;
    let o = a.as_object_mut().ok_or("bad arguments")?;
    o.entry("session").or_insert(json!("s"));
    let Some(Value::Array(checks)) = o.remove("checks") else {
        return daemon(&parse::<Request>(with_cmd("verify", a))?);
    };
    if checks.is_empty() || checks.len() > 12 {
        return Err("checks: 1..12 per call".into());
    }
    let mut results = Vec::new();
    for c in checks {
        let mut one = a.clone();
        one["selector"] = c["selector"].clone();
        one["predicate"] = c["predicate"].clone();
        let r = daemon(&parse::<Request>(with_cmd("verify", one))?)?;
        results.push(if r.get("kind").and_then(|k| k.as_str()) == Some("error") {
            json!({"error": r["message"]})
        } else {
            json!({"ok": r["data"]["ok"], "evidence": r["data"]["evidence"]})
        });
    }
    Ok(json!({"kind": "ok", "data": {"results": results}}))
}

/// cua_view: image + legend; the FIRST view of a window in this session also carries the orientation extras
/// (focused element, dialogs, other windows, the app's skills) so no separate orientation call is needed.
fn view(mut a: Value) -> Result<(Value, Vec<String>), String> {
    resolve_title(&mut a, "window")?;
    let Some(window) = a["window"].as_str().map(String::from) else {
        return Err("cua_view needs window or window_title".into());
    };
    let force = a
        .as_object_mut()
        .and_then(|o| o.remove("skills"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    normalize_view(&mut a);
    let req: Request = parse(with_cmd("view", a))?;
    let (mut v, images) = split_images(daemon(&req)?);
    if v.get("kind").and_then(|k| k.as_str()) != Some("error") && first_orientation(&window, force)
    {
        if let Ok(o) = daemon(&Request::Observe {
            session: "s".into(),
            window: window.clone(),
            max_nodes: 1,
            orient: true,
        }) {
            let d = &o["data"];
            let ident = window_ident(&window);
            if let Some(m) = v["data"].as_object_mut() {
                m.insert("window".into(), ident.clone());
                if !d["focused"].is_null() {
                    m.insert("focused".into(), focus_line(&d["focused"]));
                }
                for k in ["dialogs", "windows"] {
                    if d[k].as_array().is_some_and(|x| !x.is_empty()) {
                        m.insert(k.into(), d[k].clone());
                    }
                }
                if let Some(sk) = ident["title"].as_str().and_then(skills_for_title) {
                    m.insert("skills".into(), sk);
                }
            }
        }
    }
    Ok((v, images))
}

fn call_tool(name: &str, args: Value) -> Result<(Value, Vec<String>), String> {
    let args = if args.is_null() { json!({}) } else { args };
    let req: Request = match name {
        "cua_doctor" => Request::Doctor,
        "cua_windows" => Request::Windows,
        "cua_status" => Request::Status,
        "cua_stop" => parse(with_cmd("stop", args))?,
        "cua_observe" => return observe(args).map(|v| (v, vec![])),
        "cua_resolve" => return resolve(args).map(|v| (v, vec![])),
        "cua_verify" => return verify(args).map(|v| (v, vec![])),
        "cua_run" => {
            let mut a = args;
            resolve_title(&mut a, "target_window")?;
            normalize_program(&mut a);
            parse(with_cmd("run", a))?
        }
        "cua_view" => return view(args),
        "cua_skill" => return skill(args).map(split_images),
        other => return Err(format!("unknown tool {other}")),
    };
    daemon(&req).map(split_images)
}

fn split_images(mut v: Value) -> (Value, Vec<String>) {
    let images = extract_images(&mut v);
    (shrink(v), images)
}

fn skill(a: Value) -> Result<Value, String> {
    let dir = skills_dir();
    let action = a["action"].as_str().unwrap_or("");
    let app = a["app"].as_str().unwrap_or("");
    let name = a["name"].as_str().unwrap_or("");
    // app skills (skills/apps/<app>.json): list / show / run named, parameterised actions
    match action {
        "list" if !app.is_empty() => {
            return cua_skills::load_app(&dir, app).map(|s| s.summary());
        }
        "list" => {
            let want = a["window_title"].as_str().map(|t| t.to_lowercase());
            let mut apps = Vec::new();
            for n in cua_skills::list_apps(&dir) {
                if let Ok(s) = cua_skills::load_app(&dir, &n) {
                    if want
                        .as_ref()
                        .is_some_and(|w| !w.contains(&s.window.title_contains.to_lowercase()))
                    {
                        continue;
                    }
                    apps.push(if want.is_some() {
                        s.summary()
                    } else {
                        json!({"app": s.app, "window_title": s.window.title_contains,
                               "actions": s.actions.iter().map(|(k, v)| json!({"action": k, "intent": v.intent})).collect::<Vec<_>>()})
                    });
                }
            }
            let mut v = Vec::new();
            if want.is_none() {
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
            }
            return Ok(json!({"apps": apps, "skills": v}));
        }
        "show" if !app.is_empty() => {
            let s = cua_skills::load_app(&dir, app)?;
            return if name.is_empty() {
                Ok(s.summary())
            } else {
                s.actions
                    .get(name)
                    .map(|x| serde_json::to_value(x).unwrap())
                    .ok_or_else(|| format!("unknown action {name:?}"))
            };
        }
        "run" if !app.is_empty() => {
            let s = cua_skills::load_app(&dir, app)?;
            if name.is_empty() {
                return Err("run needs name = the action (see list)".into());
            }
            let mut body = s.render(name, &a["params"])?;
            let nsteps = body["steps"].as_array().map(|v| v.len()).unwrap_or(0);
            let mut a = a.clone();
            if a["window_title"].is_null() && a["target_window"].is_null() {
                a["window_title"] = json!(s.window.title_contains);
            }
            resolve_title(&mut a, "target_window")?;
            normalize_skill_body(&mut body);
            for k in ["session", "target_window"] {
                if !a[k].is_null() {
                    body[k] = a[k].clone();
                }
            }
            normalize_program(&mut body);
            let req: Request = parse(with_cmd("run", body))?;
            let mut r = daemon(&req)?;
            r["skill"] = json!({"app": app, "action": name, "steps": nsteps});
            return Ok(r);
        }
        _ => {}
    }
    skill_legacy(a.clone(), &dir, action, name)
}

/// Skill programs are strict: stop at the first unproven step (normalize_program would default to continue_on_unknown).
fn normalize_skill_body(b: &mut Value) {
    if let Some(o) = b.as_object_mut() {
        o.entry("on_failure").or_insert(json!("stop_and_report"));
    }
}

fn skill_legacy(
    a: Value,
    dir: &std::path::Path,
    action: &str,
    name: &str,
) -> Result<Value, String> {
    match action {
        "list" => Ok(json!({"skills": []})),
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
                    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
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
                    if p.get("proof").is_none() {
                        p["proof"] = json!("auto");
                    }
                    for k in ["session", "target_window"] {
                        if !a[k].is_null() {
                            p[k] = a[k].clone();
                        }
                    }
                    let req: Request = parse(with_cmd("run", p))?;
                    daemon(&req)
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
        Ok((v, images)) => {
            let is_err =
                v.get("kind").and_then(|k| k.as_str()) == Some("error") || v.get("error").is_some();
            let mut c = vec![ContentBlock::text(compact(&v))];
            for b in images {
                c.push(ContentBlock::image(b, "image/png"));
            }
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
            .with_instructions("Windows UI automation, every step independently verified. Fewest calls: one cua_run with window_title and ALL steps (targets by visible name); use wait_for / if / on_dialog inside the same cua_run for dialogs and slow results, and read the result's `changes` instead of re-observing. Trust verified_success; never re-read or repeat verified steps. cua_observe/cua_windows only when a name is ambiguous or unknown. FIRST call cua_observe {window_title} (ONE orientation call: controls, focus, dialogs, the app's skills; no cua_skill list / cua_windows needed). Then ONE cua_skill run, or ONE cua_run program with expect on its steps (inline verification; cua_verify only for read-only checks). Each cua_run result ends with `post` (controls + dialogs after the run): plan the next program from it, not from another observe. Several reads = one cua_resolve with selectors / one cua_observe with find. Use cua_run only for what no skill covers.")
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
    fn ten_tools_no_admin_ops() {
        let t = tools();
        assert_eq!(t.len(), 10);
        assert!(t.iter().any(|t| t.name == "cua_view"));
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
    fn view_reply_png_becomes_image_block_text_stays_small() {
        let mut v = json!({"kind":"ok","data":{"png_b64":"QUJD","image_size":[1400,900],"generation":"g1",
            "legend":"1 -> Button \"OK\"\n","marks":[{"n":1}]}});
        let imgs = extract_images(&mut v);
        assert_eq!(imgs, vec!["QUJD".to_string()]);
        assert!(v["data"].get("png_b64").is_none() && v["data"].get("marks").is_none());
        assert_eq!(v["data"]["tokens_est"], 1400 * 900 / 750);
        assert!(!serde_json::to_string(&v).unwrap().contains("QUJD"));
    }

    #[test]
    fn run_proof_images_extracted_and_labelled_by_order() {
        let mut v = json!({"kind":"run","status":"unknown","steps":[
            {"id":"s1","status":"verified_success","proof":{"changed":true,"note":"changed region attached","region":[1,2,3,4],"changed_fraction":0.1,"png_b64":"AAAA"}},
            {"id":"s2","status":"verified_success","proof":{"changed":false,"note":"no visible change","changed_fraction":0.0}},
            {"id":"s3","status":"unknown","proof":{"changed":true,"note":"visible change (image omitted: per-call image budget spent)","region":[5,6,7,8],"changed_fraction":0.2}},
            {"id":"s4","status":"unknown","proof":{"changed":true,"note":"changed region attached","region":[9,9,9,9],"changed_fraction":0.3,"png_b64":"BBBB"}}]});
        let imgs = extract_images(&mut v);
        assert_eq!(imgs, vec!["AAAA".to_string(), "BBBB".to_string()]);
        assert_eq!(v["steps"][0]["proof"]["image"], 1);
        assert_eq!(v["steps"][1]["proof"], "no visible change");
        assert!(v["steps"][2]["proof"].get("image").is_none());
        assert_eq!(v["steps"][3]["proof"]["image"], 2);
        // compaction keeps proof and never touches statuses
        compact_run(&mut v);
        assert_eq!(v["steps"][2]["status"], "unknown");
        assert_eq!(v["steps"][1]["proof"], "no visible change");
        assert_eq!(v["status"], "unknown");
    }

    #[test]
    fn view_region_accepts_object_or_array_and_run_defaults_proof_auto() {
        let mut a = json!({"window":"w1","region":{"x":1,"y":2,"w":30,"h":40}});
        normalize_view(&mut a);
        assert_eq!(a["region"], json!([1, 2, 30, 40]));
        let r: Request = parse(with_cmd("view", a)).unwrap();
        assert!(matches!(
            r,
            Request::View {
                marks: true,
                region: Some([1, 2, 30, 40]),
                ..
            }
        ));
        let mut p = json!({"target_window":"w1","steps":[{"op":"invoke","target":{"mark":3,"generation":"g9"}}]});
        normalize_program(&mut p);
        assert_eq!(p["proof"], "auto");
        let r: Request = parse(with_cmd("run", p)).unwrap();
        match r {
            Request::Run(p) => {
                assert_eq!(p.proof, cua_protocol::ProofMode::Auto);
                assert_eq!(p.steps[0].target.as_ref().unwrap().mark, Some(3));
                assert!(p.validate().is_ok());
            }
            _ => panic!(),
        }
    }

    #[test]
    fn run_result_marks_verified_and_unverified_and_post_is_kept() {
        let mut v = json!({"kind":"run","status":"partial","unresolved_steps":[],
            "post":{"controls":["Edit \"A\" =\"1\""]},
            "steps":[{"id":"s1","status":"verified_success"},{"id":"s2","status":"unknown","reason":"no_postcondition_to_verify"}]});
        compact_run(&mut v);
        assert_eq!(v["verified"], "1/2");
        assert_eq!(v["unverified"], json!(["s2"]));
        assert!(v["steps"][0].get("verified").is_none());
        assert_eq!(v["steps"][1]["verified"], false);
        assert_eq!(v["status"], "partial");
        assert!(v["post"]["controls"].is_array());
    }

    #[test]
    fn run_defaults_post_auto_and_verify_alias() {
        let mut p = json!({"target_window":"w1","steps":[{"op":"verify","target":{"name":"A"},"predicate":{"exists":{"name":"A"}}}]});
        normalize_program(&mut p);
        assert_eq!(p["post"], "auto");
        assert_eq!(p["steps"][0]["op"], "assert");
        let r: Request = parse(with_cmd("run", p)).unwrap();
        match r {
            Request::Run(p) => assert_eq!(p.post, cua_protocol::ProofMode::Auto),
            _ => panic!(),
        }
        let mut q = json!({"target_window":"w1","post":"off","steps":[{"op":"invoke","target":{"name":"A"}}]});
        normalize_program(&mut q);
        assert_eq!(q["post"], "off");
    }

    #[test]
    fn orientation_bundle_is_compact_ranked_and_skills_listed_once() {
        let nodes: Vec<Value> = (0..120)
            .map(|i| {
                json!({"runtime_id":format!("r{i}"),"automation_id":format!("id{i}"),"name":format!("Item {i}"),"role":"Button",
                "class_name":"","enabled":true,"offscreen":false,"rect":[0,0,1,1],"pid":1,"patterns":[]})
            })
            .collect();
        let d = json!({"generation":"g","truncated":false,"nodes":nodes,"focused":{"role":"Edit","name":"Name","automation_id":"n"},
            "dialogs":[{"id":"w9","title":"Save As","controls":["Button \"Save\""]}],"windows":[]});
        let o = orient_reply(json!({"id":"w9"}), &d, &[], false);
        assert_eq!(o["controls"].as_array().unwrap().len(), ORIENT_CAP);
        assert_eq!(o["truncated"], true);
        assert_eq!(o["focused"], "Edit \"Name\" #n");
        assert_eq!(o["dialogs"][0]["title"], "Save As");
        assert!(serde_json::to_string(&o).unwrap().len() < 4000);
        let f = orient_reply(
            json!({"id":"w9"}),
            &d,
            &["Item 119".into(), "nothing".into()],
            false,
        );
        assert_eq!(f["found"]["Item 119"].as_array().unwrap().len(), 1);
        assert_eq!(f["found"]["nothing"].as_array().unwrap().len(), 0);
        assert!(first_orientation("wtest1", false));
        assert!(!first_orientation("wtest1", false));
        assert!(first_orientation("wtest1", true));
    }

    #[test]
    fn app_state_line_is_honest() {
        let ad = json!({"line":"new app: probing","trusted_recipes":0,"skills":0});
        assert_eq!(app_state(&ad, 0)["line"], "new app: probing");
        assert_eq!(
            app_state(&ad, 3)["line"],
            "known app (skills 3, trusted recipes 0)"
        );
        assert_eq!(app_state(&json!({"learning":"off"}), 3)["learning"], "off");
    }

    #[test]
    fn reply_cap_8k() {
        let big = json!({"x": "a".repeat(20000)});
        let c = compact(&big);
        assert!(c.len() < MAX_REPLY + 200 && c.contains("truncated"));
    }
}
