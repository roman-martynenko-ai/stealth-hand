//! cua-skill: command line front end of the app skills (same renderer as the MCP `cua_skill` tool).
//!   cua-skill check [--dir skills]                      render every shipped action with its defaults/samples
//!   cua-skill learn status|wipe                         adaptive store (CUA_LEARN_DIR, CUA_LEARN=0 disables); wipe deletes it
//!   cua-skill run --app A --action X [--params JSON] [--window-title T] [--pipe P] [--dir skills]
use cua_skills::{find_window, list_apps, load_app, skills_root, Client};
use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let root = get("--dir")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            skills_root(
                &std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                    .unwrap_or_default(),
            )
        });
    match args.first().map(String::as_str) {
        Some("check") => {
            let mut bad = 0;
            for a in list_apps(&root) {
                match load_app(&root, &a) {
                    Ok(s) => {
                        let n = s.actions.len();
                        for e in s.check_all() {
                            println!("FAIL {e}");
                            bad += 1;
                        }
                        println!("ok {a}: {n} actions");
                    }
                    Err(e) => {
                        println!("FAIL {a}: {e}");
                        bad += 1;
                    }
                }
            }
            std::process::exit(if bad == 0 { 0 } else { 1 });
        }
        Some("learn") => {
            let l = cua_protocol::adaptive::Learn::from_env();
            let Some(dir) = l.dir().map(|d| d.display().to_string()) else {
                println!("learning is disabled (CUA_LEARN=0 or no LOCALAPPDATA)");
                return;
            };
            match args.get(1).map(String::as_str) {
                Some("wipe") => println!("wiped {} file(s) in {dir}", l.wipe()),
                Some("status") | None => {
                    println!("learn store: {dir}");
                    for v in l.summary() {
                        println!("{v}");
                    }
                }
                Some(x) => {
                    eprintln!("unknown learn command {x} (status|wipe)");
                    std::process::exit(2);
                }
            }
        }
        Some("run") => {
            let (Some(app), Some(action)) = (get("--app"), get("--action")) else {
                eprintln!("run needs --app and --action");
                std::process::exit(2);
            };
            let s = load_app(&root, &app).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1)
            });
            let params: Value = get("--params")
                .map(|p| serde_json::from_str(&p).expect("params json"))
                .unwrap_or(json!({}));
            let mut body = s.render(&action, &params).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1)
            });
            if body.get("on_failure").is_none() {
                body["on_failure"] = json!("stop_and_report");
            }
            let c = Client::new(&get("--pipe").unwrap_or_else(|| "cua-runtime-v2".into()));
            let title = get("--window-title").unwrap_or(s.window.title_contains.clone());
            let w = find_window(&c, &title).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1)
            });
            let wid = w["id"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| format!("w{}", w["hwnd"]));
            let r = c.run(&wid, "skill", &body).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1)
            });
            println!("{r}");
        }
        _ => eprintln!("usage: cua-skill check|run ..."),
    }
}
