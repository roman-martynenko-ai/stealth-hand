# Stealth Hand - release notes

# 1.0.3 (12.12.2026)
- App skills (Notepad, Paint, WordPad, Calculator) were missing from the zip: the packager put the files in `skills\` instead of `skills\apps\`, so `cua_skill list` was empty. Fixed in the package; the loader also accepts the old flat layout, so 1.0.0-1.0.2 installs work after an update. `doctor.ps1` shows "app skills: N found" (FAIL if 0), and `smoke_dist.ps1` now checks `skills\apps\*.json` and a real `cua_skill list` call.
- `doctor.ps1` foreground row now matches the daemon: foreground allowed by default, "background-only" when `CUA_ALLOW_FOREGROUND=0`, a warning when `CUA_ALLOW_PHYSICAL=1`.
- `cua allow --app NAME` for a program that is not running says "not running: start it first or pass the full path to the .exe". The install hint shows the `--app` form (`allow <pid>` stays for one process).
- `cua_doctor` lists the persistent consent in `allowed_apps` (it only showed this session's pids in `allowed`).
- A Save As / PDF export that closes its own dialog after the file was written is now `verified_success` (note "window closed after commit") when the step expects `file_written`. Every other vanished window stays `stale`.
- A combo box that renames itself after `select` / `set_value` is found again by its id or position, so the step is no longer reported as failed.
- If the program is gone after a step, the reason is `app_exited` (status stays honest, never success).
- Clearer errors: `unknown role` lists the valid roles; a refused window capture says what to do; `no_invoke_pattern` / `no_toggle_pattern` / `no_expand_pattern` / `no_value_pattern` list the patterns the element has.
- Docs: `shortcut` takes `keys`; background Enter / newline in Chromium browsers needs the foreground (and why); Excel cells, Notepad save and the modified flag, `fg_cause` vs `changes.foreground`, `allow --app` by name, consent per program not per window.
- Thanks to the outside tester whose first test of 1.0.2 found these.

# 1.0.2 (12.12.2026)
- install.ps1 no longer aborts on a clean PC: `claude mcp get cua` writes "No MCP server named cua" to stderr, which Windows PowerShell 5.1
  turned into a terminating error under ErrorActionPreference=Stop. The claude CLI now runs with errors non-terminating and stderr read as text.
- install / doctor / uninstall call claude.exe or claude.cmd, never the npm claude.ps1 shim (PowerShell dropped the `--` in
  `claude mcp add ... -- <exe>`: "missing required argument commandOrUrl").
- install.ps1 writes a provisional manifest right after copying, so a failed later step can be re-run without -Force or undone with uninstall.ps1.
- Docs: foreground delivery is allowed by default and always marked (`CUA_ALLOW_FOREGROUND=0` turns it off); the results were measured on
  Windows 10 (RESULTS.md said Windows 11); SKILL.md names `cua allow --app` like the daemon's hint. Thanks to the first outside tester.

# 1.0.1 (12.12.2026)
- Package name `stealth-hand-<version>-win-x64.zip`. No functional changes.
- Install smoke test waits for the daemon pipe instead of a fixed sleep.

# 1.0.0 (12.12.2026)

## New in 1.0.0
- Persistent per-app consent: `cua.exe allow --app notepad.exe` / `--pick`; Explorer, terminals and UAC always denied.
- Adaptive layer for unknown apps: app-type detection, background probe of safe controls (never menus, never "Delete/Send/Pay"),
  local recipes from verified tasks, memory of routes proven not to work in the background. Learned data never upgrades a status.
- Fewer calls: the first answer carries the window, its elements and the app "remote" (skill actions); every action returns the new state.
- Vision: `cua_view` (one window, background capture, numbered marks), per-step visual proof of the changed region.
- `file_written` predicate: proves a Save reached the disk (this program / last N seconds). Notepad/WordPad save skills use it.
- Excel grid cells: background UI Automation writes are refused before acting (`needs_foreground_typing`): Excel echoes them
  but never stores them (found as the only false "done" of the first 1.0 run).
- Daemon: a transient named-pipe failure no longer stops the daemon (retry with back-off; seen once in the soak).

## Results
See README.md, section Results (fresh 31-task set D, soak, recovery, latency).

## Known limits
- Windows 10 only; Windows 11 not tested. Binaries unsigned (SmartScreen may warn).
- Strict UIA equivalence suite was not re-run after round 6 (its changes there are additive); `allow --pick` not tested live.
- Unknown apps: honest refusals instead of guesses, but more calls/time than known apps.


---

# History: 1.0.0-rc2

This is a release candidate, not 1.0.0: some gates FAIL (see Known limits; the mix latency gate is the main one). Numbers and caveats are in [RESULTS.md](RESULTS.md); every figure comes from a file under `results/raw/`. Anything not measured is marked as such.

## What it is

A Windows background-GUI runtime: a named-pipe daemon (`cua-daemon`), a CLI (`cua`), a stdio MCP server (`cua-mcp`, 9 tools) and a UI Automation worker (`cua-uia-worker`). Actions go through UIA patterns and verified state reads, not synthetic foreground input. A call returns `verified_success` only if the post-state was read back and matches; otherwise it returns a refusal, `needs_foreground` or a not-verified status.

## New in rc2

- **Op::Stroke (drawing on a canvas).** Physical, foreground-only (no background route exists: Paint activates itself on background input). It takes the input lease, refuses any point outside the canvas before pressing a button (canvas-only hit-test), and reports success only if an independent PrintWindow diff shows at least 8 changed pixels inside the stroke's bounding box and none outside. Gate (n=24): run 0 8/24 FAIL, run 1 24/24, run 2 24/24 with negative border strokes 2/4, run 3 24/24 with negatives 4/4; 0 foreground steals. Verified at 96 DPI only.
- **Showcase.** `docs/showcase/flower.png`: Claude drawing a flower in Paint through the MCP server (recognisable, off-centre, angular curves). A second attempt failed (a stroke at the canvas edge hit the Paint frame; this found the bug fixed by the canvas-only hit-test); a third was not accepted.
- **R7 head-to-head** (41 frozen tasks, adapters without an LLM): ours 41/41, cua-driver 0.38 30/41, Windows-MCP 0.9.1 23/41, open-computer-use 1.1.1 17/41. Own task list, thin deterministic competitor adapters, n=41.
- **Regression on the current build.** Strict equivalence: 4160 resolves, 0 mismatches. Background mix, seeds 101-135: 1260/1260, 0 false_success, 0 wrong_target, 0 steals; latency p50/p95/p99 = 14.7/410.6/425.5 ms (the latency gate still FAILS).

## What works in the background

Pre-registered holdout runs (frozen task list with sha256, independent oracle, foreground monitor). All had 0 steals and 0 wrong_target.

| Holdout | Result |
|---|---|
| v1 | 114/118 |
| v2 | 47/63 |
| v3 run 1 | 55/71 (oracle-blind: 12 false_success counted against us; 66/71 with the corrected oracle) |
| v4 | 85/92 |
| v5 | 89/90, CP95 lower bound 0.940 (single run; not claimed as a 95 % lower bound) |

Classes covered: Notepad/WordPad text (set_value, long strings), WordPad slider and tabs, Paint tabs/zoom/shape selection, Chrome fixture controls (button, textbox, checkbox, slider, duplicate-label groups, delayed state), and deliberate refusals (ambiguous target, disabled control, missing id).

## With Claude (Sonnet), 30 tasks, same prompts, independent oracle

| Arm | success | false claims | steals | tool calls | cost | 
|---|---|---|---|---|---|
| ours, first run | 23/30 | 1 | 0 | 115 | $1.14 |
| stock cua-driver, first run | 21/30 | 1 | 15 | 199 | $2.85 |
| ours, rerun after fixes | 29/30 | 0 | 0 | 99 | $1.03 |

23 vs 21 is not a significant difference; the steal, call and cost differences are larger. **The fixes behind the rerun were made after seeing the first-run failures on these same tasks, so 29/30 is not out-of-sample, and the competitor arm was not rerun.** The remaining failure is `R4-wp-04` (WordPad zoom exactly 200 %).

## Known limits

1. **Latency gate FAIL.** Gate: p95 <= 150 ms, p99 <= 350 ms. Measured p95/p99 about 410-417 / 425-478 ms across four runs; the 400 ms delayed-state timer in the fixture sets the tail, p50 is 14-18 ms.
2. **HTML `<select>` in Chrome in the background is unsupported.**
3. **Launching classic Calculator, Explorer and Settings steals the foreground.** Control of an already running instance is not validated.
4. **Background canvas drawing is impossible** (Paint self-activates); drawing exists only as foreground `Op::Stroke`.
5. **R4-wp-04** (zoom 200 %) fails: slider positions give 196 % or 204 %.
6. Op::Stroke verified at 96 DPI only. Windows only; one machine; one Chrome build; no multi-monitor or high-DPI matrix; elevated windows and games not validated.
7. R7 and R4 are small samples (n=41, n=30).
8. The legacy trackbar route was removed; slider results from before that change are not cited.

## Install

```
powershell -ExecutionPolicy Bypass -File scripts\install.ps1      # from source: builds release and creates dist\ + SHA256SUMS; from the release zip: prints the config
powershell -ExecutionPolicy Bypass -File scripts\smoke_dist.ps1   # no-GUI smoke of dist\ (add -Gates for fmt/clippy/test)
powershell -ExecutionPolicy Bypass -File scripts\uninstall.ps1    # removes dist\ and runtime state
```

`install.ps1` registers nothing in your global Claude config; it prints the MCP snippet and a `claude mcp add` line for you to run. Contents: `bin\{cua,cua-daemon,cua-mcp,cua-uia-worker}.exe`, `skill\cua\SKILL.md`, `skills\`, `mcp-config.snippet.json`. The optional OCR tool (`cua-vision`) and dev tools are not packaged.
