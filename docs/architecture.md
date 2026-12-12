# Stealth Hand (formerly CUA Runtime V2) - architecture (M2 state)

Status: M0 (fixtures, harness, baseline), M1 (daemon + UIA worker + executor + verifier), M2 (browser worker, WinEvent-validated
resolve cache, full DSL, observer worker, latency/paired benches). OCR/capture and the MCP front-end are later milestones.

## Process model
```
client (CLI / bench / later cua-mcp) --named pipe (current-user ACL)--> cua-daemon
   Core: policy (pid + creation time) | lease (single mutation/input owner) | executor (guarded DSL) | audit
   owner worker    cua-uia-worker.exe   MTA, windows-rs UIA, all mutations + program-internal verification reads
   observer worker cua-uia-worker.exe   MTA, read-only: client observe / resolve / verify / windows (never Act)
   browser worker  Playwright 1.65.2 (bundled Chromium, isolated profile) for DOM targets
   independent verifier (cua-verify): fresh polling re-read through the same Backend trait, never the executor's own claim
```
Both workers are child processes with a watchdog (timeout -> kill -> respawn; `side_effect_state` becomes `unknown`, a non-idempotent op is never
auto-retried). The daemon never calls UIA itself (a hung provider cannot hang the daemon).

## Crates
- `cua-protocol`: wire types, status contract (spec 7), selector, limits, DSL (Step/Flow/Program) and its static validation.
- `cua-daemon`: `Core<B: Backend>` (executor, policy, lease, observer routing), named-pipe server, `ProcessBackend`.
- `cua-uia`: `uia.rs` engine, `winevents.rs` (WinEvent hook thread), `input.rs` (guarded SendInput: click, drag, type, shortcut),
  `winutil.rs`, bins: worker, profile (evidence tools), equiv (equivalence gate driver).
- `cua-verify`, `cua-bench`.

## Name-selector latency design (spec 4.1)
Root cause of the original latency FAIL: a WinForms tree is MSAA-proxied and every node costs 1-2 ms to read, so a full `FindAll` is ~80-90 ms,
while id-based cached queries are ~1 ms. The fix keeps the full walk as the reference and makes the fast path provably equivalent:
- `winevents.rs`: a dedicated thread with a message loop installs out-of-context `SetWinEventHook`s (CREATE, DESTROY, SHOW, HIDE, NAMECHANGE,
  REORDER, STATECHANGE, VALUECHANGE, LOCATIONCHANGE) filtered per target PID. Events bump two counters (structural, other) that, together with the
  UIA structure-changed counter, form the generation `snap`.
- Resolve cache `TEntry{nodes, hwnds, snap, born}`: valid while `snap` is unchanged and age < 5 s (strict/mutating resolves additionally wait a
  40 ms quiet period). NAMECHANGE on a mapped HWND-backed node refreshes only that node (`apply_dirty`); an unmapped event invalidates globally.
- Cached candidates are never trusted blindly: `revalidate` re-reads them live (BuildUpdatedCache), checks identity (id/role/class) and re-matches the
  selector. Negative/empty answers never rest on the cache (always a full walk), so a stale cache cannot hide a target or invent uniqueness.
- Mandatory equivalence gate (`bench/m2_equiv.py`, `cua-uia-equiv`): randomised resolves with state mutated between them; every fast/cached answer
  is compared with `find_all_slow` (same unique element, or same ambiguous/none). Any mismatch is a bug.
- HWND fast path: NOT shipped as a separate path. The event-validated cache already reaches ~1 ms for HWND-backed controls and keeps one code path
  whose semantics equal the full walk. An EnumChildWindows+class+text path would have to replicate UIA Name semantics (LabeledBy, AccessibleName,
  ancestor scoping) and would add a second implementation to keep equivalent for no measured gain.

## DSL (spec 7) - all ops implemented
`resolve observe click invoke set_value type shortcut select ensure_toggle expand collapse focus scroll wait_for assert` plus:
- `branch`: one fresh read of a locally verifiable predicate (value/name/exists/absent... on the step target), runs `flow.then` or `flow.else`.
- `foreach`: `flow.items` (placeholder `{item}` in value/item/keys/selectors/predicates) or `flow.repeat`, bound 20, optional until-predicate;
  nesting depth <= 3; static worst-case cost (each leaf step times loop bounds) counts against the 32/64 step limit; step ids unique across nesting.
- `drag`: `target` -> `to`; both ends resolved unique + enabled/on-screen; physical input lease required; `WindowFromPoint` must belong to the
  target process at both ends and the foreground window is re-checked during the gesture; the button is always released (also on failure).
  Success still needs an independent postcondition (`expect`), otherwise `unknown`.
Any failing step stops the whole program; flow steps appear in the results (`backend: flow`) with the branch taken / pass count as evidence.

## Observer worker
`Core.observer` is a second worker process. Client `observe`, `resolve`, `verify` and `windows` requests go there, so a read-only observation
never queues behind a long mutation. The single owner worker keeps every Act and the program-internal verification reads (program semantics
unchanged: mutation + independent re-read on the same worker, same lease). Without an observer the owner serves everything (fallback, tested).

## Selection of combo items
Read-only (DropDownList) MSAA-proxied combos first try keyboard type-ahead of the full item text (selects and raises SelectedIndexChanged without
expanding); accepted only when a fresh read shows exactly that item. Fallback: F4 + click on the popup item. Editable combos are never typed into.

## Integrity level note (UIPI measured)
The development session is elevated (High). bench/m5_uipi.py (raw: results/raw/m5_uipi.jsonl) runs the daemon and the fixture at every
Medium/High pair. Medium daemon -> High fixture (case A): observe works (52 nodes), UIA semantic ops are NOT blocked by UIPI (the oracle saw
the click and the text; `set_value` verified), physical typing is refused up front as `uipi_target_elevated` (never sent). Cases B (High -> Medium)
and C (Medium -> Medium) ran without a foreground lease: no physical text landed there, so nothing is claimed about physical input for B/C.

## Backend decision
Primary backend = OWN windows-rs UIA backend. cua-driver 0.38.0 and Windows-MCP 0.9.1 are COMPARISON baselines only (see reports/M2_report.md).
ListItem: SelectionItem.Select (+ ScrollItem.ScrollIntoView when offscreen) on UIA-native providers; on MSAA-proxied lists the item is clicked
(proven by the fixture oracle: Select on a proxy changes native selection but never notifies the application).

## M2 closing pass: event fence and postcondition polling
* `winevents::fence()` replaces the blind 40 ms quiet wait: a `WM_APP+1` marker is posted to the hook thread; the thread acks it after it has dispatched every WinEvent queued before it. Timeout 20 ms; on timeout the cache entry of that hwnd is dropped (full walk). Caveat: events an app emits asynchronously after the call returns are not covered; the 2400-program equivalence gate is the empirical check.
* `verify_poll`: first read immediate, then backoff 1,2,4,8,16 ms (cap 16) until the step deadline. Success needs two consecutive passing fresh reads at least 5 ms apart plus unchanged app identity (`recheck_identity`); any failing read resets stability. Early wake from WinEvents is NOT implemented (the cap bounds the added latency at 16 ms).
* `Timings` gained `pre_us`, `verify_polls`, `stab_us` so tail samples can be attributed (bench/m2_tail.py).

## M3: cua-vision (crate `cua-vision`, binary `cua-vision`)
* `geom`: Rect, Frame (screen origin + scale, negative origins allowed), DPI conversions, `to_absolute` for SendInput over the virtual desktop (pixel-centre aware).
* `capture`: WGC window capture (IGraphicsCaptureItemInterop, D3D11 staging read-back, DWM extended bounds as frame origin), WGC monitor capture, DXGI output duplication with dirty rects and accumulated frames. Pixel cap `MAX_PIXELS` bounds memory; one device, staging texture reused.
* `ocr`: Windows.Media.Ocr (en-US, ru installed), ROI crop, 2x upscale of tiny ROIs, LRU cache (64) keyed by (pixel hash, language).
* `ground`: folded fuzzy matching (l/I/1, 0/O, Cyrillic lookalikes), ambiguity = refusal, UIA hit test (pid must match the target window or the click is refused), physical click via SendInput, independent verifier = pixel change in the region (no OCR involved). The final oracle in the bench is the fixture's own events.jsonl.
* Fixture: `fixtures/canvas/CanvasFixture.cs`, one owner-drawn control (no per-button UIA nodes), English + Russian labels, one disabled button.

## M4 front end
* `cua-mcp`: hand-written MCP stdio server (JSON-RPC 2.0), 9 tools, bridges to the daemon pipe, auto-starts a detached daemon next to the binary. Hand-rolled instead of rmcp to avoid a heavy dependency for a 4-method protocol. Allow/revoke/shutdown are not exposed to the model.
* `.mcp.json.example`, `.claude/skills/cua/SKILL.md`, `scripts/{setup,start,stop,uninstall,bench}.ps1`. Nothing registers itself in any Claude config.

## Background delivery (`delivery: "background"`)
Session/program option (default `foreground`). In background mode the runtime never calls SetForegroundWindow, SetFocus on a top-level window,
SendInput, AttachThreadInput, keybd_event/mouse_event, never activates or restores a window and never moves the real cursor. The guarantee is
structural: one process-wide flag (`bgmsg::BG`, set per Act) makes `input::send`/`check_foreground` and the single `set_focus` call site return
`blocked: needs_foreground`; an op that cannot be done without the foreground is reported `blocked` with that reason, never silently retried
in the foreground. Because no input lease is needed, background programs do not take the input lease.

Routes (first that applies; each result is still verified by the independent re-read / `expect`):
1. UIA patterns that need no focus (Invoke, Toggle, Value, RangeValue, ExpandCollapse, Scroll, ScrollItem). Where the stock Win32 class is
   known to need the app-side notification (button, edit, trackbar) the pattern is replaced by the control's own message: `BM_CLICK` (button, check
   box, radio; a posted WM_LBUTTONDOWN makes WinForms call SetFocus and may activate the window, BM_CLICK does not), `WM_SETTEXT` (edit),
   `TBM_SETPOS` + `WM_HSCROLL` TB_THUMBTRACK/TB_ENDTRACK (trackbar; the UIA proxy for it activates the window, `SB_THUMBPOSITION` is ignored by WinForms).
2. Window messages to the control's own HWND (`ChildWindowFromPointEx`, identity check pid/root/enabled): WM_CHAR (after EM_SETSEL to the end),
   a single unmodified key as WM_KEYDOWN/UP, a posted click for other classes. Chords with modifiers are `blocked` (apps read GetKeyState).
3. WPF elements without their own HWND: patterns only; typing/keys/clicks that would need the HwndWrapper are `blocked`.
4. Browser: Playwright over CDP (headless by default); no bringToFront/OS focus is used anywhere in `browser-worker/worker.js`.
5. Vision: WGC capture works for occluded windows; grounded click with `--background` = posted message to the HWND under the point after the same
   hit-test/identity checks and the `expect`; minimized windows are `blocked`.
6. Drag, focus, MSAA-proxy list/combo selection (the proxy `Select` does not notify the app) are `blocked: needs_foreground`.
Minimized windows: every message route is refused (`blocked`), by design (no restore).

Caveat measured with a control: a WPF fixture may activate itself on a UIA Invoke even when driven by a stock UIA client with no runtime
(results/raw/m7_wpf_invoke_control.jsonl); such app-side activations are listed separately from runtime-caused ones in the bench.

## Focus and physical-input safety (orders 05.12 10:14-10:17 UTC)
- Shortcut policy: `cua_protocol::forbidden_shortcut` rejects any Win-key combination, Alt+Tab/Esc/F4, Ctrl+Esc, Ctrl+Alt+Del. It runs in `Step::validate` (program rejected before any worker call) and again in `input::parse_keys` (also used by background `post_key`). Unit tests in cua-protocol and cua-uia.
- Key/button release: `shortcut` sends press+release in one SendInput batch and then `release_if_down` (GetAsyncKeyState, reverse order, anomaly line on stderr); a physical drag holds a `MouseUpGuard` (released on error and unwind).
- Physical input and any foreground-taking is OFF by default: runtime needs the input lease + human-idle gate; `cua-vision click` without `--background` needs `CUA_ALLOW_PHYSICAL=1` and 120 s of user idle; harness paths (`m1_bench.focus_fixture`, `winmcp_baseline.focus`, `m7_control --lock`) call `fgguard.require_physical_ok()` (same rule). The Alt-tap "lift the foreground lock" trick is removed.
- Launch rules: all harness subprocesses get STARTF_USESHOWWINDOW + SW_SHOWNOACTIVATE (`fgguard`, imported by baseline/cuaclient/m3_vision/mcpclient and everything that imports them); fixtures use ShowWithoutActivation / ShowActivated=false; the Playwright worker is headless; the test Chrome starts SW_SHOWMINNOACTIVE off-screen. `fgguard` runs an EVENT_SYSTEM_FOREGROUND hook in every bench and appends steals to results/raw/fg_monitor.jsonl.
