//! cua-explore: offline, local, LLM-free exploration of a RUNNING app through the daemon, background only.
//! Walks buttons / menus / combos / checkboxes / tabs, records action -> effect (the daemon's `changes` + a node diff) and
//! writes candidate skill entries to skills/candidates/<app>.json. Never writes outside --out.
//!
//! usage: cua-explore --app-title "Character Map" [--app-id charmap] [--pipe cua-runtime-v2] [--out DIR] [--budget 40] [--allow]
//!   --allow  policy_allow the window's process (only for apps YOU launched; refused for explorer.exe / shell windows)
use cua_skills::{find_window, safe_name, Client};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// Names that are never probed (destructive, irreversible, or leave the app / write user data).
const DENY: &[&str] = &[
    "delete",
    "remove",
    "close",
    "exit",
    "quit",
    "format",
    "erase",
    "clear",
    "uninstall",
    "reset",
    "shutdown",
    "print",
    "save",
    "overwrite",
    "send",
    "submit",
    "rename",
    "cut",
    "copy",
    "paste",
    "undo",
    "redo",
    "minimize",
    "maximize",
    "restore",
    "закрыть",
    "выход",
    "удалить",
    "очистить",
    "сохранить",
    "печать",
    "вырезать",
    "копировать",
    "вставить",
    "свернуть",
    "развернуть",
    "восстановить",
    "сброс",
    "формат",
    "отправить",
    "переименовать",
    "отменить",
    "вернуть",
    "help",
    "справка",
    "about",
    "reload",
];

fn denied(name: &str) -> bool {
    let n = name.to_lowercase();
    DENY.iter().any(|d| n.contains(d))
}

fn slug(name: &str, fallback: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let s = s.trim_matches('_').to_string();
    let s: String = s.chars().take(40).collect();
    if s.chars().filter(|c| *c != '_').count() >= 2 {
        s
    } else {
        fallback.to_string()
    }
}

struct Ex {
    c: Client,
    win: String,
    pid: u64,
    runs: u32,
}

impl Ex {
    fn nodes(&self) -> Vec<Value> {
        self.c
            .call(&json!({"cmd":"observe","session":"x","window":self.win,"max_nodes":1500}))
            .ok()
            .and_then(|r| r["data"]["nodes"].as_array().cloned())
            .unwrap_or_default()
    }
    fn run(&mut self, steps: Vec<Value>) -> Value {
        self.runs += 1;
        let body = json!({"version":1,"delivery":"background","on_failure":"stop_and_report","steps":steps});
        self.c
            .run(&self.win, "x", &body)
            .unwrap_or_else(|e| json!({"status":"error","error":e}))
    }
    fn open_windows(&self) -> Vec<String> {
        self.c
            .windows()
            .unwrap_or_default()
            .iter()
            .filter(|w| w["pid"].as_u64() == Some(self.pid))
            .filter_map(|w| w["title"].as_str().map(String::from))
            .collect()
    }
    /// Close every window of the app that was not there before (Escape, background); true when none is left.
    fn close_new(&mut self, before: &[String]) -> bool {
        for _ in 0..3 {
            let now = self.open_windows();
            let extra: Vec<String> = now
                .iter()
                .filter(|t| !before.contains(t))
                .cloned()
                .collect();
            if extra.is_empty() {
                return true;
            }
            for t in extra {
                if t.is_empty() {
                    // untitled popup (combo drop-down list): Escape goes to the app's own window, which owns the popup
                    let _ = self.run(vec![json!({"id":"esc0","op":"shortcut","keys":"Escape","window":{"class_name":"ComboLBox"}})]);
                    let _ = self.run(vec![json!({"id":"esc","op":"shortcut","keys":"Escape"})]);
                    // still open: collapse every combo box (UIA ExpandCollapse) of the app
                    let combos: Vec<Value> = self
                        .nodes()
                        .into_iter()
                        .filter(|c| c["role"] == "ComboBox" && has(c, "Expand"))
                        .collect();
                    for c in combos {
                        let _ =
                            self.run(vec![json!({"id":"col","op":"collapse","target":sel(&c)})]);
                    }
                } else {
                    let _ = self.run(vec![json!({"id":"esc","op":"shortcut","keys":"Escape","window":{"title_equals":t}})]);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        // untitled leftovers (drop-down lists, shadows) are not dialogs: they close by themselves on the next click
        // elsewhere, so exploration may go on; any titled window that stays open still stops it
        self.open_windows()
            .iter()
            .all(|t| t.is_empty() || before.contains(t))
    }
}

fn sel(n: &Value) -> Value {
    let mut o = Map::new();
    o.insert("role".into(), n["role"].clone());
    if n["automation_id"].as_str().is_some_and(|s| !s.is_empty()) {
        o.insert("automation_id".into(), n["automation_id"].clone());
    } else if n["name"].as_str().is_some_and(|s| !s.is_empty()) {
        o.insert("name".into(), n["name"].clone());
    }
    Value::Object(o)
}

fn key(n: &Value) -> String {
    format!("{}|{}|{}", n["role"], n["name"], n["automation_id"])
}

fn has(n: &Value, p: &str) -> bool {
    n["patterns"]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x == p))
}

fn effect(r: &Value) -> Value {
    let ch = &r["changes"];
    json!({"status": r["status"], "windows_opened": ch["windows_opened"], "windows_closed": ch["windows_closed"],
           "values": ch["values"], "focused": ch["focused"]})
}

fn opened_title(eff: &Value) -> Option<String> {
    eff["windows_opened"][0]["title"].as_str().map(String::from)
}

fn add(actions: &mut BTreeMap<String, Value>, base: String, v: Value) {
    let mut name = base.clone();
    let mut i = 2;
    while actions.contains_key(&name) {
        name = format!("{base}_{i}");
        i += 1;
    }
    actions.insert(name, v);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let Some(title) = get("--app-title") else {
        eprintln!("usage: cua-explore --app-title T [--app-id id] [--pipe P] [--out DIR] [--budget N] [--allow]");
        std::process::exit(2);
    };
    let pipe = get("--pipe").unwrap_or_else(|| "cua-runtime-v2".into());
    let budget: u32 = get("--budget").and_then(|b| b.parse().ok()).unwrap_or(40);
    let out_dir =
        std::path::PathBuf::from(get("--out").unwrap_or_else(|| "skills/candidates".into()));
    let c = Client::new(&pipe);
    let w = match find_window(&c, &title) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let pid = w["pid"].as_u64().unwrap_or(0);
    let exe = w["exe"].as_str().unwrap_or("").to_lowercase();
    if exe.contains("explorer")
        || w["class_name"]
            .as_str()
            .is_some_and(|c| c == "CabinetWClass" || c == "Shell_TrayWnd")
    {
        eprintln!("refusing: shell / Explorer windows are never driven");
        std::process::exit(3);
    }
    if args.iter().any(|a| a == "--allow") {
        let _ = c.call(&json!({"cmd":"policy_allow","pid":pid}));
    }
    let win = w["id"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| format!("w{}", w["hwnd"]));
    let app_id = get("--app-id").unwrap_or_else(|| slug(&title, "app"));
    if !safe_name(&app_id) {
        eprintln!("bad --app-id");
        std::process::exit(2);
    }
    let mut ex = Ex {
        c,
        win,
        pid,
        runs: 0,
    };
    let nodes0 = ex.nodes();
    if nodes0.is_empty() {
        eprintln!(
            "observe returned no nodes (is the process allowed? use --allow for apps you started)"
        );
        std::process::exit(1);
    }
    let mut actions: BTreeMap<String, Value> = BTreeMap::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut n_id = 0u32;
    let chrome = [
        "TitleBar",
        "ScrollBar",
        "Thumb",
        "Header",
        "Image",
        "Text",
        "StatusBar",
        "Pane",
        "Group",
        "Custom",
    ];
    'nodes: for n in &nodes0 {
        if ex.runs >= budget {
            skipped.push("budget exhausted".into());
            break;
        }
        let role = n["role"].as_str().unwrap_or("");
        let name = n["name"].as_str().unwrap_or("");
        if chrome.contains(&role) || n["offscreen"] == true || n["enabled"] == false {
            continue;
        }
        if !seen.insert(key(n)) {
            continue;
        }
        n_id += 1;
        let fb = format!("{}_{}", role.to_lowercase(), n_id);
        let label = if name.is_empty() {
            n["automation_id"].as_str().unwrap_or("")
        } else {
            name
        };
        if label.is_empty() {
            continue;
        }
        if denied(label) {
            skipped.push(format!("{role} {label:?}: deny-list"));
            continue;
        }
        let before_w = ex.open_windows();
        let before_nodes: Vec<String> = ex.nodes().iter().map(key).collect();
        match role {
            "Button" | "SplitButton" if has(n, "Invoke") => {
                let r = ex.run(vec![json!({"id":"p","op":"invoke","target":sel(n)})]);
                let eff = effect(&r);
                let closed = ex.close_new(&before_w);
                let mut steps = vec![json!({"id":"a1","op":"invoke","target":sel(n)})];
                let mut verify: Vec<Value> = vec![];
                if let Some(t) = opened_title(&eff) {
                    verify.push(json!({"id":"v1","op":"wait_for","predicate":{"window_exists":{"title_equals":t}},"deadline_ms":3000}));
                    steps.push(json!({"id":"a2","op":"shortcut","keys":"Escape","window":{"title_equals":t}}));
                }
                add(
                    &mut actions,
                    slug(label, &fb),
                    json!({
                    "intent": format!("press {role} {label:?}"), "steps": steps, "verify": [],
                    "evidence": {"effect": eff, "probe_status": r["status"], "dialog_closed": closed, "verify_hint": verify},
                    "promotable": false}),
                );
                if !closed {
                    skipped.push(format!(
                        "{label:?}: opened window could not be closed; exploration stopped"
                    ));
                    break 'nodes;
                }
            }
            "MenuItem" if has(n, "Expand") => {
                let r = ex.run(vec![json!({"id":"p","op":"expand","target":sel(n)})]);
                let after = ex.nodes();
                let kids: Vec<Value> = after
                    .iter()
                    .filter(|x| !before_nodes.contains(&key(x)) && x["role"] == "MenuItem")
                    .cloned()
                    .collect();
                let items: Vec<Value> = kids
                    .iter()
                    .map(|k| json!({"name": k["name"], "automation_id": k["automation_id"], "invoke": has(k, "Invoke"),
                                    "denied": denied(k["name"].as_str().unwrap_or(""))}))
                    .collect();
                let _ = ex.run(vec![json!({"id":"c","op":"collapse","target":sel(n)})]);
                let _ = ex.close_new(&before_w);
                add(
                    &mut actions,
                    format!("menu_{}", slug(label, &fb)),
                    json!({
                    "intent": format!("open menu {label:?} (lists its items)"),
                    "steps": [{"id":"a1","op":"expand","target":sel(n)}], "verify": [],
                    "evidence": {"effect": effect(&r), "items": items}, "promotable": false}),
                );
                for k in kids {
                    if ex.runs >= budget {
                        break;
                    }
                    let kn = k["name"].as_str().unwrap_or("");
                    let short = kn
                        .split('\t')
                        .next()
                        .unwrap_or("")
                        .trim_end_matches(['.', '…'])
                        .to_string();
                    let aid = k["automation_id"].as_str().unwrap_or("");
                    if !has(&k, "Invoke") || denied(kn) || aid.is_empty() {
                        continue;
                    }
                    let rr = ex.run(vec![
                        json!({"id":"o","op":"expand","target":sel(n)}),
                        json!({"id":"p","op":"invoke","target":sel(&k)}),
                    ]);
                    let eff = effect(&rr);
                    let closed = ex.close_new(&before_w);
                    let mut steps = vec![
                        json!({"id":"a1","op":"expand","target":sel(n)}),
                        json!({"id":"a2","op":"invoke","target":sel(&k)}),
                    ];
                    if let Some(t) = opened_title(&eff) {
                        steps.push(json!({"id":"a3","op":"shortcut","keys":"Escape","window":{"title_equals":t}}));
                    }
                    add(
                        &mut actions,
                        format!(
                            "{}_{}",
                            slug(label, &fb),
                            slug(&short, &format!("item{aid}"))
                        ),
                        json!({
                        "intent": format!("menu {label:?} > {short:?}"), "steps": steps, "verify": [],
                        "evidence": {"effect": eff, "probe_status": rr["status"], "dialog_closed": closed},
                        "promotable": false}),
                    );
                    if !closed {
                        skipped.push(format!(
                            "{kn:?}: opened window could not be closed; exploration stopped"
                        ));
                        break 'nodes;
                    }
                }
            }
            "ComboBox" if has(n, "Expand") => {
                let r = ex.run(vec![json!({"id":"p","op":"expand","target":sel(n)})]);
                let after = ex.nodes();
                let opts: Vec<String> = after
                    .iter()
                    .filter(|x| x["role"] == "ListItem" && !before_nodes.contains(&key(x)))
                    .filter_map(|x| x["name"].as_str().map(String::from))
                    .take(60)
                    .collect();
                let _ = ex.run(vec![json!({"id":"c","op":"collapse","target":sel(n)})]);
                add(
                    &mut actions,
                    format!("choose_{}", slug(label, &fb)),
                    json!({
                    "intent": format!("choose an option of {label:?}"),
                    "params": {"option": {"type":"enum","required":true,"enum": opts.clone(),"description": format!("option of {label}")}},
                    "steps": [{"id":"a1","op":"select","target": sel(n), "item": "{{option}}"}],
                    "verify": [], "evidence": {"effect": effect(&r), "options": opts}, "promotable": false}),
                );
            }
            "CheckBox" if has(n, "Toggle") => {
                add(
                    &mut actions,
                    format!("set_{}", slug(label, &fb)),
                    json!({
                    "intent": format!("turn {label:?} on or off"),
                    "params": {"on": {"type":"bool","required":true}},
                    "steps": [{"id":"a1","op":"ensure_toggle","target": sel(n), "state": "{{on}}"}],
                    "verify": [], "evidence": {"toggle_on": n["toggle_on"], "probed": false}, "promotable": false}),
                );
            }
            "TabItem" if has(n, "Select") => {
                let r = ex.run(vec![json!({"id":"p","op":"select","target":sel(n)})]);
                add(
                    &mut actions,
                    format!("tab_{}", slug(label, &fb)),
                    json!({
                    "intent": format!("switch to tab {label:?}"),
                    "steps": [{"id":"a1","op":"select","target": sel(n)}], "verify": [],
                    "evidence": {"effect": effect(&r), "probe_status": r["status"]}, "promotable": false}),
                );
            }
            "Edit" | "Document" if has(n, "Value") => {
                add(
                    &mut actions,
                    format!("set_{}", slug(label, &fb)),
                    json!({
                    "intent": format!("set the text of {role} {label:?}"),
                    "params": {"text": {"type":"string","required":true,"max_len":4000}},
                    "steps": [{"id":"a1","op":"set_value","target": sel(n), "value": "{{text}}"}],
                    "verify": [{"id":"v1","op":"assert","target": sel(n), "predicate": {"value_equals": "{{text}}"}}],
                    "evidence": {"probed": false, "note": "generic text entry; replay needed before promotion"}, "promotable": false}),
                );
            }
            _ => {}
        }
    }
    let skill = json!({
        "schema": 1, "app": app_id, "version": 0,
        "description": format!("CANDIDATES explored from {title:?} by cua-explore; not loaded by cua_skill run until promoted"),
        "window": {"title_contains": title},
        "source": {"tool": "cua-explore", "probes": ex.runs, "skipped": skipped},
        "actions": actions});
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("{e}");
        std::process::exit(1);
    }
    let path = out_dir.join(format!("{app_id}.json"));
    std::fs::write(&path, serde_json::to_string_pretty(&skill).unwrap()).expect("write candidates");
    println!(
        "{}",
        json!({"app": app_id, "candidates": skill["actions"].as_object().map(|o| o.len()), "probes": ex.runs,
               "skipped": skill["source"]["skipped"].as_array().map(|a| a.len()), "file": path.display().to_string()})
    );
}
