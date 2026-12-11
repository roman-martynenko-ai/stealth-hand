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
