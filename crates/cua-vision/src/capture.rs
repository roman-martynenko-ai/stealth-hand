//! Pixel capture: Windows.Graphics.Capture (per-window, works for occluded windows) and DXGI desktop
//! duplication (per-output, with dirty-rect metadata). Both return tight BGRA8 bitmaps plus a `Frame`
//! (screen origin + scale) so every pixel can be mapped back to physical screen coordinates.
//!
//! Resource bounds: one D3D11 device per `Capturer` (hardware, no render targets, staging texture only),
//! frame pool depth 1, session closed after each capture, a hard pixel cap (`MAX_PIXELS`), and the
//! staging texture is recreated only when the size changes.

use crate::geom::{Frame, Rect};
use serde::Serialize;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::core::{Interface, Result as WResult};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

pub const MAX_PIXELS: usize = 3840 * 2160 * 2;

#[derive(Debug, Clone)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    /// tight BGRA8, w*h*4 bytes
    pub bgra: Vec<u8>,
}

impl Image {
    pub fn crop(&self, r: &Rect) -> Option<Image> {
        let full = Rect::new(0, 0, self.w as i32, self.h as i32);
        let r = full.intersect(r)?;
        let mut out = Vec::with_capacity((r.w * r.h * 4) as usize);
        for y in r.y..r.bottom() {
            let s = (y as usize * self.w + r.x as usize) * 4;
            out.extend_from_slice(&self.bgra[s..s + r.w as usize * 4]);
        }
        Some(Image {
            w: r.w as usize,
            h: r.h as usize,
            bgra: out,
        })
    }
    pub fn write_png(&self, path: &str) -> Result<(), String> {
        let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), self.w as u32, self.h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        let mut rgba = self.bgra.clone();
        for px in rgba.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        w.write_image_data(&rgba).map_err(|e| e.to_string())
    }
    /// 64-bit FNV-1a over the pixels (OCR cache key, change detection).
    pub fn hash(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for b in &self.bgra {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^ ((self.w as u64) << 32) ^ self.h as u64
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CaptureMeta {
    pub method: &'static str,
    pub frame: Frame,
    pub width: usize,
    pub height: usize,
    pub capture_ms: f64,
    pub dirty_rects: Vec<Rect>,
    pub accumulated_frames: u32,
}

pub struct Capturer {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    winrt_dev: IDirect3DDevice,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    live: HashMap<u64, LiveWin>,
}

/// A window capture session kept open between calls (a fresh session costs ~50 ms to the first frame; an open one
/// delivers the latest frame at once). Closed after `LIVE_TTL` without use so the capture indicator never lingers.
struct LiveWin {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: (i32, i32),
    last: Option<Image>,
    used: Instant,
}

impl LiveWin {
    fn close(&self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

pub const LIVE_TTL: Duration = Duration::from_millis(2500);
const LIVE_MAX: usize = 4;
/// How long an after-action capture waits for the compositor to deliver a frame newer than the previous one.
const SETTLE_WAIT: Duration = Duration::from_millis(90);

fn w<T>(r: WResult<T>, what: &str) -> Result<T, String> {
    r.map_err(|e| format!("{what}: {e}"))
}

impl Capturer {
    pub fn new() -> Result<Self, String> {
        Self::with_adapter(None)
    }

    /// Device on a specific adapter (desktop duplication needs the output's own adapter).
    pub fn with_adapter(ad: Option<&IDXGIAdapter>) -> Result<Self, String> {
        Self::with_adapter_flags(ad, D3D11_CREATE_DEVICE_BGRA_SUPPORT)
    }

    pub fn with_adapter_flags(
        ad: Option<&IDXGIAdapter>,
        flags: D3D11_CREATE_DEVICE_FLAG,
    ) -> Result<Self, String> {
        unsafe {
            let mut dev = None;
            let mut ctx = None;
            w(
                D3D11CreateDevice(
                    ad,
                    if ad.is_some() {
                        D3D_DRIVER_TYPE_UNKNOWN
                    } else {
                        D3D_DRIVER_TYPE_HARDWARE
                    },
                    HMODULE::default(),
                    flags,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut dev),
                    None,
                    Some(&mut ctx),
                ),
                "D3D11CreateDevice",
            )?;
            let dev = dev.ok_or("no device")?;
            let ctx = ctx.ok_or("no context")?;
            let dxgi: IDXGIDevice = w(dev.cast(), "IDXGIDevice")?;
            let insp = w(
                CreateDirect3D11DeviceFromDXGIDevice(&dxgi),
                "CreateDirect3D11Device",
            )?;
            let winrt_dev: IDirect3DDevice = w(insp.cast(), "IDirect3DDevice")?;
            Ok(Capturer {
                dev,
                ctx,
                winrt_dev,
                staging: None,
                live: HashMap::new(),
            })
        }
    }

    fn read_texture(&mut self, tex: &ID3D11Texture2D) -> Result<Image, String> {
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut d);
            let (tw, th) = (d.Width, d.Height);
            if (tw as usize) * (th as usize) > MAX_PIXELS {
                return Err(format!("capture too large: {tw}x{th}"));
            }
            let need_new = !matches!(&self.staging, Some((_, a, b)) if *a == tw && *b == th);
            if need_new {
                let sd = D3D11_TEXTURE2D_DESC {
                    Width: tw,
                    Height: th,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut st = None;
                w(
                    self.dev.CreateTexture2D(&sd, None, Some(&mut st)),
                    "CreateTexture2D(staging)",
                )?;
                self.staging = Some((st.ok_or("staging")?, tw, th));
            }
            let st = &self.staging.as_ref().unwrap().0;
            self.ctx.CopyResource(st, tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            w(self.ctx.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut m)), "Map")?;
            let mut out = vec![0u8; tw as usize * th as usize * 4];
            for y in 0..th as usize {
                let src = std::slice::from_raw_parts(
                    (m.pData as *const u8).add(y * m.RowPitch as usize),
                    tw as usize * 4,
                );
                out[y * tw as usize * 4..(y + 1) * tw as usize * 4].copy_from_slice(src);
            }
            self.ctx.Unmap(st, 0);
            Ok(Image {
                w: tw as usize,
                h: th as usize,
                bgra: out,
            })
        }
    }

    /// Windows.Graphics.Capture of one top-level window (also works when it is partly covered).
    pub fn window(&mut self, hwnd: u64, timeout: Duration) -> Result<(Image, CaptureMeta), String> {
        let t0 = Instant::now();
        unsafe {
            let h = HWND(hwnd as isize as *mut _);
            let interop = w(
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>(),
                "capture interop",
            )?;
            let item: GraphicsCaptureItem = w(interop.CreateForWindow(h), "CreateForWindow")?;
            let (img, ms) = self.grab_item(&item, timeout, t0)?;
            let r = frame_bounds(h);
            let meta = CaptureMeta {
                method: "wgc_window",
                frame: Frame {
                    origin_x: r.x,
                    origin_y: r.y,
                    scale: 1.0,
                },
                width: img.w,
                height: img.h,
                capture_ms: ms,
                dirty_rects: vec![],
                accumulated_frames: 1,
            };
            Ok((img, meta))
        }
    }

    /// Close live window sessions idle for longer than `LIVE_TTL`.
    pub fn reap_live(&mut self) {
        let now = Instant::now();
        self.live.retain(|_, l| {
            let keep = now.duration_since(l.used) <= LIVE_TTL;
            if !keep {
                l.close();
            }
            keep
        });
    }

    pub fn close_live(&mut self) {
        for (_, l) in self.live.drain() {
            l.close();
        }
    }

    /// Latest frame of one window from a persistent WGC session (same pixels as `window`, no per-call session
    /// setup). `settle`: for a capture right after an action, wait up to `SETTLE_WAIT` for a frame newer than the
    /// previous one (an unchanged window delivers none: the previous frame is then the current content).
    pub fn window_live(
        &mut self,
        hwnd: u64,
        settle: bool,
        timeout: Duration,
    ) -> Result<(Image, CaptureMeta), String> {
        let t0 = Instant::now();
        self.reap_live();
        unsafe {
            let h = HWND(hwnd as isize as *mut _);
            let mut live = match self.live.remove(&hwnd) {
                Some(l) => l,
                None => {
                    if self.live.len() >= LIVE_MAX {
                        self.close_live();
                    }
                    let interop = w(
                        windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>(
                        ),
                        "capture interop",
                    )?;
                    let item: GraphicsCaptureItem =
                        w(interop.CreateForWindow(h), "CreateForWindow")?;
                    let size = w(item.Size(), "item.Size")?;
                    let pool = w(
                        Direct3D11CaptureFramePool::CreateFreeThreaded(
                            &self.winrt_dev,
                            DirectXPixelFormat::B8G8R8A8UIntNormalized,
                            2,
                            size,
                        ),
                        "FramePool",
                    )?;
                    let session = w(pool.CreateCaptureSession(&item), "CreateCaptureSession")?;
                    let _ = session.SetIsCursorCaptureEnabled(false);
                    let _ = session.SetIsBorderRequired(false);
                    w(session.StartCapture(), "StartCapture")?;
                    LiveWin {
                        pool,
                        session,
                        size: (size.Width, size.Height),
                        last: None,
                        used: Instant::now(),
                    }
                }
            };
            let res = self.live_frame(&mut live, settle, timeout, t0);
            live.used = Instant::now();
            match res {
                Ok(img) => {
                    self.live.insert(hwnd, live);
                    let r = frame_bounds(h);
                    let meta = CaptureMeta {
                        method: "wgc_window",
                        frame: Frame {
                            origin_x: r.x,
                            origin_y: r.y,
                            scale: 1.0,
                        },
                        width: img.w,
                        height: img.h,
                        capture_ms: t0.elapsed().as_secs_f64() * 1000.0,
                        dirty_rects: vec![],
                        accumulated_frames: 1,
                    };
                    Ok((img, meta))
                }
                Err(e) => {
                    live.close(); // a broken session is never reused
                    Err(e)
                }
            }
        }
    }

    fn live_frame(
        &mut self,
        live: &mut LiveWin,
        settle: bool,
        timeout: Duration,
        t0: Instant,
    ) -> Result<Image, String> {
        let mut wait = if settle && live.last.is_some() {
            SETTLE_WAIT
        } else {
            timeout
        };
        let mut started = Instant::now();
        let mut settled_at: Option<Instant> = None;
        loop {
            let mut newest = None;
            while let Ok(f) = live.pool.TryGetNextFrame() {
                newest = Some(f);
            }
            if let Some(f) = newest {
                let cs = w(f.ContentSize(), "ContentSize")?;
                if (cs.Width, cs.Height) != live.size {
                    // the window was resized: new pool size, the old frame and the cached image are void
                    w(
                        live.pool.Recreate(
                            &self.winrt_dev,
                            DirectXPixelFormat::B8G8R8A8UIntNormalized,
                            2,
                            cs,
                        ),
                        "pool.Recreate",
                    )?;
                    live.size = (cs.Width, cs.Height);
                    live.last = None;
                    wait = timeout;
                    started = Instant::now();
                    continue;
                }
                let surface = w(f.Surface(), "Surface")?;
                let access: IDirect3DDxgiInterfaceAccess =
                    w(surface.cast(), "DxgiInterfaceAccess")?;
                let tex: ID3D11Texture2D = w(unsafe { access.GetInterface() }, "GetInterface")?;
                live.last = Some(self.read_texture(&tex)?);
                // right after an action take the newest frame of the next few ms (the change may span frames)
                if settle && settled_at.is_none() {
                    settled_at = Some(Instant::now());
                    std::thread::sleep(Duration::from_millis(4));
                    continue;
                }
                break;
            }
            if settled_at.is_some() {
                break;
            }
            if live.last.is_some() && !settle {
                break; // nothing newer than the cached frame: the window has not changed
            }
            if started.elapsed() >= wait {
                break;
            }
            if t0.elapsed() >= timeout {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        live.last
            .clone()
            .ok_or_else(|| "no frame within timeout".into())
    }

    /// WGC capture of a whole monitor (fallback where DXGI duplication is unavailable).
    pub fn monitor(
        &mut self,
        index: usize,
        timeout: Duration,
    ) -> Result<(Image, CaptureMeta), String> {
        use windows::core::BOOL;
        use windows::Win32::Foundation::LPARAM;
        use windows::Win32::Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
        };
        unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
            unsafe { (*(l.0 as *mut Vec<HMONITOR>)).push(m) };
            BOOL(1)
        }
        let t0 = Instant::now();
        unsafe {
            let mut mons: Vec<HMONITOR> = Vec::new();
            let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut mons as *mut _ as isize));
            let m = *mons.get(index).ok_or("monitor index out of range")?;
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(m, &mut mi).as_bool() {
                return Err("GetMonitorInfo".into());
            }
            let interop = w(
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>(),
                "capture interop",
            )?;
            let item: GraphicsCaptureItem = w(interop.CreateForMonitor(m), "CreateForMonitor")?;
            let (img, ms) = self.grab_item(&item, timeout, t0)?;
            let r = mi.rcMonitor;
            Ok((
                img.clone(),
                CaptureMeta {
                    method: "wgc_monitor",
                    frame: Frame {
                        origin_x: r.left,
                        origin_y: r.top,
                        scale: 1.0,
                    },
                    width: img.w,
                    height: img.h,
                    capture_ms: ms,
                    dirty_rects: vec![],
                    accumulated_frames: 1,
                },
            ))
        }
    }

    fn grab_item(
        &mut self,
        item: &GraphicsCaptureItem,
        timeout: Duration,
        t0: Instant,
    ) -> Result<(Image, f64), String> {
        unsafe {
            let size = w(item.Size(), "item.Size")?;
            let pool = w(
                Direct3D11CaptureFramePool::CreateFreeThreaded(
                    &self.winrt_dev,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    1,
                    size,
                ),
                "FramePool",
            )?;
            let session = w(pool.CreateCaptureSession(item), "CreateCaptureSession")?;
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false);
            w(session.StartCapture(), "StartCapture")?;
            let mut frame = None;
            while t0.elapsed() < timeout {
                if let Ok(f) = pool.TryGetNextFrame() {
                    frame = Some(f);
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let frame = frame.ok_or("no frame within timeout")?;
            let surface = w(frame.Surface(), "Surface")?;
            let access: IDirect3DDxgiInterfaceAccess = w(surface.cast(), "DxgiInterfaceAccess")?;
            let tex: ID3D11Texture2D = w(access.GetInterface(), "GetInterface")?;
            let img = self.read_texture(&tex)?;
            let _ = session.Close();
            let _ = pool.Close();
            Ok((img, t0.elapsed().as_secs_f64() * 1000.0))
        }
    }

    /// DXGI desktop duplication of output `index` (flat index over all adapters), with dirty rects.
    pub fn output(
        &mut self,
        index: usize,
        timeout: Duration,
    ) -> Result<(Image, CaptureMeta), String> {
        let t0 = Instant::now();
        unsafe {
            let fac: IDXGIFactory1 = w(CreateDXGIFactory1(), "CreateDXGIFactory1")?;
            let mut flat = 0usize;
            let mut found: Option<(IDXGIAdapter1, IDXGIOutput)> = None;
            let mut ai = 0;
            while let Ok(ad) = fac.EnumAdapters1(ai) {
                let mut oi = 0;
                while let Ok(o) = ad.EnumOutputs(oi) {
                    if flat == index {
                        found = Some((ad.clone(), o));
                    }
                    flat += 1;
                    oi += 1;
                }
                ai += 1;
            }
            let (ad, out) = found.ok_or("output index out of range")?;
            let adapter: IDXGIAdapter = w(ad.cast(), "IDXGIAdapter")?;
            let mut on_ad = Capturer::with_adapter(Some(&adapter))?;
            let this = &mut on_ad;
            let desc = w(out.GetDesc(), "GetDesc")?;
            let o1: IDXGIOutput1 = w(out.cast(), "IDXGIOutput1")?;
            // duplication must be created on the device of the adapter that owns the output
            let adesc = w(adapter.GetDesc(), "adapter desc")?;
            let aname = String::from_utf16_lossy(&adesc.Description)
                .trim_end_matches(' ')
                .to_string();
            let dup = match o1.DuplicateOutput(&this.dev) {
                Ok(d) => d,
                Err(e1) => {
                    // second chance: DuplicateOutput1 (IDXGIOutput5) with an explicit format list
                    let o5: IDXGIOutput5 = w(out.cast(), "IDXGIOutput5")
                        .map_err(|x| format!("{x}; first error on '{aname}': {e1}"))?;
                    w(
                        o5.DuplicateOutput1(&this.dev, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM]),
                        "DuplicateOutput1",
                    )
                    .map_err(|x| format!("DuplicateOutput on '{aname}': {e1}; {x}"))?
                }
            };
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            let mut tries = 0;
            loop {
                match dup.AcquireNextFrame(timeout.as_millis() as u32, &mut info, &mut res) {
                    Ok(()) if res.is_some() && info.LastPresentTime != 0 => break,
                    Ok(()) => {
                        let _ = dup.ReleaseFrame();
                        res = None;
                    }
                    Err(e) => return Err(format!("AcquireNextFrame: {e}")),
                }
                tries += 1;
                if tries > 20 || t0.elapsed() > timeout * 4 {
                    return Err("no presented frame".into());
                }
            }
            let tex: ID3D11Texture2D = w(res.ok_or("res")?.cast(), "texture cast")?;
            let img = this.read_texture(&tex);
            let mut dirty = Vec::new();
            if info.TotalMetadataBufferSize > 0 {
                let mut buf = vec![
                    RECT::default();
                    (info.TotalMetadataBufferSize as usize
                        / std::mem::size_of::<RECT>())
                    .max(1)
                ];
                let mut req = 0u32;
                if dup
                    .GetFrameDirtyRects(
                        (buf.len() * std::mem::size_of::<RECT>()) as u32,
                        buf.as_mut_ptr(),
                        &mut req,
                    )
                    .is_ok()
                {
                    for r in &buf[..(req as usize / std::mem::size_of::<RECT>()).min(buf.len())] {
                        dirty.push(Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top));
                    }
                }
            }
            let _ = dup.ReleaseFrame();
            let img = img?;
            let d = desc.DesktopCoordinates;
            Ok((
                img.clone(),
                CaptureMeta {
                    method: "dxgi_duplication",
                    frame: Frame {
                        origin_x: d.left,
                        origin_y: d.top,
                        scale: 1.0,
                    },
                    width: img.w,
                    height: img.h,
                    capture_ms: t0.elapsed().as_secs_f64() * 1000.0,
                    dirty_rects: dirty,
                    accumulated_frames: info.AccumulatedFrames,
                },
            ))
        }
    }
}

/// DWM extended frame bounds (what the user sees; excludes the invisible resize border).
pub fn frame_bounds(h: HWND) -> Rect {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let mut r = RECT::default();
        if DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            let _ = GetWindowRect(h, &mut r);
        }
        Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
    }
}

/// Diagnostic: enumerate every adapter/output (DeviceName, attached, adapter LUID/name), then try DuplicateOutput
/// and DuplicateOutput1 on a device created on the output's OWN adapter, timing AcquireNextFrame.
pub fn dxgi_probe() -> serde_json::Value {
    let mut rows = Vec::new();
    unsafe {
        let fac: IDXGIFactory1 = match CreateDXGIFactory1() {
            Ok(f) => f,
            Err(e) => return serde_json::json!({"error": format!("CreateDXGIFactory1: {e}")}),
        };
        let mut ai = 0;
        while let Ok(ad) = fac.EnumAdapters1(ai) {
            let adesc = ad.GetDesc1().unwrap_or_default();
            rows.push(serde_json::json!({"adapter_listing": ai, "name": String::from_utf16_lossy(&adesc.Description).trim_end_matches(' ').trim(), "vendor": format!("{:#x}", adesc.VendorId), "flags": adesc.Flags, "has_output0": ad.EnumOutputs(0).is_ok()}));
            let aname = String::from_utf16_lossy(&adesc.Description)
                .trim_end_matches(' ')
                .trim()
                .to_string();
            let mut oi = 0;
            while let Ok(o) = ad.EnumOutputs(oi) {
                let d = o.GetDesc().unwrap_or_default();
                let dn = String::from_utf16_lossy(&d.DeviceName)
                    .trim_end_matches(' ')
                    .to_string();
                let c = d.DesktopCoordinates;
                let mut row = serde_json::json!({"adapter_index": ai, "adapter": aname, "luid": format!("{:x}:{:x}", adesc.AdapterLuid.HighPart, adesc.AdapterLuid.LowPart),
                    "vendor": format!("{:#x}", adesc.VendorId), "output_index": oi, "device_name": dn, "attached": d.AttachedToDesktop.as_bool(),
                    "rect": [c.left, c.top, c.right, c.bottom]});
                if d.AttachedToDesktop.as_bool() {
                    let adapter: IDXGIAdapter = ad.cast().unwrap();
                    for (vname, vflags) in [
                        ("flags0", D3D11_CREATE_DEVICE_FLAG(0)),
                        ("bgra", D3D11_CREATE_DEVICE_BGRA_SUPPORT),
                    ] {
                        let mut row2 = serde_json::json!({});
                        match Capturer::with_adapter_flags(Some(&adapter), vflags) {
                            Err(e) => {
                                row2["device"] =
                                    serde_json::json!(format!("create device failed: {e}"));
                            }
                            Ok(cap) => {
                                let o1: IDXGIOutput1 = o.cast().unwrap();
                                for (name, which) in
                                    [("DuplicateOutput", 0), ("DuplicateOutput1", 1)]
                                {
                                    let r = if which == 0 {
                                        o1.DuplicateOutput(&cap.dev)
                                    } else {
                                        match o.cast::<IDXGIOutput5>() {
                                            Ok(o5) => o5.DuplicateOutput1(
                                                &cap.dev,
                                                0,
                                                &[DXGI_FORMAT_B8G8R8A8_UNORM],
                                            ),
                                            Err(e) => Err(e),
                                        }
                                    };
                                    match r {
                                        Ok(dup) => {
                                            let mut lat = Vec::new();
                                            for _ in 0..5 {
                                                let t = Instant::now();
                                                let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                                                let mut res = None;
                                                match dup.AcquireNextFrame(500, &mut info, &mut res)
                                                {
                                                    Ok(()) => {
                                                        lat.push(
                                                            t.elapsed().as_secs_f64() * 1000.0,
                                                        );
                                                        let _ = dup.ReleaseFrame();
                                                    }
                                                    Err(e) => {
                                                        lat.push(-1.0);
                                                        row2[format!("{name}_acquire_err")] =
                                                            serde_json::json!(format!("{e}"));
                                                        break;
                                                    }
                                                }
                                            }
                                            row2[name] =
                                                serde_json::json!({"ok": true, "acquire_ms": lat});
                                        }
                                        Err(e) => {
                                            row2[name] = serde_json::json!({"ok": false, "hresult": format!("{:#x}", e.code().0)});
                                        }
                                    }
                                }
                            }
                        }
                        row[vname] = row2;
                    }
                }
                rows.push(row);
                oi += 1;
            }
            ai += 1;
        }
    }
    // cross-adapter experiment: device on EVERY other adapter, duplicate the first attached output (expected to be refused)
    unsafe {
        if let Ok(fac) = CreateDXGIFactory1::<IDXGIFactory1>() {
            if let Ok(a0) = fac.EnumAdapters1(0) {
                if let Ok(o) = a0.EnumOutputs(0) {
                    let o1: IDXGIOutput1 = o.cast().unwrap();
                    let mut ai = 1;
                    while let Ok(ad) = fac.EnumAdapters1(ai) {
                        let adapter: IDXGIAdapter = ad.cast().unwrap();
                        let r = match Capturer::with_adapter(Some(&adapter)) {
                            Err(e) => format!("device: {e}"),
                            Ok(cap) => match o1.DuplicateOutput(&cap.dev) {
                                Ok(_) => "ok".into(),
                                Err(e) => format!("{:#x}", e.code().0),
                            },
                        };
                        rows.push(serde_json::json!({"cross_adapter_device_index": ai, "output0_of_adapter0_duplicate": r}));
                        ai += 1;
                    }
                }
            }
        }
    }
    serde_json::json!({"outputs": rows})
}
