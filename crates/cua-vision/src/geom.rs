//! Coordinate transforms. Every point lives in exactly one space and is converted explicitly:
//! * image px   - pixels of a captured bitmap (origin top-left of the capture)
//! * screen px  - physical virtual-desktop pixels (origin may be negative: monitors left/above primary)
//! * logical    - DPI-virtualised coordinates a DPI-unaware process sees (screen px * 96 / dpi)

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }
    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        (r > x && b > y).then(|| Rect::new(x, y, r - x, b - y))
    }
    pub fn iou(&self, o: &Rect) -> f64 {
        match self.intersect(o) {
            None => 0.0,
            Some(i) => {
                let ia = (i.w as f64) * (i.h as f64);
                let ua = (self.w as f64) * (self.h as f64) + (o.w as f64) * (o.h as f64) - ia;
                if ua <= 0.0 {
                    0.0
                } else {
                    ia / ua
                }
            }
        }
    }
}

/// A captured region: where it sits on the physical virtual desktop and the scale of its pixels.
/// `scale` = capture pixels per screen pixel (1.0 for a 1:1 capture; 0.5 for a half-size downscale).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub origin_x: i32,
    pub origin_y: i32,
    pub scale: f64,
}

impl Frame {
    pub fn image_to_screen(&self, ix: f64, iy: f64) -> (i32, i32) {
        (
            self.origin_x + (ix / self.scale).round() as i32,
            self.origin_y + (iy / self.scale).round() as i32,
        )
    }
    pub fn screen_to_image(&self, sx: i32, sy: i32) -> (f64, f64) {
        (
            (sx - self.origin_x) as f64 * self.scale,
            (sy - self.origin_y) as f64 * self.scale,
        )
    }
    pub fn rect_to_screen(&self, r: &Rect) -> Rect {
        let (x0, y0) = self.image_to_screen(r.x as f64, r.y as f64);
        let (x1, y1) = self.image_to_screen(r.right() as f64, r.bottom() as f64);
        Rect::new(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
    }
}

/// Screen px -> logical (what a DPI-unaware process reports) for a monitor at `dpi`.
pub fn screen_to_logical(v: i32, dpi: u32) -> i32 {
    ((v as i64 * 96 + (dpi as i64) / 2).div_euclid(dpi as i64)) as i32
}

/// Logical -> screen px.
pub fn logical_to_screen(v: i32, dpi: u32) -> i32 {
    ((v as i64 * dpi as i64 + 48).div_euclid(96)) as i32
}

/// Absolute SendInput coordinates (0..65535 over the virtual desktop) for a physical screen point.
pub fn to_absolute(px: i32, py: i32, vx: i32, vy: i32, vw: i32, vh: i32) -> (i32, i32) {
    // Windows maps absolute x to pixel floor(ax * vw / 65536): aim at the pixel centre.
    let f = |p: i32, v: i32, n: i32| -> i32 {
        let n = n.max(1) as i64;
        ((((p - v) as i64) * 65536 + 32768) / n).clamp(0, 65535) as i32
    };
    (f(px, vx, vw), f(py, vy, vh))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_origin_roundtrip() {
        let f = Frame {
            origin_x: -1920,
            origin_y: -200,
            scale: 1.0,
        };
        let (sx, sy) = f.image_to_screen(100.0, 50.0);
        assert_eq!((sx, sy), (-1820, -150));
        let (ix, iy) = f.screen_to_image(sx, sy);
        assert_eq!((ix, iy), (100.0, 50.0));
    }

    #[test]
    fn downscaled_capture() {
        let f = Frame {
            origin_x: 100,
            origin_y: 100,
            scale: 0.5,
        };
        assert_eq!(f.image_to_screen(50.0, 25.0), (200, 150));
        let r = f.rect_to_screen(&Rect::new(10, 10, 20, 10));
        assert_eq!(r, Rect::new(120, 120, 40, 20));
    }

    #[test]
    fn dpi_roundtrip_exact_for_common_scales() {
        for dpi in [96u32, 120, 144, 192] {
            for v in [-3000, -1, 0, 1, 99, 1920, 3839] {
                let l = screen_to_logical(v, dpi);
                let s = logical_to_screen(l, dpi);
                // logical is coarser than physical: round trip may differ by < one logical unit
                assert!(
                    (s - v).abs() as f64 <= dpi as f64 / 96.0,
                    "dpi {dpi} v {v} -> {l} -> {s}"
                );
            }
        }
    }

    #[test]
    fn absolute_coordinates_with_negative_virtual_origin() {
        // virtual desktop: x from -1920..1919 (3840 wide), y 0..1079
        let back = |a: i32, n: i32| (a as i64 * n as i64 / 65536) as i32;
        for (px, py) in [(-1920, 0), (-1, 5), (0, 0), (1919, 1079), (-1000, 540)] {
            let (ax, ay) = to_absolute(px, py, -1920, 0, 3840, 1080);
            assert_eq!(back(ax, 3840) - 1920, px, "x {px}");
            assert_eq!(back(ay, 1080), py, "y {py}");
        }
    }

    #[test]
    fn rect_ops() {
        let a = Rect::new(0, 0, 10, 10);
        assert_eq!(
            a.intersect(&Rect::new(5, 5, 10, 10)),
            Some(Rect::new(5, 5, 5, 5))
        );
        assert!(a.intersect(&Rect::new(10, 0, 5, 5)).is_none());
        assert!((a.iou(&a) - 1.0).abs() < 1e-9);
        assert!(a.contains(9, 9) && !a.contains(10, 9));
    }
}
