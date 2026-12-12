//! Foreground-change recorder for the daemon (spec: no hidden foreground). One WinEvent hook
//! (EVENT_SYSTEM_FOREGROUND, every process, out of context) on its own message-loop thread keeps a bounded
//! log of (sequence, time, hwnd, pid, class). Steps read "everything since mark X" to learn whether the
//! target application activated one of its own windows while a background step ran.
//! Read-only: never calls SetForegroundWindow / SetFocus / input APIs.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FgEvent {
    pub seq: u64,
    pub hwnd: u64,
    pub pid: u32,
    pub at: Instant,
}

#[derive(Default)]
struct Log {
    seq: u64,
    ev: VecDeque<FgEvent>,
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();
static TID: AtomicU32 = AtomicU32::new(0);

fn log() -> &'static Mutex<Log> {
    LOG.get_or_init(|| Mutex::new(Log::default()))
}

unsafe extern "system" fn cb(
    _h: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _o: i32,
    _c: i32,
    _t: u32,
    _ms: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND || hwnd.0.is_null() {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    record_event(hwnd.0 as usize as u64, pid);
}

/// Append one foreground event (the hook callback; also lets tests of other crates simulate one).
pub fn record_event(hwnd: u64, pid: u32) {
    let mut l = log().lock().unwrap();
    l.seq += 1;
    let seq = l.seq;
    l.ev.push_back(FgEvent {
        seq,
        hwnd,
        pid,
        at: Instant::now(),
    });
    while l.ev.len() > 256 {
        l.ev.pop_front();
    }
}

/// Install the hook once (idempotent). Returns false when the hook could not be installed.
pub fn start() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();
        std::thread::spawn(move || unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            TID.store(GetCurrentThreadId(), Ordering::SeqCst);
            let h = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(cb),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            let _ = ready_tx.send(!h.0.is_null());
            if h.0.is_null() {
                return;
            }
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = (WPARAM(0), LPARAM(0));
        });
        ready_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or(false)
    })
}

/// Sequence number of the newest event (use as a mark; call `start` first).
pub fn mark() -> u64 {
    log().lock().unwrap().seq
}

/// Events newer than `mark`, oldest first.
pub fn since(mark: u64) -> Vec<FgEvent> {
    log()
        .lock()
        .unwrap()
        .ev
        .iter()
        .filter(|e| e.seq > mark)
        .cloned()
        .collect()
}

/// Current foreground window (hwnd, pid); (0, 0) when none.
pub fn foreground() -> (u64, u32) {
    unsafe {
        let h = GetForegroundWindow();
        if h.0.is_null() {
            return (0, 0);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        (h.0 as usize as u64, pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mark_and_since_are_monotonic() {
        let m = mark();
        assert!(since(m).is_empty());
        {
            let mut l = log().lock().unwrap();
            l.seq += 1;
            let seq = l.seq;
            l.ev.push_back(FgEvent {
                seq,
                hwnd: 1,
                pid: 2,
                at: Instant::now(),
            });
        }
        let v = since(m);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].pid, 2);
    }
}
