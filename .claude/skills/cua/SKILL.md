---
name: cua
version: 1.0.3
description: Drive native Windows apps (and browser pages through the same runtime) with verified semantic actions. Use when asked to operate a desktop GUI application, fill forms, click buttons, read UI state, or test a Windows app.
---

# Stealth Hand

Fast, verified Windows UI control. Tools: `cua_doctor`, `cua_windows`, `cua_observe`, `cua_resolve`, `cua_view`, `cua_run`, `cua_verify`, `cua_status`, `cua_stop`, `cua_skill`.

## Rules

1. Never act on the user's own windows. Only apps the user allowed (`cua allow --app <exe>`, remembered per program; or `cua allow <pid>` for one running process) can be touched; a `blocked` result means ask the user, never work around it. You cannot allow processes yourself. `allow --app notepad` by NAME works only while the program is running (start it first); otherwise the user passes the full path to the .exe. Consent is per PROGRAM, not per window: `cua_observe`/`cua_windows` of an allowed app can show its other windows (every open document, recent files); do not read out or act on content the task did not ask for.
2. Prefer semantic actions (invoke, set_value, select, ensure_toggle) over coordinates. Use pixels only when `cua_observe` shows the target has no UIA node.
3. Every step must carry an `expect` postcondition. Success is what the independent re-read says, not what the call returned.
4. Status handling:
   - `verified_success`: done, trust it.
   - `ambiguous`: more than one match. Narrow the selector (automation_id first, then role+name) and retry.
   - `stale`: the UI changed. Call `cua_observe` again, then retry once.
   - `blocked`, `timeout`, `failed`: report the evidence to the user; do not loop.
   - A Save / Save As / Export: put `expect:{"file_written":{"path":"<full path>"}}` on the save step (passes only if the file was written during this program), or after an `unknown` save call `cua_verify` with that predicate. An unproven save is NEVER reported as saved.
   - `needs_foreground_typing` (Excel grid cells, class XLMAIN, role DataItem): the app shows a background cell write but does not store it, so `set_value` on a cell is refused before anything is sent. Excel cell editing needs the foreground: `select` the cell (target the DataItem by its name as `cua_observe` shows it), `type` the value, `shortcut` with `keys:"Enter"` and `delivery:"foreground"`, and prove it with `expect {file_written}` after saving. The Name Box and the formula bar are plain Edit controls and are not refused.
   - `stale` / `window_gone` after a step whose `expect` was `file_written` and that proved TRUE: a Save As / PDF export closes its own dialog, so this is success (`verified_success`, evidence ends with "window closed after commit"). Any other `stale` stays `stale`. `reason:"app_exited"` = the whole program is gone (crash or quit), never success.
   - `unknown` or `partial`: a side effect may have happened. Re-observe, verify with `cua_verify`, never blindly repeat a side-effecting step. After an `unknown` step the batch keeps running only non-committing steps (set_value, toggle, select, expand/collapse, assert/wait); it STOPS before any invoke/click/shortcut/Enter step (`stopped_before_commit_after_unknown`, listed in `unresolved_steps`): verify the unknown step with `cua_verify`, then re-send the remaining committing steps. Mark custom committing steps with `commit:true`.
5. Prefer `"delivery":"background"` on every program. It never brings a window to the front, never takes focus and never moves the real mouse or keyboard, so the user can keep working. Patterns, window messages to the control's own HWND, vision clicks and the browser all work this way. A step that truly needs the foreground (drag, focus, key chords with modifiers, `type` and `shortcut` into a target that has no HWND of its own such as Chromium page content, list/combo selection on legacy controls, minimized windows) comes back `blocked` with reason `needs_foreground`: then re-send the steps that were not done with `"delivery":"foreground"`. The owner allows foreground when the task needs it, but every such step is marked `foreground:true` and the program `used_foreground:true`; say in your final answer that the foreground was used. Only if the owner turned it off (`CUA_ALLOW_FOREGROUND=0`) the daemon answers `blocked` / `foreground_not_allowed`: then stop and report it. Foreground has one input lease and pauses while the human is active.
6. Stop on any unexpected dialog. Observe it, tell the user, and wait.
7. Tabs, ribbon tabs and gallery items (WordPad/Paint ribbon, shape galleries, tab strips): use `select`, and target THE ITEM ITSELF: `{"op":"select","target":{"role":"TabItem","name":"View"}}` or `{"op":"select","target":{"role":"ListItem","name":"Heart"}}` (role + visible name; no `item` field, or `item` equal to that same name). `item` is only for a container that holds options (combo box, list box): `{"op":"select","target":{"name":"Color"},"item":"Red"}`. Do not target the gallery/list container with `item`, and do not use click on tabs/gallery items (click needs the foreground). `invoke` on such a tab/item is accepted and does the same verified select, but `select` is the documented route. If a bare name is `ambiguous` (a group and an item share it), add `"role":"ListItem"` / `"role":"TabItem"`.
8. Numeric sliders: `set_value` with the number. A discrete slider (Paint zoom: 11 levels, thumb positions 0,7,21,50,57,64,71,78,85,92,100) refuses a value that is not one of its levels (`trackbar_value_not_representable`, state unchanged): ask for an existing level, do not retry.

## Browsers (which tool for which job)
- Isolated task, no login needed (scrape, fill a form, test a page): the Playwright worker (`browser-worker/worker.js`, own profile, headless). Fastest and cleanest; it can never touch the user's tabs.
- A site where the user is logged in (real Chrome, real profile): the user's Chrome is an allowlisted app, driven in two layers. Chrome 136+ ignores `--remote-debugging-port` on the default profile; do not try to bypass it (no flag hacks, no profile copies).
  - Layer A (works today, nothing to install): UIA on the Chrome window. Resolve links/buttons/edits by ARIA name + role under the Document node, act with patterns / background delivery, OCR as fallback. Only the ACTIVE tab has a document in the tree; read tab titles from the tab strip, do not activate tabs you did not open.
  - Layer B (precision, DOM-level, background tabs): the CUA Bridge extension + native host (`chrome-ext/`). Needs the user to load it (developer mode is the user's decision); until then only layer A exists for the user's profile. Shows the "is debugging" infobar. Never navigates/closes tabs it did not open.
- Hard rules for the user's Chrome: never open another window or tab (never `chrome.exe <url>`), never type passwords, one window and one tab unless the program asks for a new tab, and ANY input into the live browser needs the user's explicit OK. Read-only UIA probing is fine.

## Workflow (fewest calls: orient once, one program, done)

1. ONE orientation call: `cua_observe {window_title:"<app>"}`. It returns the window identity, ranked actionable controls (`Role "name" #id =value on/off disabled`), the focused element, open dialogs with their controls, other windows of the app and (first call per window) the app's skills as `name(params*) intent`. No separate `cua_doctor`, `cua_windows` or `cua_skill list` is needed. `find:["A","B"]` answers several lookups in the same call; `raw:true` gives the full node list (ambiguity, geometry).
2. If a skill covers the job: ONE `cua_skill {action:"run", app, name, params}`. Otherwise ONE `cua_run` program with ALL steps (up to 32), `expect` on every step whose outcome you must be sure of (inline verification, same call), `wait_for` / `if` / `on_dialog` for dialogs and slow results.
3. Read the result: `verified:"n/m"` and `unverified:[..]` say what is proven (a step with `verified:false` is not). `post` (controls + dialogs after the run) and `changes` are evidence for planning the next program: use them instead of another `cua_observe`. They never turn an unverified step into a success.
4. Several reads or lookups: ONE `cua_resolve {selectors:[..]}` (batch, up to 12) or one `cua_observe {find:[..]}`; several read-only checks: `cua_verify {checks:[..]}`. Use `cua_verify` only for read-only checks; after an action put `expect` on the step.
5. Done = every needed step verified. Do not re-read or repeat verified steps.

## Seeing the window (cua_view, marks, proof)
- `cua_view {window_title|window, marks?, region?}` returns a PNG of that ONE window (WGC, works when covered, never activates it) plus a legend `N -> role "name" (automation_id)` and a `generation`. Cost is about width*height/750 tokens; the full view is capped at ~1400 px long side.
- Use it when the layout is unclear, for canvases/custom-drawn UI/text formatting, or when a result is `unknown` and you need to look. For plain forms `cua_observe` by name is cheaper.
- Prefer marks over coordinates: act with a step target `{"mark":N,"generation":"<generation from that cua_view>"}`. `stale_generation` means the view is outdated: call `cua_view` again. `unknown_mark` means that number was not drawn. Never guess a mark from an older view.
- `region {x,y,w,h}` (window-relative image px) gives a native-scale crop (tiny crops are upscaled x2): cheap way to read small text or confirm a result.
- `cua_run` proof (`proof:"auto"` default, `"off"` disables): a state-changing step that visibly changed the window gets ONE cropped image of the changed region (max 3 per call) or the note "no visible change". It is evidence for you to look at. It does NOT change statuses: `unknown` stays `unknown`, never report it as success because the crop looks right unless you verify it.
- Errors: `capture_unavailable` = minimized, cloaked, black or protected window. Restore it or fall back to `cua_observe`; do not pretend you saw it.

## One-call scenarios and `changes` (prefer ONE cua_run over many small calls)
- `wait_for` step (with `deadline_ms`) waits for a predicate: `exists`/`absent` (+target), `value_equals`/`value_contains` (+target), `window_exists`/`window_absent` `{title?,title_equals?,class_name?,owned?,pid?}` (a window or dialog of the app), `file_exists:"C:/path"` (exists with size>0).
- `{op:"if", predicate:{...}, flow:{then:[...], else:[...]}}` branches on a fresh read, e.g. `window_exists` of a dialog.
- A step with `window:{title:"Save As"}` acts inside a window/dialog that appeared during the run. It must match exactly one window of the allowed process (`window_not_found` / `ambiguous_window` otherwise).
- Program `on_dialog:[{title,text?,button}]` presses that exact button only when a dialog matching the title (and the text, if given) appears, e.g. `{title:"Confirm Save As",text:"already exists",button:"Yes"}`. Unmatched dialogs are never touched; they appear in `changes`. Handled ones are steps `dlg:N` (backend `on_dialog`).
- Every result has `changes` (<=600 chars): `windows_opened`/`windows_closed`, `foreground {to,cause}`, `focused`, `values {name,before,after}`. Read it instead of calling `cua_observe`/`cua_windows` again. `cua_view` carries `changes` too (windows opened/closed since the last run/view).
- If the app itself activates a window during a background step, that step is `foreground:true` with `fg_cause:"app_activated"` (declared, never hidden): the APP activated its own window (internal, the runtime did not take the foreground). `fg_cause:"runtime"` = the runtime delivered the step in the foreground. What actually changed on the desktop is in `changes.foreground {to,cause}` (the window that became the system foreground window; only a pid is told for processes the runtime may not touch): read `changes.foreground` to know whether the user's screen was affected, `fg_cause` to know who did it.

## Text ops: select_text, selection/format predicates, key sequences (any rich edit / TextPattern control)
- `{op:"select_text", target:{role:"Document"}, value:"exact text", nth:2}` selects the nth (default 1; non-overlapping, case-sensitive) occurrence. Works in the background (no focus, no input) on WordPad, Notepad, WinForms RichTextBox/TextBox, WPF RichTextBox/TextBox. Route: UIA TextPattern (FindText+Select); when the control has no TextPattern: rich-edit messages (EM_FINDTEXTEXW + EM_EXSETSEL) or EM_SETSEL on a stock Edit. The default postcondition reads the selection back and requires it to be exactly that occurrence (`selection` predicate). `text_occurrence_not_found` = no such text (nothing changed).
- Predicates (expect/assert/wait_for/if), relative to a text target: `{selection:{text,nth?}}`; `{format:{text?,nth?,bold?,italic?,underline?,strikethrough?,font_name?,font_size?,color?:"RRGGBB"}}` = attributes of the current selection, or of that text occurrence when `text` is given. Mixed or unreadable attributes never match (evidence shows `mixed/none`). Plain Edit controls expose no formatting.
- To format in the BACKGROUND: select_text, then `{op:"set_format", target, format:{bold?,italic?,underline?,strikethrough?,font_name?,font_size?,color?:"RRGGBB"}}` (EM_SETCHARFORMAT on the selection; rich edits: WordPad, WinForms RichTextBox; verified by reading the format back). WPF / plain Edit: `blocked needs_foreground` -> then select_text, ctrl+b / ctrl+i / ctrl+u via `shortcut` (foreground, marked), then `assert {format:{text:"..",bold:true}}`.
- Selector `name` accepts alternatives `"Save|Сохранить"` (locale independent). Step flag `deferred:true`: an unproven (`unknown`) result does not stop later steps; the program is only success if a later `assert`/`wait_for` is verified.
- `shortcut` takes the key combo in the `keys` field (not `value`): `{op:"shortcut",keys:"ctrl+shift+end"}`, one chord or a space-separated sequence in ONE step (`"Right Right shift+End"`); F1..F24, PageUp/PageDown/Insert work. Background delivery posts unmodified keys (Enter, Right, F5) as WM_KEYDOWN/WM_KEYUP to the target control's OWN window handle, so it works only when the target element has an HWND of its own (classic Win32/WinForms controls). A sequence containing a modified chord, or a target without its own HWND, returns `blocked needs_foreground` before anything is sent (all or nothing). Chromium browsers (Chrome, Edge, Brave) and Electron draw the page without per-element HWNDs: Enter, other keys and `type` (including a newline in the text) into page content and into the browser's own address bar return `needs_foreground`; re-send with `delivery:"foreground"`, or use the browser layer described in the Browsers section for page input. This corrects older text that promised unmodified keys always go through in the background.
- Notepad: Save / Save As is foreground only (`cua_skill notepad.save_as`, declared foreground). A background `set_value` writes the text but does not set Notepad's modified flag (seen in the outside test of 1.0.2), so closing the window does NOT ask to save: save before closing and prove it with `expect {file_written}`; never rely on a save prompt.

## Program shape

```json
{"version":1,"session":"s1","target_window":"w123456","delivery":"background",
 "deadline_ms":10000,
 "steps":[
  {"id":"a1","op":"set_value","target":{"role":"Edit","automation_id":"Name"},"value":"hello",
   "guard":{"unique":true,"enabled":true},"expect":{"value_equals":"hello"}},
  {"id":"a2","op":"invoke","target":{"role":"Button","name":"Apply"},
   "expect":{"exists":{"role":"Text","name":"Applied"}}}
 ]}
```

Operations: resolve, invoke, set_value, ensure_toggle, select, select_text, expand, collapse, focus, type, shortcut, click, drag, stroke, scroll, wait_for, assert, observe, branch, foreach, repeat. `stroke` (physical freehand drawing, FOREGROUND only: marked `foreground:true`, refused with `foreground_not_allowed` only if the owner set `CUA_ALLOW_FOREGROUND=0`; it also needs the single input lease and pauses on human activity): `target` = the canvas pane (e.g. in Paint `{"role":"Pane","ancestor":{"automation_id":"59648"}}`), `value` = JSON string of 2..400 `[x,y]` points in CLIENT pixels of that canvas (0,0 = its top-left); the stroke is drawn with the app's current tool and colour and is `verified_success` only if an independent pixel diff changed inside the points' bounding box, else `unknown`. Straight segments are interpolated, so give curves as many points. No shell, script or code execution exists in the DSL.

Predicates (`expect`): value_equals, value_contains, toggled_on, selected, range_equals, expanded, enabled, name_equals, selection, format, window_exists, window_absent, file_exists, exists, absent.

## Skills (app actions) - check FIRST
Before composing steps for WordPad / Notepad / Paint / Calculator (or any app with a file in `skills/apps/`) call `cua_skill {action:"list", app:"wordpad"}` (or `window_title`), then ONE call: `cua_skill {action:"run", app, name, params:{...}}` runs a named, parameterised, verified action (e.g. wordpad `set_text`, `format_text` {text,nth,bold,..}, `save_new` {path}; notepad `set_text`, `save_as` (foreground, declared); calculator `compute` {expression,expect_display}). One skill call replaces 3-9 cua_run steps. `action:"show"` prints the program shape. Skills are per-app versioned JSON (schema 1: params, preconditions, steps, verify, on_dialog); unknown/blocked results are reported as-is, never faked.
- Paint: `select_tool` only (result honestly `unknown`: canvas pixels are not readable).
- `action:"save"` still stores a validated ad-hoc program (legacy flat skills); save only after one `verified_success`.
- Tools (CLI, offline, no LLM): `cua-skill check|run`, `cua-explore --app-title T --app-id id` (walks menus/buttons/dialogs in the background, deny-list for destructive commands, writes `skills/candidates/<app>.json`; candidates are never run by `cua_skill run` until promoted by hand), `cua-learn --audit audit.jsonl [--replay --pipe P]` (groups repeated verified programs into parameterised recipes, replays them, `promotable` only at 100 % verified with 0 foreground steps).

## Output hygiene

Observe returns compact deltas under 8 KiB. Do not request screenshots unless the control has no UIA node. If a reply says `truncated`, narrow the request (lower `max_nodes`, add a selector) instead of asking for more.

## Not covered

Elevated (admin) target windows, system DPI scales other than 100 percent, and games are not validated. Report them as unsupported rather than trying.
