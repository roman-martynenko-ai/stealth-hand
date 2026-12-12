//! Rich-edit / Edit message route for text operations (selection, find, character format) when the control does not
//! expose a UIA TextPattern. Everything is a window message to the control's own HWND (SendMessageTimeout): no focus,
//! no activation, no input. Struct-carrying messages (EM_FINDTEXTEXW, EM_EXSETSEL, EM_EXGETSEL, EM_GETSELTEXT,
//! EM_GETCHARFORMAT) use a block of memory allocated inside the target process (VirtualAllocEx), freed on drop.
//! Offsets are the control's own character offsets (RichEdit counts a paragraph mark as one character).

use crate::winutil::*;
use std::ffi::c_void;
use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows::Win32::System::Threading::{
    IsWow64Process, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION,
    PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindowUnicode, SendMessageTimeoutW, SMTO_ABORTIFHUNG,
};

pub const EM_GETSEL: u32 = 0x00B0;
pub const EM_SETSEL: u32 = 0x00B1;
pub const EM_EXGETSEL: u32 = 0x0434;
pub const EM_EXSETSEL: u32 = 0x0437;
pub const EM_GETCHARFORMAT: u32 = 0x043A;
pub const EM_GETSELTEXT: u32 = 0x043E;
pub const EM_FINDTEXTEXW: u32 = 0x047C;
const FR_DOWN: usize = 1;
const FR_MATCHCASE: usize = 4;
const SCF_SELECTION: usize = 1;
const EM_SETCHARFORMAT: u32 = 0x0444;

const CFM_BOLD: u32 = 1;
const CFM_ITALIC: u32 = 2;
const CFM_UNDERLINE: u32 = 4;
const CFM_STRIKEOUT: u32 = 8;
const CFM_COLOR: u32 = 0x4000_0000;
const CFM_FACE: u32 = 0x2000_0000;
const CFM_SIZE: u32 = 0x8000_0000;
const CFE_BOLD: u32 = 1;
const CFE_ITALIC: u32 = 2;
const CFE_UNDERLINE: u32 = 4;
const CFE_STRIKEOUT: u32 = 8;
const CFE_AUTOCOLOR: u32 = 0x4000_0000;
/// sizeof(CHARFORMAT2W) on 32/64-bit (no pointers inside).
const CF2_SIZE: usize = 116;
const MAX_SEL_CHARS: usize = 1 << 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Rich,
    Edit,
}

pub fn kind(h: HWND) -> Option<Kind> {
    let c = class_name(h).to_lowercase();
    if c.contains("richedit") || c.contains("rich edit") || c.contains("richtext") {
        Some(Kind::Rich)
    } else if c == "edit" || c.contains(".edit.") {
        Some(Kind::Edit)
    } else {
        None
    }
}

fn smsg(h: HWND, m: u32, w: usize, l: isize) -> Result<isize, String> {
    let mut res = 0usize;
    let r = unsafe {
        SendMessageTimeoutW(
            h,
            m,
            WPARAM(w),
            LPARAM(l),
            SMTO_ABORTIFHUNG,
            2000,
            Some(&mut res),
        )
    };
    if r.0 == 0 {
        return Err("send_timeout".into());
    }
    Ok(res as isize)
}

/// A block of committed memory inside another process.
struct Remote {
    proc: HANDLE,
    ptr: *mut c_void,
}

impl Remote {
    fn alloc(pid: u32, size: usize) -> Result<Remote, String> {
        unsafe {
            let proc = OpenProcess(
                PROCESS_VM_OPERATION
                    | PROCESS_VM_READ
                    | PROCESS_VM_WRITE
                    | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )
            .map_err(|e| format!("remote_open_denied:{e}"))?;
            let mut wow = BOOL(0);
            if IsWow64Process(proc, &mut wow).is_ok() && wow.as_bool() {
                let _ = CloseHandle(proc);
                return Err("remote_wow64_unsupported".into());
            }
            let ptr = VirtualAllocEx(proc, None, size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            if ptr.is_null() {
                let _ = CloseHandle(proc);
                return Err("remote_alloc_failed".into());
            }
            Ok(Remote { proc, ptr })
        }
    }
    fn at(&self, off: usize) -> *mut c_void {
        (self.ptr as usize + off) as *mut c_void
    }
    fn write(&self, off: usize, data: &[u8]) -> Result<(), String> {
        let mut n = 0usize;
        unsafe {
            WriteProcessMemory(
                self.proc,
                self.at(off),
                data.as_ptr() as *const c_void,
                data.len(),
                Some(&mut n),
            )
            .map_err(|e| format!("remote_write_failed:{e}"))?;
        }
        if n != data.len() {
            return Err("remote_write_short".into());
        }
        Ok(())
    }
    fn read(&self, off: usize, len: usize) -> Result<Vec<u8>, String> {
        let mut buf = vec![0u8; len];
        let mut n = 0usize;
        unsafe {
            ReadProcessMemory(
                self.proc,
                self.at(off),
                buf.as_mut_ptr() as *mut c_void,
                len,
                Some(&mut n),
            )
            .map_err(|e| format!("remote_read_failed:{e}"))?;
        }
        buf.truncate(n);
        Ok(buf)
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        unsafe {
            let _ = VirtualFreeEx(self.proc, self.ptr, 0, MEM_RELEASE);
            let _ = CloseHandle(self.proc);
        }
    }
}

fn i32_at(b: &[u8], off: usize) -> i32 {
    b.get(off..off + 4)
        .map(|s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .unwrap_or(0)
}
fn u32_at(b: &[u8], off: usize) -> u32 {
    i32_at(b, off) as u32
}

/// Paragraph marks: rich edit uses CR; callers use any of CRLF / CR / LF.
pub fn to_rich_text(s: &str) -> String {
    s.replace("\r\n", "\r").replace('\n', "\r")
}

pub fn norm_nl(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Selection (start, end) in the control's offsets.
pub fn get_selection(h: HWND, pid: u32) -> Result<(i32, i32), String> {
    match kind(h) {
        Some(Kind::Rich) => {
            let r = Remote::alloc(pid, 16)?;
            smsg(h, EM_EXGETSEL, 0, r.ptr as isize)?;
            let b = r.read(0, 8)?;
            Ok((i32_at(&b, 0), i32_at(&b, 4)))
        }
        Some(Kind::Edit) => {
            // EM_GETSEL with both pointers null returns LOWORD = start, HIWORD = end
            let v = smsg(h, EM_GETSEL, 0, 0)? as u32;
            Ok(((v & 0xFFFF) as i32, (v >> 16) as i32))
        }
        None => Err("not_an_edit_control".into()),
    }
}

pub fn set_selection(h: HWND, pid: u32, a: i32, b: i32) -> Result<(), String> {
    match kind(h) {
        Some(Kind::Rich) => {
            let r = Remote::alloc(pid, 16)?;
            let mut d = Vec::with_capacity(8);
            d.extend_from_slice(&a.to_le_bytes());
            d.extend_from_slice(&b.to_le_bytes());
            r.write(0, &d)?;
            smsg(h, EM_EXSETSEL, 0, r.ptr as isize)?;
            Ok(())
        }
        Some(Kind::Edit) => {
            smsg(h, EM_SETSEL, a as usize, b as isize)?;
            Ok(())
        }
        None => Err("not_an_edit_control".into()),
    }
}

/// Offsets (start, end) of the `nth` (1-based, non-overlapping, left to right, case-sensitive) occurrence of `text`.
pub fn find_nth(h: HWND, pid: u32, text: &str, nth: u32) -> Result<Option<(i32, i32)>, String> {
    match kind(h) {
        Some(Kind::Rich) => {
            let w: Vec<u16> = to_rich_text(text).encode_utf16().chain(Some(0)).collect();
            let r = Remote::alloc(pid, 24 + w.len() * 2)?;
            let bytes: Vec<u8> = w.iter().flat_map(|c| c.to_le_bytes()).collect();
            r.write(24, &bytes)?;
            let mut from = 0i32;
            for k in 1..=nth.max(1) {
                // FINDTEXTEXW (x64): CHARRANGE chrg @0 (cpMin, cpMax), LPCWSTR lpstrText @8, CHARRANGE chrgText @16
                let mut d = Vec::with_capacity(24);
                d.extend_from_slice(&from.to_le_bytes());
                d.extend_from_slice(&(-1i32).to_le_bytes());
                d.extend_from_slice(&(r.at(24) as u64).to_le_bytes());
                d.extend_from_slice(&[0u8; 8]);
                r.write(0, &d)?;
                let idx = smsg(h, EM_FINDTEXTEXW, FR_DOWN | FR_MATCHCASE, r.ptr as isize)?;
                if idx < 0 {
                    return Ok(None);
                }
                let b = r.read(16, 8)?;
                let (s, e) = (i32_at(&b, 0), i32_at(&b, 4));
                if k == nth.max(1) {
                    return Ok(Some((s, e)));
                }
                from = e.max(from + 1);
            }
            Ok(None)
        }
        Some(Kind::Edit) => {
            let doc = crate::bgmsg::get_text(h).ok_or("get_text_failed")?;
            let want: Vec<u16> = text.encode_utf16().collect();
            let hay: Vec<u16> = doc.encode_utf16().collect();
            let mut from = 0usize;
            let mut k = 0u32;
            while from + want.len() <= hay.len() && !want.is_empty() {
                if hay[from..from + want.len()] == want[..] {
                    k += 1;
                    if k == nth.max(1) {
                        return Ok(Some((from as i32, (from + want.len()) as i32)));
                    }
                    from += want.len();
                } else {
                    from += 1;
                }
            }
            Ok(None)
        }
        None => Err("not_an_edit_control".into()),
    }
}

/// Text of [a, b) in the control's own offsets (newlines normalised to LF).
pub fn range_text(h: HWND, pid: u32, a: i32, b: i32) -> Result<String, String> {
    if b <= a {
        return Ok(String::new());
    }
    let n = ((b - a) as usize).min(MAX_SEL_CHARS);
    match kind(h) {
        Some(Kind::Rich) => {
            let saved = get_selection(h, pid)?;
            set_selection(h, pid, a, b)?;
            let uni = unsafe { IsWindowUnicode(h).as_bool() };
            let unit = if uni { 2 } else { 1 };
            let r = Remote::alloc(pid, (n + 2) * unit)?;
            let got = smsg(h, EM_GETSELTEXT, 0, r.ptr as isize);
            let raw = r.read(0, (n + 2) * unit);
            let _ = set_selection(h, pid, saved.0, saved.1);
            got?;
            let raw = raw?;
            let s = if uni {
                let v: Vec<u16> = raw
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|c| *c != 0)
                    .collect();
                String::from_utf16_lossy(&v)
            } else {
                let v: Vec<u8> = raw.iter().copied().take_while(|c| *c != 0).collect();
                String::from_utf8_lossy(&v).into_owned()
            };
            Ok(norm_nl(&s))
        }
        Some(Kind::Edit) => {
            let doc = crate::bgmsg::get_text(h).ok_or("get_text_failed")?;
            let u: Vec<u16> = doc.encode_utf16().collect();
            let (a, b) = (a.max(0) as usize, (b.max(0) as usize).min(u.len()));
            Ok(norm_nl(&String::from_utf16_lossy(&u[a.min(b)..b])))
        }
        None => Err("not_an_edit_control".into()),
    }
}

#[derive(Debug, Clone, Default)]
pub struct CharFmt {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    pub font_name: Option<String>,
    pub font_size: Option<f64>,
    pub color: Option<String>,
}

/// Character format of the current selection. Attributes the control reports as mixed over the selection (mask bit
/// cleared) are `None`.
pub fn selection_format(h: HWND, pid: u32) -> Result<CharFmt, String> {
    if kind(h) != Some(Kind::Rich) {
        return Err("format_unsupported_plain_edit".into());
    }
    let r = Remote::alloc(pid, CF2_SIZE)?;
    let mut d = vec![0u8; CF2_SIZE];
    d[0..4].copy_from_slice(&(CF2_SIZE as u32).to_le_bytes());
    r.write(0, &d)?;
    smsg(h, EM_GETCHARFORMAT, SCF_SELECTION, r.ptr as isize)?;
    let b = r.read(0, CF2_SIZE)?;
    if b.len() < CF2_SIZE {
        return Err("charformat_short_read".into());
    }
    let mask = u32_at(&b, 4);
    let eff = u32_at(&b, 8);
    let height = i32_at(&b, 12);
    let colorref = u32_at(&b, 20);
    let flag = |m: u32, e: u32| (mask & m != 0).then_some(eff & e != 0);
    let name = (mask & CFM_FACE != 0).then(|| {
        let v: Vec<u16> = b[26..26 + 64]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|c| *c != 0)
            .collect();
        String::from_utf16_lossy(&v)
    });
    let color = (mask & CFM_COLOR != 0).then(|| {
        let c = if eff & CFE_AUTOCOLOR != 0 {
            // automatic colour = the system window text colour
            unsafe {
                windows::Win32::Graphics::Gdi::GetSysColor(
                    windows::Win32::Graphics::Gdi::COLOR_WINDOWTEXT,
                )
            }
        } else {
            colorref
        };
        format!(
            "{:02X}{:02X}{:02X}",
            c & 0xFF,
            (c >> 8) & 0xFF,
            (c >> 16) & 0xFF
        )
    });
    Ok(CharFmt {
        bold: flag(CFM_BOLD, CFE_BOLD),
        italic: flag(CFM_ITALIC, CFE_ITALIC),
        underline: flag(CFM_UNDERLINE, CFE_UNDERLINE),
        strikethrough: flag(CFM_STRIKEOUT, CFE_STRIKEOUT),
        font_name: name,
        font_size: (mask & CFM_SIZE != 0).then(|| height as f64 / 20.0),
        color,
    })
}

/// Build the CHARFORMAT2W block (116 bytes) that applies `f` (only the given attributes are in the mask).
pub fn charformat_bytes(f: &cua_protocol::FormatSet) -> Vec<u8> {
    let mut d = vec![0u8; CF2_SIZE];
    d[0..4].copy_from_slice(&(CF2_SIZE as u32).to_le_bytes());
    let (mut mask, mut eff) = (0u32, 0u32);
    for (v, m, e) in [
        (f.bold, CFM_BOLD, CFE_BOLD),
        (f.italic, CFM_ITALIC, CFE_ITALIC),
        (f.underline, CFM_UNDERLINE, CFE_UNDERLINE),
        (f.strikethrough, CFM_STRIKEOUT, CFE_STRIKEOUT),
    ] {
        if let Some(on) = v {
            mask |= m;
            if on {
                eff |= e;
            }
        }
    }
    if let Some(sz) = f.font_size {
        mask |= CFM_SIZE;
        d[12..16].copy_from_slice(&((sz * 20.0).round() as i32).to_le_bytes());
    }
    if let Some(c) = &f.color {
        if let Ok(v) = u32::from_str_radix(c, 16) {
            // RRGGBB -> COLORREF 0x00BBGGRR; CFE_AUTOCOLOR stays clear = explicit colour
            let cr = ((v & 0xFF) << 16) | (v & 0xFF00) | ((v >> 16) & 0xFF);
            mask |= CFM_COLOR;
            d[20..24].copy_from_slice(&cr.to_le_bytes());
        }
    }
    if let Some(n) = &f.font_name {
        mask |= CFM_FACE;
        for (i, u) in n.encode_utf16().take(31).enumerate() {
            d[26 + 2 * i..28 + 2 * i].copy_from_slice(&u.to_le_bytes());
        }
    }
    d[4..8].copy_from_slice(&mask.to_le_bytes());
    d[8..12].copy_from_slice(&eff.to_le_bytes());
    d
}

/// Write character attributes to the current selection of a rich edit (background: window message only).
pub fn set_selection_format(h: HWND, pid: u32, f: &cua_protocol::FormatSet) -> Result<(), String> {
    if kind(h) != Some(Kind::Rich) {
        return Err("format_unsupported_plain_edit".into());
    }
    let d = charformat_bytes(f);
    let r = Remote::alloc(pid, CF2_SIZE)?;
    r.write(0, &d)?;
    let ok = smsg(h, EM_SETCHARFORMAT, SCF_SELECTION, r.ptr as isize)?;
    if ok == 0 {
        return Err("em_setcharformat_rejected".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn charformat_block_layout() {
        let f = cua_protocol::FormatSet {
            bold: Some(true),
            italic: Some(false),
            font_size: Some(14.0),
            color: Some("FF8000".into()),
            font_name: Some("Arial".into()),
            ..Default::default()
        };
        let b = super::charformat_bytes(&f);
        assert_eq!(b.len(), 116);
        let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!(u(0), 116);
        assert_eq!(u(4), 1 | 2 | 0x4000_0000 | 0x2000_0000 | 0x8000_0000);
        assert_eq!(u(8), 1); // bold on, italic explicitly off
        assert_eq!(u(12), 280); // 14 pt = 280 twips
        assert_eq!(u(20), 0x0000_80FF); // COLORREF 0x00BBGGRR
        assert_eq!(&b[26..30], &[b'A', 0, b'r', 0]);
    }

    use super::*;
    #[test]
    fn newline_normalisation() {
        assert_eq!(to_rich_text("a\r\nb\nc"), "a\rb\rc");
        assert_eq!(norm_nl("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }
    #[test]
    fn le_readers() {
        let b = [1u8, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(i32_at(&b, 0), 1);
        assert_eq!(i32_at(&b, 4), -1);
        assert_eq!(i32_at(&b, 8), 0);
    }
}
