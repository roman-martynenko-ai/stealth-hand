//! Local grounding: OCR text -> candidate rect -> UIA hit test, then a physical click and an independent
//! pixel verifier. No model, no network. Ambiguity (several equally good matches) is a refusal, never a guess.

use crate::capture::Image;
use crate::geom::{to_absolute, Frame, Rect};
use crate::ocr::{find_text, Word};
use serde::Serialize;

/// Fold OCR confusables so "Indig019" matches "Indigo19": l/I/1/| -> l, 0/O/o -> o, Cyrillic lookalikes -> Latin.
pub fn fold(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            'I' | '1' | '|' | 'і' | 'І' => 'l',
            '0' | 'O' | 'о' | 'О' => 'o',
            'а' | 'А' => 'a',
            'е' | 'Е' => 'e',
            'р' | 'Р' => 'p',
            'с' | 'С' => 'c',
            'х' | 'Х' => 'x',
            'у' => 'y',
            'Т' => 't',
            'В' => 'b',
            'Н' => 'h',
            'К' => 'k',
            'М' => 'm',
            'б' => '6', // ru engine reads a trailing digit 6 as the letter
            'З' | 'з' => '3',
            c => c.to_lowercase().next().unwrap_or(c),
        })
        .collect()
}

fn lev(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            let c = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur.push((prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + c));
        }
        prev = cur;
    }
    prev[b.len()]
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Cand {
    pub rect: Rect,
    pub score: f64,
    pub text: String,
}

/// Candidates for `needle` among OCR words (single word or run of consecutive words), best first.
/// Exact folded match = 1.0; one edit on a >=6 char target = 0.8.
pub fn candidates(words: &[Word], needle: &str) -> Vec<Cand> {
    let n: Vec<char> = fold(needle).chars().collect();
    if n.is_empty() {
        return vec![];
    }
    let mut out: Vec<Cand> = Vec::new();
    for i in 0..words.len() {
        let mut acc = String::new();
        let mut r = words[i].rect;
        let mut txt = String::new();
        for wd in words.iter().skip(i).take(6) {
            acc.push_str(&fold(&wd.text));
            txt.push_str(&wd.text);
            let x = r.x.min(wd.rect.x);
            let y = r.y.min(wd.rect.y);
            r = Rect::new(
                x,
                y,
                r.right().max(wd.rect.right()) - x,
                r.bottom().max(wd.rect.bottom()) - y,
            );
            let a: Vec<char> = acc.chars().collect();
            let score = if a == n {
                1.0
            } else if n.len() >= 6 && lev(&a, &n) <= 1 {
                0.8
            } else {
                0.0
            };
            if score > 0.0 {
                out.push(Cand {
                    rect: r,
                    score,
                    text: txt.clone(),
                });
            }
            if a.len() > n.len() + 2 {
                break;
            }
        }
    }
    // drop candidates strictly contained in a better one with overlapping span
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap()
            .then(a.rect.w.cmp(&b.rect.w))
    });
    let mut keep: Vec<Cand> = Vec::new();
    for c in out {
        if !keep.iter().any(|k| k.rect.iou(&c.rect) > 0.3) {
            keep.push(c);
        }
    }
    keep
}

#[derive(Debug, Serialize)]
pub enum Pick {
    One(Cand),
    NotFound,
    Ambiguous(Vec<Cand>),
}

pub fn pick(words: &[Word], needle: &str) -> Pick {
    let c = candidates(words, needle);
    match c.len() {
        0 => Pick::NotFound,
        1 => Pick::One(c[0].clone()),
        _ => {
            if c[0].score > c[1].score {
                Pick::One(c[0].clone())
            } else {
                Pick::Ambiguous(c)
            }
        }
    }
}

/// What the UI Automation tree says is under a screen point.
#[derive(Debug, Serialize, Clone)]
pub struct Hit {
    pub pid: u32,
    pub name: String,
    pub class_name: String,
    pub role: String,
    pub enabled: bool,
}

pub fn uia_hit(x: i32, y: i32) -> Result<Hit, String> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Accessibility::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let a: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
        let el = a
            .ElementFromPoint(windows::Win32::Foundation::POINT { x, y })
            .map_err(|e| e.to_string())?;
        Ok(Hit {
            pid: el.CurrentProcessId().unwrap_or(0) as u32,
            name: el.CurrentName().map(|s| s.to_string()).unwrap_or_default(),
            class_name: el
                .CurrentClassName()
                .map(|s| s.to_string())
                .unwrap_or_default(),
            role: el
                .CurrentLocalizedControlType()
                .map(|s| s.to_string())
                .unwrap_or_default(),
            enabled: el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
        })
    }
}

/// Physical left click at a screen pixel (absolute 0..65535 over the virtual desktop; negative origins ok).
pub fn click_screen(x: i32, y: i32) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let (vx, vy) = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        );
        let (vw, vh) = (
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        );
        let (ax, ay) = to_absolute(x, y, vx, vy, vw, vh);
        let mk = |flags: MOUSE_EVENT_FLAGS| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: ax,
                    dy: ay,
                    mouseData: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let base = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_MOVE | MOUSEEVENTF_VIRTUALDESK;
        let v = [
            mk(base),
            mk(base | MOUSEEVENTF_LEFTDOWN),
            mk(base | MOUSEEVENTF_LEFTUP),
        ];
        if SendInput(&v, std::mem::size_of::<INPUT>() as i32) != 3 {
            // never leave the left button logically down after a partial injection
            if GetAsyncKeyState(0x01) as u16 & 0x8000 != 0 {
                eprintln!("anomaly:left_button_stuck released");
                let _ = SendInput(
                    &[mk(base | MOUSEEVENTF_LEFTUP)],
                    std::mem::size_of::<INPUT>() as i32,
                );
            }
            return Err("SendInput injected fewer events than requested".into());
        }
    }
    Ok(())
}

/// Independent verifier: did pixels inside `rect` (image space) change between two captures of the same
/// window? Returns the fraction of pixels whose BGR differs by > 24 in any channel. Uses no OCR.
pub fn changed_fraction(before: &Image, after: &Image, rect: &Rect) -> f64 {
    if before.w != after.w || before.h != after.h {
        return 1.0;
    }
    let full = Rect::new(0, 0, before.w as i32, before.h as i32);
    let Some(r) = full.intersect(rect) else {
        return 0.0;
    };
    let (mut n, mut d) = (0u64, 0u64);
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let i = (y as usize * before.w + x as usize) * 4;
            n += 1;
            if (0..3).any(|k| (before.bgra[i + k] as i32 - after.bgra[i + k] as i32).abs() > 24) {
                d += 1;
            }
        }
    }
    if n == 0 {
        0.0
    } else {
        d as f64 / n as f64
    }
}

pub fn screen_point(frame: &Frame, r: &Rect) -> (i32, i32) {
    let (cx, cy) = r.center();
    frame.image_to_screen(cx as f64, cy as f64)
}

pub fn words_find_exact(words: &[Word], needle: &str) -> usize {
    find_text(words, needle).len()
}

#[cfg(test)]
mod tests {
    #[test]
    fn fold_ru_digit_confusions() {
        assert_eq!(fold("Готово63"), fold("Готовоб3"));
        assert_eq!(fold("Готово33"), fold("Готовоз3"));
    }

    use super::*;
    fn wd(t: &str, x: i32) -> Word {
        Word {
            text: t.into(),
            rect: Rect::new(x, 0, 30, 10),
        }
    }
    #[test]
    fn confusables_fold_together() {
        assert_eq!(fold("Indigo19"), fold("lndig019"));
    }
    #[test]
    fn exact_beats_fuzzy_and_dupes_are_ambiguous() {
        let ws = vec![wd("Indigo19", 0), wd("lndig092", 100)];
        assert!(matches!(pick(&ws, "Indigo19"), Pick::One(_)));
        let ws = vec![wd("Delta11", 0), wd("Delta11", 100)];
        assert!(matches!(pick(&ws, "Delta11"), Pick::Ambiguous(_)));
        assert!(matches!(pick(&ws, "Zeta99"), Pick::NotFound));
    }
}
