//! Supervision of the child UIA worker process (watchdog + lazy restart).

use cua_protocol::{WorkerReply, WorkerRequest};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// No reply within the deadline: the worker was killed.
    Timeout,
    /// Worker died or the pipe broke: the worker was discarded.
    Died(String),
}

/// What the executor needs from a UIA backend (real worker process, or a mock in tests).
pub trait Backend: Send {
    fn call(
        &mut self,
        req: &WorkerRequest,
        timeout: Duration,
        kill_after_send: bool,
    ) -> Result<WorkerReply, Fail>;
    fn kill(&mut self);
    fn restarts(&self) -> u32;
}

struct Live {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
}

pub struct ProcessBackend {
    exe: PathBuf,
    live: Option<Live>,
    spawned: u32,
}

impl ProcessBackend {
    pub fn new(exe: PathBuf) -> Self {
        ProcessBackend {
            exe,
            live: None,
            spawned: 0,
        }
    }

    pub fn default_worker_path() -> PathBuf {
        let mut p = std::env::current_exe().unwrap_or_default();
        p.set_file_name("cua-uia-worker.exe");
        p
    }

    fn ensure(&mut self) -> Result<&mut Live, Fail> {
        if self.live.is_none() {
            let mut child = Command::new(&self.exe)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .spawn()
                .map_err(|e| Fail::Died(format!("spawn worker: {e}")))?;
            let stdin = child.stdin.take().ok_or(Fail::Died("no stdin".into()))?;
            let stdout = child.stdout.take().ok_or(Fail::Died("no stdout".into()))?;
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                use std::io::BufRead;
                for l in std::io::BufReader::new(stdout).lines() {
                    let Ok(l) = l else { break };
                    if tx.send(l).is_err() {
                        break;
                    }
                }
            });
            self.spawned += 1;
            self.live = Some(Live { child, stdin, rx });
        }
        Ok(self.live.as_mut().unwrap())
    }
}

impl Backend for ProcessBackend {
    fn call(
        &mut self,
        req: &WorkerRequest,
        timeout: Duration,
        kill_after_send: bool,
    ) -> Result<WorkerReply, Fail> {
        let line = serde_json::to_string(req).map_err(|e| Fail::Died(e.to_string()))?;
        let res = (|| {
            let live = self.ensure()?;
            writeln!(live.stdin, "{line}")
                .and_then(|_| live.stdin.flush())
                .map_err(|e| Fail::Died(format!("write: {e}")))?;
            if kill_after_send {
                let _ = live.child.kill();
            }
            match live.rx.recv_timeout(timeout) {
                Ok(l) => serde_json::from_str::<WorkerReply>(&l)
                    .map_err(|e| Fail::Died(format!("bad reply: {e}"))),
                Err(RecvTimeoutError::Timeout) => Err(Fail::Timeout),
                Err(RecvTimeoutError::Disconnected) => Err(Fail::Died("worker exited".into())),
            }
        })();
        if res.is_err() {
            self.kill();
        }
        res
    }

    fn kill(&mut self) {
        if let Some(mut l) = self.live.take() {
            let _ = l.child.kill();
            let _ = l.child.wait();
        }
    }

    fn restarts(&self) -> u32 {
        self.spawned.saturating_sub(1)
    }
}
