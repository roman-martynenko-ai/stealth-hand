---
name: cua
version: 1.0.0-rc2
description: Drive native Windows apps (and browser pages through the same runtime) with verified semantic actions. Use when asked to operate a desktop GUI application, fill forms, click buttons, read UI state, or test a Windows app.
---

# CUA Runtime V2

Fast, verified Windows UI control. Tools: `cua_doctor`, `cua_windows`, `cua_observe`, `cua_resolve`, `cua_run`, `cua_verify`, `cua_status`, `cua_stop`, `cua_skill`.

## Rules

1. Never act on the user's own windows. Only processes the user allowed (`cua allow <pid>`) can be touched; a `blocked` result means ask the user, never work around it. You cannot allow processes yourself.
2. Prefer semantic actions (invoke, set_value, select, ensure_toggle) over coordinates. Use pixels only when `cua_observe` shows the target has no UIA node.
3. Every step must carry an `expect` postcondition. Success is what the independent re-read says, not what the call returned.
4. Status handling:
   - `verified_success`: done, trust it.
   - `ambiguous`: more than one match. Narrow the selector (automation_id first, then role+name) and retry.
   - `stale`: the UI changed. Call `cua_observe` again, then retry once.
   - `blocked`, `timeout`, `failed`: report the evidence to the user; do not loop.
   - `unknown` or `partial`: a side effect may have happened. Re-observe, verify with `cua_verify`, never blindly repeat a side-effecting step. After an `unknown` step the batch keeps running only non-committing steps (set_value, toggle, select, expand/collapse, assert/wait); it STOPS before any invoke/click/shortcut/Enter step (`stopped_before_commit_after_unknown`, listed in `unresolved_steps`): verify the unknown step with `cua_verify`, then re-send the remaining committing steps. Mark custom committing steps with `commit:true`.
5. Prefer `"delivery":"background"` on every program. It never brings a window to the front, never takes focus and never moves the real mouse or keyboard, so the user can keep working. Patterns, window messages to the control's own HWND, vision clicks and the browser all work this way. A step that truly needs the foreground (drag, focus, key chords with modifiers, list/combo selection on legacy controls, minimized windows) comes back `blocked` with reason `needs_foreground`: tell the user and, only with their OK, re-run that step with `"delivery":"foreground"`. Never retry a blocked step in the foreground on your own.
6. Stop on any unexpected dialog. Observe it, tell the user, and wait.
7. Tabs, ribbon tabs and gallery items (WordPad/Paint ribbon, shape galleries, tab strips): use `select`, and target THE ITEM ITSELF: `{"op":"select","target":{"role":"TabItem","name":"View"}}` or `{"op":"select","target":{"role":"ListItem","name":"Heart"}}` (role + visible name; no `item` field, or `item` equal to that same name). `item` is only for a container that holds options (combo box, list box): `{"op":"select","target":{"name":"Color"},"item":"Red"}`. Do not target the gallery/list container with `item`, and do not use click on tabs/gallery items (click needs the foreground). `invoke` on such a tab/item is accepted and does the same verified select, but `select` is the documented route. If a bare name is `ambiguous` (a group and an item share it), add `"role":"ListItem"` / `"role":"TabItem"`.
8. Numeric sliders: `set_value` with the number. A discrete slider (Paint zoom: 11 levels, thumb positions 0,7,21,50,57,64,71,78,85,92,100) refuses a value that is not one of its levels (`trackbar_value_not_representable`, state unchanged): ask for an existing level, do not retry.

## Browsers (which tool for which job)
- Isolated task, no login needed (scrape, fill a form, test a page): the Playwright worker (`browser-worker/worker.js`, own profile, headless). Fastest and cleanest; it can never touch the user's tabs.
- A site where the user is logged in (real Chrome, real profile): the user's Chrome is an allowlisted app, driven in two layers. Chrome 136+ ignores `--remote-debugging-port` on the default profile; do not try to bypass it (no flag hacks, no profile copies).
  - Layer A (works today, nothing to install): UIA on the Chrome window. Resolve links/buttons/edits by ARIA name + role under the Document node, act with patterns / background delivery, OCR as fallback. Only the ACTIVE tab has a document in the tree; read tab titles from the tab strip, do not activate tabs you did not open.
  - Layer B (precision, DOM-level, background tabs): the CUA Bridge extension + native host (`chrome-ext/`). Needs the user to load it (developer mode is the user's decision); until then only layer A exists for the user's profile. Shows the "is debugging" infobar. Never navigates/closes tabs it did not open.
- Hard rules for the user's Chrome: never open another window or tab (never `chrome.exe <url>`), never type passwords, one window and one tab unless the program asks for a new tab, and ANY input into the live browser needs the user's explicit OK. Read-only UIA probing is fine.

## Workflow

1. `cua_doctor` once per task (health, boundaries). 
2. `cua_windows` to get the window handle (`w<hwnd>`).
3. `cua_observe` with a small `max_nodes` (default 200 is plenty). Prefer ids from `automation_id`; names are localized and may repeat.
4. `cua_run` with a program of up to 32 steps and a `deadline_ms`. Batch related steps in one call: the runtime verifies each one. Fewer calls is faster and cheaper than many single steps.
5. `cua_verify` for a final read-only check when the program had no `assert`.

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

Operations: resolve, invoke, set_value, ensure_toggle, select, expand, collapse, focus, type, shortcut, click, drag, stroke, scroll, wait_for, assert, observe, branch, foreach, repeat. `stroke` (physical freehand drawing, FOREGROUND only, needs the user's OK and the input lease): `target` = the canvas pane (e.g. in Paint `{"role":"Pane","ancestor":{"automation_id":"59648"}}`), `value` = JSON string of 2..400 `[x,y]` points in CLIENT pixels of that canvas (0,0 = its top-left); the stroke is drawn with the app's current tool and colour and is `verified_success` only if an independent pixel diff changed inside the points' bounding box, else `unknown`. Straight segments are interpolated, so give curves as many points. No shell, script or code execution exists in the DSL.

Predicates (`expect`): value_equals, toggled_on, selected, range_equals, expanded, enabled, name_equals, exists, absent.

## Skills (reusable workflows)

`cua_skill` with `action:"save"` stores a validated program under a name; `action:"run"` replays it with a new `session`/`target_window`. Save a workflow only after it reached `verified_success` once. Skills are re-validated on every run; if the UI changed, the run fails closed.

## Output hygiene

Observe returns compact deltas under 8 KiB. Do not request screenshots unless the control has no UIA node. If a reply says `truncated`, narrow the request (lower `max_nodes`, add a selector) instead of asking for more.

## Not covered

Elevated (admin) target windows, system DPI scales other than 100 percent, and games are not validated. Report them as unsupported rather than trying.
