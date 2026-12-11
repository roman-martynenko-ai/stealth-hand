//! Independent postcondition verification (spec 8). The verifier never sees the executor's
//! success flag: it performs its own fresh query through a `FreshReader` and evaluates the
//! predicate against what the application reports now.

use cua_protocol::{NodeInfo, Predicate, Selector};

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
}
