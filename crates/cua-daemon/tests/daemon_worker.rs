//! Daemon <-> worker integration without any GUI: real daemon process over its named pipe, real worker child.
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn worker_path() -> Option<std::path::PathBuf> {
    let exe = std::path::PathBuf::from(env!("CARGO_BIN_EXE_cua-daemon"));
    let w = exe.with_file_name("cua-uia-worker.exe");
    w.exists().then_some(w)
}

struct Kill(std::process::Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl std::ops::Deref for Kill {
    type Target = std::process::Child;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for Kill {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

fn call(f: &mut std::fs::File, req: &str) -> serde_json::Value {
    f.write_all(format!("{req}\n").as_bytes()).unwrap();
    let mut buf = Vec::new();
    let mut b = [0u8; 65536];
    while !buf.ends_with(b"\n") {
        let n = f.read(&mut b).unwrap();
        assert!(n > 0, "pipe closed");
        buf.extend_from_slice(&b[..n]);
    }
    serde_json::from_slice(&buf).unwrap()
}

#[test]
fn doctor_windows_status_and_foreign_pid_refusal() {
    let Some(w) = worker_path() else {
        eprintln!("worker binary not built next to the daemon: skipped");
        return;
    };
    let pipe = format!("cua-itest-{}", std::process::id());
    let child = Command::new(env!("CARGO_BIN_EXE_cua-daemon"))
        .args(["--pipe", &pipe, "--worker"])
        .arg(&w)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut child = Kill(child);
    let path = format!(r"\\.\pipe\{pipe}");
    let t = Instant::now();
    let mut f = loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(f) => break f,
            Err(_) if t.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(50))
            }
            Err(e) => {
                let _ = child.kill();
                panic!("daemon pipe not available: {e}");
            }
        }
    };
    let d = call(&mut f, r#"{"cmd":"doctor"}"#);
    assert!(d.get("ok").is_some() || d.get("data").is_some(), "{d}");
    let st = call(&mut f, r#"{"cmd":"status"}"#);
    assert!(st.is_object());
    // a window of a process that was never allowed must be refused (no worker call, no GUI touched)
    let win = "w1";
    let r = call(
        &mut f,
        &format!(
            r#"{{"cmd":"run","version":1,"session":"it","target_window":"{win}","delivery":"background","steps":[{{"id":"a","op":"invoke","target":{{"name":"x"}}}}]}}"#
        ),
    );
    let s = r.to_string();
    assert!(!s.contains("verified_success"), "{s}");
    let _ = call(&mut f, r#"{"cmd":"shutdown"}"#);
    let t = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if t.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
