//! Thin client: `cua [--pipe NAME] <doctor|windows|status|stop [SESSION]|shutdown|allow PID|revoke PID|run FILE|send JSON|@FILE>`
//! Prints the daemon response (one JSON line). Exit code 0 when the response is not an error.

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
