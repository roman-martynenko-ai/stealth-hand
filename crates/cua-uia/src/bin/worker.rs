//! UIA worker child process: line-delimited JSON on stdin/stdout, one dedicated MTA thread.
//! A hung UIA provider can only hang this process; the daemon watchdog kills and restarts it.

use cua_protocol::{WorkerReply, WorkerRequest};
use cua_uia::uia::{handle, init_mta};
use cua_uia::Engine;
use std::io::{BufRead, Write};

fn main() {
    // Dedicated MTA thread owns every COM object.
    let t = std::thread::Builder::new()
        .name("uia-mta".into())
        .spawn(|| {
            if let Err(e) = init_mta() {
                eprintln!("com init failed: {e}");
                std::process::exit(2);
            }
            let mut eng = match Engine::new() {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("uia init failed: {e}");
                    std::process::exit(3);
                }
            };
            let stdin = std::io::stdin();
            let mut out = std::io::stdout().lock();
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                if line.trim().is_empty() {
                    continue;
                }
                let reply = match serde_json::from_str::<WorkerRequest>(&line) {
                    Ok(req) => handle(&mut eng, req),
                    Err(e) => WorkerReply::Error {
                        message: format!("bad request: {e}"),
                    },
                };
                let s = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".into());
                if writeln!(out, "{s}").is_err() || out.flush().is_err() {
                    break;
                }
            }
        })
        .expect("spawn mta thread");
    let _ = t.join();
}
