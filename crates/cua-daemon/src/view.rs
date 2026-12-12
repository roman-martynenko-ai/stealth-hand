//! Pure logic of `cua_view` (numbered marks) and per-step visual proof; the daemon glue lives in exec.rs.
//! Proof is EVIDENCE for the model only: nothing here can change a step status.

use cua_protocol::{NodeInfo, NodeRef, Selector, StepProof};
use cua_vision::capture::Image;
use cua_vision::geom::Rect;
use cua_vision::view::{
    base64_encode, diff_regions, encode_png, prepare_view, proof_crop, ProofBudget, MAX_MARKS,
};

/// A captured window: pixels + the desktop position of image px (0,0) + the backend that produced it.
#[derive(Debug, Clone)]
pub struct Captured {
    pub image: Image,
    pub origin: (i32, i32),
    pub backend: &'static str,
}

/// (hwnd, settle): `settle` = the capture follows an action, so wait briefly for the compositor's newer frame.
pub type CaptureFn = Box<dyn Fn(u64, bool) -> Result<Captured, String> + Send + Sync>;

/// One numbered node of a view (rect = window-relative px of the capture).
#[derive(Debug, Clone)]
pub struct Mark {
    pub n: u32,
    pub node: NodeInfo,
    pub rect: Rect,
}

/// Marks of the latest view of one window; the generation is the snapshot the numbers belong to.
#[derive(Debug, Clone, Default)]
pub struct MarkTable {
    pub generation: String,
    pub marks: Vec<Mark>,
}

/// Roles that only structure the tree; a number on them is noise, not a target.
fn structural(role: &str) -> bool {
    matches!(
        role,
        "Window" | "Pane" | "TitleBar" | "ScrollBar" | "Thumb" | "Separator" | "ToolTip"
    )
}

/// Number the nodes a model could act on: enabled, on screen, at least 4x4 px inside the window, not a container
/// that fills the window. Document order, numbered from 1, bounded by MAX_MARKS.
pub fn build_marks(nodes: &[NodeInfo], origin: (i32, i32), win: (i32, i32)) -> Vec<Mark> {
    let wr = Rect::new(0, 0, win.0, win.1);
    let mut out = Vec::new();
    for n in nodes {
        if out.len() >= MAX_MARKS {
            break;
        }
        if n.offscreen || !n.enabled || structural(&n.role) {
            continue;
        }
        let r = Rect::new(
            n.rect[0] - origin.0,
            n.rect[1] - origin.1,
            n.rect[2] - n.rect[0],
            n.rect[3] - n.rect[1],
        );
        let Some(c) = r.intersect(&wr) else { continue };
        if c.w < 4 || c.h < 4 {
            continue;
        }
        if (c.w as i64 * c.h as i64) * 10 >= (win.0 as i64 * win.1 as i64) * 9 {
            continue;
        }
        out.push(Mark {
            n: out.len() as u32 + 1,
            node: n.clone(),
            rect: c,
        });
    }
    out
}

/// `N -> role "name" (automation_id)` per line.
pub fn legend(marks: &[Mark]) -> String {
    let mut s = String::new();
    for m in marks {
        s.push_str(&format!("{} \u{2192} {}", m.n, m.node.role));
        if !m.node.name.is_empty() {
            let name: String = m.node.name.chars().take(60).collect();
            s.push_str(&format!(" \"{}\"", name.replace('"', "'")));
        }
        if !m.node.automation_id.is_empty() {
            s.push_str(&format!(" ({})", m.node.automation_id));
        }
        s.push('\n');
    }
    s
}

pub const STALE_GENERATION: &str = "stale_generation";
pub const UNKNOWN_MARK: &str = "unknown_mark";

/// Resolve `{mark, generation}` against the latest view of the window. A generation that is not the latest issued
/// one is `stale_generation` (never a guess); a number that was not drawn is `unknown_mark`. The result pins the
/// exact node of that snapshot (`ref`), so a node that vanished is answered `stale` by the worker, not re-guessed.
pub fn resolve_mark(
    table: Option<&MarkTable>,
    mark: u32,
    generation: &str,
) -> Result<Selector, &'static str> {
    let t = table.ok_or(STALE_GENERATION)?;
    if t.generation != generation {
        return Err(STALE_GENERATION);
    }
    let m = t.marks.iter().find(|m| m.n == mark).ok_or(UNKNOWN_MARK)?;
    let nd = &m.node;
    let mut sel = Selector {
        role: Some(nd.role.clone()).filter(|r| !r.is_empty()),
        node_ref: Some(NodeRef {
            generation: generation.to_string(),
            runtime_id: nd.runtime_id.clone(),
        }),
        ..Default::default()
    };
    if !nd.automation_id.is_empty() {
        sel.automation_id = Some(nd.automation_id.clone());
    } else if !nd.name.is_empty() {
        sel.name = Some(nd.name.clone());
    }
    Ok(sel)
}

/// Visual proof of one step from the window before and after it. `budget` is the per-call image allowance:
/// when it is spent the change is still reported (region, fraction) but without an image.
pub fn make_proof(before: &Image, after: &Image, budget: &mut ProofBudget) -> StepProof {
    let d = diff_regions(before, after);
    let Some(crop) = proof_crop(&d.rects, after.w as i32, after.h as i32) else {
        return StepProof {
            changed: false,
            note: "no visible change".into(),
            region: None,
            changed_fraction: d.fraction,
            png_b64: None,
        };
    };
    let region = Some([crop.x, crop.y, crop.w, crop.h]);
    if !budget.take() {
        return StepProof {
            changed: true,
            note: "visible change (image omitted: per-call image budget spent; use cua_view with region)"
                .into(),
            region,
            changed_fraction: d.fraction,
            png_b64: None,
        };
    }
    let png = prepare_view(after, Some(crop))
        .and_then(|p| encode_png(&p.image))
        .map(|b| base64_encode(&b));
    match png {
        Ok(b) => StepProof {
            changed: true,
            note: "changed region attached (evidence only, not a verification)".into(),
            region,
            changed_fraction: d.fraction,
            png_b64: Some(b),
        },
        Err(e) => StepProof {
            changed: true,
            note: format!("visible change (image failed: {e})"),
            region,
            changed_fraction: d.fraction,
            png_b64: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, name: &str, role: &str, rect: [i32; 4]) -> NodeInfo {
        NodeInfo {
            runtime_id: format!("rt-{id}-{name}"),
            automation_id: id.into(),
            name: name.into(),
            role: role.into(),
            class_name: String::new(),
            enabled: true,
            offscreen: false,
            rect,
            pid: 1,
            value: None,
            toggle_on: None,
            selected: None,
            range: None,
            expanded: None,
            patterns: vec![],
            parent_automation_id: None,
        }
    }

    fn solid(w: usize, h: usize, v: u8) -> Image {
        Image {
            w,
            h,
            bgra: vec![v; w * h * 4],
        }
    }

    fn table() -> MarkTable {
        let nodes = vec![
            node("", "Main", "Window", [100, 100, 900, 700]),
            node("btnOk", "OK", "Button", [200, 300, 280, 330]),
            node("", "Name", "Edit", [200, 200, 500, 230]),
            node("hid", "Hidden", "Button", [0, 0, 0, 0]),
        ];
        let marks = build_marks(&nodes, (100, 100), (800, 600));
        MarkTable {
            generation: "g7".into(),
            marks,
        }
    }

    #[test]
    fn marks_skip_structure_offscreen_tiny_and_number_from_one() {
        let t = table();
        assert_eq!(t.marks.len(), 2);
        assert_eq!(t.marks[0].n, 1);
        assert_eq!(t.marks[0].node.automation_id, "btnOk");
        // window-relative
        assert_eq!((t.marks[0].rect.x, t.marks[0].rect.y), (100, 200));
        let mut n = node("x", "Off", "Button", [200, 200, 300, 230]);
        n.offscreen = true;
        assert!(build_marks(&[n.clone()], (100, 100), (800, 600)).is_empty());
        n.offscreen = false;
        n.enabled = false;
        assert!(build_marks(&[n], (100, 100), (800, 600)).is_empty());
    }

    #[test]
    fn marks_bounded() {
        let nodes: Vec<NodeInfo> = (0..200)
            .map(|i| node(&format!("b{i}"), "b", "Button", [10 + i, 10, 30 + i, 40]))
            .collect();
        let m = build_marks(&nodes, (0, 0), (800, 600));
        assert_eq!(m.len(), MAX_MARKS);
        assert_eq!(m.last().unwrap().n as usize, MAX_MARKS);
    }

    #[test]
    fn legend_format() {
        let l = legend(&table().marks);
        assert!(l.contains("1 \u{2192} Button \"OK\" (btnOk)"), "{l}");
        assert!(l.contains("2 \u{2192} Edit \"Name\""), "{l}");
    }

    #[test]
    fn mark_resolves_to_exact_node_ref() {
        let t = table();
        let s = resolve_mark(Some(&t), 1, "g7").unwrap();
        assert_eq!(s.automation_id.as_deref(), Some("btnOk"));
        let r = s.node_ref.unwrap();
        assert_eq!(r.generation, "g7");
        assert_eq!(r.runtime_id, "rt-btnOk-OK");
        assert!(s.mark.is_none() && s.generation.is_none());
        // no automation id -> name
        let s = resolve_mark(Some(&t), 2, "g7").unwrap();
        assert_eq!(s.name.as_deref(), Some("Name"));
    }

    #[test]
    fn stale_generation_never_guessed() {
        let t = table();
        assert_eq!(
            resolve_mark(Some(&t), 1, "g6").unwrap_err(),
            STALE_GENERATION
        );
        assert_eq!(resolve_mark(None, 1, "g7").unwrap_err(), STALE_GENERATION);
        assert_eq!(resolve_mark(Some(&t), 99, "g7").unwrap_err(), UNKNOWN_MARK);
        assert_eq!(resolve_mark(Some(&t), 0, "g7").unwrap_err(), UNKNOWN_MARK);
    }

    #[test]
    fn proof_no_change_has_no_image() {
        let a = solid(300, 200, 90);
        let mut b = ProofBudget::default();
        let p = make_proof(&a, &a.clone(), &mut b);
        assert!(!p.changed);
        assert_eq!(p.note, "no visible change");
        assert!(p.png_b64.is_none() && p.region.is_none());
        assert_eq!(b.left, 3, "no image, no budget spent");
    }

    #[test]
    fn proof_change_attaches_one_capped_crop_and_budget_runs_out() {
        let a = solid(1000, 800, 90);
        let mut c = a.clone();
        for y in 100..180 {
            for x in 100..400 {
                let i = (y * 1000 + x) * 4;
                c.bgra[i..i + 3].fill(240);
            }
        }
        let mut b = ProofBudget::default();
        let mut imgs = 0;
        for _ in 0..5 {
            let p = make_proof(&a, &c, &mut b);
            assert!(p.changed);
            let r = p.region.unwrap();
            assert!(r[2] <= 600 && r[3] <= 400);
            if p.png_b64.is_some() {
                imgs += 1;
            } else {
                assert!(p.note.contains("budget"));
            }
        }
        assert_eq!(imgs, 3, "at most 3 crops per call");
    }

    #[test]
    fn proof_is_evidence_only_type_has_no_status() {
        // the proof type carries no status field: it cannot promote unknown to verified_success
        let p = StepProof::default();
        let v = serde_json::to_value(&p).unwrap();
        assert!(v.get("status").is_none());
    }
}
