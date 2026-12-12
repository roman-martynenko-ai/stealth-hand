//! UIA engine: cached scoped queries, selector resolution, pattern-priority semantic actions.
//! ListItem is selected with SelectionItem.Select (+ ScrollItem for offscreen items), never Invoke.

use crate::input;
use crate::norm;
use crate::winutil::*;
use cua_protocol::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{implement, Interface, Ref, BSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, SAFEARRAY,
};
use windows::Win32::System::Ole::{SafeArrayDestroy, SafeArrayGetElement};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;

pub struct Engine {
    auto: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    min_cache: IUIAutomationCacheRequest,
    last_own_input_tick: u32,
    click_flip: bool,
    // ---- resolve cache (M2): element sets are reused only while a UIA structure-changed
    // subscription on the window has seen no event since the set was built.
    watches: RefCell<HashMap<u64, Watch>>,
    tree: RefCell<HashMap<u64, TEntry>>,
    last_act: Cell<Option<Instant>>,
    last_typeahead: Cell<Option<Instant>>,
    rcache_on: bool,
    pub hits: Cell<u64>,
    /// FindAll calls that failed transiently (UIA_E_ELEMENTNOTAVAILABLE / HRESULT 0) and were retried.
    pub transient_retries: Cell<u64>,
    /// Equivalence reference mode: ancestor selectors use the per-candidate parent walk instead of the scoped search.
    pub ref_walk: Cell<bool>,
    /// diagnostic: duration of the last fast-path answer inside `equiv` (microseconds)
    pub last_fast_us: Cell<u64>,
    /// Diagnostic log of transient failures: (ms since the first failure of that call, hresult). Drained by equiv.
    pub retry_log: RefCell<Vec<(u64, u32)>>,
    pub misses: Cell<u64>,
}

/// Minimum quiet time after our own action before a cached element set may be reused
/// (structure-changed events are delivered asynchronously).
const RCACHE_QUIET_MS: u64 = 40;
/// Hard age cap of a cached element set.
const RCACHE_MAX_AGE_MS: u64 = 5000;

fn trace_on() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var_os("CUA_TRACE_CACHE").is_some())
}

struct Watch {
    counter: Arc<AtomicU64>,
    pev: Arc<crate::winevents::PidEv>,
    _prop: IUIAutomationPropertyChangedEventHandler,
    _root: IUIAutomationElement,
    _handler: IUIAutomationStructureChangedEventHandler,
}

/// Window enumeration (minimal keys: automation id, role, class, name), reusable for id-based
/// selectors while the structure-changed counter is unchanged.
struct TEntry {
    nodes: Vec<(IUIAutomationElement, [String; 4])>,
    /// Native window handle per node (0 = not HWND-backed), parallel to `nodes`.
    hwnds: Vec<isize>,
    /// (uia structure counter, winevent structural counter, winevent other counter) at build time.
    snap: (u64, u64, u64),
    /// scoped WinEvent log position at build time (see `PidEv::scoped_relevant`)
    sseq: u64,
    born: Instant,
}

#[implement(IUIAutomationPropertyChangedEventHandler)]
struct PcHandler(Arc<crate::winevents::PidEv>);

impl IUIAutomationPropertyChangedEventHandler_Impl for PcHandler_Impl {
    fn HandlePropertyChangedEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        _property: UIA_PROPERTY_ID,
        _value: &VARIANT,
    ) -> windows::core::Result<()> {
        let h = sender
            .as_ref()
            .and_then(|e| unsafe { e.CurrentNativeWindowHandle().ok() })
            .map(|h| h.0 as isize)
            .unwrap_or(0);
        if h != 0 {
            self.0.dirty.lock().unwrap().push(h);
        } else {
            self.0.other.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

#[implement(IUIAutomationStructureChangedEventHandler)]
struct ScHandler(Arc<AtomicU64>);

impl IUIAutomationStructureChangedEventHandler_Impl for ScHandler_Impl {
    fn HandleStructureChangedEvent(
        &self,
        _sender: Ref<'_, IUIAutomationElement>,
        _change: StructureChangeType,
        _runtime_id: *const SAFEARRAY,
    ) -> windows::core::Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn role_name(ct: i32) -> String {
    let n = match ct {
        50000 => "Button",
        50001 => "Calendar",
        50002 => "CheckBox",
        50003 => "ComboBox",
        50004 => "Edit",
        50005 => "Hyperlink",
        50006 => "Image",
        50007 => "ListItem",
        50008 => "List",
        50009 => "Menu",
        50010 => "MenuBar",
        50011 => "MenuItem",
        50012 => "ProgressBar",
        50013 => "RadioButton",
        50014 => "ScrollBar",
        50015 => "Slider",
        50016 => "Spinner",
        50017 => "StatusBar",
        50018 => "Tab",
        50019 => "TabItem",
        50020 => "Text",
        50021 => "ToolBar",
        50022 => "ToolTip",
        50023 => "Tree",
        50024 => "TreeItem",
        50025 => "Custom",
        50026 => "Group",
        50027 => "Thumb",
        50028 => "DataGrid",
        50029 => "DataItem",
        50030 => "Document",
        50031 => "SplitButton",
        50032 => "Window",
        50033 => "Pane",
        50034 => "Header",
        50035 => "HeaderItem",
        50036 => "Table",
        50037 => "TitleBar",
        50038 => "Separator",
        _ => return format!("Control{ct}"),
    };
    n.to_string()
}

fn role_id(role: &str) -> Option<i32> {
    (50000..=50038).find(|c| role_name(*c).eq_ignore_ascii_case(role))
}

/// Error text for a selector role that is not a UIA control type: says what to write instead.
fn unknown_role_msg(role: &str) -> String {
    let valid: Vec<String> = (50000..=50038).map(role_name).collect();
    format!(
        "unknown role {role}; valid roles (case-insensitive): {}",
        valid.join(", ")
    )
}

/// `no_<x>_pattern` plus the patterns the element does have, so the caller can pick another op.
fn no_pattern_msg(code: &str, node: &NodeInfo) -> String {
    let have = if node.patterns.is_empty() {
        "none".to_string()
    } else {
        node.patterns.join(", ")
    };
    format!(
        "{code} ({} has patterns: {have}; choose an op that matches)",
        node.role
    )
}

/// Ancestor-scoped subtree search is a shortcut that cannot prove it saw every candidate (UIA non-client / proxy
/// elements appear and vanish transiently), so equivalence with the full parent walk was not guaranteed. Off: ancestor
/// selectors always use the full candidate walk with the per-candidate parent check.
const SCOPED_ANCESTOR_SEARCH: bool = false;

pub fn init_mta() -> windows::core::Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }
}

fn runtime_id(e: &IUIAutomationElement) -> String {
    unsafe {
        let Ok(psa) = e.GetRuntimeId() else {
            return String::new();
        };
        let mut out = Vec::new();
        for i in 0..16i32 {
            let mut v: i32 = 0;
            if SafeArrayGetElement(psa, &i, &mut v as *mut i32 as *mut core::ffi::c_void).is_err() {
                break;
            }
            out.push(v.to_string());
        }
        let _ = SafeArrayDestroy(psa);
        // System-menu items (MSAA proxy, OBJID 0x80000002 in slot 3) embed a process/thread id in slot 4 that
        // alternates between two values across consecutive live walks (equivalence run 09:52: fast and slow
        // both live, 1064 vs 9644, in both directions). Identity of such an item is window + position: mask the slot.
        if out.len() >= 6 && out[3] == "-2147483646" {
            out[4] = "*".into();
        }
        out.join(".")
    }
}

impl Engine {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let cache = auto.CreateCacheRequest()?;
            for p in [
                UIA_AutomationIdPropertyId,
                UIA_NamePropertyId,
                UIA_ControlTypePropertyId,
                UIA_ClassNamePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_ProcessIdPropertyId,
                UIA_ValueValuePropertyId,
                UIA_ToggleToggleStatePropertyId,
                UIA_SelectionItemIsSelectedPropertyId,
                UIA_RangeValueValuePropertyId,
                UIA_ExpandCollapseExpandCollapseStatePropertyId,
            ] {
                cache.AddProperty(p)?;
            }
            for p in [
                UIA_InvokePatternId,
                UIA_ValuePatternId,
                UIA_TogglePatternId,
                UIA_SelectionItemPatternId,
                UIA_RangeValuePatternId,
                UIA_ExpandCollapsePatternId,
                UIA_ScrollItemPatternId,
            ] {
                cache.AddPattern(p)?;
            }
            cache.SetTreeScope(TreeScope_Element)?;
            let min_cache = auto.CreateCacheRequest()?;
            for p in [
                UIA_AutomationIdPropertyId,
                UIA_ControlTypePropertyId,
                UIA_ClassNamePropertyId,
                UIA_NamePropertyId,
                UIA_NativeWindowHandlePropertyId,
            ] {
                min_cache.AddProperty(p)?;
            }
            min_cache.SetTreeScope(TreeScope_Element)?;
            Ok(Engine {
                auto,
                cache,
                min_cache,
                last_own_input_tick: 0,
                click_flip: false,
                watches: RefCell::new(HashMap::new()),
                tree: RefCell::new(HashMap::new()),
                last_act: Cell::new(None),
                last_typeahead: Cell::new(None),
                rcache_on: std::env::var("CUA_NO_RCACHE").is_err(),
                hits: Cell::new(0),
                transient_retries: Cell::new(0),
                ref_walk: Cell::new(false),
                last_fast_us: Cell::new(0),
                retry_log: RefCell::new(Vec::new()),
                misses: Cell::new(0),
            })
        }
    }

    // ------------------------------------------------------------ node extraction
    /// info() of an element that was not fetched with the cache request (e.g. ElementFromHandle root).
    fn info_fresh(&self, e: &IUIAutomationElement) -> Option<NodeInfo> {
        unsafe { e.BuildUpdatedCache(&self.cache) }
            .ok()
            .map(|u| self.info(&u, false))
    }

    fn info(&self, e: &IUIAutomationElement, with_rid: bool) -> NodeInfo {
        unsafe {
            let ct = e.CachedControlType().map(|c| c.0).unwrap_or(0);
            let r = e.CachedBoundingRectangle().unwrap_or_default();
            let mut n = NodeInfo {
                runtime_id: if with_rid {
                    runtime_id(e)
                } else {
                    String::new()
                },
                automation_id: e
                    .CachedAutomationId()
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                name: e.CachedName().map(|s| s.to_string()).unwrap_or_default(),
                role: role_name(ct),
                class_name: e
                    .CachedClassName()
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                enabled: e.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(false),
                offscreen: e.CachedIsOffscreen().map(|b| b.as_bool()).unwrap_or(false),
                rect: [r.left, r.top, r.right, r.bottom],
                pid: e.CachedProcessId().unwrap_or(0) as u32,
                value: None,
                toggle_on: None,
                selected: None,
                range: None,
                expanded: None,
                patterns: vec![],
                parent_automation_id: None,
            };
            if e.GetCachedPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .is_ok()
            {
                n.patterns.push("Invoke".into());
            }
            if let Ok(p) = e.GetCachedPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
                n.patterns.push("Value".into());
                n.value = p.CachedValue().ok().map(|s| s.to_string());
                // The MSAA proxy of a stock Edit cuts Value at 4096 UTF-16 units: complete it from the control's
                // own text (a read) so a long value is verified in full, never as a prefix.
                if let Some(h) =
                    Self::native_hwnd(e).filter(|h| crate::bgmsg::is_richedit_class(*h))
                {
                    // RichEdit's UIA Value carries the final paragraph mark; the control's own text does not (dev#10).
                    if let Some(full) = crate::bgmsg::get_text(h) {
                        n.value = Some(full);
                    }
                } else if let Some(h) = Self::native_hwnd(e).filter(|h| {
                    crate::bgmsg::is_trackbar_class(*h)
                        && n.value
                            .as_ref()
                            .is_some_and(|v| v.trim().parse::<f64>().is_err())
                }) {
                    // A ribbon/MSAA trackbar proxy may report display text ("100%"): the settable, verifiable
                    // state of a stock trackbar is its own position (TBM_GETPOS, a read).
                    if let Some(pos) = crate::bgmsg::trackbar_pos(h) {
                        n.value = Some(pos.to_string());
                    }
                } else if n
                    .value
                    .as_ref()
                    .is_some_and(|v| v.encode_utf16().count() >= 4096)
                {
                    if let Some(h) =
                        Self::native_hwnd(e).filter(|h| crate::bgmsg::is_edit_class(*h))
                    {
                        if let Some(full) = crate::bgmsg::get_text(h) {
                            n.value = Some(full);
                        }
                    }
                }
            }
            if let Ok(p) = e.GetCachedPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                n.patterns.push("Toggle".into());
                n.toggle_on = p.CachedToggleState().ok().map(|s| s == ToggleState_On);
            }
            if let Ok(p) = e
                .GetCachedPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            {
                n.patterns.push("SelectionItem".into());
                n.selected = p.CachedIsSelected().ok().map(|b| b.as_bool());
            }
            if let Ok(p) =
                e.GetCachedPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)
            {
                n.patterns.push("RangeValue".into());
                n.range = p.CachedValue().ok();
            }
            if let Ok(p) = e.GetCachedPatternAs::<IUIAutomationExpandCollapsePattern>(
                UIA_ExpandCollapsePatternId,
            ) {
                n.patterns.push("ExpandCollapse".into());
                n.expanded = p
                    .CachedExpandCollapseState()
                    .ok()
                    .map(|s| s == ExpandCollapseState_Expanded);
            }
            if e.GetCachedPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)
                .is_ok()
            {
                n.patterns.push("ScrollItem".into());
            }
            n
        }
    }

    fn root(&self, hwnd: u64) -> Result<IUIAutomationElement, String> {
        let h = hwnd_of(hwnd);
        if !window_exists(h) {
            return Err("window_gone".into());
        }
        unsafe { self.auto.ElementFromHandle(h) }.map_err(|e| format!("element_from_handle: {e}"))
    }

    fn prop_cond(&self, sel: &Selector) -> Result<IUIAutomationCondition, String> {
        unsafe {
            let mut conds: Vec<IUIAutomationCondition> = Vec::new();
            if let Some(id) = &sel.automation_id {
                conds.push(
                    self.auto
                        .CreatePropertyCondition(
                            UIA_AutomationIdPropertyId,
                            &VARIANT::from(BSTR::from(id.as_str())),
                        )
                        .map_err(|e| e.to_string())?,
                );
            }
            if let Some(role) = &sel.role {
                let id = role_id(role).ok_or_else(|| unknown_role_msg(role))?;
                conds.push(
                    self.auto
                        .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(id))
                        .map_err(|e| e.to_string())?,
                );
            }
            let mut it = conds.into_iter();
            let Some(first) = it.next() else {
                return self.auto.CreateTrueCondition().map_err(|e| e.to_string());
            };
            let mut acc = first;
            for c in it {
                acc = self
                    .auto
                    .CreateAndCondition(&acc, &c)
                    .map_err(|e| e.to_string())?;
            }
            Ok(acc)
        }
    }

    fn matches_ancestor(
        &self,
        e: &IUIAutomationElement,
        anc: &Selector,
        stop: &IUIAutomationElement,
    ) -> Result<bool, ()> {
        unsafe {
            let Ok(walker) = self.auto.ControlViewWalker() else {
                return Err(());
            };
            let mut cur = e.clone();
            for _ in 0..32 {
                // a failed parent fetch is a provider error, NOT "no matching ancestor": report it so the caller
                // retries or fails instead of silently dropping the candidate
                let Ok(p) = walker.GetParentElementBuildCache(&cur, &self.cache) else {
                    return Err(());
                };
                let n = self.info(&p, false);
                if sel_matches_info(anc, &n) {
                    return Ok(true);
                }
                if self
                    .auto
                    .CompareElements(&p, stop)
                    .map(|b| b.as_bool())
                    .unwrap_or(true)
                {
                    return Ok(false);
                }
                cur = p;
            }
            Ok(false)
        }
    }

    /// Same verdict as `matches_ancestor`, but the verdict of every parent element walked is remembered for the rest
    /// of ONE find_all pass (candidates in a list share their parents, so the chain is walked once, not per
    /// candidate). A parent is recognised with CompareElements (identity), never by name/rect, so a memo hit means
    /// the very same element whose chain was already evaluated in this pass. Chains that hit the depth cap are not
    /// memoised (their verdict depends on the start depth).
    fn matches_ancestor_memo(
        &self,
        e: &IUIAutomationElement,
        anc: &Selector,
        stop: &IUIAutomationElement,
        memo: &mut Vec<(IUIAutomationElement, bool)>,
    ) -> Result<bool, ()> {
        unsafe {
            let Ok(walker) = self.auto.ControlViewWalker() else {
                return Err(());
            };
            let mut cur = e.clone();
            let mut pending: Vec<IUIAutomationElement> = Vec::new();
            let mut verdict: Option<bool> = None;
            for _ in 0..32 {
                let Ok(p) = walker.GetParentElementBuildCache(&cur, &self.cache) else {
                    return Err(());
                };
                let hit = memo.iter().find(|(m, _)| {
                    self.auto
                        .CompareElements(m, &p)
                        .map(|b| b.as_bool())
                        .unwrap_or(false)
                });
                if let Some((_, v)) = hit {
                    verdict = Some(*v);
                    break;
                }
                let n = self.info(&p, false);
                if sel_matches_info(anc, &n) {
                    pending.push(p);
                    verdict = Some(true);
                    break;
                }
                let is_stop = self
                    .auto
                    .CompareElements(&p, stop)
                    .map(|b| b.as_bool())
                    .unwrap_or(true);
                pending.push(p.clone());
                if is_stop {
                    verdict = Some(false);
                    break;
                }
                cur = p;
            }
            match verdict {
                Some(v) => {
                    for p in pending {
                        memo.push((p, v));
                    }
                    Ok(v)
                }
                None => Ok(false),
            }
        }
    }

    fn ensure_watch(&self, hwnd: u64) -> Option<Arc<AtomicU64>> {
        if let Some(w) = self.watches.borrow().get(&hwnd) {
            return Some(w.counter.clone());
        }
        let root = self.root(hwnd).ok()?;
        let counter = Arc::new(AtomicU64::new(0));
        let pev = crate::winevents::events_for(window_pid(hwnd_of(hwnd)))?;
        let handler: IUIAutomationStructureChangedEventHandler = ScHandler(counter.clone()).into();
        let prop: IUIAutomationPropertyChangedEventHandler = PcHandler(pev.clone()).into();
        unsafe {
            self.auto
                .AddStructureChangedEventHandler(&root, TreeScope_Subtree, None, &handler)
                .ok()?;
            let ids = [UIA_NamePropertyId];
            self.auto
                .AddPropertyChangedEventHandlerNativeArray(
                    &root,
                    TreeScope_Subtree,
                    None,
                    &prop,
                    &ids,
                )
                .ok()?;
        }
        self.watches.borrow_mut().insert(
            hwnd,
            Watch {
                counter: counter.clone(),
                pev,
                _prop: prop,
                _root: root,
                _handler: handler,
            },
        );
        Some(counter)
    }

    fn key_matches(sel: &Selector, k: &[String; 4]) -> bool {
        sel.automation_id.as_ref().is_none_or(|a| *a == k[0])
            && sel
                .role
                .as_ref()
                .is_none_or(|r| r.eq_ignore_ascii_case(&k[1]))
            && sel.name.as_ref().is_none_or(|x| crate::name_eq(x, &k[3]))
    }

    /// FindAllBuildCache with a bounded retry (up to 3 re-tries) for the provider failure an app causes when it
    /// rebuilds controls right after an action: the first call fails with UIA_E_ELEMENTNOTAVAILABLE (0x80040201,
    /// ~45 ms) or returns S_OK with a null array (windows-rs: HRESULT 0). The cause is a stale root element
    /// reference (measured: re-trying with the SAME root keeps failing, a fresh ElementFromHandle succeeds
    /// at once), so every retry re-acquires the root. A persistent error is returned as the error; the retry count
    /// is exported (transient_retries) so it is never hidden.
    fn find_all_retry(
        &self,
        hwnd: u64,
        root: &IUIAutomationElement,
        cond: &IUIAutomationCondition,
        cache: &IUIAutomationCacheRequest,
    ) -> windows::core::Result<IUIAutomationElementArray> {
        let mut tries = 0;
        let t0 = Instant::now();
        let mut cur = root.clone();
        loop {
            match unsafe { cur.FindAllBuildCache(TreeScope_Descendants, cond, cache) } {
                Err(e) if tries < 3 && (e.code().0 as u32 == 0x8004_0201 || e.code().0 == 0) => {
                    self.retry_log
                        .borrow_mut()
                        .push((t0.elapsed().as_millis() as u64, e.code().0 as u32));
                    tries += 1;
                    self.transient_retries.set(self.transient_retries.get() + 1);
                    if let Ok(r) = self.root(hwnd) {
                        cur = r;
                    }
                }
                r => return r,
            }
        }
    }

    /// Enumerate the window with a minimal cache request (the tree walk dominates; fetching more
    /// properties per node does not change its cost, see reports/raw/m2_uia_profile_*).
    #[allow(clippy::type_complexity)]
    fn enumerate_min(
        &self,
        hwnd: u64,
    ) -> Result<(Vec<(IUIAutomationElement, [String; 4])>, Vec<isize>), String> {
        let root = self.root(hwnd)?;
        let all = unsafe { self.auto.CreateTrueCondition() }.map_err(|e| e.to_string())?;
        let arr = self
            .find_all_retry(hwnd, &root, &all, &self.min_cache)
            .map_err(|e| format!("find_all: {e}"))?;
        let len = unsafe { arr.Length() }.unwrap_or(0);
        let mut out = Vec::with_capacity(len as usize);
        let mut hw = Vec::with_capacity(len as usize);
        for i in 0..len {
            let Ok(e) = (unsafe { arr.GetElement(i) }) else {
                continue;
            };
            hw.push(
                unsafe { e.CachedNativeWindowHandle() }
                    .map(|h| h.0 as isize)
                    .unwrap_or(0),
            );
            let k = unsafe {
                [
                    e.CachedAutomationId()
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    role_name(e.CachedControlType().map(|c| c.0).unwrap_or(0)),
                    e.CachedClassName()
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    e.CachedName().map(|s| s.to_string()).unwrap_or_default(),
                ]
            };
            out.push((e, k));
        }
        Ok((out, hw))
    }

    /// Apply queued NAMECHANGE notifications: re-read the named nodes in place. False = something
    /// unknown changed (unmapped node, identity change): the whole entry must be dropped.
    fn apply_dirty(&self, e: &mut TEntry, pev: &crate::winevents::PidEv) -> bool {
        let dirty: Vec<isize> = std::mem::take(&mut *pev.dirty.lock().unwrap());
        for h in dirty {
            let idx: Vec<usize> = e
                .hwnds
                .iter()
                .enumerate()
                .filter(|(_, x)| **x == h)
                .map(|(i, _)| i)
                .collect();
            if idx.is_empty() {
                return false;
            }
            for i in idx {
                let Ok(u) = (unsafe { e.nodes[i].0.BuildUpdatedCache(&self.min_cache) }) else {
                    return false;
                };
                let k = unsafe {
                    [
                        u.CachedAutomationId()
                            .map(|s| s.to_string())
                            .unwrap_or_default(),
                        role_name(u.CachedControlType().map(|c| c.0).unwrap_or(0)),
                        u.CachedClassName()
                            .map(|s| s.to_string())
                            .unwrap_or_default(),
                        u.CachedName().map(|s| s.to_string()).unwrap_or_default(),
                    ]
                };
                if k[0] != e.nodes[i].1[0] || k[1] != e.nodes[i].1[1] || k[2] != e.nodes[i].1[2] {
                    return false;
                }
                e.nodes[i] = (u, k);
            }
        }
        true
    }

    /// Fresh full-property fetch of candidate elements; identity (id, role, class) must equal the
    /// enumeration's and the selector must still match the fresh values. Any doubt -> None.
    fn revalidate(
        &self,
        sel: &Selector,
        cands: &[(IUIAutomationElement, [String; 4])],
    ) -> Option<Vec<(IUIAutomationElement, NodeInfo)>> {
        let mut out = Vec::new();
        for (el, k) in cands {
            let u = unsafe { el.BuildUpdatedCache(&self.cache) }.ok()?;
            let n = self.info(&u, true);
            if n.automation_id != k[0] || n.role != k[1] || n.class_name != k[2] {
                return None;
            }
            if !sel_matches_info(sel, &n) {
                return None;
            }
            out.push((u, n));
        }
        Some(out)
    }

    /// Strict (mutating) resolves right after our own action do not sleep: they pass an event
    /// barrier (the hook thread has dispatched every WinEvent queued so far). If the barrier does not
    /// complete in time the cached entry is dropped and the answer comes from a full walk.
    fn quiet_wait(&self, strict: bool, hwnd: u64) {
        if !strict {
            return;
        }
        if let Some(t) = self.last_act.get() {
            if t.elapsed() < Duration::from_millis(RCACHE_QUIET_MS)
                && !crate::winevents::fence(Duration::from_millis(20))
            {
                self.tree.borrow_mut().remove(&hwnd);
            }
        }
    }

    /// Scoped query. Id-based selectors without an ancestor clause are answered from the window
    /// enumeration while no structure-changed event arrived since it was taken (candidates are
    /// re-fetched live and identity-checked); a stale or missing enumeration is rebuilt. Name-only
    /// and ancestor selectors always search the tree.
    fn find_all(
        &self,
        hwnd: u64,
        sel: &Selector,
        with_rid: bool,
        strict: bool,
    ) -> Result<Vec<(IUIAutomationElement, NodeInfo)>, String> {
        let mut v = self.find_all_inner(hwnd, sel, with_rid, strict)?;
        if with_rid {
            // an element whose runtime id cannot be read is already gone: never hand out a dead element
            // (proxied ListBox items legitimately have no runtime id, so test liveness, not emptiness)
            v.retain(|(e, n)| {
                !n.runtime_id.is_empty() || unsafe { e.CurrentControlType().is_ok() }
            });
        }
        Ok(v)
    }

    fn find_all_inner(
        &self,
        hwnd: u64,
        sel: &Selector,
        with_rid: bool,
        strict: bool,
    ) -> Result<Vec<(IUIAutomationElement, NodeInfo)>, String> {
        // Ancestor clause whose ancestor is itself cacheable: resolve the ancestor from the event-validated tree
        // cache (live revalidated) and search only inside its subtree; an empty answer falls back to the full path.
        if let Some(anc) = &sel.ancestor {
            if SCOPED_ANCESTOR_SEARCH
                && self.rcache_on
                && anc.ancestor.is_none()
                && (anc.automation_id.is_some() || anc.name.is_some())
            {
                if let Ok(av) = self.find_all_inner(hwnd, anc, false, strict) {
                    let mut ancs: Vec<IUIAutomationElement> =
                        av.into_iter().map(|(e, _)| e).collect();
                    // the window root can itself be the ancestor (parent walk semantics)
                    if let Ok(r) = self.root(hwnd) {
                        if self
                            .info_fresh(&r)
                            .is_some_and(|n| sel_matches_info(anc, &n))
                        {
                            ancs.push(r);
                        }
                    }
                    if !ancs.is_empty() {
                        if let Ok(cond) = self.prop_cond(sel) {
                            if let Some(v) = self.collect_under(&ancs, sel, &cond, with_rid) {
                                if !v.is_empty() {
                                    return Ok(v);
                                }
                            }
                        }
                    }
                }
            }
        }
        // Ancestor selector with an id or name: take the candidates (same selector WITHOUT the ancestor clause) from
        // the event-validated path, whose equality with the full walk is proven by the equivalence gate, then apply the
        // very same per-candidate parent walk as the slow path to those few candidates. Result set = slow path result
        // set; any parent-fetch failure falls through to the slow path (never guessed).
        if let Some(anc) = &sel.ancestor {
            if self.rcache_on
                && !self.ref_walk.get()
                && (sel.automation_id.is_some() || sel.name.is_some())
            {
                let mut base = sel.clone();
                base.ancestor = None;
                if let (Ok(cands), Ok(root)) = (
                    self.find_all_inner(hwnd, &base, with_rid, strict),
                    self.root(hwnd),
                ) {
                    let mut memo: Vec<(IUIAutomationElement, bool)> = Vec::new();
                    let mut out = Vec::new();
                    let mut failed = false;
                    for (e, n) in cands {
                        match self.matches_ancestor_memo(&e, anc, &root, &mut memo) {
                            Ok(true) => out.push((e, n)),
                            Ok(false) => {}
                            Err(()) => {
                                failed = true;
                                break;
                            }
                        }
                    }
                    if !failed {
                        return Ok(out);
                    }
                }
            }
        }
        let cacheable = self.rcache_on
            && sel.ancestor.is_none()
            && (sel.automation_id.is_some() || sel.name.is_some());
        let Some((counter, pev)) = (if cacheable {
            self.ensure_watch(hwnd)
                .map(|c| (c, self.watches.borrow().get(&hwnd).unwrap().pev.clone()))
        } else {
            None
        }) else {
            return self.find_all_slow(hwnd, sel, with_rid);
        };
        self.quiet_wait(strict, hwnd);
        let snap_now = (
            counter.load(Ordering::SeqCst),
            pev.structural.load(Ordering::SeqCst),
            pev.other.load(Ordering::SeqCst),
        );
        let age = Duration::from_millis(RCACHE_MAX_AGE_MS);
        let hit = {
            let mut t = self.tree.borrow_mut();
            let mut drop_it = false;
            let r = match t.get_mut(&hwnd) {
                Some(e)
                    if e.snap == snap_now
                        && e.born.elapsed() < age
                        && !pev.scoped_relevant(e.sseq, hwnd as isize, &e.hwnds) =>
                {
                    if self.apply_dirty(e, &pev) {
                        Some(
                            e.nodes
                                .iter()
                                .filter(|(_, k)| Self::key_matches(sel, k))
                                .cloned()
                                .collect::<Vec<_>>(),
                        )
                        .filter(|c| !c.is_empty())
                    } else {
                        drop_it = true;
                        None
                    }
                }
                _ => None,
            };
            if drop_it {
                t.remove(&hwnd);
            }
            r
        };
        if let Some(c) = hit {
            if window_exists(hwnd_of(hwnd)) {
                if let Some(v) = self.revalidate(sel, &c) {
                    self.hits.set(self.hits.get() + 1);
                    return Ok(v);
                }
            }
            self.tree.borrow_mut().remove(&hwnd);
        }
        self.misses.set(self.misses.get() + 1);
        if trace_on() {
            let why = match self.tree.borrow().get(&hwnd) {
                None => "no_entry".to_string(),
                Some(e) if e.snap != snap_now => format!("snap {:?}->{:?}", e.snap, snap_now),
                Some(e) if pev.scoped_relevant(e.sseq, hwnd as isize, &e.hwnds) => {
                    "scoped_event".into()
                }
                Some(e) if e.born.elapsed() >= age => "aged".into(),
                Some(_) => "dirty_or_revalidate".into(),
            };
            if let Some(path) = std::env::var_os("CUA_TRACE_CACHE") {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                {
                    let _ = writeln!(
                        f,
                        "miss sel_id={:?} sel_name={:?} strict={strict} why={why}",
                        sel.automation_id, sel.name
                    );
                }
            }
        }
        pev.dirty.lock().unwrap().clear(); // the walk below reads current names
        let sseq = pev.scoped_seq();
        let snap = (
            counter.load(Ordering::SeqCst),
            pev.structural.load(Ordering::SeqCst),
            pev.other.load(Ordering::SeqCst),
        );
        let (nodes, hwnds) = self.enumerate_min(hwnd)?;
        let c: Vec<_> = nodes
            .iter()
            .filter(|(_, k)| Self::key_matches(sel, k))
            .cloned()
            .collect();
        self.tree.borrow_mut().insert(
            hwnd,
            TEntry {
                nodes,
                hwnds,
                snap,
                sseq,
                born: Instant::now(),
            },
        );
        if c.is_empty() {
            return Ok(Vec::new());
        }
        match self.revalidate(sel, &c) {
            Some(v) => Ok(v),
            None => {
                self.tree.borrow_mut().remove(&hwnd);
                self.find_all_slow(hwnd, sel, with_rid)
            }
        }
    }

    /// Fresh scoped query: every call builds its own cached result set (no element reuse).
    fn find_all_slow(
        &self,
        hwnd: u64,
        sel: &Selector,
        with_rid: bool,
    ) -> Result<Vec<(IUIAutomationElement, NodeInfo)>, String> {
        let root = self.root(hwnd)?;
        let cond = self.prop_cond(sel)?;
        // Ancestor clause with a searchable ancestor (id and/or role): search only inside the matching ancestors'
        // subtrees instead of walking up from every candidate (same result set, deduplicated).
        if let Some(anc) = &sel.ancestor {
            if SCOPED_ANCESTOR_SEARCH
                && !self.ref_walk.get()
                && (anc.automation_id.is_some() || anc.role.is_some())
                && anc.ancestor.is_none()
            {
                if let Some(v) = self.find_under_ancestors(&root, anc, sel, &cond, with_rid) {
                    return Ok(v);
                }
            }
        }
        let mut attempt = 0;
        loop {
            let root = if attempt == 0 {
                root.clone()
            } else {
                self.root(hwnd)?
            };
            let arr = self
                .find_all_retry(hwnd, &root, &cond, &self.cache)
                .map_err(|e| format!("find_all: {e}"))?;
            let len = unsafe { arr.Length() }.unwrap_or(0);
            let mut out = Vec::new();
            let mut parent_err = false;
            let mut memo: Vec<(IUIAutomationElement, bool)> = Vec::new();
            let use_memo = !self.ref_walk.get();
            for i in 0..len {
                let Ok(e) = (unsafe { arr.GetElement(i) }) else {
                    continue;
                };
                let n = self.info(&e, with_rid);
                if let Some(name) = &sel.name {
                    if !crate::name_eq(name, &n.name) {
                        continue;
                    }
                }
                if let Some(anc) = &sel.ancestor {
                    let r = if use_memo {
                        self.matches_ancestor_memo(&e, anc, &root, &mut memo)
                    } else {
                        self.matches_ancestor(&e, anc, &root)
                    };
                    match r {
                        Ok(true) => {}
                        Ok(false) => continue,
                        Err(()) => {
                            parent_err = true;
                            break;
                        }
                    }
                }
                out.push((e, n));
            }
            if !parent_err {
                return Ok(out);
            }
            attempt += 1;
            self.transient_retries.set(self.transient_retries.get() + 1);
            if attempt > 3 {
                return Err("find_all: ancestor_walk_failed".into());
            }
        }
    }

    fn find_under_ancestors(
        &self,
        root: &IUIAutomationElement,
        anc: &Selector,
        sel: &Selector,
        cond: &IUIAutomationCondition,
        with_rid: bool,
    ) -> Option<Vec<(IUIAutomationElement, NodeInfo)>> {
        unsafe {
            let acond = self.prop_cond(anc).ok()?;
            let aarr = root
                .FindAllBuildCache(TreeScope_Descendants, &acond, &self.cache)
                .ok()?;
            let mut ancs: Vec<IUIAutomationElement> = Vec::new();
            // the window root is itself a possible ancestor (the parent walk checks it before stopping)
            if self
                .info_fresh(root)
                .is_some_and(|n| sel_matches_info(anc, &n))
            {
                ancs.push(root.clone());
            }
            for i in 0..aarr.Length().unwrap_or(0) {
                let Ok(a) = aarr.GetElement(i) else {
                    continue;
                };
                if sel_matches_info(anc, &self.info(&a, false)) {
                    ancs.push(a);
                }
            }
            self.collect_under(&ancs, sel, cond, with_rid)
        }
    }

    /// Candidates of `sel` (property condition + name) inside the given ancestors' subtrees, deduplicated.
    fn collect_under(
        &self,
        ancs: &[IUIAutomationElement],
        sel: &Selector,
        cond: &IUIAutomationCondition,
        with_rid: bool,
    ) -> Option<Vec<(IUIAutomationElement, NodeInfo)>> {
        unsafe {
            let mut out: Vec<(IUIAutomationElement, NodeInfo)> = Vec::new();
            for a in ancs {
                let arr = a
                    .FindAllBuildCache(TreeScope_Descendants, cond, &self.cache)
                    .ok()?;
                for i in 0..arr.Length().unwrap_or(0) {
                    let Ok(e) = arr.GetElement(i) else {
                        continue;
                    };
                    let n = self.info(&e, with_rid);
                    if let Some(name) = &sel.name {
                        if !crate::name_eq(name, &n.name) {
                            continue;
                        }
                    }
                    let dup = out.iter().any(|(o, _)| {
                        self.auto
                            .CompareElements(o, &e)
                            .map(|b| b.as_bool())
                            .unwrap_or(false)
                    });
                    if !dup {
                        out.push((e, n));
                    }
                }
            }
            Some(out)
        }
    }

    fn generation_of(nodes: &[NodeInfo]) -> String {
        // FNV-1a over the structure (not values): ids, roles, names, parents.
        let mut h: u64 = 0xcbf29ce484222325;
        for n in nodes {
            for s in [&n.automation_id, &n.role, &n.name] {
                for b in s.as_bytes() {
                    h ^= *b as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
                h ^= 0xff;
                h = h.wrapping_mul(0x100000001b3);
            }
        }
        format!("g{h:016x}")
    }

    // ------------------------------------------------------------ public queries
    pub fn query(&self, hwnd: u64, sel: &Selector) -> Result<(Vec<NodeInfo>, u64), String> {
        let t = Instant::now();
        let mut s = sel.clone();
        let node_ref = s.node_ref.take();
        let found = self.find_all(hwnd, &s, true, false)?;
        let mut nodes: Vec<NodeInfo> = found.into_iter().map(|(_, n)| n).collect();
        if let Some(r) = node_ref {
            nodes.retain(|n| n.runtime_id == r.runtime_id);
        }
        Ok((nodes, t.elapsed().as_micros() as u64))
    }

    /// Existence probe. For id selectors the cached window enumeration picks candidates by id and
    /// role only (names change without structure events); candidates are re-fetched live and the
    /// full selector is checked on the fresh values. Any doubt, or no match, falls back to the full
    /// search, so a negative answer never rests on the cache.
    pub fn exists(
        &self,
        hwnd: u64,
        sel: &Selector,
        fast: bool,
    ) -> Result<(Vec<NodeInfo>, u64), String> {
        let t = Instant::now();
        if self.rcache_on
            && sel.automation_id.is_some()
            && sel.ancestor.is_none()
            && sel.node_ref.is_none()
        {
            if let Some(counter) = self.ensure_watch(hwnd) {
                let pev = self.watches.borrow().get(&hwnd).unwrap().pev.clone();
                let snap_now = (
                    counter.load(Ordering::SeqCst),
                    pev.structural.load(Ordering::SeqCst),
                    pev.other.load(Ordering::SeqCst),
                );
                let age = Duration::from_millis(RCACHE_MAX_AGE_MS);
                let loose = Selector {
                    automation_id: sel.automation_id.clone(),
                    role: sel.role.clone(),
                    ..Default::default()
                };
                let cands: Vec<_> = {
                    let tr = self.tree.borrow();
                    tr.get(&hwnd)
                        .filter(|e| {
                            e.snap == snap_now
                                && e.born.elapsed() < age
                                && !pev.scoped_relevant(e.sseq, hwnd as isize, &e.hwnds)
                        })
                        .map(|e| {
                            e.nodes
                                .iter()
                                .filter(|(_, k)| Self::key_matches(&loose, k))
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default()
                };
                if !cands.is_empty() && window_exists(hwnd_of(hwnd)) {
                    let win_pid = window_pid(hwnd_of(hwnd));
                    let mut out = Vec::new();
                    let mut out_failed = false;
                    for (el, k) in &cands {
                        let Ok(u) = (unsafe { el.BuildUpdatedCache(&self.cache) }) else {
                            out.clear();
                            out_failed = true;
                            break;
                        };
                        let n = self.info(&u, true);
                        // identity of the re-read element: same pid as the window, not a dead/replaced node, same key
                        if n.pid == win_pid
                            && !n.runtime_id.is_empty()
                            && n.automation_id == k[0]
                            && n.role == k[1]
                            && n.class_name == k[2]
                            && sel_matches_info(sel, &n)
                        {
                            out.push(n);
                        }
                    }
                    if !out.is_empty() {
                        return Ok((out, t.elapsed().as_micros() as u64));
                    }
                    // fast mid-poll read: candidates exist and were just re-read live without a match; the
                    // poll continues (the caller never reports this as a negative)
                    if fast && !out_failed {
                        return Ok((Vec::new(), t.elapsed().as_micros() as u64));
                    }
                }
            }
        }
        // live property-condition search; unlike `query` it does not rebuild the window enumeration on a
        // miss (a poll waiting for an element that is not there yet must not pay a full walk each round)
        let mut s = sel.clone();
        let node_ref = s.node_ref.take();
        let mut nodes: Vec<NodeInfo> = self
            .find_all_slow(hwnd, &s, true)?
            .into_iter()
            .map(|(_, n)| n)
            .collect();
        if let Some(r) = node_ref {
            nodes.retain(|n| n.runtime_id == r.runtime_id);
        }
        Ok((nodes, t.elapsed().as_micros() as u64))
    }

    /// UIA keyboard-focus element when it belongs to the process of `hwnd` (else None: another app has the focus).
    pub fn focused(&self, hwnd: u64) -> Option<NodeInfo> {
        let pid = crate::winutil::window_pid(crate::winutil::hwnd_of(hwnd));
        let e = unsafe { self.auto.GetFocusedElement() }.ok()?;
        let epid = unsafe { e.CurrentProcessId() }.ok()? as u32;
        if epid != pid {
            return None;
        }
        self.info_fresh(&e)
    }

    pub fn observe(
        &self,
        hwnd: u64,
        max_nodes: usize,
    ) -> Result<(Vec<NodeInfo>, String, bool, u64), String> {
        let t = Instant::now();
        let found = self.find_all_slow(hwnd, &Selector::default(), true)?;
        let all: Vec<NodeInfo> = found.into_iter().map(|(_, n)| n).collect();
        let generation = Self::generation_of(&all);
        let truncated = all.len() > max_nodes;
        let nodes = all.into_iter().take(max_nodes).collect();
        Ok((nodes, generation, truncated, t.elapsed().as_micros() as u64))
    }

    /// Hot-path micro profile (M2): median microseconds of UIA primitives against one window.
    /// Evidence tool (never used by the runtime): call SelectionItem.Select directly on a ListItem and
    /// report UIA's own IsSelected afterwards, so the caller can compare with the app's oracle.
    pub fn uia_only_select(&self, hwnd: u64, name: &str) -> Result<bool, String> {
        let sel = Selector {
            name: Some(name.to_string()),
            role: Some("ListItem".into()),
            ..Default::default()
        };
        let found = self.find_all_slow(hwnd, &sel, false)?;
        let (el, _) = found.first().ok_or("not_found")?;
        unsafe {
            let p: IUIAutomationSelectionItemPattern = el
                .GetCurrentPatternAs(UIA_SelectionItemPatternId)
                .map_err(|e| e.to_string())?;
            p.Select().map_err(|e| e.to_string())?;
            std::thread::sleep(Duration::from_millis(300));
            Ok(p.CurrentIsSelected().map(|b| b.as_bool()).unwrap_or(false))
        }
    }

    /// Equivalence evidence (never used by the runtime): the cached/event-validated path and the slow
    /// full walk, as sorted identity+name keys, for the same selector at the same moment.
    pub fn equiv(
        &self,
        hwnd: u64,
        sel: &Selector,
        strict: bool,
    ) -> Result<(Vec<String>, Vec<String>), String> {
        let key = |v: Vec<(IUIAutomationElement, NodeInfo)>| {
            let mut k: Vec<String> = v
                .into_iter()
                .map(|(_, n)| {
                    format!(
                        "{}|{}|{}|{}|{}",
                        n.runtime_id, n.automation_id, n.role, n.class_name, n.name
                    )
                })
                .collect();
            k.sort();
            k
        };
        // The app mutates asynchronously (timers, selection events), so a reference taken before and one taken after
        // the fast answer bracket it: the fast answer must equal one of them; if both references agree it MUST equal
        // them. Anything else is a real mismatch.
        let refwalk = |s: &Self| {
            s.ref_walk.set(true);
            let r = s.find_all_slow(hwnd, sel, true);
            s.ref_walk.set(false);
            r.map_err(|e| format!("slow_path: {e}")).map(key)
        };
        let slow_a = refwalk(self)?;
        let tf = Instant::now();
        let fast_raw = self
            .find_all(hwnd, sel, true, strict)
            .map_err(|e| format!("fast_path: {e}"))?;
        self.last_fast_us.set(tf.elapsed().as_micros() as u64);
        let fast = key(fast_raw);
        if std::env::var_os("CUA_EQ_STRICT").is_some() {
            // stable-state mode: single reference, no bracketing
            return Ok((fast, slow_a));
        }
        let slow_b = refwalk(self)?;
        let slow = if fast == slow_b { slow_b } else { slow_a };
        Ok((fast, slow))
    }

    pub fn profile(&self, hwnd: u64, aid: &str, iters: usize) -> Vec<(String, u64, u64)> {
        let mut res: Vec<(String, u64, u64)> = Vec::new();
        let med = |v: &mut Vec<u64>| {
            v.sort_unstable();
            (v[v.len() / 2], v[(v.len() * 95 / 100).min(v.len() - 1)])
        };
        let mut run = |name: &str, f: &mut dyn FnMut()| {
            let mut v = Vec::new();
            for _ in 0..iters {
                let t = Instant::now();
                f();
                v.push(t.elapsed().as_micros() as u64);
            }
            let (m, p95) = med(&mut v);
            res.push((name.to_string(), m, p95));
        };
        let h = hwnd_of(hwnd);
        let esel = Selector {
            automation_id: Some("status_line".into()),
            ..Default::default()
        };
        run("exists_status_line_fast", &mut || {
            let _ = self.exists(hwnd, &esel, false);
        });
        run("query_status_line_cached", &mut || {
            let _ = self.query(hwnd, &esel);
        });
        unsafe {
            run("element_from_handle", &mut || {
                let _ = self.auto.ElementFromHandle(h);
            });
            let root = self.auto.ElementFromHandle(h).unwrap();
            let all = self.auto.CreateTrueCondition().unwrap();
            run("findall_true_fullcache", &mut || {
                let _ = root.FindAllBuildCache(TreeScope_Descendants, &all, &self.cache);
            });
            let sel = Selector {
                automation_id: Some(aid.into()),
                ..Default::default()
            };
            let cond = self.prop_cond(&sel).unwrap();
            run("findall_aid_fullcache", &mut || {
                let _ = root.FindAllBuildCache(TreeScope_Descendants, &cond, &self.cache);
            });
            let small = self.auto.CreateCacheRequest().unwrap();
            let _ = small.AddProperty(UIA_NamePropertyId);
            let _ = small.SetTreeScope(TreeScope_Element);
            run("findall_aid_smallcache", &mut || {
                let _ = root.FindAllBuildCache(TreeScope_Descendants, &cond, &small);
            });
            run("findfirst_aid_smallcache", &mut || {
                let _ = root.FindFirstBuildCache(TreeScope_Descendants, &cond, &small);
            });
            let fa = root
                .FindAllBuildCache(TreeScope_Descendants, &cond, &self.cache)
                .unwrap();
            if fa.Length().unwrap_or(0) >= 1 {
                let el = fa.GetElement(0).unwrap();
                run("update_cache_one_element", &mut || {
                    let _ = el.BuildUpdatedCache(&self.cache);
                });
                run("live_5_props", &mut || {
                    let _ = el.CurrentName();
                    let _ = el.CurrentAutomationId();
                    let _ = el.CurrentIsEnabled();
                    let _ = el.CurrentIsOffscreen();
                    let _ = el.CurrentBoundingRectangle();
                });
                run("runtime_id", &mut || {
                    let _ = runtime_id(&el);
                });
            }
            for (label, props) in [
                (
                    "findall_true_cache_aid_ctype_class_name",
                    vec![
                        UIA_AutomationIdPropertyId,
                        UIA_ControlTypePropertyId,
                        UIA_ClassNamePropertyId,
                        UIA_NamePropertyId,
                    ],
                ),
                (
                    "findall_true_cache_aid_ctype",
                    vec![UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId],
                ),
                ("findall_true_cache_aid", vec![UIA_AutomationIdPropertyId]),
                ("findall_true_cache_none", vec![]),
            ] {
                let cr = self.auto.CreateCacheRequest().unwrap();
                for p in props {
                    let _ = cr.AddProperty(p);
                }
                let _ = cr.SetTreeScope(TreeScope_Element);
                run(label, &mut || {
                    let _ = root.FindAllBuildCache(TreeScope_Descendants, &all, &cr);
                });
            }
            let walker = self.auto.ControlViewWalker().unwrap();
            run("walk_children_only", &mut || {
                let mut c = walker.GetFirstChildElementBuildCache(&root, &small).ok();
                while let Some(e) = c {
                    c = walker.GetNextSiblingElementBuildCache(&e, &small).ok();
                }
            });
            run("findall_children_scope_true_smallcache", &mut || {
                let _ = root.FindAllBuildCache(TreeScope_Children, &all, &small);
            });
        }
        res
    }

    // ------------------------------------------------------------ actions
    pub fn act(&mut self, req: &WorkerRequest) -> ActOutcome {
        let bg = matches!(
            req,
            WorkerRequest::Act {
                background: true,
                ..
            }
        );
        crate::bgmsg::set_background(bg);
        let _noact = if bg {
            if let WorkerRequest::Act { hwnd, .. } = req {
                Some(crate::bgmsg::NoActivateGuard::new(hwnd_of(*hwnd)))
            } else {
                None
            }
        } else {
            None
        };
        let o = self.act_inner(req);
        crate::bgmsg::set_background(false);
        o
    }

    fn act_inner(&mut self, req: &WorkerRequest) -> ActOutcome {
        let WorkerRequest::Act {
            hwnd,
            op,
            selector,
            value,
            item,
            state,
            keys,
            to,
            nth,
            format,
            require_unique: _,
            require_enabled,
            allow_physical,
            allowed_pid,
            background: _,
        } = req
        else {
            return err_out("not an act request");
        };
        let mut out = ActOutcome::default();
        let h = hwnd_of(*hwnd);
        if !window_exists(h) {
            out.resolve = Some(ResolveState::Stale);
            out.error = Some("window_gone".into());
            return out;
        }
        if window_pid(h) != *allowed_pid {
            out.blocked = Some("pid_mismatch".into());
            return out;
        }
        if !unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h).as_bool() } {
            let m = modal_of(h).map(|w| w.title).unwrap_or_default();
            out.blocked = Some(format!("window_disabled_modal:{m}"));
            return out;
        }
        // type / shortcut without a target act on the focused control
        if selector.is_empty() && matches!(op, Op::Type | Op::Shortcut) {
            return self.physical_no_target(
                &mut out,
                h,
                *allowed_pid,
                *op,
                value,
                keys,
                *allow_physical,
            );
        }
        let t0 = Instant::now();
        let mut sel = selector.clone();
        let node_ref = sel.node_ref.take();
        let found = match self.find_all(*hwnd, &sel, node_ref.is_some(), true) {
            Ok(f) => f,
            Err(e) => {
                out.error = Some(e);
                return out;
            }
        };
        let mut cands: Vec<(IUIAutomationElement, NodeInfo)> = found;
        if let Some(r) = &node_ref {
            cands.retain(|(_, n)| n.runtime_id == r.runtime_id);
            if cands.is_empty() {
                out.resolve = Some(ResolveState::Stale);
                out.error = Some("ref_not_in_current_tree".into());
                out.resolve_us = t0.elapsed().as_micros() as u64;
                return out;
            }
        }
        out.candidates = cands.len();
        out.resolve_us = t0.elapsed().as_micros() as u64;
        match cands.len() {
            0 => {
                out.resolve = Some(ResolveState::None);
                return out;
            }
            1 => out.resolve = Some(ResolveState::Unique),
            _ => {
                out.resolve = Some(ResolveState::Ambiguous);
                return out;
            }
        }
        let (el, node) = cands.pop().unwrap();
        out.node = Some(node.clone());
        if *require_enabled && !node.enabled {
            out.error = Some("target_disabled".into());
            return out;
        }
        if *op == Op::Stroke {
            return self.stroke(out, el, node, value, h, *allowed_pid, *allow_physical, t0);
        }
        if *op == Op::SelectText {
            return self.select_text(out, &el, value, *nth, *allowed_pid);
        }
        if *op == Op::SetFormat {
            return self.set_format(out, &el, format, *allowed_pid);
        }
        if *op == Op::Drag {
            return self.drag(
                out,
                el,
                node,
                to,
                *hwnd,
                h,
                *allowed_pid,
                *allow_physical,
                t0,
            );
        }
        let t1 = Instant::now();
        let r = self.perform(
            &el,
            &node,
            *op,
            value,
            item,
            *state,
            keys,
            *allow_physical,
            h,
            *allowed_pid,
            &mut out,
        );
        out.act_us = t1.elapsed().as_micros() as u64;
        self.last_act.set(Some(Instant::now()));
        if let Err(e) = r {
            if let Some(b) = e.strip_prefix("blocked:") {
                out.blocked = Some(b.to_string());
            } else {
                out.error = Some(e);
            }
        }
        out
    }

    /// Physical freehand stroke on a canvas; client coordinates of the target's own window; proven by an independent PrintWindow diff.
    #[allow(clippy::too_many_arguments)]
    fn stroke(
        &mut self,
        mut out: ActOutcome,
        el: IUIAutomationElement,
        node: NodeInfo,
        value: &Option<String>,
        h: HWND,
        pid: u32,
        allow_physical: bool,
        t0: Instant,
    ) -> ActOutcome {
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        if crate::bgmsg::is_background() {
            out.blocked = Some("needs_foreground".into());
            return out;
        }
        if !allow_physical {
            out.blocked = Some("no_input_lease".into());
            return out;
        }
        if input::human_active(self.last_own_input_tick) {
            out.blocked = Some("human_activity".into());
            return out;
        }
        // DPI-aware conversion: this thread works in physical pixels for the whole stroke (client origin, capture, SendInput normalisation)
        let _dpi = DpiGuard::per_monitor();
        let Some(pts) = cua_protocol::parse_stroke_points(value.as_deref()) else {
            out.error = Some("stroke_bad_points".into());
            return out;
        };
        let ch = Self::native_hwnd(&el).unwrap_or(h);
        let mut org = windows::Win32::Foundation::POINT { x: 0, y: 0 };
        if !unsafe { ClientToScreen(ch, &mut org) }.as_bool() {
            out.error = Some("stroke_client_origin".into());
            return out;
        }
        let Some((w, hh, _before0)) = input::capture_client(ch) else {
            out.error = Some("stroke_capture_unavailable".into());
            return out;
        };
        let _ = &node;
        if pts
            .iter()
            .any(|p| p.0 < 0 || p.1 < 0 || p.0 >= w || p.1 >= hh)
        {
            out.error = Some("stroke_point_outside_client".into());
            return out;
        }
        let screen: Vec<(i32, i32)> = pts.iter().map(|p| (p.0 + org.x, p.1 + org.y)).collect();
        // pre-position the cursor (no button) and let the app settle: some apps finish rendering the previous stroke's last dab on the first
        // cursor move; the independent before-capture must be taken after that so the diff only contains this stroke.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(screen[0].0, screen[0].1);
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        let Some((_, _, before)) = input::capture_client(ch) else {
            out.error = Some("stroke_capture_unavailable".into());
            return out;
        };
        out.resolve_us = t0.elapsed().as_micros() as u64;
        let t1 = Instant::now();
        let r = input::stroke_points(h, pid, ch, &screen);
        self.finish_input(&mut out, r);
        out.act_us = t1.elapsed().as_micros() as u64;
        self.last_act.set(Some(Instant::now()));
        if !out.executed {
            return out;
        }
        out.executed = false; // only proven once the pixels say so
        std::thread::sleep(std::time::Duration::from_millis(150));
        let Some((w2, h2, after)) = input::capture_client(ch) else {
            out.error = Some("stroke_capture_unavailable_after".into());
            return out;
        };
        if (w, hh) != (w2, h2) {
            out.error = Some("stroke_client_resized".into());
            return out;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for p in &pts {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
            x1 = x1.max(p.0);
            y1 = y1.max(p.1);
        }
        let pad = 12;
        let (bx0, by0, bx1, by1) = (
            (x0 - pad).max(0),
            (y0 - pad).max(0),
            (x1 + pad).min(w - 1),
            (y1 + pad).min(hh - 1),
        );
        let (mut inside, mut outside) = (0u32, 0u32);
        let mut first_out: Option<(i32, i32)> = None;
        let (mut cx0, mut cy0, mut cx1, mut cy1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for y in 0..hh {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                if before[i..i + 3] != after[i..i + 3] {
                    if x >= bx0 && x <= bx1 && y >= by0 && y <= by1 {
                        inside += 1;
                        cx0 = cx0.min(x);
                        cy0 = cy0.min(y);
                        cx1 = cx1.max(x);
                        cy1 = cy1.max(y);
                    } else {
                        outside += 1;
                        first_out.get_or_insert((x, y));
                    }
                }
            }
        }
        out.pattern = format!(
            "SendInput:stroke pixel_diff inside={inside} outside={outside} changed_bbox=[{cx0},{cy0},{cx1},{cy1}] expected_bbox=[{bx0},{by0},{bx1},{by1}] pts={}",
            pts.len()
        );
        if inside >= 8 && outside == 0 {
            out.executed = true;
        } else {
            out.error = Some(format!("stroke_pixel_check_failed inside={inside} outside={outside} first_outside={first_out:?} bbox=[{bx0},{by0},{bx1},{by1}]"));
        }
        out
    }

    /// Drag source (already resolved unique + enabled) onto the unique destination `to`.
    /// Identity and hit-test are checked at both ends before and inside the input call.
    #[allow(clippy::too_many_arguments)]
    fn drag(
        &mut self,
        mut out: ActOutcome,
        _el: IUIAutomationElement,
        node: NodeInfo,
        to: &Option<cua_protocol::Selector>,
        hwnd: u64,
        h: HWND,
        pid: u32,
        allow_physical: bool,
        t0: Instant,
    ) -> ActOutcome {
        if crate::bgmsg::is_background() {
            out.blocked = Some("needs_foreground".into());
            return out;
        }
        if !allow_physical {
            out.blocked = Some("no_input_lease".into());
            return out;
        }
        if input::human_active(self.last_own_input_tick) {
            out.blocked = Some("human_activity".into());
            return out;
        }
        let Some(to) = to else {
            out.error = Some("drag_no_destination".into());
            return out;
        };
        let mut dsel = to.clone();
        dsel.node_ref = None;
        let dest = match self.find_all(hwnd, &dsel, false, true) {
            Ok(f) => f,
            Err(e) => {
                out.error = Some(e);
                return out;
            }
        };
        if dest.len() != 1 {
            out.error = Some(if dest.is_empty() {
                "drag_destination_not_found".into()
            } else {
                "drag_destination_ambiguous".into()
            });
            return out;
        }
        let dn = &dest[0].1;
        if dn.offscreen || node.offscreen {
            out.error = Some("drag_endpoint_offscreen".into());
            return out;
        }
        let c = |r: [i32; 4]| ((r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
        let (sx, sy) = c(node.rect);
        let (dx, dy) = c(dn.rect);
        out.resolve_us = t0.elapsed().as_micros() as u64;
        let t1 = Instant::now();
        let r = input::drag_points(h, pid, sx, sy, dx, dy);
        self.finish_input(&mut out, r);
        if out.executed {
            out.pattern = "SendInput:drag".into();
        }
        out.act_us = t1.elapsed().as_micros() as u64;
        self.last_act.set(Some(Instant::now()));
        out
    }

    /// The only SetFocus call site; refused in background delivery.
    /// select_text: exact text (nth occurrence) inside a text control, TextPattern first, rich-edit messages as fallback.
    fn select_text(
        &mut self,
        mut out: ActOutcome,
        el: &IUIAutomationElement,
        value: &Option<String>,
        nth: Option<u32>,
        pid: u32,
    ) -> ActOutcome {
        let t1 = Instant::now();
        let tg = crate::text::Target {
            el,
            own: Self::native_hwnd(el),
            pid,
        };
        match crate::text::select_text(&tg, value.as_deref().unwrap_or(""), nth.unwrap_or(1)) {
            Ok(route) => {
                out.executed = true;
                out.pattern = route.into();
            }
            Err(e) => out.error = Some(e),
        }
        out.act_us = t1.elapsed().as_micros() as u64;
        self.last_act.set(Some(Instant::now()));
        out
    }

    /// set_format: write character attributes to the current selection (rich-edit message route only).
    fn set_format(
        &mut self,
        mut out: ActOutcome,
        el: &IUIAutomationElement,
        format: &Option<FormatSet>,
        pid: u32,
    ) -> ActOutcome {
        let t1 = Instant::now();
        let tg = crate::text::Target {
            el,
            own: Self::native_hwnd(el),
            pid,
        };
        match format {
            None => out.error = Some("set_format_without_format".into()),
            Some(f) => match crate::text::set_format(&tg, f) {
                Ok(route) => {
                    out.executed = true;
                    out.pattern = route.into();
                }
                Err(e) if e == "no_format_route" && crate::bgmsg::is_background() => {
                    out.blocked = Some("needs_foreground".into());
                }
                Err(e) => out.error = Some(e),
            },
        }
        out.act_us = t1.elapsed().as_micros() as u64;
        self.last_act.set(Some(Instant::now()));
        out
    }

    /// Fresh selection / format read of a uniquely resolved text control.
    pub fn text_read(
        &self,
        hwnd: u64,
        sel: &Selector,
        text: Option<&str>,
        nth: Option<u32>,
    ) -> Result<TextState, String> {
        let mut s = sel.clone();
        s.node_ref = None;
        let mut found = self.find_all(hwnd, &s, false, false)?;
        if found.len() != 1 {
            return Err(format!("target matched {} nodes on re-read", found.len()));
        }
        let (el, _) = found.pop().unwrap();
        let tg = crate::text::Target {
            el: &el,
            own: Self::native_hwnd(&el),
            pid: window_pid(hwnd_of(hwnd)),
        };
        Ok(crate::text::read_state(&tg, text, nth.unwrap_or(1)))
    }

    fn set_focus(el: &IUIAutomationElement) -> Result<(), String> {
        if crate::bgmsg::is_background() {
            return Err("blocked:needs_foreground".into());
        }
        unsafe { el.SetFocus().map_err(|e| format!("focus: {e}")) }
    }

    fn native_hwnd(el: &IUIAutomationElement) -> Option<HWND> {
        unsafe {
            el.CurrentNativeWindowHandle()
                .ok()
                .filter(|h| !h.0.is_null())
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn physical_no_target(
        &mut self,
        out: &mut ActOutcome,
        h: HWND,
        pid: u32,
        op: Op,
        value: &Option<String>,
        keys: &Option<String>,
        allow: bool,
    ) -> ActOutcome {
        if crate::bgmsg::is_background() {
            out.blocked = Some("needs_foreground".into());
            return out.clone();
        }
        if !allow {
            out.blocked = Some("no_input_lease".into());
            return out.clone();
        }
        if input::human_active(self.last_own_input_tick) {
            out.blocked = Some("human_activity".into());
            return out.clone();
        }
        let r = match op {
            Op::Type => input::type_text(h, pid, value.as_deref().unwrap_or("")),
            _ => input::shortcut(h, pid, keys.as_deref().unwrap_or("")),
        };
        self.finish_input(out, r);
        out.clone()
    }

    /// Background routes for Click / Type / Shortcut: patterns first, then messages to the control's own HWND.
    #[allow(clippy::too_many_arguments)]
    fn bg_route(
        &mut self,
        el: &IUIAutomationElement,
        node: &NodeInfo,
        op: Op,
        value: &Option<String>,
        keys: &Option<String>,
        h: HWND,
        pid: u32,
        out: &mut ActOutcome,
    ) -> Result<(), String> {
        use crate::bgmsg;
        let has = |p: &str| node.patterns.iter().any(|x| x == p);
        let own = Self::native_hwnd(el);
        match op {
            Op::Click => {
                if node.offscreen {
                    return Err("target_offscreen".into());
                }
                if let Some(t) = own.filter(|t| bgmsg::is_button_class(*t)) {
                    bgmsg::post_bm_click(h, pid, t)?;
                    out.executed = true;
                    out.pattern = "bg:BM_CLICK".into();
                    return Ok(());
                }
                if has("Invoke") && node.role != "ListItem" {
                    unsafe {
                        let p: IUIAutomationInvokePattern = el
                            .GetCurrentPatternAs(UIA_InvokePatternId)
                            .map_err(|e| e.to_string())?;
                        p.Invoke().map_err(|e| format!("invoke: {e}"))?;
                    }
                    out.executed = true;
                    out.pattern = "bg:Invoke".into();
                    return Ok(());
                }
                let (cx, cy) = (
                    (node.rect[0] + node.rect[2]) / 2,
                    (node.rect[1] + node.rect[3]) / 2,
                );
                let cls = bgmsg::post_click(h, pid, cx, cy, own)?;
                out.executed = true;
                out.pattern = format!("bg:PostClick({cls})");
                Ok(())
            }
            Op::Type => {
                let text = value.as_deref().unwrap_or("");
                if let Some(t) = own {
                    bgmsg::post_text(h, pid, t, text)?;
                    out.executed = true;
                    out.pattern = "bg:WM_CHAR".into();
                    return Ok(());
                }
                Err("blocked:needs_foreground".into())
            }
            _ => {
                let Some(t) = own else {
                    return Err("blocked:needs_foreground".into());
                };
                bgmsg::post_key(h, pid, t, keys.as_deref().unwrap_or(""))?;
                out.executed = true;
                out.pattern = "bg:WM_KEYDOWN".into();
                Ok(())
            }
        }
    }

    fn finish_input(&mut self, out: &mut ActOutcome, r: Result<(), input::Blocked>) {
        match r {
            Ok(()) => {
                self.last_own_input_tick =
                    unsafe { windows::Win32::System::SystemInformation::GetTickCount() };
                out.executed = true;
                out.pattern = "SendInput".into();
            }
            Err(input::Blocked(m)) => out.blocked = Some(m),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn perform(
        &mut self,
        el: &IUIAutomationElement,
        node: &NodeInfo,
        op: Op,
        value: &Option<String>,
        item: &Option<String>,
        state: Option<bool>,
        keys: &Option<String>,
        allow_physical: bool,
        h: HWND,
        pid: u32,
        out: &mut ActOutcome,
    ) -> Result<(), String> {
        let has = |p: &str| node.patterns.iter().any(|x| x == p);
        unsafe {
            match op {
                Op::Resolve | Op::Observe | Op::Assert | Op::WaitFor => Ok(()),
                Op::Invoke => {
                    // Ribbon tab / ribbon gallery item: "invoke" and "select" are the same user action. Same verified route
                    // as `select` (SelectionItem.Select / the gallery's own Invoke), same default postcondition (selected).
                    if node.role == "TabItem" && !has("Invoke") && has("SelectionItem") {
                        out.self_select = true;
                        return self.select_item(el, allow_physical, h, pid, out);
                    }
                    if node.role == "ListItem"
                        && has("Invoke")
                        && has("SelectionItem")
                        && Self::is_msaa_proxy(el)
                        && self.owning_list_hwnd(el).is_none()
                    {
                        out.self_select = true;
                        return self.select_item(el, allow_physical, h, pid, out);
                    }
                    if node.role == "ListItem" {
                        return Err("use_select_for_listitem".into());
                    }
                    if crate::bgmsg::is_background() {
                        if let Some(t) =
                            Self::native_hwnd(el).filter(|t| crate::bgmsg::is_button_class(*t))
                        {
                            crate::bgmsg::post_bm_click(h, pid, t)?;
                            out.executed = true;
                            out.pattern = "bg:BM_CLICK".into();
                            return Ok(());
                        }
                    }
                    if !has("Invoke") {
                        return Err(no_pattern_msg("no_invoke_pattern", node));
                    }
                    let p: IUIAutomationInvokePattern = el
                        .GetCurrentPatternAs(UIA_InvokePatternId)
                        .map_err(|e| e.to_string())?;
                    p.Invoke().map_err(|e| format!("invoke: {e}"))?;
                    out.executed = true;
                    out.pattern = "Invoke".into();
                    Ok(())
                }
                Op::SetValue => {
                    let v = value.clone().unwrap_or_default();
                    if has("RangeValue") && !has("Value") {
                        let want: f64 = v
                            .trim()
                            .parse()
                            .map_err(|_| "range_value_not_number".to_string())?;
                        let p: IUIAutomationRangeValuePattern = el
                            .GetCurrentPatternAs(UIA_RangeValuePatternId)
                            .map_err(|e| e.to_string())?;
                        out.pattern = "RangeValue".into();
                        if node.range == Some(want) {
                            out.noop = true;
                            return Ok(());
                        }
                        if crate::bgmsg::is_background() {
                            if let Some(t) = Self::native_hwnd(el)
                                .filter(|t| crate::bgmsg::is_trackbar_class(*t))
                            {
                                crate::bgmsg::set_trackbar_key(h, pid, t, want.round() as i32)?;
                                out.executed = true;
                                out.pattern = "bg:TrackbarKey".into();
                                return Ok(());
                            }
                        }
                        p.SetValue(want).map_err(|e| format!("range_set: {e}"))?;
                        out.executed = true;
                        return Ok(());
                    }
                    if !has("Value") {
                        return Err(no_pattern_msg("no_value_pattern", node));
                    }
                    let p: IUIAutomationValuePattern = el
                        .GetCurrentPatternAs(UIA_ValuePatternId)
                        .map_err(|e| e.to_string())?;
                    out.pattern = "Value".into();
                    if p.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(false) {
                        return Err("value_read_only".into());
                    }
                    if node.value.as_deref() == Some(v.as_str()) {
                        out.noop = true;
                        return Ok(());
                    }
                    if crate::bgmsg::is_background() {
                        if let Some(t) =
                            Self::native_hwnd(el).filter(|t| crate::bgmsg::is_trackbar_class(*t))
                        {
                            let pos: f64 = v
                                .trim()
                                .parse()
                                .map_err(|_| "range_value_not_number".to_string())?;
                            crate::bgmsg::set_trackbar_key(h, pid, t, pos.round() as i32)?;
                            out.executed = true;
                            out.pattern = "bg:TrackbarKey".into();
                            return Ok(());
                        }
                        if let Some(t) =
                            Self::native_hwnd(el).filter(|t| crate::bgmsg::is_edit_class(*t))
                        {
                            crate::bgmsg::set_text(h, pid, t, &v)?;
                            out.executed = true;
                            out.pattern = "bg:WM_SETTEXT".into();
                            return Ok(());
                        }
                    }
                    // Value.SetValue on an MSAA-proxied ComboBox writes the displayed text / native selection but never
                    // raises SelectedIndexChanged (proven by the fixture oracle: M4 task 7 false success). Selecting
                    // an item must go through `select`; free text is only legitimate for an editable, non-proxied combo.
                    if node.role == "ComboBox" && Self::is_msaa_proxy(el) {
                        return Err("use_select_for_combobox".into());
                    }
                    p.SetValue(&BSTR::from(v.as_str()))
                        .map_err(|e| format!("set_value: {e}"))?;
                    out.executed = true;
                    Ok(())
                }
                Op::EnsureToggle => {
                    if !has("Toggle") {
                        return Err(no_pattern_msg("no_toggle_pattern", node));
                    }
                    out.pattern = "Toggle".into();
                    let want = state.unwrap_or(true);
                    let p: IUIAutomationTogglePattern = el
                        .GetCurrentPatternAs(UIA_TogglePatternId)
                        .map_err(|e| e.to_string())?;
                    // re-read the live state: never toggle based on a possibly old cache
                    let cur = p.CurrentToggleState().map_err(|e| e.to_string())? == ToggleState_On;
                    if cur == want {
                        out.noop = true;
                        return Ok(());
                    }
                    if crate::bgmsg::is_background() {
                        if let Some(t) =
                            Self::native_hwnd(el).filter(|t| crate::bgmsg::is_button_class(*t))
                        {
                            crate::bgmsg::post_bm_click(h, pid, t)?;
                            out.executed = true;
                            out.pattern = "bg:BM_CLICK(toggle)".into();
                            return Ok(());
                        }
                    }
                    p.Toggle().map_err(|e| format!("toggle: {e}"))?;
                    out.executed = true;
                    Ok(())
                }
                Op::Select => self.select(el, node, item, allow_physical, h, pid, out),
                Op::Expand | Op::Collapse => {
                    if !has("ExpandCollapse") {
                        return Err(no_pattern_msg("no_expand_pattern", node));
                    }
                    out.pattern = "ExpandCollapse".into();
                    let p: IUIAutomationExpandCollapsePattern = el
                        .GetCurrentPatternAs(UIA_ExpandCollapsePatternId)
                        .map_err(|e| e.to_string())?;
                    let cur = p.CurrentExpandCollapseState().map_err(|e| e.to_string())?
                        == ExpandCollapseState_Expanded;
                    let want = op == Op::Expand;
                    if cur == want {
                        out.noop = true;
                        return Ok(());
                    }
                    if want { p.Expand() } else { p.Collapse() }.map_err(|e| e.to_string())?;
                    out.executed = true;
                    Ok(())
                }
                Op::Focus => {
                    Self::set_focus(el)?;
                    out.executed = true;
                    out.pattern = "SetFocus".into();
                    Ok(())
                }
                Op::Scroll => {
                    let p: IUIAutomationScrollItemPattern = el
                        .GetCurrentPatternAs(UIA_ScrollItemPatternId)
                        .map_err(|_| "no_scrollitem_pattern".to_string())?;
                    p.ScrollIntoView().map_err(|e| e.to_string())?;
                    out.executed = true;
                    out.pattern = "ScrollItem".into();
                    Ok(())
                }
                Op::Type | Op::Shortcut | Op::Click if crate::bgmsg::is_background() => {
                    self.bg_route(el, node, op, value, keys, h, pid, out)
                }
                Op::Type | Op::Shortcut => {
                    if !allow_physical {
                        return Err("blocked:no_input_lease".into());
                    }
                    if input::human_active(self.last_own_input_tick) {
                        return Err("blocked:human_activity".into());
                    }
                    // Never change the user's foreground: the target window must already be foreground.
                    if let Err(e) = input::check_foreground(h, pid) {
                        return Err(format!("blocked:{}", e.0));
                    }
                    Self::set_focus(el)?;
                    if !Self::wait_focus(el) {
                        return Err("blocked:focus_not_acquired".into());
                    }
                    let r = if op == Op::Type {
                        input::type_text(h, pid, value.as_deref().unwrap_or(""))
                    } else {
                        input::shortcut(h, pid, keys.as_deref().unwrap_or(""))
                    };
                    self.finish_input(out, r);
                    Ok(())
                }
                Op::Click => {
                    if !allow_physical {
                        return Err("blocked:no_input_lease".into());
                    }
                    if input::human_active(self.last_own_input_tick) {
                        return Err("blocked:human_activity".into());
                    }
                    if node.offscreen {
                        return Err("target_offscreen".into());
                    }
                    let (cx, cy) = (
                        (node.rect[0] + node.rect[2]) / 2,
                        (node.rect[1] + node.rect[3]) / 2,
                    );
                    let r = input::click_point(h, pid, cx, cy);
                    self.finish_input(out, r);
                    Ok(())
                }
                Op::Drag
                | Op::Stroke
                | Op::SelectText
                | Op::SetFormat
                | Op::Branch
                | Op::Foreach => Err("handled_elsewhere".into()),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn select(
        &mut self,
        el: &IUIAutomationElement,
        node: &NodeInfo,
        item: &Option<String>,
        allow_physical: bool,
        h: HWND,
        pid: u32,
        out: &mut ActOutcome,
    ) -> Result<(), String> {
        unsafe {
            // Select on a tab / list item with item == the element's own name means "select this element" (the skill text
            // told callers to always pass `item`): the same route and the same `selected` postcondition as without item.
            if let Some(n) = item {
                if matches!(node.role.as_str(), "TabItem" | "ListItem")
                    && norm(n) == norm(&node.name)
                {
                    out.self_select = true;
                    return self.select_item(el, allow_physical, h, pid, out);
                }
            }
            // ComboBox (or any container) + item name: expand, find the unique item, select, collapse.
            if let Some(item_name) = item {
                // Stock (MSAA-proxied) drop-down in background delivery: every continuation below (F4+click,
                // proxied item click) is physical input, which background refuses (needs_foreground). Refuse before
                // expanding: same outcome, no 400 ms item poll and no popup toggled in the user's app.
                if crate::bgmsg::is_background() && Self::is_msaa_proxy(el) {
                    // Stock ListBox / DROPDOWNLIST ComboBox: select through the control's own keyboard handling
                    // (silent pre-position + one posted arrow to its hwnd). Anything else stays blocked.
                    let own = Self::native_hwnd(el).filter(|t| {
                        crate::bgmsg::is_combo_class(*t) || crate::bgmsg::is_listbox_class(*t)
                    });
                    let Some(t) = own else {
                        return Err("blocked:needs_foreground".into());
                    };
                    crate::bgmsg::pick_item(h, pid, t, item_name)?;
                    out.executed = true;
                    out.pattern = "bg:PostKey(select)".into();
                    return Ok(());
                }
                let mut collapse_after = false;
                if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                    UIA_ExpandCollapsePatternId,
                ) {
                    if p.CurrentExpandCollapseState()
                        .map(|s| s != ExpandCollapseState_Expanded)
                        .unwrap_or(false)
                    {
                        p.Expand().map_err(|e| format!("expand: {e}"))?;
                        collapse_after = true;
                    }
                }
                let cond = self
                    .auto
                    .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(50007i32))
                    .map_err(|e| e.to_string())?;
                let mut hit: Vec<IUIAutomationElement> = Vec::new();
                for _ in 0..40 {
                    hit.clear();
                    if let Ok(arr) = el.FindAllBuildCache(TreeScope_Descendants, &cond, &self.cache)
                    {
                        for i in 0..arr.Length().unwrap_or(0) {
                            if let Ok(e) = arr.GetElement(i) {
                                if norm(&self.info(&e, false).name) == norm(item_name) {
                                    hit.push(e);
                                }
                            }
                        }
                    }
                    if !hit.is_empty() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                let res = match hit.len() {
                    0 if Self::is_msaa_proxy(el) => {
                        // Proxied Win32/WinForms drop-down without an item tree: select the way a user does,
                        // open the drop-down with F4, then click the item (the app receives its own notifications).
                        self.physical_gate(allow_physical, h, pid)?;
                        Self::set_focus(el)?;
                        if !Self::wait_focus(el) {
                            return Err("blocked:focus_not_acquired".into());
                        }
                        match self.combo_keyboard_pick(el, item_name, h, pid, out) {
                            Some(r) => r,
                            None => self.proxied_combo_pick(item_name, h, pid, out),
                        }
                    }
                    0 => Err("item_not_found".to_string()),
                    1 => self.select_item(&hit[0], allow_physical, h, pid, out),
                    _ => Err("item_ambiguous".to_string()),
                };
                if collapse_after {
                    if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    ) {
                        let _ = p.Collapse();
                    }
                }
                return res;
            }
            let _ = node;
            self.select_item(el, allow_physical, h, pid, out)
        }
    }

    /// Keyboard-first selection on a focused, read-only (DropDownList) proxied combo: type-ahead of the full
    /// item text selects it and raises SelectedIndexChanged without expanding (no popup, ~10x faster than
    /// expand+click). Accepted only when a fresh read shows exactly the wanted item selected; otherwise None
    /// (caller falls back to F4 + click). An editable combo is never typed into (that edits its text).
    fn combo_keyboard_pick(
        &mut self,
        el: &IUIAutomationElement,
        item_name: &str,
        h: HWND,
        pid: u32,
        out: &mut ActOutcome,
    ) -> Option<Result<(), String>> {
        unsafe {
            let vp: IUIAutomationValuePattern = el.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
            if !vp.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(false) {
                return None;
            }
            let cur = vp.CurrentValue().map(|v| v.to_string()).unwrap_or_default();
            if norm(&cur) == norm(item_name) {
                out.noop = true;
                out.pattern = "Value(already selected)".into();
                return Some(Ok(()));
            }
            // a pending type-ahead buffer (WinForms ~1 s) would append to our text
            let idle = std::time::Duration::from_millis(1100);
            if let Some(t) = self.last_typeahead.get() {
                if let Some(rest) = idle.checked_sub(t.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
            self.last_typeahead.set(Some(Instant::now()));
            let r = input::type_text(h, pid, item_name);
            if r.is_err() {
                self.finish_input(out, r);
                return Some(Ok(()));
            }
            self.last_own_input_tick = windows::Win32::System::SystemInformation::GetTickCount();
            for _ in 0..40 {
                let now = vp.CurrentValue().map(|v| v.to_string()).unwrap_or_default();
                if norm(&now) == norm(item_name) {
                    out.executed = true;
                    out.pattern = "TypeAhead(DropDownList)".into();
                    return Some(Ok(()));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            None
        }
    }

    /// Proxied drop-down: F4 opens the list (a ComboLBox popup of the same process), then click the item.
    fn proxied_combo_pick(
        &mut self,
        item_name: &str,
        h: HWND,
        pid: u32,
        out: &mut ActOutcome,
    ) -> Result<(), String> {
        unsafe {
            let r = input::shortcut(h, pid, "f4");
            self.finish_input(out, r);
            if out.blocked.is_some() {
                return Ok(());
            }
            let litem = self
                .auto
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(50007i32))
                .map_err(|e| e.to_string())?;
            let mut hit: Vec<NodeInfo> = Vec::new();
            for _ in 0..50 {
                hit.clear();
                if let Some(ph) = popup_of(pid, "ComboLBox") {
                    if let Ok(pop) = self.auto.ElementFromHandle(ph) {
                        if let Ok(arr) =
                            pop.FindAllBuildCache(TreeScope_Descendants, &litem, &self.cache)
                        {
                            for i in 0..arr.Length().unwrap_or(0) {
                                if let Ok(e) = arr.GetElement(i) {
                                    let n = self.info(&e, false);
                                    if norm(&n.name) == norm(item_name) {
                                        hit.push(n);
                                    }
                                }
                            }
                        }
                    }
                }
                if !hit.is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let close = |s: &Self| {
                let _ = s;
                let _ = input::shortcut(h, pid, "esc");
            };
            match hit.len() {
                1 => {
                    let n = &hit[0];
                    let (cx, cy) = ((n.rect[0] + n.rect[2]) / 2, (n.rect[1] + n.rect[3]) / 2);
                    let res = input::click_point(h, pid, cx, cy);
                    out.pattern = "F4+Click(MSAA proxy combo)".into();
                    if res.is_err() {
                        close(self);
                    }
                    self.finish_input(out, res);
                    Ok(())
                }
                0 => {
                    close(self);
                    Err("item_not_found".into())
                }
                _ => {
                    close(self);
                    Err("item_ambiguous".into())
                }
            }
        }
    }

    /// Focus lands asynchronously after SetFocus: poll briefly instead of a single racy read.
    fn wait_focus(el: &IUIAutomationElement) -> bool {
        for _ in 0..30 {
            if unsafe { el.CurrentHasKeyboardFocus() }
                .map(|b| b.as_bool())
                .unwrap_or(false)
            {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    fn is_msaa_proxy(el: &IUIAutomationElement) -> bool {
        unsafe {
            el.CurrentProviderDescription()
                .map(|d| d.to_string().to_ascii_lowercase().contains("msaa proxy"))
                .unwrap_or(false)
        }
    }

    /// Refuse physical input unless leased, the human is idle and the target window is already foreground.
    fn physical_gate(&self, allow_physical: bool, h: HWND, pid: u32) -> Result<(), String> {
        if crate::bgmsg::is_background() {
            return Err("blocked:needs_foreground".into());
        }
        if !allow_physical {
            return Err("blocked:no_input_lease".into());
        }
        if input::human_active(self.last_own_input_tick) {
            return Err("blocked:human_activity".into());
        }
        input::check_foreground(h, pid).map_err(|e| format!("blocked:{}", e.0))
    }

    #[allow(clippy::too_many_arguments)]
    /// Native hwnd of the stock ListBox / ComboBox that contains a proxied item (walk up the control view).
    fn owning_list_hwnd(&self, el: &IUIAutomationElement) -> Option<HWND> {
        unsafe {
            let w = self.auto.ControlViewWalker().ok()?;
            let mut cur = w.GetParentElement(el).ok()?;
            for _ in 0..4 {
                if let Some(t) = Self::native_hwnd(&cur).filter(|t| {
                    crate::bgmsg::is_combo_class(*t) || crate::bgmsg::is_listbox_class(*t)
                }) {
                    return Some(t);
                }
                cur = w.GetParentElement(&cur).ok()?;
            }
            None
        }
    }

    /// EXPERIMENT (dev#11): selection of an MSAA/ribbon-proxied item that has no owning ListBox/ComboBox hwnd, by the
    /// app's own UIA provider: SelectionItem.Select (default; CUA_RIBBON_ROUTE=legacy_default|legacy_select|none for
    /// the other measured routes). Only ever reached for a TabItem-class target; the verify step is the oracle.
    fn ribbon_select(
        el: &IUIAutomationElement,
        p: &IUIAutomationSelectionItemPattern,
        out: &mut ActOutcome,
    ) -> Result<(), String> {
        let route = std::env::var("CUA_RIBBON_ROUTE").unwrap_or_else(|_| "select".into());
        unsafe {
            let ct = el.CurrentControlType().map(|c| c.0).unwrap_or(0);
            if ct == 50007 {
                // Ribbon gallery item (Paint shapes): the app's own UIA Invoke makes it the selected item; the
                // provider's SelectionItem.Select returns OK without changing anything (dev#12 probe 7/7 vs 0/7).
                let inv: IUIAutomationInvokePattern =
                    el.GetCurrentPatternAs(UIA_InvokePatternId)
                        .map_err(|_| "blocked:needs_foreground".to_string())?;
                let _ = p;
                inv.Invoke().map_err(|e| format!("invoke: {e}"))?;
                out.pattern = "bg:Invoke(gallery_select)".into();
                out.executed = true;
                return Ok(());
            }
            if ct != 50019 {
                return Err("blocked:needs_foreground".into()); // only ribbon tabs passed the n>=30 gate
            }
            match route.as_str() {
                "select" => {
                    p.Select().map_err(|e| format!("select: {e}"))?;
                    out.pattern = "bg:SelectionItem.Select".into();
                }
                "legacy_default" => {
                    let l: IUIAutomationLegacyIAccessiblePattern = el
                        .GetCurrentPatternAs(UIA_LegacyIAccessiblePatternId)
                        .map_err(|_| "no_legacy_pattern".to_string())?;
                    l.DoDefaultAction()
                        .map_err(|e| format!("legacy_default: {e}"))?;
                    out.pattern = "bg:Legacy.DoDefaultAction".into();
                }
                "legacy_select" => {
                    let l: IUIAutomationLegacyIAccessiblePattern = el
                        .GetCurrentPatternAs(UIA_LegacyIAccessiblePatternId)
                        .map_err(|_| "no_legacy_pattern".to_string())?;
                    l.Select(2).map_err(|e| format!("legacy_select: {e}"))?; // SELFLAG_TAKESELECTION
                    out.pattern = "bg:Legacy.Select".into();
                }
                _ => return Err("blocked:needs_foreground".into()),
            }
        }
        out.executed = true;
        Ok(())
    }

    fn select_item(
        &mut self,
        el: &IUIAutomationElement,
        allow_physical: bool,
        h: HWND,
        pid: u32,
        out: &mut ActOutcome,
    ) -> Result<(), String> {
        unsafe {
            let p: IUIAutomationSelectionItemPattern = el
                .GetCurrentPatternAs(UIA_SelectionItemPatternId)
                .map_err(|_| "no_selectionitem_pattern".to_string())?;
            out.pattern = "SelectionItem".into();
            if p.CurrentIsSelected().map(|b| b.as_bool()).unwrap_or(false) {
                out.noop = true;
                return Ok(());
            }
            if !Self::is_msaa_proxy(el)
                && el
                    .CurrentIsOffscreen()
                    .map(|b| b.as_bool())
                    .unwrap_or(false)
            {
                if let Ok(s) = el
                    .GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)
                {
                    s.ScrollIntoView()
                        .map_err(|e| format!("scroll_into_view: {e}"))?;
                    out.pattern = "ScrollItem+SelectionItem".into();
                }
            }
            if Self::is_msaa_proxy(el) {
                // SelectionItem.Select on an MSAA-proxied list changes the native selection but never notifies
                // the application (proven by the fixture oracle): click the item like a user does.
                // stock RadioButton: BM_CLICK to its own HWND (no focus change, no input)
                if let Some(t) = Self::native_hwnd(el).filter(|t| crate::bgmsg::is_button_class(*t))
                {
                    crate::bgmsg::post_bm_click(h, pid, t)?;
                    out.executed = true;
                    out.pattern = "bg:BM_CLICK(select)".into();
                    return Ok(());
                }
                if crate::bgmsg::is_background() {
                    // ListItem of a stock ListBox / DROPDOWNLIST: select through the owning control's own keyboard
                    // handling (see bgmsg::pick_item); no focus, no capture, no input injection.
                    let owner = self.owning_list_hwnd(el);
                    let Some(t) = owner else {
                        return Self::ribbon_select(el, &p, out);
                    };
                    let name = el
                        .CachedName()
                        .map(|b| b.to_string())
                        .unwrap_or_else(|_| self.info(el, false).name);
                    crate::bgmsg::pick_item(h, pid, t, &name)?;
                    out.executed = true;
                    out.pattern = "bg:PostKey(select)".into();
                    return Ok(());
                }
                self.physical_gate(allow_physical, h, pid)?;
                if el
                    .CurrentIsOffscreen()
                    .map(|b| b.as_bool())
                    .unwrap_or(false)
                {
                    if let Ok(s) = el.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(
                        UIA_ScrollItemPatternId,
                    ) {
                        s.ScrollIntoView()
                            .map_err(|e| format!("scroll_into_view: {e}"))?;
                        out.pattern = "ScrollItem+SelectionItem".into();
                    }
                }
                // No ScrollItem on the proxy: moving the caret to the item scrolls it fully into view
                // (a partially clipped row is not reported as offscreen).
                let _ = Self::set_focus(el);
                for _ in 0..50 {
                    if !el
                        .CurrentIsOffscreen()
                        .map(|b| b.as_bool())
                        .unwrap_or(false)
                    {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                // wait until the rectangle is stable (scrolling animates)
                let mut r = el.CurrentBoundingRectangle().map_err(|e| e.to_string())?;
                for _ in 0..30 {
                    std::thread::sleep(std::time::Duration::from_millis(15));
                    let r2 = el.CurrentBoundingRectangle().map_err(|e| e.to_string())?;
                    let same = r2.top == r.top && r2.left == r.left && r2.bottom == r.bottom;
                    r = r2;
                    if same {
                        break;
                    }
                }
                // wide rows: alternate the click column so consecutive clicks are never a double-click
                let w = r.right - r.left;
                self.click_flip = !self.click_flip;
                let dx = if w >= 100 {
                    if self.click_flip {
                        -w / 4
                    } else {
                        w / 4
                    }
                } else {
                    0
                };
                let (cx, cy) = ((r.left + r.right) / 2 + dx, (r.top + r.bottom) / 2);
                let res = input::click_point(h, pid, cx, cy);
                out.pattern = "ScrollItem+Click(MSAA proxy)".into();
                self.finish_input(out, res);
                return Ok(());
            }
            p.Select().map_err(|e| format!("select: {e}"))?;
            out.executed = true;
            Ok(())
        }
    }
}

fn err_out(m: &str) -> ActOutcome {
    ActOutcome {
        error: Some(m.into()),
        ..Default::default()
    }
}

pub fn sel_matches_info(sel: &Selector, n: &NodeInfo) -> bool {
    sel.automation_id
        .as_ref()
        .is_none_or(|a| *a == n.automation_id)
        && sel
            .role
            .as_ref()
            .is_none_or(|r| r.eq_ignore_ascii_case(&n.role))
        && sel.name.as_ref().is_none_or(|x| crate::name_eq(x, &n.name))
}

/// Dispatch one wire request (used by the worker binary and by in-process tests).
pub fn handle(eng: &mut Engine, req: WorkerRequest) -> WorkerReply {
    match req {
        WorkerRequest::Ping => WorkerReply::Pong,
        WorkerRequest::Windows => WorkerReply::Windows {
            windows: enum_windows(),
        },
        WorkerRequest::Query { hwnd, selector } => match eng.query(hwnd, &selector) {
            Ok((nodes, us)) => WorkerReply::Nodes {
                nodes,
                generation: String::new(),
                truncated: false,
                us,
            },
            Err(message) => WorkerReply::Error { message },
        },
        WorkerRequest::Exists {
            hwnd,
            selector,
            fast,
        } => match eng.exists(hwnd, &selector, fast) {
            Ok((nodes, us)) => WorkerReply::Nodes {
                nodes,
                generation: String::new(),
                truncated: false,
                us,
            },
            Err(message) => WorkerReply::Error { message },
        },
        WorkerRequest::Focused { hwnd } => WorkerReply::Nodes {
            nodes: eng.focused(hwnd).into_iter().collect(),
            generation: String::new(),
            truncated: false,
            us: 0,
        },
        WorkerRequest::TextRead {
            hwnd,
            selector,
            text,
            nth,
        } => match eng.text_read(hwnd, &selector, text.as_deref(), nth) {
            Ok(st) => WorkerReply::Text(st),
            Err(message) => WorkerReply::Error { message },
        },
        WorkerRequest::Observe { hwnd, max_nodes } => match eng.observe(hwnd, max_nodes) {
            Ok((nodes, generation, truncated, us)) => WorkerReply::Nodes {
                nodes,
                generation,
                truncated,
                us,
            },
            Err(message) => WorkerReply::Error { message },
        },
        r @ WorkerRequest::Act { .. } => {
            let mut o = eng.act(&r);
            if o.generation.is_empty() {
                o.generation = String::new();
            }
            WorkerReply::Act(o)
        }
        WorkerRequest::DebugHang { ms } => {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            WorkerReply::Pong
        }
    }
}

#[allow(dead_code)]
fn _assert_interface<T: Interface>() {}

/// Thread-scoped per-monitor DPI awareness (restored on drop); the daemon/worker process itself stays DPI-unaware.
struct DpiGuard(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);
impl DpiGuard {
    fn per_monitor() -> Self {
        use windows::Win32::UI::HiDpi::*;
        DpiGuard(unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        })
    }
}
impl Drop for DpiGuard {
    fn drop(&mut self) {
        unsafe { windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_role_lists_the_valid_ones() {
        assert!(role_id("Heading").is_none());
        let m = unknown_role_msg("Heading");
        assert!(m.starts_with("unknown role Heading"), "{m}");
        for r in ["Button", "Edit", "ComboBox", "Hyperlink", "Text", "Document"] {
            assert!(m.contains(r), "{r} missing in {m}");
        }
    }

    #[test]
    fn no_pattern_names_what_the_element_has() {
        let mut n = NodeInfo {
            runtime_id: String::new(),
            automation_id: String::new(),
            name: String::new(),
            role: "Text".into(),
            class_name: String::new(),
            enabled: true,
            offscreen: false,
            rect: [0; 4],
            pid: 0,
            value: None,
            toggle_on: None,
            selected: None,
            range: None,
            expanded: None,
            patterns: vec![],
            parent_automation_id: None,
        };
        assert!(no_pattern_msg("no_invoke_pattern", &n).starts_with("no_invoke_pattern (Text has patterns: none"));
        n.patterns = vec!["Value".into(), "Toggle".into()];
        let m = no_pattern_msg("no_invoke_pattern", &n);
        assert!(m.starts_with("no_invoke_pattern"), "{m}");
        assert!(m.contains("Value, Toggle"), "{m}");
    }
}
