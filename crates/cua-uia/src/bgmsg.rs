//! Background delivery (never foreground, never SendInput, never SetFocus).
//! Window messages go to the control's OWN HWND (input to the control itself, not a parent notification);
//! identity (pid, root, class) is checked before posting. Whether the app really reacted is decided by the
//! caller's `expect` (independent oracle in the tests), never by this module.

use crate::winutil::*;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    IsWindowEnabled, MapVirtualKeyW, MAPVK_VK_TO_VSC,
};
use windows::Win32::UI::WindowsAndMessaging::*;

static BG: AtomicBool = AtomicBool::new(false);

/// Set for the duration of one background act (the worker is single-threaded).
pub fn set_background(on: bool) {
    BG.store(on, Ordering::SeqCst);
}
const NOACT: isize = 0x0800_0000;

/// One journaled style change: enough to undo it after a crash.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct JournalEntry {
    pub hwnd: u64,
    pub pid: u32,
    pub orig_ex: i64,
}

/// Pure journal logic (file = JSON array of entries). Testable without any window.
pub mod journal {
    use super::JournalEntry;
    use std::path::Path;

    pub fn load(path: &Path) -> Vec<JournalEntry> {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(path: &Path, v: &[JournalEntry]) {
        if v.is_empty() {
            let _ = std::fs::remove_file(path);
        } else if let Ok(t) = serde_json::to_string(v) {
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, t).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }
    pub fn add(path: &Path, e: JournalEntry) {
        let mut v = load(path);
        v.retain(|x| x.hwnd != e.hwnd);
        v.push(e);
        save(path, &v);
    }
    pub fn remove(path: &Path, hwnd: u64) {
        let mut v = load(path);
        v.retain(|x| x.hwnd != hwnd);
        save(path, &v);
    }
    /// Restore every journaled entry whose window still exists with the same pid.
    /// `pid_of(hwnd)` -> Some(pid) if the window exists; `restore(entry)` undoes the style.
    /// Entries for dead windows / reused handles are dropped. Returns the number restored.
    pub fn recover(
        path: &Path,
        pid_of: &dyn Fn(u64) -> Option<u32>,
        restore: &mut dyn FnMut(&JournalEntry),
    ) -> usize {
        let v = load(path);
        let mut n = 0;
        for e in &v {
            if pid_of(e.hwnd) == Some(e.pid) {
                restore(e);
                n += 1;
            }
        }
        let _ = std::fs::remove_file(path);
        n
    }
}

/// Default journal location: next to the running executable.
pub fn journal_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("CUA_NOACT_JOURNAL") {
        return p.into();
    }
    std::env::current_exe()
        .map(|p| p.with_file_name("noact_journal.json"))
        .unwrap_or_else(|_| "noact_journal.json".into())
}

/// Set GWL_EXSTYLE with a real success check (prev == 0 is a valid value; failure = 0 AND last-error != 0).
fn set_exstyle(h: HWND, v: isize) -> Option<isize> {
    unsafe {
        SetLastError_zero();
        let prev = SetWindowLongPtrW(h, GWL_EXSTYLE, v);
        if prev == 0 && windows::Win32::Foundation::GetLastError().0 != 0 {
            None
        } else {
            Some(prev)
        }
    }
}

/// Top-level root of any hwnd (a child control resolves to its window).
pub fn root_of(h: HWND) -> HWND {
    unsafe {
        let r = GetAncestor(h, GA_ROOT);
        if r.0.is_null() {
            h
        } else {
            r
        }
    }
}

/// Undo journaled style changes left by a killed process (call once at daemon start).
pub fn recover_journal() -> usize {
    let path = journal_path();
    journal::recover(
        &path,
        &|h| {
            let hw = crate::winutil::hwnd_of(h);
            crate::winutil::window_exists(hw).then(|| crate::winutil::window_pid(hw))
        },
        &mut |e| unsafe {
            let hw = crate::winutil::hwnd_of(e.hwnd);
            let cur = GetWindowLongPtrW(hw, GWL_EXSTYLE);
            // only clear the bit we set; keep any other style the app changed meanwhile
            if e.orig_ex as isize & NOACT == 0 {
                set_exstyle(hw, cur & !NOACT);
            }
        },
    )
}

static ACTIVE: std::sync::Mutex<Vec<(u64, u32, isize)>> = std::sync::Mutex::new(Vec::new());

/// Background delivery: a temporary WS_EX_NOACTIVATE on the TOP-LEVEL root of the target for the duration of
/// one step (act + verification + settle). Some toolkits (WPF) activate their window as a side effect of a UIA
/// pattern call; the style stops that. Journaled before the change so a crash cannot leave it on forever;
/// refcounted so overlapping steps on one window restore only once. Restored on drop.
pub struct NoActivateGuard {
    hwnd: u64,
    held: bool,
}
impl NoActivateGuard {
    pub fn new(h: HWND) -> Self {
        let none = Self {
            hwnd: 0,
            held: false,
        };
        if h.0.is_null() {
            return none;
        }
        let root = root_of(h);
        let key = crate::winutil::hwnd_u64(root);
        let mut act = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = act.iter_mut().find(|e| e.0 == key) {
            e.1 += 1;
            return Self {
                hwnd: key,
                held: true,
            };
        }
        unsafe {
            if !crate::winutil::window_exists(root) {
                return none;
            }
            let cur = GetWindowLongPtrW(root, GWL_EXSTYLE);
            if cur & NOACT != 0 {
                return none; // app already has it: nothing to change, nothing to restore
            }
            journal::add(
                &journal_path(),
                JournalEntry {
                    hwnd: key,
                    pid: crate::winutil::window_pid(root),
                    orig_ex: cur as i64,
                },
            );
            if set_exstyle(root, cur | NOACT).is_none() {
                journal::remove(&journal_path(), key);
                return none;
            }
        }
        act.push((key, 1, 0));
        Self {
            hwnd: key,
            held: true,
        }
    }
}
#[allow(non_snake_case)]
fn SetLastError_zero() {
    unsafe { windows::Win32::Foundation::SetLastError(windows::Win32::Foundation::WIN32_ERROR(0)) }
}
impl Drop for NoActivateGuard {
    fn drop(&mut self) {
        if !self.held {
            return;
        }
        let mut act = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(i) = act.iter().position(|e| e.0 == self.hwnd) else {
            return;
        };
        act[i].1 -= 1;
        if act[i].1 > 0 {
            return;
        }
        act.remove(i);
        let root = crate::winutil::hwnd_of(self.hwnd);
        if crate::winutil::window_exists(root) {
            unsafe {
                let cur = GetWindowLongPtrW(root, GWL_EXSTYLE);
                set_exstyle(root, cur & !NOACT);
            }
        }
        journal::remove(&journal_path(), self.hwnd);
    }
}

pub fn is_background() -> bool {
    BG.load(Ordering::SeqCst)
}

fn mk_lparam(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF)) as isize)
}

/// Deepest HWND-backed child of `root` at a screen point (ChildWindowFromPointEx, descending).
pub fn hwnd_at(root: HWND, sx: i32, sy: i32) -> HWND {
    let mut cur = root;
    unsafe {
        for _ in 0..16 {
            let mut p = POINT { x: sx, y: sy };
            if !ScreenToClient(cur, &mut p).as_bool() {
                break;
            }
            let c = ChildWindowFromPointEx(
                cur,
                p,
                CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT,
            );
            if c.0.is_null() || c == cur {
                break;
            }
            cur = c;
        }
    }
    cur
}

fn same_app(target: HWND, root: HWND, pid: u32) -> Result<(), String> {
    if window_pid(target) != pid {
        return Err("blocked:pid_mismatch".into());
    }
    let r = unsafe { GetAncestor(target, GA_ROOT) };
    if target != root && r != root {
        return Err("blocked:target_not_in_window".into());
    }
    Ok(())
}

fn usable(root: HWND) -> Result<(), String> {
    unsafe {
        if IsIconic(root).as_bool() {
            return Err("blocked:needs_foreground".into());
        }
        Ok(())
    }
}

/// Posted left click at a screen point. Returns the class of the control that received it.
pub fn post_click(
    root: HWND,
    pid: u32,
    sx: i32,
    sy: i32,
    own_hwnd: Option<HWND>,
) -> Result<String, String> {
    usable(root)?;
    let target = match own_hwnd {
        Some(h) if !h.0.is_null() => h,
        _ => hwnd_at(root, sx, sy),
    };
    same_app(target, root, pid)?;
    // WPF draws everything into one HwndSource: no element-level HWND, so a posted message cannot be attributed
    let cls = class_name(target);
    if cls.starts_with("HwndWrapper") {
        return Err("blocked:needs_foreground".into());
    }
    unsafe {
        if !IsWindowEnabled(target).as_bool() {
            return Err("blocked:target_window_disabled".into());
        }
        let mut p = POINT { x: sx, y: sy };
        let _ = ScreenToClient(target, &mut p);
        let lp = mk_lparam(p.x, p.y);
        PostMessageW(Some(target), WM_MOUSEMOVE, WPARAM(0), lp)
            .map_err(|e| format!("blocked:post_failed:{e}"))?;
        PostMessageW(Some(target), WM_LBUTTONDOWN, WPARAM(1), lp)
            .map_err(|e| format!("blocked:post_failed:{e}"))?;
        PostMessageW(Some(target), WM_LBUTTONUP, WPARAM(0), lp)
            .map_err(|e| format!("blocked:post_failed:{e}"))?;
    }
    Ok(cls)
}

/// WM_CHAR per UTF-16 unit to the control's own HWND.
pub fn post_text(root: HWND, pid: u32, target: HWND, text: &str) -> Result<(), String> {
    usable(root)?;
    same_app(target, root, pid)?;
    unsafe {
        if !IsWindowEnabled(target).as_bool() {
            return Err("blocked:target_window_disabled".into());
        }
        if is_edit_class(target) {
            // append semantics: caret to the end (EM_SETSEL -1,-1), posted in order before the characters
            let _ = PostMessageW(
                Some(target),
                0x00B1,
                WPARAM(0x7FFF_FFFE),
                LPARAM(0x7FFF_FFFE),
            );
        }
        for c in text.encode_utf16() {
            PostMessageW(Some(target), WM_CHAR, WPARAM(c as usize), LPARAM(1))
                .map_err(|e| format!("blocked:post_failed:{e}"))?;
        }
    }
    Ok(())
}

/// A key sequence of unmodified keys ("Right Right F5") posted to the control's own hwnd, in order. Apps read modifier
/// state through GetKeyState, which a posted message cannot set: any chord that needs a modifier is refused as
/// `needs_foreground` BEFORE anything is posted (all-or-nothing).
pub fn post_key(root: HWND, pid: u32, target: HWND, keys: &str) -> Result<(), String> {
    usable(root)?;
    same_app(target, root, pid)?;
    let Some(seq) = crate::input::parse_sequence(keys) else {
        return Err("bad_keys".into());
    };
    if seq
        .iter()
        .any(|c| c.len() != 1 || crate::input::is_modifier(c[0]))
    {
        return Err("blocked:needs_foreground".into());
    }
    unsafe {
        for c in &seq {
            let vk = c[0] as u32;
            let sc = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
            let ext = if crate::input::is_extended(c[0]) {
                1isize << 24
            } else {
                0
            };
            let down = 1isize | ((sc as isize) << 16) | ext;
            let up = down | (0xC000_0000u32 as isize);
            PostMessageW(Some(target), WM_KEYDOWN, WPARAM(vk as usize), LPARAM(down))
                .map_err(|e| format!("blocked:post_failed:{e}"))?;
            PostMessageW(Some(target), WM_KEYUP, WPARAM(vk as usize), LPARAM(up))
                .map_err(|e| format!("blocked:post_failed:{e}"))?;
        }
    }
    Ok(())
}

/// True for the stock Win32 / WinForms button class (push button, check box, radio): BM_CLICK is handled by the
/// button itself and, unlike a posted WM_LBUTTONDOWN, does not make the app call SetFocus (measured: bench/m7_control.py).
pub fn is_button_class(h: HWND) -> bool {
    let c = class_name(h).to_lowercase();
    c == "button" || c.contains(".button.")
}

pub fn post_bm_click(root: HWND, pid: u32, target: HWND) -> Result<(), String> {
    usable(root)?;
    same_app(target, root, pid)?;
    unsafe {
        if !IsWindowEnabled(target).as_bool() {
            return Err("blocked:target_window_disabled".into());
        }
        PostMessageW(Some(target), BM_CLICK, WPARAM(0), LPARAM(0))
            .map_err(|e| format!("blocked:post_failed:{e}"))
    }
}

pub fn is_edit_class(h: HWND) -> bool {
    let c = class_name(h).to_lowercase();
    c == "edit" || c.contains(".edit.")
}

/// Stock RichEdit (RICHEDIT50W, RichEdit20W, ...): its UIA Value provider reports the final paragraph mark (e.g. "hello" plus CR);
/// the control's own WM_GETTEXT does not, so Value is read from the control itself (dev#10).
pub fn is_richedit_class(h: HWND) -> bool {
    class_name(h).to_lowercase().starts_with("richedit")
}

/// WM_SETTEXT to the edit control's own HWND (the control itself raises its change notification; the caller's
/// `expect` / the fixture oracle decides whether the app really took the text).
pub fn set_text(root: HWND, pid: u32, target: HWND, text: &str) -> Result<(), String> {
    usable(root)?;
    same_app(target, root, pid)?;
    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if !IsWindowEnabled(target).as_bool() {
            return Err("blocked:target_window_disabled".into());
        }
        let mut res = 0usize;
        let r = SendMessageTimeoutW(
            target,
            WM_SETTEXT,
            WPARAM(0),
            LPARAM(PCWSTR(w.as_ptr()).0 as isize),
            SMTO_ABORTIFHUNG,
            2000,
            Some(&mut res),
        );
        if r.0 == 0 {
            return Err("set_text_timeout".into());
        }
    }
    Ok(())
}

/// Full text of a stock Edit control through its own hwnd (WM_GETTEXTLENGTH + WM_GETTEXT, a read; no input, no focus).
/// Used only to complete a UIA Value read that the MSAA proxy truncated at 4096 UTF-16 units.
pub fn get_text(h: HWND) -> Option<String> {
    let n = smsg(h, 0x000E, 0, 0).ok()?;
    if !(0..=(1 << 22)).contains(&n) {
        return None;
    }
    let mut buf = vec![0u16; n as usize + 2];
    let got = smsg(h, 0x000D, n as usize + 1, buf.as_mut_ptr() as isize).ok()?;
    if got < 0 || got as usize > n as usize {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..got as usize]))
}

pub fn is_combo_class(h: HWND) -> bool {
    let c = class_name(h).to_lowercase();
    c == "combobox" || c.contains(".combobox.")
}

pub fn is_listbox_class(h: HWND) -> bool {
    let c = class_name(h).to_lowercase();
    c == "listbox" || c.contains(".listbox.")
}

pub fn is_trackbar_class(h: HWND) -> bool {
    let c = class_name(h).to_lowercase();
    c.contains("trackbar")
}

/// TBM_GETPOS of a stock trackbar (a read on its own hwnd).
pub fn trackbar_pos(h: HWND) -> Option<i32> {
    smsg(h, 0x0400, 0, 0).ok().map(|v| v as i32)
}

/// Trackbar through its OWN keyboard handling (no parent notification is synthesised, no focus, works while the window
/// is minimized): silent TBM_SETPOS to a neighbour of the target (no notification), then ONE posted arrow key to the
/// trackbar's hwnd; the control moves the thumb and notifies its parent itself (measured on the WordPad zoom slider,
/// bench/m11_zoom_probe.py: EM_GETZOOM + status text follow, fg unchanged). If the thumb does not land on `pos` the
/// original position is restored silently and an error is returned.
pub fn set_trackbar_key(root: HWND, pid: u32, target: HWND, pos: i32) -> Result<(), String> {
    if unsafe { !IsWindow(Some(root)).as_bool() } {
        return Err("blocked:target_not_in_window".into());
    }
    same_app(target, root, pid)?;
    if unsafe { !IsWindowEnabled(target).as_bool() } {
        return Err("blocked:target_window_disabled".into());
    }
    let vert = (unsafe { GetWindowLongW(target, GWL_STYLE) } & 0x2) != 0;
    let (lo, hi) = (
        smsg(target, 0x0401, 0, 0)? as i32,
        smsg(target, 0x0402, 0, 0)? as i32,
    );
    if pos < lo || pos > hi {
        return Err("range_value_out_of_range".into());
    }
    let line = (smsg(target, 0x0418, 0, 0)? as i32).max(1); // TBM_GETLINESIZE
    let orig = smsg(target, 0x0400, 0, 0)? as i32;
    if orig == pos {
        return Ok(());
    }
    // pre-position one line step away from the target, on the side the arrow key will move from
    let (pre, vk) = if pos - line >= lo {
        (pos - line, if vert { 0x28usize } else { 0x27 }) // from below: Right / Down increases
    } else if pos + line <= hi {
        (pos + line, if vert { 0x26usize } else { 0x25 })
    } else {
        return Err("blocked:needs_foreground".into());
    };
    // Vertical trackbars: Up decreases the value unless TBS_REVERSED; the landing check below catches any mismatch.
    if pre != orig {
        smsg(target, 0x0405, 0, pre as isize)?; // TBM_SETPOS, no redraw, no notification
    }
    unsafe {
        let sc = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC);
        let down = 1isize | ((sc as isize) << 16);
        let up = down | (0xC000_0000u32 as isize);
        let r1 = PostMessageW(Some(target), WM_KEYDOWN, WPARAM(vk), LPARAM(down));
        let r2 = PostMessageW(Some(target), WM_KEYUP, WPARAM(vk), LPARAM(up));
        if r1.is_err() || r2.is_err() {
            let _ = smsg(target, 0x0405, 1, orig as isize);
            return Err("failed:post_failed".into());
        }
    }
    // Wait until the control/app reacts: the thumb leaves `pre` (WordPad: lands on `pos`; Paint: its own discrete zoom level).
    let t0 = std::time::Instant::now();
    let mut cur = pre;
    let mut moved = false;
    while t0.elapsed().as_millis() < 500 {
        cur = smsg(target, 0x0400, 0, 0)? as i32;
        if cur == pos {
            return Ok(());
        }
        if cur != pre {
            moved = true;
            std::thread::sleep(std::time::Duration::from_millis(40)); // let the app finish its own re-position
            cur = smsg(target, 0x0400, 0, 0)? as i32;
            if cur == pos {
                return Ok(());
            }
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if !moved {
        // The app ignored the key: the thumb still shows our silent pre-position, which the app never saw -> restore it.
        let _ = smsg(target, 0x0405, 1, orig as isize);
        return Err("failed:trackbar_not_landed".into());
    }
    // The app moved the thumb itself to a position that is not `pos` (Paint: the zoom slider is a ladder of discrete levels
    // that ignores the silent pre-position and steps one level per key). Continue with the app's own key handling, one key
    // at a time, reading the thumb after each step, while we are approaching `pos`; the thumb is never moved silently here.
    let (inc, dec) = if vert {
        (0x28usize, 0x26usize)
    } else {
        (0x27, 0x25)
    };
    let step = |vk: usize| -> Result<Option<i32>, String> {
        let before = smsg(target, 0x0400, 0, 0)? as i32;
        post_vk(target, vk)?;
        let t = std::time::Instant::now();
        while t.elapsed().as_millis() < 300 {
            let p = smsg(target, 0x0400, 0, 0)? as i32;
            if p != before {
                std::thread::sleep(std::time::Duration::from_millis(40));
                return Ok(Some(smsg(target, 0x0400, 0, 0)? as i32));
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Ok(None)
    };
    let mut keys = 1u32; // keys already sent in this call
    let mut overshoot = false;
    while cur != pos && keys < 64 {
        let want_up = pos > cur;
        match step(if want_up { inc } else { dec })? {
            Some(p) => {
                keys += 1;
                if (want_up && p > pos) || (!want_up && p < pos) {
                    cur = p;
                    overshoot = true;
                    break;
                }
                cur = p;
            }
            None => break, // end of the ladder
        }
    }
    if cur == pos {
        return Ok(());
    }
    // Not representable (between two levels) or unreachable: walk back to the original position with the same keys.
    let mut back = 0;
    while cur != orig && back < 64 {
        let up = orig > cur;
        match step(if up { inc } else { dec })? {
            Some(p) => cur = p,
            None => break,
        }
        back += 1;
    }
    if cur != orig {
        return Err("failed:trackbar_state_uncertain".into());
    }
    Err(if overshoot {
        "failed:trackbar_value_not_representable".into()
    } else {
        "failed:trackbar_not_landed".into()
    })
}

fn post_vk(target: HWND, vk: usize) -> Result<(), String> {
    unsafe {
        let sc = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC);
        let down = 1isize | ((sc as isize) << 16);
        let up = down | (0xC000_0000u32 as isize);
        PostMessageW(Some(target), WM_KEYDOWN, WPARAM(vk), LPARAM(down))
            .map_err(|_| "failed:post_failed".to_string())?;
        PostMessageW(Some(target), WM_KEYUP, WPARAM(vk), LPARAM(up))
            .map_err(|_| "failed:post_failed".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_flag_blocks_every_sendinput_path() {
        set_background(true);
        let h = HWND(std::ptr::null_mut());
        assert_eq!(
            crate::input::type_text(h, 1, "x").unwrap_err().0,
            "needs_foreground"
        );
        assert_eq!(
            crate::input::shortcut(h, 1, "ctrl+a").unwrap_err().0,
            "needs_foreground"
        );
        assert_eq!(
            crate::input::click_point(h, 1, 0, 0).unwrap_err().0,
            "needs_foreground"
        );
        assert_eq!(
            crate::input::drag_points(h, 1, 0, 0, 1, 1).unwrap_err().0,
            "needs_foreground"
        );
        set_background(false);
        assert!(!is_background());
    }
}

#[cfg(test)]
mod journal_tests {
    use super::journal::*;
    use super::JournalEntry;

    fn tmp(n: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("cua_jt_{}_{}.json", std::process::id(), n))
    }
    #[test]
    fn add_remove_roundtrip() {
        let p = tmp("a");
        add(
            &p,
            JournalEntry {
                hwnd: 1,
                pid: 10,
                orig_ex: 5,
            },
        );
        add(
            &p,
            JournalEntry {
                hwnd: 2,
                pid: 11,
                orig_ex: 6,
            },
        );
        add(
            &p,
            JournalEntry {
                hwnd: 1,
                pid: 10,
                orig_ex: 7,
            },
        ); // replaces
        assert_eq!(load(&p).len(), 2);
        remove(&p, 1);
        assert_eq!(
            load(&p),
            vec![JournalEntry {
                hwnd: 2,
                pid: 11,
                orig_ex: 6
            }]
        );
        remove(&p, 2);
        assert!(!p.exists());
    }
    #[test]
    fn recover_only_same_pid() {
        let p = tmp("b");
        add(
            &p,
            JournalEntry {
                hwnd: 1,
                pid: 10,
                orig_ex: 5,
            },
        ); // alive, same pid
        add(
            &p,
            JournalEntry {
                hwnd: 2,
                pid: 11,
                orig_ex: 6,
            },
        ); // handle reused by other pid
        add(
            &p,
            JournalEntry {
                hwnd: 3,
                pid: 12,
                orig_ex: 7,
            },
        ); // window gone
        let mut got = vec![];
        let n = recover(
            &p,
            &|h| match h {
                1 => Some(10),
                2 => Some(99),
                _ => None,
            },
            &mut |e| got.push(e.hwnd),
        );
        assert_eq!(n, 1);
        assert_eq!(got, vec![1]);
        assert!(!p.exists());
    }
}

fn smsg(h: HWND, m: u32, w: usize, l: isize) -> Result<isize, String> {
    let mut res = 0usize;
    unsafe {
        let r = SendMessageTimeoutW(
            h,
            m,
            WPARAM(w),
            LPARAM(l),
            SMTO_ABORTIFHUNG,
            1000,
            Some(&mut res),
        );
        if r.0 == 0 {
            return Err("blocked:send_timeout".into());
        }
    }
    Ok(res as isize)
}

/// Background selection of one item of a stock single-select ListBox / DROPDOWNLIST ComboBox without focus, capture,
/// parent notification or physical input. Silent pre-position (LB/CB_SETCURSEL to a neighbour, no notification), then
/// ONE posted VK_UP/VK_DOWN to the control's own hwnd: the control moves the selection and raises SELCHANGE itself
/// (measured: bench/m5_listprobe.py, exactly one SelectedIndexChanged, fg/focus unchanged, visible and minimized).
/// If the selection does not land on the target the original selection is restored and an error is returned.
pub fn pick_item(root: HWND, pid: u32, target: HWND, item: &str) -> Result<(), String> {
    // Unlike posted clicks (which need a laid-out, visible client area), control-level messages work for a minimized
    // window too, so IsIconic is deliberately not a refusal here.
    if unsafe { !IsWindow(Some(root)).as_bool() } {
        return Err("blocked:target_not_in_window".into());
    }
    same_app(target, root, pid)?;
    if unsafe { !IsWindowEnabled(target).as_bool() } {
        return Err("blocked:target_window_disabled".into());
    }
    let combo = is_combo_class(target);
    if !combo && !is_listbox_class(target) {
        return Err("blocked:needs_foreground".into());
    }
    let (count_m, text_m, len_m, get_m, set_m) = if combo {
        (0x146u32, 0x148u32, 0x149u32, 0x147u32, 0x14Eu32)
    } else {
        (0x18Bu32, 0x189u32, 0x18Au32, 0x188u32, 0x186u32)
    };
    let style = unsafe { GetWindowLongW(target, GWL_STYLE) } as u32;
    if combo {
        if style & 3 != 3 || smsg(target, 0x157, 0, 0)? != 0 {
            return Err("blocked:needs_foreground".into()); // editable or already dropped down
        }
    } else if style & (0x8 | 0x800 | 0x400) != 0 {
        return Err("blocked:needs_foreground".into()); // multi-select / WANTKEYBOARDINPUT
    }
    let n = smsg(target, count_m, 0, 0)?;
    let want = crate::norm(item);
    let mut idx: Option<isize> = None;
    for i in 0..n {
        let len = smsg(target, len_m, i as usize, 0)?;
        if !(0..4096).contains(&len) {
            continue;
        }
        let mut buf = vec![0u16; len as usize + 2];
        smsg(target, text_m, i as usize, buf.as_mut_ptr() as isize)?;
        let s = String::from_utf16_lossy(&buf[..len as usize]);
        if crate::norm(&s) == want {
            if idx.is_some() {
                return Err("blocked:ambiguous_item".into());
            }
            idx = Some(i);
        }
    }
    let Some(t) = idx else {
        return Err("item_not_found".into());
    };
    let orig = smsg(target, get_m, 0, 0)?;
    if orig == t {
        return Ok(());
    }
    let adj = orig >= 0 && (orig - t).abs() == 1;
    let (pre, vk) = if adj {
        (None, if t > orig { 0x28usize } else { 0x26 })
    } else if t > 0 {
        (Some(t - 1), 0x28)
    } else {
        (Some(t + 1), 0x26)
    };
    if n < 2 {
        return Err("blocked:needs_foreground".into());
    }
    if let Some(p) = pre {
        smsg(target, set_m, p as usize, 0)?;
    }
    if !combo {
        // Bring the target row fully into view first: a key that moves the selection to a clipped row makes the
        // ListBox run its scroll animation inside the key handler (~370 ms measured); LB_SETTOPINDEX is instant.
        let top = smsg(target, 0x18E, 0, 0)?; // LB_GETTOPINDEX
        let ih = smsg(target, 0x1A1, 0, 0)?.max(1); // LB_GETITEMHEIGHT
        let mut rc = windows::Win32::Foundation::RECT::default();
        unsafe {
            let _ = GetClientRect(target, &mut rc);
        }
        let rows = ((rc.bottom - rc.top) as isize / ih).max(1);
        let hi = t.max(pre.unwrap_or(t));
        let lo = t.min(pre.unwrap_or(t));
        if lo < top || hi > top + rows - 1 {
            smsg(target, 0x197, (lo - rows / 2).max(0) as usize, 0)?; // LB_SETTOPINDEX
        }
    }

    unsafe {
        let sc = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC);
        let down = 1isize | ((sc as isize) << 16);
        let up = down | (0xC000_0000u32 as isize);
        let r1 = PostMessageW(Some(target), WM_KEYDOWN, WPARAM(vk), LPARAM(down));
        let r2 = PostMessageW(Some(target), WM_KEYUP, WPARAM(vk), LPARAM(up));
        if r1.is_err() || r2.is_err() {
            let _ = smsg(target, set_m, orig as usize, 0);
            return Err("failed:post_failed".into());
        }
    }
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_millis() < 500 {
        if smsg(target, get_m, 0, 0)? == t {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let _ = smsg(target, set_m, orig as usize, 0); // roll back (silent)
    Err("failed:selection_not_applied".into())
}
