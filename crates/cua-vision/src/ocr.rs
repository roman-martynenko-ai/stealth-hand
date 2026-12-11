//! Windows.Media.Ocr on a region of interest, with a small result cache keyed by (pixel hash, language).
//! Requires a multithreaded COM apartment (the worker is MTA).

use crate::capture::Image;
use crate::geom::Rect;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

#[derive(Debug, Clone, Serialize)]
pub struct Word {
    pub text: String,
    /// image pixel space of the bitmap that was recognised
    pub rect: Rect,
}

#[derive(Debug, Clone, Serialize)]
pub struct OcrOut {
    pub lang: String,
    pub words: Vec<Word>,
    pub ms: f64,
    pub cached: bool,
}

pub struct Ocr {
    engines: HashMap<String, OcrEngine>,
    cache: HashMap<(u64, String), Vec<Word>>,
    order: VecDeque<(u64, String)>,
    cap: usize,
    /// recognize() calls and cache hits since creation (end-to-end hit rate)
    pub calls: u64,
    pub hits: u64,
}

impl Ocr {
    pub fn new() -> Self {
        Ocr {
            engines: HashMap::new(),
            cache: HashMap::new(),
            order: VecDeque::new(),
            cap: 64,
            calls: 0,
            hits: 0,
        }
    }

    pub fn available_languages() -> Vec<String> {
        let mut v = Vec::new();
        if let Ok(l) = OcrEngine::AvailableRecognizerLanguages() {
            for lang in l {
                if let Ok(t) = lang.LanguageTag() {
                    v.push(t.to_string());
                }
            }
        }
        v
    }

    fn engine(&mut self, lang: &str) -> Result<&OcrEngine, String> {
        if !self.engines.contains_key(lang) {
            let l = Language::CreateLanguage(&HSTRING::from(lang)).map_err(|e| e.to_string())?;
            if !OcrEngine::IsLanguageSupported(&l).unwrap_or(false) {
                return Err(format!("OCR language {lang} not installed"));
            }
            let e = OcrEngine::TryCreateFromLanguage(&l).map_err(|e| e.to_string())?;
            self.engines.insert(lang.to_string(), e);
        }
        Ok(&self.engines[lang])
    }

    /// Recognise `roi` (image pixels; None = whole image). Word rects are relative to the ROI origin
    /// shifted back into full-image coordinates.
    pub fn recognize(
        &mut self,
        img: &Image,
        roi: Option<Rect>,
        lang: &str,
    ) -> Result<OcrOut, String> {
        let t0 = std::time::Instant::now();
        self.calls += 1;
        let (sub, ox, oy) = match roi {
            Some(r) => {
                let c = img.crop(&r).ok_or("empty roi")?;
                let full = Rect::new(0, 0, img.w as i32, img.h as i32);
                let r = full.intersect(&r).ok_or("empty roi")?;
                (c, r.x, r.y)
            }
            None => (img.clone(), 0, 0),
        };
        let key = (sub.hash(), lang.to_string());
        if let Some(ws) = self.cache.get(&key) {
            self.hits += 1;
            let words = ws.iter().map(|w| shift(w, ox, oy)).collect();
            return Ok(OcrOut {
                lang: lang.into(),
                words,
                ms: t0.elapsed().as_secs_f64() * 1000.0,
                cached: true,
            });
        }
        // OCR needs a reasonably large bitmap; upscale tiny ROIs 2x (nearest) so small UI text is read
        let (bm_img, up) = if sub.h < 40 || sub.w < 40 {
            (upscale2(&sub), 2)
        } else {
            (sub.clone(), 1)
        };
        let words = self.run(&bm_img, lang, up)?;
        if self.order.len() >= self.cap {
            if let Some(k) = self.order.pop_front() {
                self.cache.remove(&k);
            }
        }
        self.order.push_back(key.clone());
        self.cache.insert(key, words.clone());
        let words = words.iter().map(|w| shift(w, ox, oy)).collect();
        Ok(OcrOut {
            lang: lang.into(),
            words,
            ms: t0.elapsed().as_secs_f64() * 1000.0,
            cached: false,
        })
    }

    fn run(&mut self, img: &Image, lang: &str, up: i32) -> Result<Vec<Word>, String> {
        let max = OcrEngine::MaxImageDimension().unwrap_or(10000) as usize;
        if img.w > max || img.h > max {
            return Err(format!("image {}x{} exceeds OCR limit {max}", img.w, img.h));
        }
        let engine = self.engine(lang)?.clone();
        let dw = DataWriter::new().map_err(|e| e.to_string())?;
        dw.WriteBytes(&img.bgra).map_err(|e| e.to_string())?;
        let buf = dw.DetachBuffer().map_err(|e| e.to_string())?;
        let sb = SoftwareBitmap::CreateWithAlpha(
            BitmapPixelFormat::Bgra8,
            img.w as i32,
            img.h as i32,
            BitmapAlphaMode::Ignore,
        )
        .map_err(|e| e.to_string())?;
        sb.CopyFromBuffer(&buf).map_err(|e| e.to_string())?;
        let res = engine
            .RecognizeAsync(&sb)
            .map_err(|e| e.to_string())?
            .get()
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for line in res.Lines().map_err(|e| e.to_string())? {
            for wd in line.Words().map_err(|e| e.to_string())? {
                let r = wd.BoundingRect().map_err(|e| e.to_string())?;
                out.push(Word {
                    text: wd.Text().map_err(|e| e.to_string())?.to_string(),
                    rect: Rect::new(
                        (r.X / up as f32).floor() as i32,
                        (r.Y / up as f32).floor() as i32,
                        ((r.Width / up as f32).ceil() as i32).max(1),
                        ((r.Height / up as f32).ceil() as i32).max(1),
                    ),
                });
            }
        }
        Ok(out)
    }
}

impl Default for Ocr {
    fn default() -> Self {
        Self::new()
    }
}

fn shift(w: &Word, ox: i32, oy: i32) -> Word {
    Word {
        text: w.text.clone(),
        rect: Rect::new(w.rect.x + ox, w.rect.y + oy, w.rect.w, w.rect.h),
    }
}

fn upscale2(i: &Image) -> Image {
    let (nw, nh) = (i.w * 2, i.h * 2);
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            let s = ((y / 2) * i.w + x / 2) * 4;
            let d = (y * nw + x) * 4;
            out[d..d + 4].copy_from_slice(&i.bgra[s..s + 4]);
        }
    }
    Image {
        w: nw,
        h: nh,
        bgra: out,
    }
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Find `needle` (possibly several words) in recognised words: returns bounding rects of matches
/// (exact normalised match of one word, or of a run of consecutive words), best first.
pub fn find_text(words: &[Word], needle: &str) -> Vec<Rect> {
    let n = norm(needle);
    if n.is_empty() {
        return vec![];
    }
    let mut out = Vec::new();
    for i in 0..words.len() {
        let mut acc = String::new();
        let mut r = words[i].rect;
        for (j, wd) in words.iter().enumerate().skip(i) {
            if j - i >= 8 {
                break;
            }
            acc.push_str(&norm(&wd.text));
            r = union(&r, &wd.rect);
            if acc == n {
                out.push(r);
                break;
            }
            if !n.starts_with(&acc) {
                break;
            }
        }
    }
    out
}

fn union(a: &Rect, b: &Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    Rect::new(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wd(t: &str, x: i32) -> Word {
        Word {
            text: t.into(),
            rect: Rect::new(x, 0, 10, 10),
        }
    }
    #[test]
    fn find_single_and_multi_word() {
        let ws = vec![wd("Save", 0), wd("as", 20), wd("Copy", 40), wd("Save", 60)];
        assert_eq!(find_text(&ws, "save").len(), 2);
        let m = find_text(&ws, "Save as");
        assert_eq!(m.len(), 1);
        assert_eq!(m[0], Rect::new(0, 0, 30, 10));
        assert!(find_text(&ws, "nothing").is_empty());
    }
}
