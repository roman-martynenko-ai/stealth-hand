//! Evidence / bench CLI: `cua-vision langs | window <hwnd> <png> | output <idx> <png> | ocr <hwnd> <lang> [text]`.
use cua_vision::{
    capture::Capturer,
    ocr::{find_text, Ocr},
};
use std::time::Duration;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let dpi = a
        .iter()
        .position(|x| x == "--dpi")
        .and_then(|i| a.get(i + 1))
        .cloned()
        .unwrap_or_else(|| "permonitor".into());
    set_dpi(&dpi);
    let a: Vec<String> = a
        .into_iter()
        .filter(|x| x != "--dpi" && x != &dpi)
        .collect();
    let cmd = a.get(1).map(String::as_str).unwrap_or("");
    let res: Result<serde_json::Value, String> = (|| match cmd {
        "langs" => Ok(serde_json::json!({ "ocr_languages": Ocr::available_languages() })),
        "window" => {
            let h: u64 = a[2].parse().map_err(|_| "hwnd")?;
            let mut c = Capturer::new()?;
            let (img, meta) = c.window(h, Duration::from_secs(2))?;
            img.write_png(&a[3])?;
            Ok(serde_json::to_value(meta).unwrap())
        }
        "output" => {
            let mut c = Capturer::new()?;
            let (img, meta) =
                c.output(a[2].parse().map_err(|_| "idx")?, Duration::from_millis(500))?;
            img.write_png(&a[3])?;
            Ok(serde_json::to_value(meta).unwrap())
        }
        "monitor" => {
            let mut c = Capturer::new()?;
            let (img, meta) =
                c.monitor(a[2].parse().map_err(|_| "idx")?, Duration::from_secs(2))?;
            img.write_png(&a[3])?;
            Ok(serde_json::to_value(meta).unwrap())
        }
        "ocr" => {
            let h: u64 = a[2].parse().map_err(|_| "hwnd")?;
            let mut c = Capturer::new()?;
            let (img, meta) = c.window(h, Duration::from_secs(2))?;
            let mut o = Ocr::new();
            let r = o.recognize(&img, None, &a[3])?;
            let hits = a.get(4).map(|t| find_text(&r.words, t));
            Ok(serde_json::json!({ "meta": meta, "ocr": r, "hits": hits }))
        }
        "bench-ocr" => {
            // no input: capture the window `n` times, ground `text` with the full window or the search ROI;
            // reports ocr_ms percentiles and the end-to-end cache hit rate of one process
            let h: u64 = a[2].parse().map_err(|_| "hwnd")?;
            let text = &a[3];
            let n: usize = arg(&a, "--n").and_then(|x| x.parse().ok()).unwrap_or(40);
            let sroi = arg(&a, "--search-roi-frac").map(|s| {
                s.split(',')
                    .filter_map(|x| x.parse::<f64>().ok())
                    .collect::<Vec<_>>()
            });
            let mut c = Capturer::new()?;
            let mut o = Ocr::new();
            let cyr = text.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c));
            let lang = if cyr { "ru" } else { "en-US" };
            let mut ms = Vec::new();
            let mut found = 0;
            for _ in 0..n {
                let (img, _) = c.window(h, Duration::from_secs(2))?;
                let roi = sroi
                    .as_ref()
                    .filter(|v| v.len() == 4)
                    .map(|v| frac_rect(&img, v));
                let t = std::time::Instant::now();
                let r = o.recognize(&img, roi, lang)?;
                if !find_text(&r.words, text).is_empty() {
                    found += 1;
                }
                ms.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            ms.sort_by(|x, y| x.partial_cmp(y).unwrap());
            let pct = |q: f64| ms[((ms.len() as f64 - 1.0) * q).round() as usize];
            Ok(
                serde_json::json!({"n": n, "roi": sroi.is_some(), "found": found, "p50_ms": pct(0.5), "p95_ms": pct(0.95),
                "ocr_calls": o.calls, "ocr_hits": o.hits, "hit_rate": o.hits as f64 / o.calls.max(1) as f64}),
            )
        }
        "dxgi-probe" => Ok(cua_vision::capture::dxgi_probe()),
        "click" => {
            let h: u64 = a[2].parse().map_err(|_| "hwnd")?;
            visual_click(h, &a[3], &a)
        }
        _ => Err("usage: cua-vision langs|window|output|ocr".into()),
    })();
    match res {
        Ok(v) => println!("{v}"),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1)
        }
    }
}

fn set_dpi(mode: &str) {
    use windows::Win32::UI::HiDpi::*;
    unsafe {
        let ctx = match mode {
            "unaware" => DPI_AWARENESS_CONTEXT_UNAWARE,
            "system" => DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
            _ => DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };
        let _ = SetProcessDpiAwarenessContext(ctx);
    }
}

fn frac_rect(img: &cua_vision::capture::Image, v: &[f64]) -> cua_vision::geom::Rect {
    cua_vision::geom::Rect::new(
        (v[0] * img.w as f64) as i32,
        (v[1] * img.h as f64) as i32,
        (v[2] * img.w as f64) as i32,
        (v[3] * img.h as f64) as i32,
    )
}

fn arg<'a>(a: &'a [String], k: &str) -> Option<&'a String> {
    a.iter().position(|x| x == k).and_then(|i| a.get(i + 1))
}

fn parse_expect(
    a: &[String],
) -> Result<Option<(cua_vision::expect::Expect, cua_vision::expect::RoiSpec)>, String> {
    use cua_vision::expect::*;
    let nums = |s: &str| -> Result<Vec<f64>, String> {
        s.split(',')
            .map(|x| x.trim().parse::<f64>().map_err(|e| e.to_string()))
            .collect()
    };
    let roi = if let Some(s) = arg(a, "--roi") {
        let v = nums(s)?;
        if v.len() != 4 {
            return Err("--roi x,y,w,h".into());
        }
        RoiSpec::Px(cua_vision::geom::Rect::new(
            v[0] as i32,
            v[1] as i32,
            v[2] as i32,
            v[3] as i32,
        ))
    } else if let Some(s) = arg(a, "--roi-frac") {
        let v = nums(s)?;
        if v.len() != 4 {
            return Err("--roi-frac fx,fy,fw,fh".into());
        }
        RoiSpec::Frac(v[0], v[1], v[2], v[3])
    } else {
        RoiSpec::Whole
    };
    let e = if let Some(t) = arg(a, "--expect-text-appears") {
        Expect::TextAppears { text: t.clone() }
    } else if let Some(t) = arg(a, "--expect-text-gone") {
        Expect::TextGone { text: t.clone() }
    } else if let Some(t) = arg(a, "--expect-text-equals") {
        Expect::TextEquals { text: t.clone() }
    } else if let Some(p) = arg(a, "--expect-region-matches") {
        Expect::RegionMatches {
            reference: read_png(p)?,
        }
    } else if let Some(p) = arg(a, "--expect-region-differs") {
        Expect::RegionDiffers {
            reference: read_png(p)?,
        }
    } else {
        return Ok(None);
    };
    Ok(Some((e, roi)))
}

/// Opt-in (CUA_ALLOW_PHYSICAL=1) plus a user-idle gate (>= 120 s without human input) for every foreground / SendInput path.
fn physical_allowed() -> Result<(), String> {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    if std::env::var("CUA_ALLOW_PHYSICAL").as_deref() != Ok("1") {
        return Err("physical_input_disabled".into());
    }
    let mut lii = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        if GetLastInputInfo(&mut lii).as_bool() && GetTickCount().wrapping_sub(lii.dwTime) < 120_000
        {
            return Err("human_activity".into());
        }
    }
    Ok(())
}

/// Statuses use the spec vocabulary only. A click is never reported as success without an expectation that
/// was false before the click and holds on two fresh captures >= 5 ms apart afterwards.
fn visual_click(h: u64, text: &str, a: &[String]) -> Result<serde_json::Value, String> {
    use cua_vision::ground::*;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let dry = a.iter().any(|x| x == "--dry");
    let bg = a.iter().any(|x| x == "--background");
    if bg && unsafe { IsIconic(HWND(h as *mut _)).as_bool() } {
        return Ok(
            serde_json::json!({"status":"blocked","reason":"needs_foreground","detail":"window_minimized"}),
        );
    }
    let expect = parse_expect(a)?;
    let t0 = std::time::Instant::now();
    let cyr = text.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c));
    let langs: [&str; 2] = if cyr {
        ["ru", "en-US"]
    } else {
        ["en-US", "ru"]
    };
    let mut cap = Capturer::new()?;
    let (img, meta) = cap.window(h, Duration::from_secs(2))?;
    let mut ocr = Ocr::new();
    let mut verdict = Pick::NotFound;
    let mut lang_used = "";
    // optional caller-supplied search ROI (e.g. the client area without a known status strip): crop before OCR,
    // fall back to the whole window when nothing is found inside it
    let sroi = arg(a, "--search-roi-frac")
        .map(|s| {
            s.split(',')
                .filter_map(|x| x.parse::<f64>().ok())
                .collect::<Vec<_>>()
        })
        .filter(|v| v.len() == 4);
    let mut roi_fallback = false;
    for pass in 0..2 {
        let roi = if pass == 0 {
            sroi.as_ref().map(|v| frac_rect(&img, v))
        } else {
            None
        };
        if pass == 1 && sroi.is_none() {
            break;
        }
        for l in langs {
            let r = ocr.recognize(&img, roi, l)?;
            verdict = pick(&r.words, text);
            lang_used = l;
            if !matches!(verdict, Pick::NotFound) {
                break;
            }
        }
        if !matches!(verdict, Pick::NotFound) {
            break;
        }
        roi_fallback = pass == 0 && sroi.is_some();
    }
    let ocr_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let cand = match verdict {
        Pick::One(c) => c,
        Pick::NotFound => {
            return Ok(serde_json::json!({"status":"failed","reason":"not_found","ocr_ms":ocr_ms}))
        }
        Pick::Ambiguous(c) => return Ok(serde_json::json!({"status":"ambiguous","candidates":c})),
    };
    let (sx, sy) = screen_point(&meta.frame, &cand.rect);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(HWND(h as *mut _), Some(&mut pid)) };
    // background: the point may be covered by another window, so the hit-test walks the target's own window tree
    let bg_target = if bg {
        Some(bg_hwnd_at(HWND(h as *mut _), sx, sy))
    } else {
        None
    };
    let hit = match bg_target {
        Some(t) => {
            let mut tp = 0u32;
            unsafe { GetWindowThreadProcessId(t, Some(&mut tp)) };
            cua_vision::ground::Hit {
                pid: tp,
                name: String::new(),
                class_name: String::new(),
                role: "hwnd".into(),
                enabled: true,
            }
        }
        None => uia_hit(sx, sy)?,
    };
    if hit.pid != pid {
        return Ok(
            serde_json::json!({"status":"blocked","reason":"wrong_target","screen":[sx,sy],"hit":hit,"expected_pid":pid}),
        );
    }
    if dry {
        return Ok(
            serde_json::json!({"status":"unknown","reason":"dry_run","cand":cand,"screen":[sx,sy],"hit":hit,"lang":lang_used,"ocr_ms":ocr_ms}),
        );
    }
    // the expectation must be false BEFORE the click, else it proves nothing about the click
    if let Some((e, roi)) = &expect {
        if e.holds(&img, roi, &mut ocr, &langs)? {
            return Ok(
                serde_json::json!({"status":"unknown","reason":"expect_already_true_before_action","expect":e.name(),"clicked":false}),
            );
        }
    }
    let region = cua_vision::geom::Rect::new(
        cand.rect.x - 60,
        cand.rect.y - 20,
        cand.rect.w + 120,
        cand.rect.h + 40,
    );
    if let Some(t) = bg_target {
        if let Err(e) = bg_post_click(HWND(h as *mut _), t, sx, sy) {
            return Ok(serde_json::json!({"status":"blocked","reason":e,"clicked":false}));
        }
    } else {
        // Foreground delivery = physical input: disabled unless explicitly opted in AND the human has been idle for 2 minutes.
        if let Err(e) = physical_allowed() {
            return Ok(serde_json::json!({"status":"blocked","reason":e,"clicked":false}));
        }
        unsafe {
            let _ = SetForegroundWindow(HWND(h as *mut _));
        }
        std::thread::sleep(Duration::from_millis(80));
        click_screen(sx, sy)?;
    }
    let t1 = std::time::Instant::now();
    let mut frac = 0.0f64;
    let mut polls = 0;
    let mut holds: Vec<std::time::Instant> = Vec::new();
    let mut verified = false;
    while t1.elapsed() < Duration::from_millis(2500) {
        std::thread::sleep(Duration::from_millis(30));
        let (after, _) = cap.window(h, Duration::from_secs(1))?;
        polls += 1;
        frac = frac.max(changed_fraction(&img, &after, &region));
        let Some((e, roi)) = &expect else {
            if frac > 0.05 && polls >= 3 {
                break;
            }
            continue;
        };
        if e.holds(&after, roi, &mut ocr, &langs)? {
            let now = std::time::Instant::now();
            if holds
                .last()
                .is_none_or(|l| now.duration_since(*l) >= Duration::from_millis(5))
            {
                holds.push(now);
            }
            if holds.len() >= 2 {
                verified = true;
                break;
            }
        } else {
            holds.clear();
        }
    }
    let (status, reason) = match (&expect, verified) {
        (Some(_), true) => ("verified_success", "expect_held_on_2_fresh_captures"),
        (Some(_), false) => ("unknown", "expect_not_met"),
        (None, _) => ("unknown", "no_expect_given"),
    };
    Ok(
        serde_json::json!({"status": status, "reason": reason, "expect": expect.as_ref().map(|(e, _)| e.name()),
        "changed_fraction_evidence_only": frac, "polls": polls,
        "cand": cand, "screen":[sx,sy], "hit": hit, "lang": lang_used, "total_ms": t0.elapsed().as_secs_f64()*1000.0, "ocr_ms": ocr_ms,
        "ocr_calls": ocr.calls, "ocr_hits": ocr.hits, "search_roi": sroi.is_some(), "roi_fallback": roi_fallback}),
    )
}

fn bg_hwnd_at(
    root: windows::Win32::Foundation::HWND,
    sx: i32,
    sy: i32,
) -> windows::Win32::Foundation::HWND {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::WindowsAndMessaging::*;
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

/// Posted click to the control's own HWND (identity already checked by the caller: same pid). No SendInput, no foreground.
fn bg_post_click(
    root: windows::Win32::Foundation::HWND,
    t: windows::Win32::Foundation::HWND,
    sx: i32,
    sy: i32,
) -> Result<(), String> {
    use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let mut buf = [0u16; 128];
        let n = GetClassNameW(t, &mut buf) as usize;
        let cls = String::from_utf16_lossy(&buf[..n]);
        if cls.starts_with("HwndWrapper") {
            return Err("needs_foreground".into());
        }
        if GetAncestor(t, GA_ROOT) != root && t != root {
            return Err("target_not_in_window".into());
        }
        let mut p = POINT { x: sx, y: sy };
        let _ = ScreenToClient(t, &mut p);
        let lp = LPARAM((((p.y as u32 & 0xFFFF) << 16) | (p.x as u32 & 0xFFFF)) as isize);
        PostMessageW(Some(t), WM_MOUSEMOVE, WPARAM(0), lp).map_err(|e| e.to_string())?;
        PostMessageW(Some(t), WM_LBUTTONDOWN, WPARAM(1), lp).map_err(|e| e.to_string())?;
        PostMessageW(Some(t), WM_LBUTTONUP, WPARAM(0), lp).map_err(|e| e.to_string())?;
    }
    Ok(())
}
