//! Independent postconditions for visual actions (spec 7/8). Pixel change alone is never a postcondition.
//! An expectation is evaluated on fresh captures; success needs it to hold on two consecutive fresh
//! captures at least 5 ms apart, and it must be FALSE before the action (otherwise it proves nothing).
use crate::capture::Image;
use crate::geom::Rect;
use crate::ground::candidates;
use crate::ocr::Ocr;

#[derive(Debug, Clone)]
pub enum Expect {
    TextAppears {
        text: String,
    },
    TextGone {
        text: String,
    },
    /// the ROI's recognised words, joined, equal `text` after confusable folding
    TextEquals {
        text: String,
    },
    /// ROI pixels equal the reference crop (<= 2 % pixels differ)
    RegionMatches {
        reference: Image,
    },
    /// ROI pixels differ from the reference crop (> 10 % pixels differ)
    RegionDiffers {
        reference: Image,
    },
}

#[derive(Debug, Clone, Copy)]
pub enum RoiSpec {
    Whole,
    Px(Rect),
    Frac(f64, f64, f64, f64),
}

impl RoiSpec {
    pub fn resolve(&self, img: &Image) -> Rect {
        match *self {
            RoiSpec::Whole => Rect::new(0, 0, img.w as i32, img.h as i32),
            RoiSpec::Px(r) => r,
            RoiSpec::Frac(x, y, w, h) => Rect::new(
                (x * img.w as f64) as i32,
                (y * img.h as f64) as i32,
                (w * img.w as f64) as i32,
                (h * img.h as f64) as i32,
            ),
        }
    }
}

pub fn read_png(path: &str) -> Result<Image, String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut r = png::Decoder::new(std::io::BufReader::new(f))
        .read_info()
        .map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let ch = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        _ => return Err("reference png must be RGB or RGBA".into()),
    };
    let mut bgra = Vec::with_capacity(info.width as usize * info.height as usize * 4);
    for p in buf[..info.buffer_size()].chunks_exact(ch) {
        bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    Ok(Image {
        w: info.width as usize,
        h: info.height as usize,
        bgra,
    })
}

/// Fraction of pixels (BGR channel delta > 24) that differ between equally sized images.
pub fn diff_fraction(a: &Image, b: &Image) -> f64 {
    if a.w != b.w || a.h != b.h || a.w == 0 {
        return 1.0;
    }
    let n = a.w * a.h;
    let d = (0..n)
        .filter(|i| {
            (0..3).any(|k| (a.bgra[i * 4 + k] as i32 - b.bgra[i * 4 + k] as i32).abs() > 24)
        })
        .count();
    d as f64 / n as f64
}

impl Expect {
    /// Does the expectation hold on this capture? `langs` are tried in order (OCR text expectations).
    pub fn holds(
        &self,
        img: &Image,
        roi: &RoiSpec,
        ocr: &mut Ocr,
        langs: &[&str],
    ) -> Result<bool, String> {
        let r = roi.resolve(img);
        match self {
            Expect::TextAppears { text } => Ok(self.ocr_find(img, r, ocr, langs, text)? > 0),
            Expect::TextGone { text } => Ok(self.ocr_find(img, r, ocr, langs, text)? == 0),
            Expect::TextEquals { text } => {
                for l in langs {
                    let o = ocr.recognize(img, Some(r), l)?;
                    let joined: String = o
                        .words
                        .iter()
                        .map(|w| w.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if crate::ground::fold(&joined) == crate::ground::fold(text) {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Expect::RegionMatches { reference } => {
                let c = img.crop(&r).ok_or("empty roi")?;
                Ok(diff_fraction(&c, reference) <= 0.02)
            }
            Expect::RegionDiffers { reference } => {
                let c = img.crop(&r).ok_or("empty roi")?;
                Ok(diff_fraction(&c, reference) > 0.10)
            }
        }
    }
    fn ocr_find(
        &self,
        img: &Image,
        r: Rect,
        ocr: &mut Ocr,
        langs: &[&str],
        text: &str,
    ) -> Result<usize, String> {
        let mut n = 0;
        for l in langs {
            let o = ocr.recognize(img, Some(r), l)?;
            n += candidates(&o.words, text)
                .iter()
                .filter(|c| c.score >= 1.0)
                .count(); // exact after confusable folding only
        }
        Ok(n)
    }
    pub fn name(&self) -> &'static str {
        match self {
            Expect::TextAppears { .. } => "text_appears",
            Expect::TextGone { .. } => "text_gone",
            Expect::TextEquals { .. } => "text_equals",
            Expect::RegionMatches { .. } => "region_matches",
            Expect::RegionDiffers { .. } => "region_differs",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn img(v: u8) -> Image {
        Image {
            w: 10,
            h: 10,
            bgra: vec![v; 400],
        }
    }
    #[test]
    fn diff() {
        assert_eq!(diff_fraction(&img(0), &img(0)), 0.0);
        assert_eq!(diff_fraction(&img(0), &img(200)), 1.0);
        let e = Expect::RegionDiffers { reference: img(0) };
        let mut o = Ocr::new();
        assert!(e
            .holds(&img(200), &RoiSpec::Whole, &mut o, &["en-US"])
            .unwrap());
        assert!(!e
            .holds(&img(0), &RoiSpec::Whole, &mut o, &["en-US"])
            .unwrap());
    }
    #[test]
    fn frac_roi() {
        let r = RoiSpec::Frac(0.0, 0.5, 1.0, 0.5).resolve(&img(0));
        assert_eq!((r.y, r.h), (5, 5));
    }
}
