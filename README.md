# Stealth Hand 1.0.3

Background desktop automation for Windows, exposed to Claude as an MCP server. It lets Claude operate native Windows apps (and browser pages through the same runtime) through UI Automation, and it only reports `verified_success` after reading the resulting state back from the app.

Parts: `cua-daemon` (named-pipe daemon that owns the UI work), `cua-mcp` (stdio MCP server, 10 tools: `cua_windows`, `cua_observe`, `cua_view`, `cua_resolve`, `cua_run`, `cua_skill`, `cua_verify`, `cua_status`, `cua_doctor`, `cua_stop`), `cua` (owner CLI), `cua-uia-worker`.

> Release 1.0.3 (results below were measured on 1.0.0; 1.0.1 and 1.0.2 change only packaging, installer scripts and docs; 1.0.3 fixes the app-skills packaging and a few runtime results, see docs/RELEASE_NOTES.md). Every number in this README was measured; limits are listed under Known limits in RELEASE_NOTES.md.

## What it does and what it does not

- **Background first.** Actions are delivered to the target window through UI Automation patterns and window messages, without moving the real mouse or taking the keyboard focus.
- **Foreground only when needed, and always marked.** If an action cannot be done in the background the runtime answers `needs_foreground` instead of forcing it. The agent then re-sends that step with foreground delivery (also used for drawing strokes): this is allowed by default, every such step is reported as foreground, and *you* can turn it off with `CUA_ALLOW_FOREGROUND=0` in the daemon's environment (the step then comes back `foreground_not_allowed`). Physical input from the vision tools (real mouse/keyboard via SendInput) stays OFF unless you set `CUA_ALLOW_PHYSICAL=1`. Some apps still steal focus on their own launch (classic Calculator/Explorer/Settings were observed doing so).
- **Honest results.** The agent cannot grant itself access: allow / revoke / shutdown are CLI-only, not MCP tools. Success is verified by state read-back; a failed verification is reported as failure.
- **Known limits.**
  - Tested on **Windows 10 (build 19045)**. **Windows 11 is NOT tested.**
  - The binaries are **unsigned** (no code-signing certificate): Windows SmartScreen may warn on a downloaded copy.
  - OCR uses Windows' built-in OCR and only reads languages whose OCR pack is installed (`doctor.ps1` lists them; `install_ocr.ps1` adds English/Russian and needs an elevated prompt).
  - Canvas drawing (Paint-style strokes) is foreground-only. Some browser page internals (e.g. native HTML `<select>` in the background) are not reachable.
  - Apps that do not expose UI Automation (games, some custom-drawn UIs) cannot be driven reliably.
  - Chromium browsers (Chrome, Edge, Brave) and Electron apps: Enter and other keys, and `type` with a newline, into page content and the address bar return `needs_foreground` in the background (so a URL cannot be opened from the address bar in the background) (page elements have no window handle of their own, and a background key is posted to the control's own handle). The step is then re-sent in the foreground, marked.
  - Excel grid cells: a background cell write is refused (`needs_foreground_typing`) because Excel shows it but does not store it; select the cell, type and press Enter in the foreground, then prove the save with `file_written`.
  - Notepad: Save / Save As is foreground only (the `notepad.save_as` skill). A background `set_value` does not set Notepad's modified flag, so closing does not ask to save: save before closing.
  - `foreground:true` with `fg_cause:"app_activated"` means the program activated its own window during a background step (internal); the system foreground change itself is reported in `changes.foreground`.
  - Needs an interactive desktop session; it is not a service / Session 0 tool.

## Quickstart

1. Download `stealth-hand-1.0.3-win-x64.zip` and `SHA256SUMS`. Check the hash: `Get-FileHash .\stealth-hand-1.0.3-win-x64.zip -Algorithm SHA256` must equal the value in `SHA256SUMS`. Right-click the zip > Properties > Unblock (or `Unblock-File`) before extracting.
2. Extract, open PowerShell in the extracted folder, run (no admin needed):
   ```
   powershell -ExecutionPolicy Bypass -File .\install.ps1
   ```
   It copies the runtime to `%LOCALAPPDATA%\cua-runtime`, registers the MCP server `cua` for Claude Code (user scope, only if the `claude` CLI exists) and prints a JSON snippet for **Claude Desktop** (paste it into `%APPDATA%\Claude\claude_desktop_config.json` and restart it; the installer does not edit that file). `-WhatIf` shows what it would do; `-InstallSkill` also copies the Claude usage skill to `~\.claude\skills\cua`.
3. Check: `powershell -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\cua-runtime\doctor.ps1"` (each line PASS / WARN / FAIL with a fix hint).
4. Allow the app you want Claude to drive (you do this, not the model):
   ```
   "%LOCALAPPDATA%\cua-runtime\bin\cua.exe" allow --app notepad.exe
   ```
   or `cua.exe allow --pick` and click the app's window within a few seconds. The permission is remembered per program (survives app and PC restarts) in `%LOCALAPPDATA%\cua-runtime\consent.json`. `allow --app notepad.exe` by name works only while the program is running (start it first); otherwise pass the full path to the .exe. Consent is per program, not per window: when you allow an app, Claude can also see its other windows and recent files that its UI shows. `cua.exe consent list` shows what is allowed, `cua.exe revoke --app notepad.exe` takes it back. Explorer, terminals/shells, the UAC prompt and any elevated (admin) process are never controllable, whatever you allow. If Claude meets an app you have not allowed, it gets `pid_not_allowed` and asks you to run the command above; it has no tool to allow itself.
   Then start a new Claude session and ask, for example: *"In Notepad, type 'hello' in the background and verify the text."*

The daemon starts by itself on the first MCP call (disable with `CUA_NO_AUTOSTART=1`; pipe name via `CUA_PIPE`, default `cua-runtime-v2`).

## Privacy

- **Local only.** The runtime has no telemetry, no account and makes no network call of its own. It talks to Windows APIs and, over stdio, to your local Claude client.
- **What Claude can see.** The tools return what the allowed app's UI exposes (element names/values/rectangles, and screenshots if you use the vision tools). That output goes to the Claude session you run, under that product's data policy. Allow only apps whose content you accept sharing.
- **What is stored.** By default the runtime writes no log of window content to disk. The install folder holds the program, skills and `.cua-install.json` (what the installer added). An audit log is written only if the daemon is started with `--audit <file>`; the debug switches `CUA_TRACE_CACHE` / `CUA_NOACT_JOURNAL` write trace files only if you set them. (Established by reading the sources for this release; the reviewer should re-confirm before publishing.)
- **What it learns.** To adapt to programs it has not seen, the runtime keeps a small local memory in `%LOCALAPPDATA%\cua-runtime\learn`: per program (exe name + version) which control types work in the background, which routes failed (forgotten after 7 days or when the program updates) and the shape of verified step sequences. It stores **no typed text, no field values and no screenshots**. On the first look at a newly allowed program it may try up to 3 harmless in-place expand/collapse actions and one tab switch that it switches back (never buttons, menus, drop-downs or anything named like delete/send/pay). Learned data only changes which route is tried first; it can never turn an unverified result into a success. `CUA_LEARN=0` turns learning off, `CUA_PROBE=0` turns off the first-look probe, `cua-skill learn status` shows the memory and `cua-skill learn wipe` erases it.
- **Delete everything:** run the uninstaller (below), delete any audit/trace files you created yourself, and remove the `cua` entry from `claude_desktop_config.json` if you added it.

## Uninstall

```
powershell -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\cua-runtime\uninstall.ps1"
```
Stops the runtime processes started from the install folder, removes the Claude Code `cua` MCP entry **only if the installer added it**, removes the skill copy if the installer made one, and deletes `%LOCALAPPDATA%\cua-runtime`. `-WhatIf` previews. It never edits `claude_desktop_config.json`: remove the `cua` entry there yourself. Developer repo cleanup (old behaviour): `uninstall.ps1 -Dev [-Purge]`.

## Troubleshooting

Run `doctor.ps1` first. `cua.exe doctor` / `cua.exe status` show daemon and worker health; every binary answers `--version`. "Pipe busy": another daemon owns `cua-runtime-v2` - stop it (`cua.exe shutdown`) or set `CUA_PIPE`. Blocked by SmartScreen/antivirus: unblock the zip (see Quickstart) and re-extract.

## Results

Measured 12.12.2026 on Windows 10 22H2, Claude Sonnet driving every tool with the same prompts, independent hidden checks of the files/apps. Raw data: `results/raw/setD/` (per-task results of all tools, first run and the 1.0.0 re-run) and `results/raw/soak_final_1.0.0.json`. The task set D itself and its hidden checks are kept private so the set can be re-used for unbiased comparisons.

**Fresh set D: 31 tasks, 11 of them in apps the developers never saw (Excel, 7-Zip, Character Map).**

| Tool | Done | Unseen apps | False "done" | Tasks where it took the screen without saying so |
|---|---|---|---|---|
| **Stealth Hand 1.0.0** | **31/31** by task wording (30/31 by the strict hidden check, see below) | **11/11** | **0** | **0** (foreground used and marked where needed) |
| cua-driver 0.38 | 29/31 | 11/11 | 0 | 17 |
| Windows-MCP | 27/31 | 9/11 | 1 | 27 |

- The first 1.0 run had ONE false "done" (Excel, D-xl-01): Excel shows a cell written through UI Automation but never stores it, so the readback lied and the saved workbook was empty. Fixed in 1.0.0: that write is refused before acting (`needs_foreground_typing`), and saves are proven on disk (`file_written`). The re-run of all 13 Excel/Notepad/WordPad tasks: 13/13, 0 false "done". In D-xl-01 Claude used `=A1+A2+A3` (= 60); the task asked for "a formula that adds them up", the hidden check demanded SUM, so the strict count is 30/31.
- The WordPad bold check of the bench was wrong (it rejected correct files); it was fixed and our file re-checked. Competitor numbers are from their first run with the old check and were not re-run (they may be one higher).
- Soak on the final build: 15 min, 2263 calls (observe/run/resolve/view in Notepad), 0 failures, 0 crashes, 0 foreground steals, daemon memory 47 MB at the end. An earlier 16-min soak on the previous build had one daemon exit (transient named-pipe error), fixed in 1.0.0 by a retry.
- Crash recovery: the daemon was killed 3 times; the next call succeeded ~100 ms later (auto-restart).
- Latency (soak, notepad): observe p50 13 ms, resolve p50 14 ms, one verified edit (`cua_run`) p50 345 ms, `cua_view` image p50 123 ms.

Earlier measurements and history (rc2, holdouts, R4/R7 head-to-heads, latency and stroke gates): `docs/RESULTS.md`.

## Documentation

- `docs/architecture.md` - how daemon, worker and MCP server fit together
- `docs/dependencies.md` - third-party components
- `docs/RESULTS.md` - earlier measurements and history
- `RELEASE_NOTES.md` - per-release notes (inside the zip)

## Build from source (maintainers)

`scripts\cg.cmd build --release --workspace` (plain `cargo` fails to link in this environment). `scripts\package_release.ps1` builds nothing: it packages `target\release` into `dist\cua-runtime-<version>-win-x64.zip` with `SHA256SUMS`. Verify a package with `scripts\smoke_dist.ps1 -Package <zip>` (add `-Gates` for fmt/clippy/tests).
