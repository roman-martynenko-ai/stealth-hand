//! Physical input via SendInput with identity / foreground / hit-test guards (spec 4.2, 8).
//! Only used when the daemon holds the single input lease and says `allow_physical`.

use crate::winutil::*;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug)]
pub struct Blocked(pub String);

fn b<T>(s: &str) -> Result<T, Blocked> {
    Err(Blocked(s.to_string()))
}

/// The window must be foreground (root) and belong to the allowed pid.
pub fn check_foreground(hwnd: HWND, pid: u32) -> Result<(), Blocked> {
    if crate::bgmsg::is_background() {
        return b("needs_foreground");
    }
    if window_pid(hwnd) != pid {
        return b("pid_mismatch");
    }
    // UIPI: the system silently drops injected input aimed at a higher-integrity window; refuse up front
    if target_more_privileged(pid) {
        return b("uipi_target_elevated");
    }
    let fg = unsafe { GetForegroundWindow() };
    if fg != hwnd && unsafe { GetAncestor(fg, GA_ROOT) } != hwnd {
        // allow a window of the same process (e.g. its own dialog) only if owned by the target
        if window_pid(fg) != pid {
            return b("not_foreground");
        }
    }
    Ok(())
}

/// Human activity pause: refuse when the user touched mouse/keyboard very recently
/// (after our own last injection).
pub fn human_active(last_own_tick: u32) -> bool {
    let mut lii = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        if !GetLastInputInfo(&mut lii).as_bool() {
            return false;
        }
        let now = GetTickCount();
        let idle = now.wrapping_sub(lii.dwTime);
        let since_own = now.wrapping_sub(last_own_tick);
        // user input newer than our last injection and within 150 ms
        idle < 150 && idle + 30 < since_own
    }
}

fn key(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn uni(c: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: c,
                dwFlags: KEYEVENTF_UNICODE
                    | if up {
                        KEYEVENTF_KEYUP
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send(v: &[INPUT]) -> Result<(), Blocked> {
    if crate::bgmsg::is_background() {
        return b("needs_foreground");
    }
    let n = unsafe { SendInput(v, std::mem::size_of::<INPUT>() as i32) };
    if n as usize != v.len() {
        return b("sendinput_partial_or_blocked");
    }
    Ok(())
}

/// Type Unicode text into the focused control of the (verified foreground) target window.
pub fn type_text(hwnd: HWND, pid: u32, text: &str) -> Result<(), Blocked> {
    check_foreground(hwnd, pid)?;
    let mut v = Vec::new();
    for c in text.encode_utf16() {
        v.push(uni(c, false));
        v.push(uni(c, true));
    }
    send(&v)
}

fn vk_of(name: &str) -> Option<u16> {
    let n = name.to_lowercase();
    Some(match n.as_str() {
        "ctrl" | "control" => 0x11,
        "shift" => 0x10,
        "alt" => 0x12,
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "home" => 0x24,
        "end" => 0x23,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "space" => 0x20,
        "pageup" | "pgup" | "prior" => 0x21,
        "pagedown" | "pgdn" | "next" => 0x22,
        "insert" | "ins" => 0x2D,
        // F1..F24
        s if s.len() >= 2
            && s.len() <= 3
            && s.starts_with('f')
            && s[1..].chars().all(|c| c.is_ascii_digit()) =>
        {
            let n: u16 = s[1..].parse().ok()?;
            if (1..=24).contains(&n) {
                0x6F + n
            } else {
                return None;
            }
        }
        s if s.len() == 1 => {
            let c = s.chars().next().unwrap();
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase() as u16
            } else {
                return None;
            }
        }
        _ => return None,
    })
}

/// Maximum chords in one key sequence step.
pub const MAX_CHORDS: usize = 32;

/// One chord ("ctrl+shift+end"): modifiers first, one key last (any order of modifiers).
pub fn parse_keys(keys: &str) -> Option<Vec<u16>> {
    if cua_protocol::forbidden_shortcut(keys).is_some() {
        return None;
    }
    keys.split('+').map(|k| vk_of(k.trim())).collect()
}

/// A key sequence: chords separated by whitespace ("Right Right shift+End"). `None` when empty, too long, forbidden
/// by policy or any key is unknown.
pub fn parse_sequence(keys: &str) -> Option<Vec<Vec<u16>>> {
    if cua_protocol::forbidden_shortcut(keys).is_some() {
        return None;
    }
    let v: Vec<Vec<u16>> = keys
        .split_whitespace()
        .map(parse_keys)
        .collect::<Option<_>>()?;
    (!v.is_empty() && v.len() <= MAX_CHORDS).then_some(v)
}

pub fn is_modifier(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12)
}

/// Keys whose WM_KEYDOWN carries the "extended key" bit (arrows, Home/End, PgUp/PgDn, Insert, Delete).
pub fn is_extended(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2D | 0x2E)
}

pub fn shortcut(hwnd: HWND, pid: u32, keys: &str) -> Result<(), Blocked> {
    check_foreground(hwnd, pid)?;
    let Some(seq) = parse_sequence(keys) else {
        return b("bad_keys");
    };
    let mut r = Ok(());
    for vks in &seq {
        let mut v: Vec<INPUT> = vks.iter().map(|k| key(*k, false)).collect();
        v.extend(vks.iter().rev().map(|k| key(*k, true)));
        r = send(&v);
        // drop guard: whatever happened (partial injection, error), none of the keys this chord pressed may stay logically down
        release_if_down(vks);
        if r.is_err() {
            break;
        }
    }
    r
}

/// After a physical gesture: every key it pressed must be up (GetAsyncKeyState). Any still down gets a key-up (reverse order) and an
/// anomaly line on stderr (the daemon's log / the bench raw output). Only keys this gesture pressed are touched, never the human's.
pub fn release_if_down(vks: &[u16]) {
    for k in vks.iter().rev() {
        let down = unsafe { GetAsyncKeyState(*k as i32) } as u16 & 0x8000 != 0;
        if down {
            eprintln!("anomaly:key_stuck_after_gesture vk=0x{:02x} released", k);
            let _ = unsafe { SendInput(&[key(*k, true)], std::mem::size_of::<INPUT>() as i32) };
        }
    }
}

/// Physical left click at a desktop point. Guards: target window foreground, point inside the
/// window and `WindowFromPoint` belongs to the target window (not an overlapping window).
pub fn click_point(hwnd: HWND, pid: u32, x: i32, y: i32) -> Result<(), Blocked> {
    check_foreground(hwnd, pid)?;
    avoid_double_click(x, y);
    let hit = unsafe { WindowFromPoint(POINT { x, y }) };
    if hit.0.is_null() {
        return b("no_window_at_point");
    }
    if window_pid(hit) != pid {
        return b("point_covered_by_other_process");
    }
    unsafe {
        let (vx, vy, vw, vh) = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        );
        let nx = (((x - vx) as i64 * 65535) / (vw.max(1) as i64 - 1).max(1)) as i32;
        let ny = (((y - vy) as i64 * 65535) / (vh.max(1) as i64 - 1).max(1)) as i32;
        let flags = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        let m = |f: MOUSE_EVENT_FLAGS| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: nx,
                    dy: ny,
                    mouseData: 0,
                    dwFlags: f | flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        send(&[
            m(MOUSEEVENTF_MOVE),
            m(MOUSEEVENTF_LEFTDOWN),
            m(MOUSEEVENTF_LEFTUP),
        ])
    }
}

/// Physical left-button drag between two desktop points with stepwise moves. Both ends are
/// hit-tested against the target process and the foreground window is re-checked mid-gesture;
/// on any failure after the button went down the button is released (no stuck button).
pub fn drag_points(
    hwnd: HWND,
    pid: u32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
) -> Result<(), Blocked> {
    check_foreground(hwnd, pid)?;
    for (x, y) in [(x0, y0), (x1, y1)] {
        let hit = unsafe { WindowFromPoint(POINT { x, y }) };
        if hit.0.is_null() || window_pid(hit) != pid {
            return b("drag_point_covered_or_foreign");
        }
    }
    unsafe {
        let (vx, vy, vw, vh) = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        );
        let norm = |x: i32, y: i32| {
            (
                (((x - vx) as i64 * 65535) / (vw.max(1) as i64 - 1).max(1)) as i32,
                (((y - vy) as i64 * 65535) / (vh.max(1) as i64 - 1).max(1)) as i32,
            )
        };
        let m = |x: i32, y: i32, f: MOUSE_EVENT_FLAGS| {
            let (nx, ny) = norm(x, y);
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: nx,
                        dy: ny,
                        mouseData: 0,
                        dwFlags: f | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }
        };
        send(&[m(x0, y0, MOUSEEVENTF_MOVE), m(x0, y0, MOUSEEVENTF_LEFTDOWN)])?;
        let _guard = MouseUpGuard; // button released on every exit path, also panic/unwind
        let mut res = Ok(());
        for i in 1..=8 {
            std::thread::sleep(std::time::Duration::from_millis(15));
            if check_foreground(hwnd, pid).is_err() {
                res = b("foreground_lost_during_drag");
                break;
            }
            let (x, y) = (x0 + (x1 - x0) * i / 8, y0 + (y1 - y0) * i / 8);
            if let Err(e) = send(&[m(x, y, MOUSEEVENTF_MOVE)]) {
                res = Err(e);
                break;
            }
        }
        if res.is_ok() {
            let hit = WindowFromPoint(POINT { x: x1, y: y1 });
            if hit.0.is_null() || window_pid(hit) != pid {
                res = b("drop_point_covered_or_foreign");
            }
        }
        let up = if res.is_ok() { (x1, y1) } else { (x0, y0) };
        let _ = send(&[m(up.0, up.1, MOUSEEVENTF_LEFTUP)]);
        res
    }
}

/// Physical freehand stroke through `pts` (screen coordinates): left button down at the first point, interpolated moves, up at the last.
/// Every point is hit-tested against the target process; the foreground is re-checked every few moves; the button is always released.
/// True when the screen point lies in the client area of `canvas` (or a descendant) and the window under it answers HTCLIENT.
/// Frame borders, resize handles, ribbon and scrollbars fail this even though they belong to the same process.
fn point_on_canvas_client(canvas: HWND, x: i32, y: i32) -> bool {
    // SendInput absolute coordinates are rounded (0..65535 normalisation), so the pointer can land 1-2 px away from the requested pixel:
    // the point and its four neighbours at 2 px must all be canvas client area (a point on the frame/resize border fails this).
    const R: i32 = 2;
    [(0, 0), (R, 0), (-R, 0), (0, R), (0, -R)]
        .iter()
        .all(|&(dx, dy)| point_on_canvas_client_exact(canvas, x + dx, y + dy))
}

fn point_on_canvas_client_exact(canvas: HWND, x: i32, y: i32) -> bool {
    use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    unsafe {
        let hit = WindowFromPoint(POINT { x, y });
        if hit.0.is_null() || !(hit == canvas || IsChild(canvas, hit).as_bool()) {
            return false;
        }
        let mut p = POINT { x, y };
        let mut rc = RECT::default();
        if !ScreenToClient(canvas, &mut p).as_bool() || GetClientRect(canvas, &mut rc).is_err() {
            return false;
        }
        if p.x < rc.left || p.y < rc.top || p.x >= rc.right || p.y >= rc.bottom {
            return false;
        }
        let mut r = 0usize;
        let lp = ((y as i16 as u16 as isize) << 16) | (x as i16 as u16 as isize);
        let ok = SendMessageTimeoutW(
            hit,
            WM_NCHITTEST,
            WPARAM(0),
            LPARAM(lp),
            SMTO_ABORTIFHUNG,
            200,
            Some(&mut r as *mut usize),
        );
        ok.0 != 0 && r as i32 == 1 // HTCLIENT
    }
}

pub fn stroke_points(
    hwnd: HWND,
    pid: u32,
    canvas: HWND,
    pts: &[(i32, i32)],
) -> Result<(), Blocked> {
    check_foreground(hwnd, pid)?;
    if pts.len() < 2 {
        return b("stroke_too_short");
    }
    for &(x, y) in pts {
        let hit = unsafe { WindowFromPoint(POINT { x, y }) };
        if hit.0.is_null() || window_pid(hit) != pid {
            return b("stroke_point_covered_or_foreign");
        }
    }
    // interpolate: no gap longer than 10 px
    let mut path: Vec<(i32, i32)> = vec![pts[0]];
    for w in pts.windows(2) {
        let (a, c) = (w[0], w[1]);
        let n = (((c.0 - a.0).abs().max((c.1 - a.1).abs())) / 10).max(1);
        for i in 1..=n {
            path.push((a.0 + (c.0 - a.0) * i / n, a.1 + (c.1 - a.1) * i / n));
        }
    }
    // every point of the path (start, end, samples) must be on the canvas client area: refused BEFORE any button press
    if let Some(&(x, y)) = path
        .iter()
        .find(|&&(x, y)| !point_on_canvas_client(canvas, x, y))
    {
        let _ = (x, y);
        return b("stroke_point_outside_canvas");
    }
    unsafe {
        let (vx, vy, vw, vh) = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        );
        let m = |x: i32, y: i32, f: MOUSE_EVENT_FLAGS| {
            let nx = (((x - vx) as i64 * 65535) / (vw.max(1) as i64 - 1).max(1)) as i32;
            let ny = (((y - vy) as i64 * 65535) / (vh.max(1) as i64 - 1).max(1)) as i32;
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: nx,
                        dy: ny,
                        mouseData: 0,
                        dwFlags: f | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }
        };
        let (x0, y0) = path[0];
        send(&[m(x0, y0, MOUSEEVENTF_MOVE)])?;
        std::thread::sleep(std::time::Duration::from_millis(20));
        send(&[m(x0, y0, MOUSEEVENTF_LEFTDOWN)])?;
        let _guard = MouseUpGuard;
        let mut res = Ok(());
        for (i, &(x, y)) in path.iter().enumerate().skip(1) {
            std::thread::sleep(std::time::Duration::from_millis(6));
            if i % 8 == 0 && check_foreground(hwnd, pid).is_err() {
                res = b("foreground_lost_during_stroke");
                break;
            }
            if let Err(e) = send(&[m(x, y, MOUSEEVENTF_MOVE)]) {
                res = Err(e);
                break;
            }
        }
        let last = *path.last().unwrap();
        let _ = send(&[m(last.0, last.1, MOUSEEVENTF_LEFTUP)]);
        res
    }
}

/// Independent pixel read of a window's client area (PrintWindow, PW_CLIENTONLY | PW_RENDERFULLCONTENT): (width, height, BGRA bytes).
pub fn capture_client(hwnd: HWND) -> Option<(i32, i32, Vec<u8>)> {
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    unsafe {
        let mut rc = windows::Win32::Foundation::RECT::default();
        GetClientRect(hwnd, &mut rc).ok()?;
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        if w <= 0 || h <= 0 || w > 8000 || h > 8000 {
            return None;
        }
        let hdc = GetDC(Some(hwnd));
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old = SelectObject(mem, bmp.into());
        let ok = PrintWindow(hwnd, mem, PRINT_WINDOW_FLAGS(1 | 2)).as_bool();
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = 0;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(
            mem,
            bmp,
            0,
            h as u32,
            Some(buf.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(Some(hwnd), hdc);
        if !ok || lines == 0 {
            return None;
        }
        Some((w, h, buf))
    }
}

/// Drop guard of a physical drag: if the left button is still logically down on exit (error, panic, failed key-up send), release it.
struct MouseUpGuard;
impl Drop for MouseUpGuard {
    fn drop(&mut self) {
        if unsafe { GetAsyncKeyState(0x01) } as u16 & 0x8000 != 0 {
            eprintln!("anomaly:mouse_left_stuck_after_drag released");
            let i = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: 0,
                        dwFlags: MOUSEEVENTF_LEFTUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            unsafe { SendInput(&[i], std::mem::size_of::<INPUT>() as i32) };
        }
    }
}

static LAST_CLICK: std::sync::Mutex<Option<(std::time::Instant, i32, i32)>> =
    std::sync::Mutex::new(None);

/// Two clicks at (nearly) the same point inside the system double-click time are one double-click for
/// the application: the second selection can be swallowed. Wait the interval out instead.
fn avoid_double_click(x: i32, y: i32) {
    let dct = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u64;
    let mut g = LAST_CLICK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((t, lx, ly)) = *g {
        if (lx - x).abs() <= 6 && (ly - y).abs() <= 6 {
            let need = std::time::Duration::from_millis(dct + 30);
            if let Some(rest) = need.checked_sub(t.elapsed()) {
                std::thread::sleep(rest);
            }
        }
    }
    *g = Some((std::time::Instant::now(), x, y));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequences_and_function_keys_parse() {
        let s = parse_sequence("Right Right shift+End").expect("seq");
        assert_eq!(s.len(), 3);
        assert_eq!(s[2].len(), 2);
        for n in 1..=24u16 {
            let k = parse_sequence(&format!("F{n}")).unwrap_or_else(|| panic!("F{n}"));
            assert_eq!(k[0], vec![0x6F + n]);
        }
        assert!(parse_sequence("F25").is_none());
        assert!(parse_sequence("").is_none());
    }

    #[test]
    fn parse_keys_rejects_forbidden_system_shortcuts() {
        for k in [
            "alt+tab",
            "win+v",
            "lwin+space",
            "ctrl+esc",
            "alt+esc",
            "alt+f4",
            "ctrl+shift+esc",
        ] {
            assert!(parse_keys(k).is_none(), "{k}");
        }
        assert_eq!(parse_keys("ctrl+a"), Some(vec![0x11, 0x41]));
        assert_eq!(parse_keys("f4"), Some(vec![0x73]));
    }
}
