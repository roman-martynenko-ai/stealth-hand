//! Pure logic of the `changes` state push (windows opened/closed, foreground, focus, values of touched controls).
//! The daemon glue (window enumeration, foreground hook, UIA reads) lives in exec.rs.

use cua_protocol::{Changes, FgChange, NodeInfo, ValueChange, WinRef, WindowInfo};
use std::collections::HashSet;

pub fn win_ref(w: &WindowInfo, owner_pid: Option<u32>) -> WinRef {
    WinRef {
        id: w.id.clone(),
        title: w.title.clone(),
        class: w.class_name.clone(),
        pid: w.pid,
        owner_pid,
    }
}

/// Windows present only in `after` (opened) / only in `before` (closed), keyed by window id, input order kept.
pub fn diff_windows(before: &[WinRef], after: &[WinRef]) -> (Vec<WinRef>, Vec<WinRef>) {
    let b: HashSet<&str> = before.iter().map(|w| w.id.as_str()).collect();
    let a: HashSet<&str> = after.iter().map(|w| w.id.as_str()).collect();
    (
        after
            .iter()
            .filter(|w| !b.contains(w.id.as_str()))
            .cloned()
            .collect(),
        before
            .iter()
            .filter(|w| !a.contains(w.id.as_str()))
            .cloned()
            .collect(),
    )
}

fn state_text(n: &NodeInfo) -> String {
    if let Some(v) = &n.value {
        return v.clone();
    }
    if let Some(t) = n.toggle_on {
        return if t { "on" } else { "off" }.into();
    }
    if let Some(s) = n.selected {
        return format!("selected={s}");
    }
    if let Some(e) = n.expanded {
        return format!("expanded={e}");
    }
    if let Some(r) = n.range {
        return format!("{r}");
    }
    String::new()
}

/// Value of one touched control before (pre-act read) vs after (fresh read); None when unchanged.
pub fn value_change(before: &NodeInfo, after: &NodeInfo) -> Option<ValueChange> {
    let (b, a) = (state_text(before), state_text(after));
    if b == a {
        return None;
    }
    let name = if !before.name.is_empty() {
        before.name.clone()
    } else if !before.automation_id.is_empty() {
        before.automation_id.clone()
    } else {
        before.role.clone()
    };
    Some(ValueChange {
        name,
        before: b,
        after: a,
    })
}

/// Foreground cause. `runtime_step`: a step of this run was delivered in the foreground by the runtime.
pub fn fg_cause(runtime_step: bool, pid_allowed: bool) -> &'static str {
    if runtime_step {
        "runtime"
    } else if pid_allowed {
        "app_activated"
    } else {
        "other"
    }
}

pub fn fg_change(to: WinRef, cause: &str) -> FgChange {
    FgChange {
        to,
        cause: cause.into(),
    }
}

/// Assemble and bound the block; None when nothing changed (the field is then omitted from the result).
pub fn finish(mut c: Changes) -> Option<Changes> {
    if c.is_empty() {
        return None;
    }
    c.compact();
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cua_protocol::{FocusRef, MAX_CHANGES_CHARS};

    fn w(id: &str, title: &str) -> WinRef {
        WinRef {
            id: id.into(),
            title: title.into(),
            class: "#32770".into(),
            pid: 7,
            owner_pid: Some(7),
        }
    }

    fn node(name: &str, value: Option<&str>) -> NodeInfo {
        NodeInfo {
            runtime_id: "1".into(),
            automation_id: "aid".into(),
            name: name.into(),
            role: "Edit".into(),
            class_name: String::new(),
            enabled: true,
            offscreen: false,
            rect: [0, 0, 1, 1],
            pid: 7,
            value: value.map(String::from),
            toggle_on: None,
            selected: None,
            range: None,
            expanded: None,
            patterns: vec![],
            parent_automation_id: None,
        }
    }

    #[test]
    fn windows_diff_opened_and_closed() {
        let before = vec![w("w1", "Main"), w("w2", "Old dialog")];
        let after = vec![w("w1", "Main"), w("w3", "Save As")];
        let (o, c) = diff_windows(&before, &after);
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].id, "w3");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].title, "Old dialog");
    }

    #[test]
    fn value_change_only_when_different() {
        assert!(value_change(&node("Box", Some("a")), &node("Box", Some("a"))).is_none());
        let v = value_change(&node("Box", Some("a")), &node("Box", Some("ab"))).unwrap();
        assert_eq!(
            (v.name.as_str(), v.before.as_str(), v.after.as_str()),
            ("Box", "a", "ab")
        );
    }

    #[test]
    fn cause_is_deterministic() {
        assert_eq!(fg_cause(true, true), "runtime");
        assert_eq!(fg_cause(false, true), "app_activated");
        assert_eq!(fg_cause(false, false), "other");
    }

    #[test]
    fn empty_changes_are_omitted() {
        assert!(finish(Changes::default()).is_none());
    }

    #[test]
    fn block_is_bounded_and_deterministic() {
        let long = "x".repeat(300);
        let mk = || Changes {
            windows_opened: (0..9).map(|i| w(&format!("w{i}"), &long)).collect(),
            windows_closed: (0..9).map(|i| w(&format!("c{i}"), &long)).collect(),
            foreground: Some(fg_change(w("w1", &long), "app_activated")),
            focused: Some(FocusRef {
                role: "Edit".into(),
                name: long.clone(),
                automation_id: long.clone(),
            }),
            values: (0..9)
                .map(|_| ValueChange {
                    name: long.clone(),
                    before: long.clone(),
                    after: long.clone(),
                })
                .collect(),
            truncated: false,
        };
        let a = finish(mk()).unwrap();
        let b = finish(mk()).unwrap();
        assert_eq!(a, b);
        let n = serde_json::to_string(&a).unwrap().chars().count();
        assert!(n <= MAX_CHANGES_CHARS, "{n} chars");
        assert!(a.truncated);
        // the most important facts survive: the opened dialog and the foreground change
        assert!(!a.windows_opened.is_empty());
        assert!(a.foreground.is_some());
    }

    #[test]
    fn small_block_is_untouched() {
        let c = Changes {
            windows_opened: vec![w("w9", "Replace?")],
            ..Default::default()
        };
        let f = finish(c).unwrap();
        assert!(!f.truncated);
        assert_eq!(f.windows_opened[0].title, "Replace?");
    }
}
