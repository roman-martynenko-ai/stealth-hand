//! Win32 helpers: window enumeration with identity, process creation time, DWM cloaking.

use cua_protocol::WindowInfo;
use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn hwnd_of(v: u64) -> HWND {
    HWND(v as usize as *mut core::ffi::c_void)
}

pub fn hwnd_u64(h: HWND) -> u64 {
    h.0 as usize as u64
}

pub fn window_pid(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
    }
    pid
}

/// Process creation time as a 64-bit FILETIME; 0 when the process cannot be queried.
pub fn process_creation_time(pid: u32) -> u64 {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return 0;
        };
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok();
        let _ = CloseHandle(h);
        if ok {
            ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64
        } else {
            0
        }
    }
}

pub fn window_title(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn is_cloaked(h: HWND) -> bool {
    let mut v: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED,
            &mut v as *mut u32 as *mut core::ffi::c_void,
            4,
        )
        .is_ok()
            && v != 0
    }
}

pub fn window_info(h: HWND) -> WindowInfo {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    let pid = window_pid(h);
    WindowInfo {
        id: format!("w{}", hwnd_u64(h)),
        hwnd: hwnd_u64(h),
        pid,
        title: window_title(h),
        class_name: class_name(h),
        visible: unsafe { IsWindowVisible(h).as_bool() },
        minimized: unsafe { IsIconic(h).as_bool() },
        enabled: unsafe { IsWindowEnabled(h).as_bool() },
        foreground: unsafe { GetForegroundWindow() } == h,
        cloaked: is_cloaked(h),
        creation_time: process_creation_time(pid),
        rect: [r.left, r.top, r.right, r.bottom],
    }
}

unsafe extern "system" fn enum_cb(h: HWND, lp: LPARAM) -> BOOL {
    let v = &mut *(lp.0 as *mut Vec<HWND>);
    v.push(h);
    BOOL(1)
}

/// All visible top-level windows (the daemon filters them by policy before anything leaves it).
pub fn enum_windows() -> Vec<WindowInfo> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut v as *mut Vec<HWND> as isize));
    }
    v.into_iter()
        .filter(|h| unsafe { IsWindowVisible(*h).as_bool() })
        .map(window_info)
        .collect()
}

/// Visible top-level windows that belong to one of `pids` (info is built only for those: cheap).
pub fn enum_windows_for(pids: &[u32]) -> Vec<WindowInfo> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut v as *mut Vec<HWND> as isize));
    }
    v.into_iter()
        .filter(|h| unsafe { IsWindowVisible(*h).as_bool() } && pids.contains(&window_pid(*h)))
        .map(window_info)
        .collect()
}

pub fn window_exists(h: HWND) -> bool {
    unsafe { IsWindow(Some(h)).as_bool() }
}

/// Visible window of the same process that is owned by `owner` (a modal dialog), if any.
pub fn modal_of(owner: HWND) -> Option<WindowInfo> {
    let pid = window_pid(owner);
    enum_windows().into_iter().find(|w| {
        w.pid == pid && unsafe { GetWindow(hwnd_of(w.hwnd), GW_OWNER) }.ok() == Some(owner)
    })
}

/// GW_OWNER of a top-level window (0 when it has none).
pub fn owner_of(h: HWND) -> u64 {
    unsafe { GetWindow(h, GW_OWNER) }.map(hwnd_u64).unwrap_or(0)
}

/// True when `owner` is `h`'s owner or an owner further up the GW_OWNER chain.
pub fn owned_by(h: HWND, owner: u64) -> bool {
    let mut cur = owner_of(h);
    for _ in 0..8 {
        if cur == 0 {
            return false;
        }
        if cur == owner {
            return true;
        }
        cur = owner_of(hwnd_of(cur));
    }
    false
}

/// Visible top-level window of class `class` that belongs to process `pid` (e.g. a ComboLBox popup).
pub fn popup_of(pid: u32, class: &str) -> Option<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut v as *mut Vec<HWND> as isize));
    }
    v.into_iter().find(|h| unsafe {
        IsWindowVisible(*h).as_bool() && window_pid(*h) == pid && class_name(*h) == class
    })
}

/// Integrity RID of a process token (4096 low, 8192 medium, 12288 high, 16384 system); None when unreadable.
pub fn integrity_rid(pid: u32) -> Option<u32> {
    use windows::Win32::Security::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let proc = if pid == 0 {
            GetCurrentProcess()
        } else {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?
        };
        let mut tok = windows::Win32::Foundation::HANDLE::default();
        let ok = OpenProcessToken(proc, TOKEN_QUERY, &mut tok).is_ok();
        if pid != 0 {
            let _ = CloseHandle(proc);
        }
        if !ok {
            return None;
        }
        let mut n = 0u32;
        let _ = GetTokenInformation(tok, TokenIntegrityLevel, None, 0, &mut n);
        let mut buf = vec![0u8; n as usize];
        let r = GetTokenInformation(
            tok,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr() as *mut _),
            n,
            &mut n,
        );
        let _ = CloseHandle(tok);
        r.ok()?;
        let tml = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let sid = tml.Label.Sid;
        let cnt = *GetSidSubAuthorityCount(sid);
        if cnt == 0 {
            return None;
        }
        Some(*GetSidSubAuthority(sid, (cnt - 1) as u32))
    }
}

/// UIPI: SendInput from a lower-integrity process to a higher-integrity window is dropped by the system.
/// True when the target process runs at a higher integrity level than this one.
pub fn target_more_privileged(pid: u32) -> bool {
    match (integrity_rid(0), integrity_rid(pid)) {
        (Some(me), Some(t)) => t > me,
        _ => false,
    }
}

fn is_front(h: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        fg == h || GetAncestor(fg, GA_ROOT) == h
    }
}

/// Foreground delivery only (owner rule 11.12: allowed when needed, always marked by the caller):
/// bring the target root window to the front. No-op when it already is. First AttachThreadInput to the
/// current foreground thread (no synthetic input); if Windows' foreground lock still refuses, one ALT tap
/// lifts it. Returns whether the window is foreground afterwards.
pub fn bring_to_front(h: HWND) -> bool {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_MENU,
    };
    if !window_exists(h) {
        return false;
    }
    if is_front(h) {
        return true;
    }
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        let fg_tid = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != me && AttachThreadInput(me, fg_tid, true).as_bool();
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        if attached {
            let _ = AttachThreadInput(me, fg_tid, false);
        }
        for _ in 0..10 {
            if is_front(h) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let k = |up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_MENU,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                    ..Default::default()
                },
            },
        };
        SendInput(&[k(false), k(true)], std::mem::size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(h);
        for _ in 0..15 {
            if is_front(h) {
                // let the worker's human-activity check see our ALT tap as old input
                std::thread::sleep(std::time::Duration::from_millis(200));
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        false
    }
}

/// Full image path of a process (None when it cannot be opened/queried, e.g. a protected process).
pub fn process_image(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut n = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// Current foreground top-level window: (hwnd, pid, title).
pub fn foreground_window() -> Option<(u64, u32, String)> {
    let h = unsafe { GetForegroundWindow() };
    if h.0.is_null() {
        return None;
    }
    Some((hwnd_u64(h), window_pid(h), window_title(h)))
}

/// Distinct (pid, image path) of the processes that own a visible top-level window.
pub fn windowed_process_images() -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = Vec::new();
    for w in enum_windows() {
        if out.iter().any(|(p, _)| *p == w.pid) {
            continue;
        }
        if let Some(i) = process_image(w.pid) {
            out.push((w.pid, i));
        }
    }
    out
}
