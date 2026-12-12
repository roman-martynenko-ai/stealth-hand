//! One-window screenshot for the daemon (`cua_view`, step proof): WGC of ONE top-level window, per-monitor DPI
//! aware, no activation, no input. Privacy (spec 5.8): only that window's own pixels are ever read.

use crate::capture::{frame_bounds, Capturer, Image};
use crate::geom::Rect;
use std::sync::Mutex;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

#[derive(Debug, Clone)]
pub struct WindowShot {
    pub image: Image,
    /// desktop (physical px) position of image px (0,0)
    pub origin: (i32, i32),
    pub backend: &'static str,
}

struct SendCap(Capturer);
// SAFETY: the D3D11 device/context and the WinRT capture objects are free-threaded; every use happens under CAP's mutex.
unsafe impl Send for SendCap {}

static CAP: Mutex<Option<SendCap>> = Mutex::new(None);

/// Closes idle live sessions (so no capture indicator lingers) without a caller having to come back.
fn start_reaper() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // Live WGC sessions outlive the request thread that created them. Keep the process MTA alive for the whole
        // daemon lifetime: when the last MTA thread exits COM tears the MTA down and the next use of a cached
        // session (TryGetNextFrame) is an access violation (seen 12.12: failed run, then any run on the same window).
        unsafe {
            let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
        }
        let _ = std::thread::Builder::new()
            .name("cua-capture-reaper".into())
            .spawn(|| loop {
                unsafe {
                    let _ = RoInitialize(RO_INIT_MULTITHREADED);
                }
                std::thread::sleep(Duration::from_millis(500));
                if let Ok(mut g) = CAP.lock() {
                    if let Some(c) = g.as_mut() {
                        c.0.reap_live();
                    }
                }
            });
    });
}

/// Pick the desktop origin of the captured pixels from their size: WGC returns either the DWM visible frame or the
/// full window rect (with the invisible resize border). A size that matches neither keeps the frame origin and is
/// flagged as approximate (never silently trusted).
pub fn pick_origin(
    img_w: usize,
    img_h: usize,
    frame: Rect,
    win: Rect,
) -> ((i32, i32), &'static str) {
    if (img_w as i32, img_h as i32) == (frame.w, frame.h) {
        ((frame.x, frame.y), "wgc_window")
    } else if (img_w as i32, img_h as i32) == (win.w, win.h) {
        ((win.x, win.y), "wgc_window")
    } else {
        ((frame.x, frame.y), "wgc_window(origin_approx)")
    }
}

/// `settle`: this is the capture right after an action (see `Capturer::window_live`).
pub fn shoot_window(hwnd: u64, settle: bool) -> Result<WindowShot, String> {
    start_reaper();
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
        let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let r = (|| {
            let mut g = CAP.lock().unwrap_or_else(|e| e.into_inner());
            if g.is_none() {
                *g = Some(SendCap(Capturer::new()?));
            }
            let cap = &mut g.as_mut().unwrap().0;
            let (image, _meta) = cap.window_live(hwnd, settle, Duration::from_millis(1500))?;
            let h = HWND(hwnd as isize as *mut _);
            let frame = frame_bounds(h);
            let mut wr = RECT::default();
            let _ = GetWindowRect(h, &mut wr);
            let win = Rect::new(wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top);
            let (origin, backend) = pick_origin(image.w, image.h, frame, win);
            Ok::<WindowShot, String>(WindowShot {
                image,
                origin,
                backend,
            })
        })();
        if !old.0.is_null() {
            SetThreadDpiAwarenessContext(old);
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_follows_the_size_that_matches() {
        let frame = Rect::new(107, 100, 800, 600);
        let win = Rect::new(100, 100, 814, 607);
        assert_eq!(
            pick_origin(800, 600, frame, win),
            ((107, 100), "wgc_window")
        );
        assert_eq!(
            pick_origin(814, 607, frame, win),
            ((100, 100), "wgc_window")
        );
        assert_eq!(
            pick_origin(700, 500, frame, win).1,
            "wgc_window(origin_approx)"
        );
    }
}
