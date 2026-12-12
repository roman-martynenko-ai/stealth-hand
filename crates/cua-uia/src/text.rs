//! Semantic text operations on any text control: exact-text selection (nth occurrence) and selection / character-format
//! reads. Route 1 = UIA TextPattern (FindText + Select + GetSelection + GetAttributeValue). Route 2 (only when the
//! control has no usable TextPattern) = rich-edit / Edit window messages (richedit.rs). Both are background-safe: no
//! SetFocus, no SendInput. The selection is always read back through the API the control reports it with.

use crate::richedit as re;
use cua_protocol::{FormatSet, TextState};
use windows::core::BSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_BSTR, VT_I4, VT_R8};
use windows::Win32::UI::Accessibility::*;

pub struct Target<'a> {
    pub el: &'a IUIAutomationElement,
    /// The control's own window handle (rich edit / edit controls).
    pub own: Option<HWND>,
    pub pid: u32,
}

const MAX_READ: i32 = 1 << 16;

pub fn nl(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

fn pattern(t: &Target) -> Option<IUIAutomationTextPattern> {
    // test hook (like CUA_NO_EARLY_WAKE): force the rich-edit message route to prove it on controls that have TextPattern
    if std::env::var_os("CUA_TEXT_NO_UIA").is_some() {
        return None;
    }
    unsafe { t.el.GetCurrentPatternAs(UIA_TextPatternId).ok() }
}

fn msg_route(t: &Target) -> Option<HWND> {
    t.own.filter(|h| re::kind(*h).is_some())
}

fn range_text(r: &IUIAutomationTextRange, max: i32) -> Result<String, String> {
    unsafe {
        r.GetText(max)
            .map(|b| nl(&b.to_string()))
            .map_err(|e| format!("gettext: {e}"))
    }
}

/// `nth` (1-based, non-overlapping, left to right, case-sensitive) occurrence of `text` as a UIA range.
fn uia_find(
    pat: &IUIAutomationTextPattern,
    text: &str,
    nth: u32,
) -> Result<Option<IUIAutomationTextRange>, String> {
    unsafe {
        let doc = pat.DocumentRange().map_err(|e| format!("docrange: {e}"))?;
        let search = doc.Clone().map_err(|e| format!("clone: {e}"))?;
        let bs = BSTR::from(text);
        let want = nl(text);
        let mut found = None;
        for k in 1..=nth.max(1) {
            let r = match search.FindText(&bs, false, false) {
                Ok(r) => r,
                // a NULL range (not found) arrives as an empty error (S_OK); anything else is a provider failure
                Err(e) if e.code().0 == 0 => return Ok(None),
                Err(e) => return Err(format!("find: {e}")),
            };
            // never trust the provider blindly: the found range must read back as exactly the requested text
            let got = range_text(&r, (want.chars().count() as i32 + 8).min(MAX_READ))?;
            if got != want {
                return Err(format!("find_mismatch: range reads {got:?}"));
            }
            if k < nth.max(1) {
                search
                    .MoveEndpointByRange(
                        TextPatternRangeEndpoint_Start,
                        &r,
                        TextPatternRangeEndpoint_End,
                    )
                    .map_err(|e| format!("move: {e}"))?;
            }
            found = Some(r);
        }
        Ok(found)
    }
}

fn single_selection(
    pat: &IUIAutomationTextPattern,
) -> Result<Option<IUIAutomationTextRange>, String> {
    unsafe {
        let arr = pat
            .GetSelection()
            .map_err(|e| format!("getselection: {e}"))?;
        let n = arr.Length().map_err(|e| e.to_string())?;
        if n != 1 {
            return Ok(None);
        }
        Ok(Some(arr.GetElement(0).map_err(|e| e.to_string())?))
    }
}

/// Select the `nth` occurrence of `text`. Returns the route name that did it.
pub fn select_text(t: &Target, text: &str, nth: u32) -> Result<&'static str, String> {
    if let Some(pat) = pattern(t) {
        match uia_find(&pat, text, nth) {
            Ok(Some(r)) => {
                unsafe { r.Select() }.map_err(|e| format!("select: {e}"))?;
                return Ok("TextPattern.Select");
            }
            Ok(None) => return Err("text_occurrence_not_found".into()),
            Err(e) => {
                if msg_route(t).is_none() {
                    return Err(e);
                }
            }
        }
    }
    let Some(h) = msg_route(t) else {
        return Err("no_text_pattern".into());
    };
    match re::find_nth(h, t.pid, text, nth)? {
        None => Err("text_occurrence_not_found".into()),
        Some((a, b)) => {
            re::set_selection(h, t.pid, a, b).map_err(|e| format!("select: {e}"))?;
            Ok(if re::kind(h) == Some(re::Kind::Rich) {
                "bg:EM_EXSETSEL"
            } else {
                "bg:EM_SETSEL"
            })
        }
    }
}

/// Apply `f` to the current selection (EM_SETCHARFORMAT / SCF_SELECTION). Only controls with a rich-edit message
/// route have one; everything else is `no_format_route` (WPF: no HWND, UIA TextPattern is read-only).
pub fn set_format(t: &Target, f: &FormatSet) -> Result<&'static str, String> {
    match msg_route(t) {
        Some(h) if re::kind(h) == Some(re::Kind::Rich) => {
            re::set_selection_format(h, t.pid, f)?;
            Ok("bg:EM_SETCHARFORMAT")
        }
        _ => Err("no_format_route".into()),
    }
}

fn color_hex(v: i32) -> String {
    let c = v as u32;
    format!(
        "{:02X}{:02X}{:02X}",
        c & 0xFF,
        (c >> 8) & 0xFF,
        (c >> 16) & 0xFF
    )
}

/// Typed attribute readers; `None` for mixed / unsupported (those arrive as an IUnknown sentinel).
fn attr_i32(r: &IUIAutomationTextRange, id: UIA_TEXTATTRIBUTE_ID) -> Option<i32> {
    unsafe {
        let v: VARIANT = r.GetAttributeValue(id).ok()?;
        (v.Anonymous.Anonymous.vt == VT_I4).then(|| v.Anonymous.Anonymous.Anonymous.lVal)
    }
}
fn attr_bool(r: &IUIAutomationTextRange, id: UIA_TEXTATTRIBUTE_ID) -> Option<bool> {
    unsafe {
        let v: VARIANT = r.GetAttributeValue(id).ok()?;
        (v.Anonymous.Anonymous.vt == VT_BOOL)
            .then(|| v.Anonymous.Anonymous.Anonymous.boolVal.0 != 0)
    }
}
fn attr_f64(r: &IUIAutomationTextRange, id: UIA_TEXTATTRIBUTE_ID) -> Option<f64> {
    unsafe {
        let v: VARIANT = r.GetAttributeValue(id).ok()?;
        (v.Anonymous.Anonymous.vt == VT_R8).then(|| v.Anonymous.Anonymous.Anonymous.dblVal)
    }
}
fn attr_str(r: &IUIAutomationTextRange, id: UIA_TEXTATTRIBUTE_ID) -> Option<String> {
    unsafe {
        let v: VARIANT = r.GetAttributeValue(id).ok()?;
        (v.Anonymous.Anonymous.vt == VT_BSTR)
            .then(|| v.Anonymous.Anonymous.Anonymous.bstrVal.to_string())
    }
}

fn uia_format(r: &IUIAutomationTextRange, st: &mut TextState) {
    st.bold = attr_i32(r, UIA_FontWeightAttributeId).map(|w| w >= 700);
    st.italic = attr_bool(r, UIA_IsItalicAttributeId);
    st.underline = attr_i32(r, UIA_UnderlineStyleAttributeId).map(|s| s != 0);
    st.strikethrough = attr_i32(r, UIA_StrikethroughStyleAttributeId).map(|s| s != 0);
    st.font_name = attr_str(r, UIA_FontNameAttributeId);
    st.font_size = attr_f64(r, UIA_FontSizeAttributeId);
    st.color = attr_i32(r, UIA_ForegroundColorAttributeId).map(color_hex);
}

/// Fresh read of the selection and of the attributes of `text`'s `nth` occurrence (or of the selection).
pub fn read_state(t: &Target, text: Option<&str>, nth: u32) -> TextState {
    let mut st = TextState::default();
    if let Some(pat) = pattern(t) {
        st.route = "uia_text".into();
        match read_uia(&pat, text, nth, &mut st) {
            Ok(()) => {
                // WPF reports ForegroundColor as 0x00RRGGBB, COLORREF providers (Win32, Word, rich edit) as 0x00BBGGRR
                let wpf = unsafe { t.el.CurrentFrameworkId() }
                    .map(|b| b == "WPF")
                    .unwrap_or(false);
                if wpf {
                    if let Some(c) = st.color.take() {
                        st.color = Some(format!("{}{}{}", &c[4..6], &c[2..4], &c[0..2]));
                    }
                }
                return st;
            }
            Err(e) => {
                if msg_route(t).is_none() {
                    st.error = Some(e);
                    return st;
                }
                st = TextState::default();
            }
        }
    }
    let Some(h) = msg_route(t) else {
        st.route = "none".into();
        st.error = Some("no_text_pattern".into());
        return st;
    };
    st.route = if re::kind(h) == Some(re::Kind::Rich) {
        "richedit".into()
    } else {
        "edit(no_format)".into()
    };
    if let Err(e) = read_msg(h, t.pid, text, nth, &mut st) {
        st.error = Some(e);
    }
    st
}

fn read_uia(
    pat: &IUIAutomationTextPattern,
    text: Option<&str>,
    nth: u32,
    st: &mut TextState,
) -> Result<(), String> {
    let sel = single_selection(pat)?;
    if let Some(s) = &sel {
        st.selection = Some(range_text(s, MAX_READ)?);
    }
    let mut inspect = sel.clone();
    if let Some(txt) = text {
        let occ = uia_find(pat, txt, nth)?;
        st.occurrence_found = Some(occ.is_some());
        st.selection_is_occurrence = Some(match (&sel, &occ) {
            (Some(s), Some(o)) => unsafe {
                s.CompareEndpoints(
                    TextPatternRangeEndpoint_Start,
                    o,
                    TextPatternRangeEndpoint_Start,
                )
                .map_err(|e| e.to_string())?
                    == 0
                    && s.CompareEndpoints(
                        TextPatternRangeEndpoint_End,
                        o,
                        TextPatternRangeEndpoint_End,
                    )
                    .map_err(|e| e.to_string())?
                        == 0
            },
            _ => false,
        });
        inspect = occ;
    }
    if let Some(r) = inspect {
        uia_format(&r, st);
    }
    Ok(())
}

fn read_msg(
    h: HWND,
    pid: u32,
    text: Option<&str>,
    nth: u32,
    st: &mut TextState,
) -> Result<(), String> {
    let (a, b) = re::get_selection(h, pid)?;
    st.selection = Some(re::range_text(h, pid, a, b)?);
    let rich = re::kind(h) == Some(re::Kind::Rich);
    let mut fmt_range: Option<(i32, i32)> = Some((a, b));
    if let Some(txt) = text {
        let occ = re::find_nth(h, pid, txt, nth)?;
        st.occurrence_found = Some(occ.is_some());
        st.selection_is_occurrence = Some(occ == Some((a, b)));
        fmt_range = occ;
    }
    if rich {
        if let Some((fa, fb)) = fmt_range {
            let moved = (fa, fb) != (a, b);
            if moved {
                re::set_selection(h, pid, fa, fb)?;
            }
            let f = re::selection_format(h, pid);
            if moved {
                let _ = re::set_selection(h, pid, a, b);
            }
            let f = f?;
            st.bold = f.bold;
            st.italic = f.italic;
            st.underline = f.underline;
            st.strikethrough = f.strikethrough;
            st.font_name = f.font_name;
            st.font_size = f.font_size;
            st.color = f.color;
        }
    }
    Ok(())
}
