//! Independent postcondition verification (spec 8). The verifier never sees the executor's
//! success flag: it performs its own fresh query through a `FreshReader` and evaluates the
//! predicate against what the application reports now.

use cua_protocol::{FormatPred, NodeInfo, Predicate, Selector, TextState, WindowSel};

#[derive(Debug, Clone, PartialEq)]
pub struct Eval {
    pub ok: bool,
    pub evidence: String,
}

/// A source of fresh, uncached UI facts.
pub trait FreshReader {
    fn query(&mut self, hwnd: u64, selector: &Selector) -> Result<Vec<NodeInfo>, String>;
    /// At-least-one probe for `exists`; implementations may return a single node.
    fn exists(&mut self, hwnd: u64, selector: &Selector) -> Result<Vec<NodeInfo>, String> {
        self.query(hwnd, selector)
    }
    /// Number of visible windows of allowed processes matching `sel` (scope default: the process of `hwnd`).
    fn window_count(&mut self, _hwnd: u64, _sel: &WindowSel) -> Result<usize, String> {
        Err("window predicates are not supported by this reader".into())
    }
    /// Fresh selection / character-format read of the text control `selector` (`text`+`nth`: inspect that occurrence).
    fn text_state(
        &mut self,
        _hwnd: u64,
        _selector: &Selector,
        _text: Option<&str>,
        _nth: Option<u32>,
    ) -> Result<TextState, String> {
        Err("text predicates are not supported by this reader".into())
    }
    /// File exists and has size > 0 (metadata only).
    fn file_ready(&mut self, _path: &str) -> Result<bool, String> {
        Err("file predicates are not supported by this reader".into())
    }
    /// `file_written`: (ok, evidence). Metadata only.
    fn file_written(
        &mut self,
        _path: &str,
        _within: std::time::Duration,
    ) -> Result<(bool, String), String> {
        Err("file predicates are not supported by this reader".into())
    }
}

fn norm_color(c: &str) -> String {
    c.trim_start_matches('#').to_uppercase()
}

/// Compare every attribute the predicate names with what the control reported. Mixed / unreadable = not equal.
fn nl(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn eval_format(f: &FormatPred, st: &TextState) -> Eval {
    if let Some(e) = &st.error {
        return Eval {
            ok: false,
            evidence: format!("text read error: {e}"),
        };
    }
    if f.text.is_some() && st.occurrence_found != Some(true) {
        return Eval {
            ok: false,
            evidence: "requested text occurrence not found".into(),
        };
    }
    let mut bad: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    fn chk(
        seen: &mut Vec<String>,
        bad: &mut Vec<String>,
        name: &str,
        want: String,
        got: Option<String>,
    ) {
        seen.push(format!("{name}={}", got.as_deref().unwrap_or("mixed/none")));
        if got.as_deref() != Some(want.as_str()) {
            bad.push(name.to_string());
        }
    }
    if let Some(v) = f.bold {
        chk(
            &mut seen,
            &mut bad,
            "bold",
            v.to_string(),
            st.bold.map(|x| x.to_string()),
        );
    }
    if let Some(v) = f.italic {
        chk(
            &mut seen,
            &mut bad,
            "italic",
            v.to_string(),
            st.italic.map(|x| x.to_string()),
        );
    }
    if let Some(v) = f.underline {
        chk(
            &mut seen,
            &mut bad,
            "underline",
            v.to_string(),
            st.underline.map(|x| x.to_string()),
        );
    }
    if let Some(v) = f.strikethrough {
        chk(
            &mut seen,
            &mut bad,
            "strikethrough",
            v.to_string(),
            st.strikethrough.map(|x| x.to_string()),
        );
    }
    if let Some(v) = &f.font_name {
        let want = v.to_lowercase();
        let got = st.font_name.as_ref().map(|x| x.to_lowercase());
        chk(&mut seen, &mut bad, "font_name", want, got);
    }
    if let Some(v) = f.font_size {
        // points; the controls report whole or half points, 0.05 tolerance only absorbs float noise
        let ok = st.font_size.is_some_and(|g| (g - v).abs() < 0.05);
        seen.push(format!("font_size={:?}", st.font_size));
        if !ok {
            bad.push("font_size".into());
        }
    }
    if let Some(v) = &f.color {
        chk(
            &mut seen,
            &mut bad,
            "color",
            norm_color(v),
            st.color.as_ref().map(|c| norm_color(c)),
        );
    }
    Eval {
        ok: bad.is_empty(),
        evidence: format!("format {} (mismatch: {:?})", seen.join(" "), bad),
    }
}

fn eval_relative(p: &Predicate, nodes: &[NodeInfo]) -> Eval {
    if nodes.len() != 1 {
        return Eval {
            ok: false,
            evidence: format!("target matched {} nodes on re-read", nodes.len()),
        };
    }
    let n = &nodes[0];
    if let Some(v) = &p.value_equals {
        return Eval {
            ok: n.value.as_deref() == Some(v.as_str()),
            evidence: format!("value={:?} want={:?}", n.value, v),
        };
    }
    if let Some(t) = p.toggled_on {
        return Eval {
            ok: n.toggle_on == Some(t),
            evidence: format!("toggle_on={:?} want={t}", n.toggle_on),
        };
    }
    if let Some(s) = p.selected {
        return Eval {
            ok: n.selected == Some(s),
            evidence: format!("selected={:?} want={s}", n.selected),
        };
    }
    if let Some(r) = p.range_equals {
        return Eval {
            ok: n.range.is_some_and(|x| (x - r).abs() < 1e-9),
            evidence: format!("range={:?} want={r}", n.range),
        };
    }
    if let Some(e) = p.expanded {
        return Eval {
            ok: n.expanded == Some(e),
            evidence: format!("expanded={:?} want={e}", n.expanded),
        };
    }
    if let Some(e) = p.enabled {
        return Eval {
            ok: n.enabled == e,
            evidence: format!("enabled={} want={e}", n.enabled),
        };
    }
    if let Some(v) = &p.value_contains {
        return Eval {
            ok: n.value.as_deref().is_some_and(|x| x.contains(v.as_str())),
            evidence: format!(
                "value_len={} contains={:?}: {}",
                n.value.as_deref().map(|x| x.chars().count()).unwrap_or(0),
                v,
                n.value.as_deref().is_some_and(|x| x.contains(v.as_str()))
            ),
        };
    }
    if let Some(v) = &p.name_equals {
        return Eval {
            ok: n.name == *v,
            evidence: format!("name={:?} want={:?}", n.name, v),
        };
    }
    Eval {
        ok: false,
        evidence: "no relative field".into(),
    }
}

/// Evaluate `p`. Relative fields apply to `target` (re-resolved fresh, must be unique);
/// `exists` / `absent` carry their own selector.
pub fn verify(
    reader: &mut dyn FreshReader,
    hwnd: u64,
    target: Option<&Selector>,
    p: &Predicate,
) -> Eval {
    if let Some(sel) = &p.window_exists {
        return match reader.window_count(hwnd, sel) {
            Ok(n) => Eval {
                ok: n > 0,
                evidence: format!("window_exists: {n} match(es)"),
            },
            Err(e) => Eval {
                ok: false,
                evidence: format!("reader error: {e}"),
            },
        };
    }
    if let Some(sel) = &p.window_absent {
        return match reader.window_count(hwnd, sel) {
            Ok(n) => Eval {
                ok: n == 0,
                evidence: format!("window_absent: {n} match(es)"),
            },
            Err(e) => Eval {
                ok: false,
                evidence: format!("reader error: {e}"),
            },
        };
    }
    if let Some(path) = &p.file_exists {
        return match reader.file_ready(path) {
            Ok(ok) => Eval {
                ok,
                evidence: format!("file_exists(size>0): {ok}"),
            },
            Err(e) => Eval {
                ok: false,
                evidence: format!("reader error: {e}"),
            },
        };
    }
    if let Some(fw) = &p.file_written {
        let within = std::time::Duration::from_secs(u64::from(fw.within_s.unwrap_or(60)));
        return match reader.file_written(&fw.path, within) {
            Ok((ok, evidence)) => Eval { ok, evidence },
            Err(e) => Eval {
                ok: false,
                evidence: format!("reader error: {e}"),
            },
        };
    }
    if let Some(sel) = &p.exists {
        return match reader.exists(hwnd, sel) {
            Ok(n) => Eval {
                ok: !n.is_empty(),
                evidence: format!("exists: {} match(es)", n.len()),
            },
            Err(e) => Eval {
                ok: false,
                evidence: format!("reader error: {e}"),
            },
        };
    }
    if let Some(sel) = &p.absent {
        return match reader.query(hwnd, sel) {
            Ok(n) => Eval {
                ok: n.is_empty(),
                evidence: format!("absent: {} match(es)", n.len()),
            },
            Err(e) => Eval {
                ok: false,
                evidence: format!("reader error: {e}"),
            },
        };
    }
    let Some(t) = target else {
        return Eval {
            ok: false,
            evidence: "relative predicate without target".into(),
        };
    };
    if p.selection.is_some() || p.format.is_some() {
        let mut s = t.clone();
        s.node_ref = None;
        let (text, nth) = match (&p.selection, &p.format) {
            (Some(sp), _) => (Some(sp.text.as_str()), sp.nth),
            (_, Some(fp)) => (fp.text.as_deref(), fp.nth),
            _ => (None, None),
        };
        return match reader.text_state(hwnd, &s, text, nth) {
            Err(e) => Eval {
                ok: false,
                evidence: format!("reader error: {e}"),
            },
            Ok(st) => {
                if let Some(sp) = &p.selection {
                    let ok = st.error.is_none()
                        && st.occurrence_found == Some(true)
                        && st.selection_is_occurrence == Some(true)
                        && st.selection.as_deref().map(nl) == Some(nl(sp.text.as_str()));
                    Eval {
                        ok,
                        evidence: format!(
                            "selection={:?} want={:?} nth={} found={:?} exact_range={:?} route={} {}",
                            st.selection,
                            sp.text,
                            sp.nth.unwrap_or(1),
                            st.occurrence_found,
                            st.selection_is_occurrence,
                            st.route,
                            st.error.clone().unwrap_or_default()
                        ),
                    }
                } else {
                    let mut e = eval_format(p.format.as_ref().unwrap(), &st);
                    e.evidence = format!("{} route={}", e.evidence, st.route);
                    e
                }
            }
        };
    }
    // Verification re-resolves by stable selector fields only: a snapshot ref is not trusted here.
    let mut s = t.clone();
    s.node_ref = None;
    match reader.query(hwnd, &s) {
        Ok(nodes) => eval_relative(p, &nodes),
        Err(e) => Eval {
            ok: false,
            evidence: format!("reader error: {e}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_eval_matches_reads_and_rejects_mixed() {
        let st = TextState {
            occurrence_found: Some(true),
            bold: Some(true),
            italic: Some(false),
            font_name: Some("Arial".into()),
            font_size: Some(12.0),
            color: Some("FF0000".into()),
            ..Default::default()
        };
        let want = FormatPred {
            text: Some("x".into()),
            bold: Some(true),
            italic: Some(false),
            font_name: Some("Arial".into()),
            font_size: Some(12.0),
            color: Some("ff0000".into()),
            ..Default::default()
        };
        assert!(eval_format(&want, &st).ok);
        let mut bad = want.clone();
        bad.bold = Some(false);
        assert!(!eval_format(&bad, &st).ok);
        let mixed = TextState {
            bold: None,
            ..st.clone()
        };
        assert!(!eval_format(&want, &mixed).ok);
        let nf = TextState {
            occurrence_found: Some(false),
            ..st
        };
        assert!(!eval_format(&want, &nf).ok);
    }

    fn node(v: Option<&str>) -> NodeInfo {
        NodeInfo {
            runtime_id: "1".into(),
            automation_id: "a".into(),
            name: "n".into(),
            role: "Edit".into(),
            class_name: String::new(),
            enabled: true,
            offscreen: false,
            rect: [0, 0, 1, 1],
            pid: 1,
            value: v.map(String::from),
            toggle_on: Some(true),
            selected: None,
            range: Some(37.0),
            expanded: None,
            patterns: vec![],
            parent_automation_id: None,
        }
    }

    struct Mock(Vec<NodeInfo>);
    impl FreshReader for Mock {
        fn query(&mut self, _: u64, _: &Selector) -> Result<Vec<NodeInfo>, String> {
            Ok(self.0.clone())
        }
    }

    fn sel() -> Selector {
        Selector {
            automation_id: Some("a".into()),
            ..Default::default()
        }
    }

    #[test]
    fn value_checks() {
        let mut m = Mock(vec![node(Some("x"))]);
        let p = Predicate {
            value_equals: Some("x".into()),
            ..Default::default()
        };
        assert!(verify(&mut m, 1, Some(&sel()), &p).ok);
        let p = Predicate {
            value_equals: Some("y".into()),
            ..Default::default()
        };
        assert!(!verify(&mut m, 1, Some(&sel()), &p).ok);
    }

    #[test]
    fn ambiguous_reread_fails() {
        let mut m = Mock(vec![node(Some("x")), node(Some("x"))]);
        let p = Predicate {
            value_equals: Some("x".into()),
            ..Default::default()
        };
        assert!(!verify(&mut m, 1, Some(&sel()), &p).ok);
    }

    #[test]
    fn exists_absent_range() {
        let mut m = Mock(vec![node(None)]);
        let p = Predicate {
            exists: Some(sel()),
            ..Default::default()
        };
        assert!(verify(&mut m, 1, None, &p).ok);
        let p = Predicate {
            absent: Some(sel()),
            ..Default::default()
        };
        assert!(!verify(&mut m, 1, None, &p).ok);
        let p = Predicate {
            range_equals: Some(37.0),
            ..Default::default()
        };
        assert!(verify(&mut m, 1, Some(&sel()), &p).ok);
        let mut empty = Mock(vec![]);
        let p = Predicate {
            absent: Some(sel()),
            ..Default::default()
        };
        assert!(verify(&mut empty, 1, None, &p).ok);
    }

    #[test]
    fn relative_without_target_is_not_success() {
        let mut m = Mock(vec![node(Some("x"))]);
        let p = Predicate {
            enabled: Some(true),
            ..Default::default()
        };
        assert!(!verify(&mut m, 1, None, &p).ok);
    }

    struct World {
        windows: usize,
        file: Result<bool, String>,
    }
    impl FreshReader for World {
        fn query(&mut self, _: u64, _: &Selector) -> Result<Vec<NodeInfo>, String> {
            Ok(vec![node(Some("hello world"))])
        }
        fn window_count(&mut self, _: u64, _: &WindowSel) -> Result<usize, String> {
            Ok(self.windows)
        }
        fn file_ready(&mut self, _: &str) -> Result<bool, String> {
            self.file.clone()
        }
    }

    #[test]
    fn value_contains_window_and_file_predicates() {
        let mut w = World {
            windows: 1,
            file: Ok(true),
        };
        let p = Predicate {
            value_contains: Some("lo wo".into()),
            ..Default::default()
        };
        assert!(verify(&mut w, 1, Some(&sel()), &p).ok);
        let p = Predicate {
            value_contains: Some("nope".into()),
            ..Default::default()
        };
        assert!(!verify(&mut w, 1, Some(&sel()), &p).ok);
        let ws = WindowSel {
            title: Some("Save".into()),
            ..Default::default()
        };
        let ex = Predicate {
            window_exists: Some(ws.clone()),
            ..Default::default()
        };
        let ab = Predicate {
            window_absent: Some(ws),
            ..Default::default()
        };
        assert!(verify(&mut w, 1, None, &ex).ok);
        assert!(!verify(&mut w, 1, None, &ab).ok);
        w.windows = 0;
        assert!(!verify(&mut w, 1, None, &ex).ok);
        assert!(verify(&mut w, 1, None, &ab).ok);
        let f = Predicate {
            file_exists: Some("C:/secret/dir/x.txt".into()),
            ..Default::default()
        };
        let e = verify(&mut w, 1, None, &f);
        assert!(e.ok);
        assert!(
            !e.evidence.contains("secret"),
            "path must not leak: {}",
            e.evidence
        );
        w.file = Ok(false);
        assert!(!verify(&mut w, 1, None, &f).ok);
        // a reader without window/file support answers an error, never a guess
        let mut m = Mock(vec![]);
        assert!(!verify(&mut m, 1, None, &ex).ok);
        assert!(!verify(&mut m, 1, None, &f).ok);
    }
}
