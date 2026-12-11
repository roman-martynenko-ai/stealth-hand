//! Out-of-context WinEvent hooks (spec 4.1) on a dedicated thread with a message loop, one hook per
//! target process. Events feed generation counters that invalidate the resolve caches:
//! * `structural` - CREATE / DESTROY / SHOW / HIDE / REORDER (any of them may add or remove nodes),
//! * `other` - events that cannot be mapped to one HWND-backed node (conservative global invalidation),
//! * `dirty` - HWNDs whose NAMECHANGE arrived (the cached node is re-read, the cache survives).
//!   STATECHANGE / VALUECHANGE / LOCATIONCHANGE are counted in `total` only: they never change the
//!   identity keys the caches match on (cached candidates are always re-read live before use).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Structure events attributable to one HWND: (seq, hwnd, GA_ROOT, GA_ROOTOWNER).
#[derive(Default)]
struct ScopedLog {
    seq: u64,
    pruned: u64,
    log: std::collections::VecDeque<(u64, isize, isize, isize)>,
}

#[derive(Default)]
pub struct PidEv {
    scoped: Mutex<ScopedLog>,
    /// bumped by events that can complete a pending postcondition (value/name/selection/state change); early-wake source
    pub wake: Mutex<u64>,
    pub wake_cv: std::sync::Condvar,
    pub structural: AtomicU64,
    pub other: AtomicU64,
    pub total: AtomicU64,
    pub dirty: Mutex<Vec<isize>>,
}

impl PidEv {
    pub fn scoped_seq(&self) -> u64 {
        self.scoped.lock().unwrap().seq
    }
    fn push_scoped(&self, h: isize, root: isize, owner: isize) {
        let mut g = self.scoped.lock().unwrap();
        g.seq += 1;
        let q = g.seq;
        g.log.push_back((q, h, root, owner));
        if g.log.len() > 2048 {
            if let Some((o, ..)) = g.log.pop_front() {
                g.pruned = o;
            }
        }
    }
    /// True when a scoped structure event after `since` can touch the entry rooted at `scope` whose nodes
    /// own the window handles `members`: the event window is the scope, one of its members, or lives in the
    /// scope's window tree (root / root owner). Events from other top-level windows of the process do not.
    pub fn scoped_relevant(&self, since: u64, scope: isize, members: &[isize]) -> bool {
        let g = self.scoped.lock().unwrap();
        if since < g.pruned {
            return true;
        }
        g.log
            .iter()
            .rev()
            .take_while(|(q, ..)| *q > since)
            .any(|(_, h, root, owner)| {
                *h == scope || *root == scope || *owner == scope || members.contains(h)
            })
    }
    pub fn wake_seq(&self) -> u64 {
        *self.wake.lock().unwrap()
    }
    /// Wait until an early-wake event arrived after `seen` (true) or `timeout` elapsed (false).
    pub fn wait_wake(&self, seen: u64, timeout: std::time::Duration) -> bool {
        let g = self.wake.lock().unwrap();
        let (g, _) = self
            .wake_cv
            .wait_timeout_while(g, timeout, |w| *w == seen)
            .unwrap();
        *g != seen
    }
}

type Reg = Mutex<HashMap<u32, Arc<PidEv>>>;
static REG: OnceLock<Reg> = OnceLock::new();
static TID: AtomicU32 = AtomicU32::new(0);
type RegReq = (u32, Sender<bool>);
static TX: OnceLock<Mutex<Sender<RegReq>>> = OnceLock::new();

static FENCES: OnceLock<Mutex<Vec<Sender<()>>>> = OnceLock::new();
fn fences() -> &'static Mutex<Vec<Sender<()>>> {
    FENCES.get_or_init(|| Mutex::new(Vec::new()))
}

/// Event barrier replacing a blind quiet period: returns once the hook thread has dispatched every
/// WinEvent that was queued before the call (false on timeout or when no hook thread exists).
pub fn fence(timeout: std::time::Duration) -> bool {
    if TX.get().is_none() {
        return false;
    }
    let (tx, rx) = channel();
    fences().lock().unwrap().push(tx);
    unsafe {
        if PostThreadMessageW(TID.load(Ordering::SeqCst), WM_APP + 1, WPARAM(0), LPARAM(0)).is_err()
        {
            return false;
        }
    }
    rx.recv_timeout(timeout).is_ok()
}

fn reg() -> &'static Reg {
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe extern "system" fn cb(
    _h: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    idobject: i32,
    idchild: i32,
    _thread: u32,
    _time: u32,
) {
    // caret / cursor objects are not UIA nodes: their create/destroy/show/hide churn (every text change in
    // an edit control) must not invalidate the structure caches
    if idobject == OBJID_CARET.0 || idobject == OBJID_CURSOR.0 {
        return;
    }
    let map = reg().lock().unwrap();
    let mut pid = 0u32;
    if !hwnd.0.is_null() {
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    }
    let targets: Vec<Arc<PidEv>> = match map.get(&pid) {
        Some(p) => vec![p.clone()],
        None => map.values().cloned().collect(), // window already gone / no hwnd: conservative
    };
    for p in targets {
        p.total.fetch_add(1, Ordering::SeqCst);
        match event {
            EVENT_OBJECT_CREATE | EVENT_OBJECT_DESTROY | EVENT_OBJECT_SHOW | EVENT_OBJECT_HIDE
            | EVENT_OBJECT_REORDER => {
                // an HWND-backed object with a live window: attribute it to that window tree (scoped
                // invalidation). Anything else, or a window already gone, stays a global invalidation.
                let root = if !hwnd.0.is_null()
                    && idchild == 0
                    && (idobject == OBJID_CLIENT.0 || idobject == OBJID_WINDOW.0)
                {
                    unsafe { GetAncestor(hwnd, GA_ROOT) }
                } else {
                    HWND::default()
                };
                if root.0.is_null() || std::env::var_os("CUA_NO_SCOPED").is_some() {
                    p.structural.fetch_add(1, Ordering::SeqCst);
                } else {
                    let owner = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
                    p.push_scoped(hwnd.0 as isize, root.0 as isize, owner.0 as isize);
                }
            }
            EVENT_OBJECT_VALUECHANGE
            | EVENT_OBJECT_STATECHANGE
            | EVENT_OBJECT_SELECTION
            | EVENT_OBJECT_SELECTIONADD
            | EVENT_OBJECT_SELECTIONREMOVE
            | EVENT_OBJECT_SELECTIONWITHIN => {
                *p.wake.lock().unwrap() += 1;
                p.wake_cv.notify_all();
            }
            EVENT_OBJECT_NAMECHANGE => {
                *p.wake.lock().unwrap() += 1;
                p.wake_cv.notify_all();
                if !hwnd.0.is_null()
                    && idchild == 0
                    && (idobject == OBJID_CLIENT.0 || idobject == OBJID_WINDOW.0)
                {
                    p.dirty.lock().unwrap().push(hwnd.0 as isize);
                } else {
                    p.other.fetch_add(1, Ordering::SeqCst);
                }
            }
            _ => {}
        }
    }
}

fn start_thread() {
    let (tx, rx) = channel::<(u32, Sender<bool>)>();
    let (ready_tx, ready_rx) = channel::<()>();
    std::thread::spawn(move || unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); // create the queue
        TID.store(GetCurrentThreadId(), Ordering::SeqCst);
        let _ = ready_tx.send(());
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_APP + 1 {
                // fence: every WinEvent queued before this marker has been dispatched by now
                for ack in std::mem::take(&mut *fences().lock().unwrap()) {
                    let _ = ack.send(());
                }
            } else if msg.message == WM_APP {
                while let Ok((pid, ack)) = rx.try_recv() {
                    let h = SetWinEventHook(
                        EVENT_OBJECT_CREATE,
                        EVENT_OBJECT_VALUECHANGE,
                        None,
                        Some(cb),
                        pid,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                    let _ = ack.send(!h.0.is_null());
                }
            }
        }
    });
    let _ = ready_rx.recv();
    let _ = TX.set(Mutex::new(tx));
}

/// Counters of the target process; installs the hook (blocking until it is active) on first use.
pub fn events_for(pid: u32) -> Option<Arc<PidEv>> {
    if let Some(p) = reg().lock().unwrap().get(&pid) {
        return Some(p.clone());
    }
    if TX.get().is_none() {
        start_thread();
    }
    let ev = Arc::new(PidEv::default());
    reg().lock().unwrap().insert(pid, ev.clone());
    let (ack_tx, ack_rx) = channel();
    TX.get()?.lock().unwrap().send((pid, ack_tx)).ok()?;
    unsafe {
        PostThreadMessageW(TID.load(Ordering::SeqCst), WM_APP, WPARAM(0), LPARAM(0)).ok()?;
    }
    if ack_rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap_or(false)
    {
        Some(ev)
    } else {
        reg().lock().unwrap().remove(&pid);
        None
    }
}
