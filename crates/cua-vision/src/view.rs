//! Window view for the model (`cua_view`) and per-step visual proof: pure image logic (no capture, no I/O).
//! Size caps, set-of-marks drawing, changed-region detection / bounding / merging, PNG + base64 encoding.
//! The crop is EVIDENCE for the model, never a verifier (see docs/BRIEF_VISION_2026-12-11.md).

use crate::capture::Image;
use crate::geom::Rect;

/// Full-window view: long side is capped here (never smaller: small UI must stay readable).
pub const VIEW_MAX_LONG_SIDE: usize = 1400;
/// Crops (region of cua_view, proof) are sent at native scale; both sides below this are upscaled x2.
pub const TINY_CROP_SIDE: usize = 200;
/// Proof crop caps (native px) and padding around the changed region.
pub const PROOF_MAX_W: i32 = 600;
pub const PROOF_MAX_H: i32 = 400;
pub const PROOF_PAD: i32 = 12;
/// Total proof images per cua_run call.
pub const PROOF_MAX_IMAGES: usize = 3;
/// Marks drawn on one view (largest/most useful first is not guessed: document order, bounded).
pub const MAX_MARKS: usize = 80;
/// Pixel-difference threshold (any BGR channel) and tile size of the change detector.
pub const DIFF_CHANNEL_DELTA: i32 = 24;
pub const DIFF_TILE: usize = 8;
/// Two changed regions closer than this (px) are one region.
pub const MERGE_GAP: i32 = 24;

/// Output scale of a full-window view: <= 1.0, long side capped at VIEW_MAX_LONG_SIDE.
pub fn view_scale(w: usize, h: usize) -> f64 {
    let long = w.max(h).max(1);
    if long <= VIEW_MAX_LONG_SIDE {
        1.0
    } else {
        VIEW_MAX_LONG_SIDE as f64 / long as f64
    }
}

/// Area-average downscale to exactly (nw, nh) (box filter: keeps text readable better than nearest).
pub fn resize_area(img: &Image, nw: usize, nh: usize) -> Image {
    let (nw, nh) = (nw.max(1), nh.max(1));
    if nw == img.w && nh == img.h {
        return img.clone();
    }
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        let y0 = y * img.h / nh;
        let y1 = (((y + 1) * img.h).div_ceil(nh)).clamp(y0 + 1, img.h);
        for x in 0..nw {
            let x0 = x * img.w / nw;
            let x1 = (((x + 1) * img.w).div_ceil(nw)).clamp(x0 + 1, img.w);
            let mut acc = [0u32; 3];
            let mut n = 0u32;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * img.w + sx) * 4;
                    acc[0] += img.bgra[i] as u32;
                    acc[1] += img.bgra[i + 1] as u32;
                    acc[2] += img.bgra[i + 2] as u32;
                    n += 1;
                }
            }
            let o = (y * nw + x) * 4;
            out[o] = (acc[0] / n) as u8;
            out[o + 1] = (acc[1] / n) as u8;
            out[o + 2] = (acc[2] / n) as u8;
            out[o + 3] = 255;
        }
    }
    Image {
        w: nw,
        h: nh,
        bgra: out,
    }
}

/// Integer-factor nearest upscale (crisp pixels for tiny crops).
pub fn upscale(img: &Image, k: usize) -> Image {
    if k <= 1 {
        return img.clone();
    }
    let (nw, nh) = (img.w * k, img.h * k);
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            let s = ((y / k) * img.w + x / k) * 4;
            let o = (y * nw + x) * 4;
            out[o..o + 4].copy_from_slice(&img.bgra[s..s + 4]);
        }
    }
    Image {
        w: nw,
        h: nh,
        bgra: out,
    }
}

/// A prepared image for the model and the transform from window px to its px.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub image: Image,
    /// output px per source (window) px
    pub scale: f64,
    /// source rect that was cut (the whole window when no region was asked for)
    pub crop: Rect,
}

impl Prepared {
    /// Window-px rect -> output-image px rect (clamped to the image; None when fully outside).
    pub fn to_out(&self, r: &Rect) -> Option<Rect> {
        let x0 = ((r.x - self.crop.x) as f64 * self.scale).round() as i32;
        let y0 = ((r.y - self.crop.y) as f64 * self.scale).round() as i32;
        let x1 = ((r.right() - self.crop.x) as f64 * self.scale).round() as i32;
        let y1 = ((r.bottom() - self.crop.y) as f64 * self.scale).round() as i32;
        Rect::new(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)).intersect(&Rect::new(
            0,
            0,
            self.image.w as i32,
            self.image.h as i32,
        ))
    }
}

/// Full window (long side capped) or a region at native scale (tiny crops x2).
pub fn prepare_view(full: &Image, region: Option<Rect>) -> Result<Prepared, String> {
    match region {
        None => {
            let s = view_scale(full.w, full.h);
            let image = if s < 1.0 {
                resize_area(
                    full,
                    (full.w as f64 * s).round() as usize,
                    (full.h as f64 * s).round() as usize,
                )
            } else {
                full.clone()
            };
            Ok(Prepared {
                image,
                scale: s,
                crop: Rect::new(0, 0, full.w as i32, full.h as i32),
            })
        }
        Some(r) => {
            if r.w <= 0 || r.h <= 0 {
                return Err("region must have positive w and h".into());
            }
            let c = full.crop(&r).ok_or("region is outside the window")?;
            let crop = Rect::new(r.x.max(0), r.y.max(0), c.w as i32, c.h as i32);
            let tiny = c.w < TINY_CROP_SIDE && c.h < TINY_CROP_SIDE;
            let (image, scale) = if tiny {
                (upscale(&c, 2), 2.0)
            } else {
                (c, 1.0)
            };
            // a huge region is still bounded like a full view
            if image.w.max(image.h) > VIEW_MAX_LONG_SIDE {
                let s = view_scale(image.w, image.h);
                let nw = (image.w as f64 * s).round() as usize;
                let nh = (image.h as f64 * s).round() as usize;
                return Ok(Prepared {
                    image: resize_area(&image, nw, nh),
                    scale: scale * s,
                    crop,
                });
            }
            Ok(Prepared { image, scale, crop })
        }
    }
}

// ------------------------------------------------------------------------------------------ marks

/// One drawn mark: number + box in OUTPUT image px.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkBox {
    pub n: u32,
    pub rect: Rect,
}

const GLYPHS: [[u8; 7]; 10] = [
    [
        0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
    ], // 0
    [
        0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ], // 1
    [
        0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
    ], // 2
    [
        0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
    ], // 3
    [
        0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
    ], // 4
    [
        0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
    ], // 5
    [
        0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
    ], // 6
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
    ], // 7
    [
        0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
    ], // 8
    [
        0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
    ], // 9
];

/// High-contrast box colours (B, G, R), cycled by mark number; label text is always white on a dark outline.
const PALETTE: [[u8; 3]; 6] = [
    [40, 40, 230], // red
    [200, 90, 0],  // blue
    [0, 140, 0],   // green
    [180, 0, 180], // magenta
    [0, 120, 230], // orange
    [160, 130, 0], // teal
];

fn put(img: &mut Image, x: i32, y: i32, c: [u8; 3]) {
    if x < 0 || y < 0 || x >= img.w as i32 || y >= img.h as i32 {
        return;
    }
    let i = (y as usize * img.w + x as usize) * 4;
    img.bgra[i] = c[0];
    img.bgra[i + 1] = c[1];
    img.bgra[i + 2] = c[2];
    img.bgra[i + 3] = 255;
}

fn fill(img: &mut Image, r: &Rect, c: [u8; 3]) {
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            put(img, x, y, c);
        }
    }
}

fn outline(img: &mut Image, r: &Rect, t: i32, c: [u8; 3]) {
    fill(img, &Rect::new(r.x, r.y, r.w, t), c);
    fill(img, &Rect::new(r.x, r.bottom() - t, r.w, t), c);
    fill(img, &Rect::new(r.x, r.y, t, r.h), c);
    fill(img, &Rect::new(r.right() - t, r.y, t, r.h), c);
}

/// Label size (px) for mark number `n` at glyph scale 2: 5x7 glyphs, 1 glyph column gap, 2 px padding.
pub fn label_size(n: u32) -> (i32, i32) {
    let digits = n.to_string().len() as i32;
    (digits * 12 - 2 + 4, 14 + 4)
}

fn draw_label(img: &mut Image, x: i32, y: i32, n: u32, bg: [u8; 3]) {
    let (w, h) = label_size(n);
    fill(img, &Rect::new(x - 1, y - 1, w + 2, h + 2), [0, 0, 0]);
    fill(img, &Rect::new(x, y, w, h), bg);
    for (i, ch) in n.to_string().bytes().enumerate() {
        let g = &GLYPHS[(ch - b'0') as usize];
        for (gy, row) in g.iter().enumerate() {
            for gx in 0..5 {
                if row & (1 << (4 - gx)) != 0 {
                    let px = x + 2 + i as i32 * 12 + gx * 2;
                    let py = y + 2 + gy as i32 * 2;
                    fill(img, &Rect::new(px, py, 2, 2), [255, 255, 255]);
                }
            }
        }
    }
}

fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.intersect(b).is_some()
}

/// Draw numbered boxes. Labels sit just outside the top-left corner (not over the control's own text) and move to
/// another corner / inside when that would cover another label or fall off the image. Returns the label rects.
pub fn draw_marks(img: &mut Image, marks: &[MarkBox]) -> Vec<Rect> {
    let mut placed: Vec<Rect> = Vec::new();
    for m in marks {
        let c = PALETTE[(m.n as usize) % PALETTE.len()];
        outline(img, &m.rect, 2.min(m.rect.w.min(m.rect.h).max(1)), c);
        let (lw, lh) = label_size(m.n);
        let r = m.rect;
        let cands = [
            (r.x, r.y - lh - 1),              // above, left
            (r.x, r.y + 2),                   // inside, top-left
            (r.right() - lw, r.y - lh - 1),   // above, right
            (r.right() - lw, r.y + 2),        // inside, top-right
            (r.x, r.bottom() + 1),            // below, left
            (r.right() - lw, r.bottom() + 1), // below, right
            (r.right() + 1, r.y),             // right of the box
            (r.x - lw - 1, r.y),              // left of the box
        ];
        let fits = |x: i32, y: i32, placed: &Vec<Rect>| {
            let l = Rect::new(x - 1, y - 1, lw + 2, lh + 2);
            x >= 0
                && y >= 0
                && x + lw <= img.w as i32
                && y + lh <= img.h as i32
                && !placed.iter().any(|p| overlaps(p, &l))
        };
        let pick = cands
            .iter()
            .find(|(x, y)| fits(*x, *y, &placed))
            .copied()
            .unwrap_or((
                r.x.clamp(0, (img.w as i32 - lw).max(0)),
                (r.y - lh - 1).clamp(0, (img.h as i32 - lh).max(0)),
            ));
        draw_label(img, pick.0, pick.1, m.n, c);
        placed.push(Rect::new(pick.0 - 1, pick.1 - 1, lw + 2, lh + 2));
    }
    placed
}

// ------------------------------------------------------------------------------------------ diff / proof

#[derive(Debug, Clone, PartialEq)]
pub struct Diff {
    /// fraction of pixels that changed (same metric family as expect::diff_fraction)
    pub fraction: f64,
    /// merged changed regions, largest first (image px)
    pub rects: Vec<Rect>,
}

/// Changed regions between two captures of the same window. A tile counts as changed when >= 2 of its pixels
/// differ (a lone pixel is noise). Size mismatch (window resized) = one region covering the whole `after`.
pub fn diff_regions(a: &Image, b: &Image) -> Diff {
    if a.w != b.w || a.h != b.h || a.w == 0 || b.w == 0 {
        return Diff {
            fraction: 1.0,
            rects: vec![Rect::new(0, 0, b.w as i32, b.h as i32)],
        };
    }
    let (tw, th) = (a.w.div_ceil(DIFF_TILE), a.h.div_ceil(DIFF_TILE));
    let mut counts = vec![0u32; tw * th];
    let mut total = 0usize;
    for y in 0..a.h {
        let row = y * a.w * 4;
        for x in 0..a.w {
            let i = row + x * 4;
            if (0..3)
                .any(|k| (a.bgra[i + k] as i32 - b.bgra[i + k] as i32).abs() > DIFF_CHANNEL_DELTA)
            {
                counts[(y / DIFF_TILE) * tw + x / DIFF_TILE] += 1;
                total += 1;
            }
        }
    }
    let fraction = total as f64 / (a.w * a.h) as f64;
    let mut rects: Vec<Rect> = Vec::new();
    for ty in 0..th {
        for tx in 0..tw {
            if counts[ty * tw + tx] >= 2 {
                let t = DIFF_TILE as i32;
                let r = Rect::new(tx as i32 * t, ty as i32 * t, t, t);
                rects.push(
                    r.intersect(&Rect::new(0, 0, a.w as i32, a.h as i32))
                        .unwrap(),
                );
            }
        }
    }
    Diff {
        fraction,
        rects: merge_rects(rects, MERGE_GAP),
    }
}

fn bbox(a: &Rect, b: &Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    Rect::new(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}

fn near(a: &Rect, b: &Rect, gap: i32) -> bool {
    a.x - gap < b.right()
        && b.x - gap < a.right()
        && a.y - gap < b.bottom()
        && b.y - gap < a.bottom()
}

/// Merge rectangles that overlap or are within `gap` px, to a fixed point. Result sorted by area, largest first.
pub fn merge_rects(mut rects: Vec<Rect>, gap: i32) -> Vec<Rect> {
    loop {
        let mut merged = false;
        'outer: for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                if near(&rects[i], &rects[j], gap) {
                    let u = bbox(&rects[i], &rects[j]);
                    rects[i] = u;
                    rects.remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged {
            break;
        }
    }
    rects.sort_by_key(|r| -(r.w as i64 * r.h as i64));
    rects
}

/// The one crop attached for a step: union of all changed regions + padding when it fits the cap (600x400),
/// otherwise the largest region centred and capped. Always inside the image, never larger than the cap.
pub fn proof_crop(rects: &[Rect], img_w: i32, img_h: i32) -> Option<Rect> {
    let first = rects.first()?;
    let full = Rect::new(0, 0, img_w, img_h);
    let pad = |r: &Rect| {
        Rect::new(
            r.x - PROOF_PAD,
            r.y - PROOF_PAD,
            r.w + 2 * PROOF_PAD,
            r.h + 2 * PROOF_PAD,
        )
    };
    let mut u = *first;
    for r in &rects[1..] {
        u = bbox(&u, r);
    }
    let u = pad(&u);
    let chosen = if u.w <= PROOF_MAX_W && u.h <= PROOF_MAX_H {
        u
    } else {
        let p = pad(first);
        let (cx, cy) = p.center();
        let w = p.w.min(PROOF_MAX_W);
        let h = p.h.min(PROOF_MAX_H);
        Rect::new(cx - w / 2, cy - h / 2, w, h)
    };
    // clamp into the image without growing (shift first, then intersect)
    let w = chosen.w.min(img_w);
    let h = chosen.h.min(img_h);
    let x = chosen.x.clamp(0, (img_w - w).max(0));
    let y = chosen.y.clamp(0, (img_h - h).max(0));
    Rect::new(x, y, w, h).intersect(&full)
}

/// Image budget of one cua_run call.
#[derive(Debug, Clone, Copy)]
pub struct ProofBudget {
    pub left: usize,
}

impl Default for ProofBudget {
    fn default() -> Self {
        ProofBudget {
            left: PROOF_MAX_IMAGES,
        }
    }
}

impl ProofBudget {
    /// Take one image slot; false when the budget is spent.
    pub fn take(&mut self) -> bool {
        if self.left == 0 {
            false
        } else {
            self.left -= 1;
            true
        }
    }
}

// ------------------------------------------------------------------------------------------ encoding

/// PNG (RGB, opaque) bytes of an image.
pub fn encode_png(img: &Image) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.w as u32, img.h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        let mut rgb = Vec::with_capacity(img.w * img.h * 3);
        for px in img.bgra.chunks_exact(4) {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        w.write_image_data(&rgb).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        s.push(B64[(n >> 18) as usize & 63] as char);
        s.push(B64[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        s.push(if c.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    s
}

/// True when every pixel is (near-)identical black: a protected / failed WGC frame must not be sent as a "view".
pub fn looks_blank(img: &Image) -> bool {
    if img.w == 0 || img.h == 0 {
        return true;
    }
    let mut max = 0u8;
    for px in img.bgra.chunks_exact(4) {
        max = max.max(px[0]).max(px[1]).max(px[2]);
        if max > 8 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, v: u8) -> Image {
        Image {
            w,
            h,
            bgra: vec![v; w * h * 4],
        }
    }

    fn paint(img: &mut Image, r: Rect, v: u8) {
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let i = (y as usize * img.w + x as usize) * 4;
                img.bgra[i..i + 3].fill(v);
            }
        }
    }

    #[test]
    fn full_view_long_side_capped_small_untouched() {
        assert_eq!(view_scale(800, 600), 1.0);
        assert_eq!(view_scale(1400, 900), 1.0);
        let s = view_scale(2800, 1600);
        assert!((s - 0.5).abs() < 1e-9);
        let big = solid(2800, 1600, 200);
        let p = prepare_view(&big, None).unwrap();
        assert_eq!(p.image.w.max(p.image.h), 1400);
        assert!((p.scale - 0.5).abs() < 1e-9);
        let small = solid(640, 480, 9);
        let p = prepare_view(&small, None).unwrap();
        assert_eq!((p.image.w, p.image.h, p.scale), (640, 480, 1.0));
    }

    #[test]
    fn crop_native_scale_tiny_crop_upscaled_x2() {
        let img = solid(1000, 800, 50);
        let p = prepare_view(&img, Some(Rect::new(10, 10, 300, 200))).unwrap();
        assert_eq!((p.image.w, p.image.h, p.scale), (300, 200, 1.0));
        let p = prepare_view(&img, Some(Rect::new(10, 10, 100, 50))).unwrap();
        assert_eq!((p.image.w, p.image.h, p.scale), (200, 100, 2.0));
        assert!(prepare_view(&img, Some(Rect::new(5000, 5, 10, 10))).is_err());
        assert!(prepare_view(&img, Some(Rect::new(0, 0, 0, 10))).is_err());
        // a crop reaching past the edge is clipped, not stretched
        let p = prepare_view(&img, Some(Rect::new(900, 700, 400, 400))).unwrap();
        assert_eq!((p.crop.w, p.crop.h), (100, 100)); // clipped to the window edge
        assert_eq!((p.image.w, p.image.h, p.scale), (200, 200, 2.0)); // < 200 px both sides -> x2
    }

    #[test]
    fn huge_region_is_still_capped() {
        let img = solid(3000, 1000, 5);
        let p = prepare_view(&img, Some(Rect::new(0, 0, 3000, 1000))).unwrap();
        assert!(p.image.w <= 1400 && p.image.h <= 1400);
    }

    #[test]
    fn to_out_maps_window_px_to_image_px() {
        let img = solid(2000, 1000, 5);
        let p = prepare_view(&img, None).unwrap(); // scale 0.7
        let r = p.to_out(&Rect::new(1000, 500, 200, 100)).unwrap();
        assert_eq!((r.x, r.y, r.w, r.h), (700, 350, 140, 70));
        assert!(p.to_out(&Rect::new(5000, 5000, 10, 10)).is_none());
    }

    #[test]
    fn marks_drawn_in_distinct_labels_no_overlap() {
        let mut img = solid(300, 200, 255);
        let marks = vec![
            MarkBox {
                n: 1,
                rect: Rect::new(20, 30, 60, 20),
            },
            MarkBox {
                n: 2,
                rect: Rect::new(24, 34, 60, 20),
            }, // nearly the same place
            MarkBox {
                n: 12,
                rect: Rect::new(0, 0, 40, 20),
            }, // at the image edge: label cannot go above
        ];
        let before = img.clone();
        let labels = draw_marks(&mut img, &marks);
        assert_eq!(labels.len(), 3);
        for i in 0..labels.len() {
            for j in (i + 1)..labels.len() {
                assert!(
                    !overlaps(&labels[i], &labels[j]),
                    "{:?} {:?}",
                    labels[i],
                    labels[j]
                );
            }
            let l = labels[i];
            assert!(l.x >= -1 && l.y >= -1 && l.right() <= 302 && l.bottom() <= 202);
        }
        assert_ne!(img.bgra, before.bgra);
    }

    #[test]
    fn diff_nothing_changed_gives_no_region() {
        let a = solid(200, 100, 128);
        let d = diff_regions(&a, &a.clone());
        assert_eq!(d.fraction, 0.0);
        assert!(d.rects.is_empty());
        assert!(proof_crop(&d.rects, 200, 100).is_none());
    }

    #[test]
    fn diff_finds_and_bounds_a_changed_region() {
        let a = solid(400, 300, 100);
        let mut b = a.clone();
        paint(&mut b, Rect::new(100, 100, 60, 30), 220);
        let d = diff_regions(&a, &b);
        assert_eq!(d.rects.len(), 1);
        let r = d.rects[0];
        assert!(r.x <= 100 && r.y <= 100 && r.right() >= 160 && r.bottom() >= 130);
        assert!(r.w <= 60 + 2 * DIFF_TILE as i32 && r.h <= 30 + 2 * DIFF_TILE as i32);
        let c = proof_crop(&d.rects, 400, 300).unwrap();
        assert!(c.x <= 100 - 4 && c.right() >= 160 + 4); // padded
        assert!(c.w <= PROOF_MAX_W && c.h <= PROOF_MAX_H);
    }

    #[test]
    fn lone_pixel_is_noise_two_pixels_are_not() {
        let a = solid(64, 64, 0);
        let mut b = a.clone();
        paint(&mut b, Rect::new(10, 10, 1, 1), 255);
        assert!(diff_regions(&a, &b).rects.is_empty());
        paint(&mut b, Rect::new(11, 10, 1, 1), 255);
        assert_eq!(diff_regions(&a, &b).rects.len(), 1);
    }

    #[test]
    fn adjacent_regions_merge_far_ones_do_not() {
        let m = merge_rects(
            vec![
                Rect::new(0, 0, 10, 10),
                Rect::new(20, 0, 10, 10),
                Rect::new(300, 300, 10, 10),
            ],
            MERGE_GAP,
        );
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].x, m[0].w), (0, 30)); // the merged pair is the larger one
                                               // chain: a-b near, b-c near, a-c far => one region
        let m = merge_rects(
            vec![
                Rect::new(0, 0, 10, 10),
                Rect::new(30, 0, 10, 10),
                Rect::new(60, 0, 10, 10),
            ],
            MERGE_GAP,
        );
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].w, 70);
    }

    #[test]
    fn proof_crop_is_capped_and_inside_the_image() {
        // changed region larger than the cap: the largest region, centred, capped
        let c = proof_crop(&[Rect::new(0, 0, 1500, 900)], 1600, 1000).unwrap();
        assert!(c.w <= PROOF_MAX_W && c.h <= PROOF_MAX_H);
        assert!(c.x >= 0 && c.y >= 0 && c.right() <= 1600 && c.bottom() <= 1000);
        // region touching the corner: shifted, not clipped to a sliver
        let c = proof_crop(&[Rect::new(0, 0, 20, 20)], 1600, 1000).unwrap();
        assert_eq!((c.x, c.y), (0, 0));
        assert!(c.w >= 20 && c.h >= 20);
        // window smaller than the cap
        let c = proof_crop(&[Rect::new(10, 10, 20, 20)], 100, 80).unwrap();
        assert!(c.right() <= 100 && c.bottom() <= 80);
        // two far regions whose union exceeds the cap: crop follows the larger
        let c = proof_crop(
            &[Rect::new(100, 100, 80, 80), Rect::new(1200, 700, 40, 40)],
            1600,
            1000,
        )
        .unwrap();
        assert!(c.intersect(&Rect::new(100, 100, 80, 80)).is_some());
        assert!(c.w <= PROOF_MAX_W && c.h <= PROOF_MAX_H);
    }

    #[test]
    fn size_mismatch_is_a_full_change() {
        let d = diff_regions(&solid(100, 100, 1), &solid(120, 100, 1));
        assert_eq!(d.fraction, 1.0);
        assert_eq!(d.rects, vec![Rect::new(0, 0, 120, 100)]);
    }

    #[test]
    fn budget_allows_three_images_then_refuses() {
        let mut b = ProofBudget::default();
        assert!(b.take() && b.take() && b.take());
        assert!(!b.take());
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn png_has_signature_and_round_trips_size() {
        let img = solid(7, 5, 77);
        let b = encode_png(&img).unwrap();
        assert_eq!(&b[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let mut r = png::Decoder::new(std::io::Cursor::new(b))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size()];
        let i = r.next_frame(&mut buf).unwrap();
        assert_eq!((i.width, i.height), (7, 5));
    }

    #[test]
    fn blank_frame_detected() {
        assert!(looks_blank(&solid(10, 10, 0)));
        let mut a = solid(10, 10, 0);
        paint(&mut a, Rect::new(1, 1, 2, 2), 200);
        assert!(!looks_blank(&a));
    }
}
