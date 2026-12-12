//! Thin client: `cua [--pipe NAME] <doctor|windows|status|stop [SESSION]|shutdown|allow PID|revoke PID|run FILE|send JSON|@FILE>`
//! Consent (no daemon needed): `allow --app X|--pick`, `revoke --app X`, `consent list` (persistent, %LOCALAPPDATA%\cua-runtime\consent.json).
//! Prints the daemon response (one JSON line). Exit code 0 when the response is not an error.

use cua_protocol::consent::{self, Store};
use cua_protocol::{Program, Request, Response};
use std::io::{BufRead, BufReader, Write};
use std::time::{Duration, Instant};

fn connect(pipe: &str) -> std::io::Result<std::fs::File> {
    let t = Instant::now();
    loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(pipe)
        {
            Ok(f) => return Ok(f),
            Err(_) if t.elapsed() < Duration::from_secs(3) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e),
        }
    }
}

fn build(args: &[String]) -> Result<Request, String> {
    let cmd = args.first().ok_or("no command")?.as_str();
    let arg = args.get(1);
    let pid = |a: Option<&String>| {
        a.ok_or("pid required".to_string())?
            .parse::<u32>()
            .map_err(|e| e.to_string())
    };
    Ok(match cmd {
        "doctor" => Request::Doctor,
        "windows" => Request::Windows,
        "status" => Request::Status,
        "shutdown" => Request::Shutdown,
        "stop" => Request::Stop {
            session: arg.cloned(),
        },
        "allow" => Request::PolicyAllow { pid: pid(arg)? },
        "revoke" => Request::PolicyRevoke { pid: pid(arg)? },
        "run" => {
            let text =
                std::fs::read_to_string(arg.ok_or("file required")?).map_err(|e| e.to_string())?;
            Request::Run(serde_json::from_str::<Program>(&text).map_err(|e| e.to_string())?)
        }
        "send" => {
            let a = arg.ok_or("json or @file required")?;
            let text = match a.strip_prefix('@') {
                Some(p) => std::fs::read_to_string(p).map_err(|e| e.to_string())?,
                None => a.clone(),
            };
            serde_json::from_str::<Request>(&text).map_err(|e| e.to_string())?
        }
        other => return Err(format!("unknown command {other}")),
    })
}

fn install_dirs() -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    let env = |k: &str| std::env::var_os(k).map(std::path::PathBuf::from);
    if let Some(r) = env("SystemRoot") {
        v.push(r.join("System32"));
        v.push(r);
    }
    for k in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(p) = env(k) {
            v.push(p.join("Windows NT").join("Accessories"));
            v.push(p.join("Microsoft Office").join("root").join("Office16"));
            v.push(p);
        }
    }
    v
}

fn ask_yes(q: &str) -> bool {
    print!("{q} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut l = String::new();
    std::io::stdin().read_line(&mut l).is_ok() && l.trim().eq_ignore_ascii_case("y")
}

/// Consent commands that work on the consent file directly. Some(exit code) when handled.
fn consent_cmd(rest: &[String]) -> Option<i32> {
    let a = |i: usize| rest.get(i).map(|s| s.as_str());
    let is_allow = a(0) == Some("allow") && matches!(a(1), Some("--app") | Some("--pick"));
    let is_revoke = a(0) == Some("revoke") && a(1) == Some("--app");
    let is_list = a(0) == Some("consent");
    if !(is_allow || is_revoke || is_list) {
        return None;
    }
    let mut store = Store::from_env();
    let Some(path) = store.path().map(|p| p.to_path_buf()) else {
        eprintln!("error: no consent file (LOCALAPPDATA is not set; set CUA_CONSENT_FILE)");
        return Some(2);
    };
    if is_list {
        if a(1).is_some_and(|x| x != "list") {
            eprintln!("error: usage: cua consent list");
            return Some(2);
        }
        println!("consent file: {}", path.display());
        for e in store.entries() {
            println!(
                "{}\t{}\t{}",
                e.exe,
                if e.path.is_empty() {
                    "(any path)"
                } else {
                    &e.path
                },
                e.added
            );
        }
        if store.entries().is_empty() {
            println!("(no approved apps)");
        }
        return Some(0);
    }
    if is_revoke {
        let Some(x) = a(2) else {
            eprintln!("error: usage: cua revoke --app <exe name or path>");
            return Some(2);
        };
        return Some(match store.remove(x) {
            Ok(0) => {
                eprintln!("nothing to revoke for {x}");
                1
            }
            Ok(n) => {
                println!(
                    "revoked {n} entr{} for {x}",
                    if n == 1 { "y" } else { "ies" }
                );
                0
            }
            Err(e) => {
                eprintln!("error: {e}");
                1
            }
        });
    }
    if a(1) == Some("--pick") {
        println!("Switch to the app you want to approve. Taking the foreground window in 5 s ...");
        for i in (1..=5).rev() {
            print!("{i} ");
            let _ = std::io::stdout().flush();
            std::thread::sleep(Duration::from_secs(1));
        }
        println!();
        let Some((_, pid, title)) = cua_uia::winutil::foreground_window() else {
            eprintln!("error: no foreground window");
            return Some(1);
        };
        let Some(img) = cua_uia::winutil::process_image(pid) else {
            eprintln!(
                "error: cannot read the process of the foreground window (elevated or protected)"
            );
            return Some(1);
        };
        if let Some(r) = consent::deny_reason(&img) {
            eprintln!("refused: {r}");
            return Some(1);
        }
        println!("exe:   {img}\ntitle: {title}");
        if !ask_yes("Allow the AI agent to control this app?") {
            println!("not stored");
            return Some(1);
        }
        return Some(match store.add(&img) {
            Ok(e) => {
                println!("stored: {} ({})", e.path, e.added);
                0
            }
            Err(e) => {
                eprintln!("error: {e}");
                1
            }
        });
    }
    let Some(x) = a(2) else {
        eprintln!("error: usage: cua allow --app <exe name or path>");
        return Some(2);
    };
    let running: Vec<String> = cua_uia::winutil::windowed_process_images()
        .into_iter()
        .map(|(_, i)| i)
        .collect();
    let target = match consent::resolve_app(x, &running, &install_dirs()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: {e}");
            return Some(1);
        }
    };
    Some(match store.add(&target) {
        Ok(e) => {
            println!(
                "stored: {} (added {}) in {}",
                e.path,
                e.added,
                path.display()
            );
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    })
}

fn main() {
    if std::env::args()
        .nth(1)
        .is_some_and(|a| a == "--version" || a == "-V")
    {
        println!("cua {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let mut pipe = r"\\.\pipe\cua-runtime-v2".to_string();
    let mut rest: Vec<String> = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == "--pipe" {
            pipe = it.next().unwrap_or_default();
        } else {
            rest.push(a);
        }
    }
    if !pipe.starts_with(r"\\.\pipe\") {
        pipe = format!(r"\\.\pipe\{pipe}");
    }
    if let Some(code) = consent_cmd(&rest) {
        std::process::exit(code);
    }
    let req = match build(&rest) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    let mut f = match connect(&pipe) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("cannot connect to {pipe}: {e}");
            std::process::exit(3);
        }
    };
    let line = serde_json::to_string(&req).unwrap();
    if writeln!(f, "{line}").is_err() || f.flush().is_err() {
        eprintln!("write failed");
        std::process::exit(3);
    }
    let mut out = String::new();
    if BufReader::new(f).read_line(&mut out).is_err() || out.is_empty() {
        eprintln!("no response");
        std::process::exit(3);
    }
    print!("{out}");
    let bad = matches!(
        serde_json::from_str::<Response>(out.trim()),
        Ok(Response::Error { .. }) | Err(_)
    );
    std::process::exit(if bad { 1 } else { 0 });
}
