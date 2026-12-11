# CUA Runtime (1.0.0-rc2)

A background-first computer-use runtime for Windows, with a stdio MCP server for Claude Code and other MCP-capable agents.

An agent describes what it wants to do in a small JSON program (invoke, set a value, select, toggle, wait, assert...). The runtime resolves each target through Windows UI Automation (UIA), performs the action without touching the foreground window, reads the state back with an independent verifier, and reports `verified_success` only if the read-back matches the expected postcondition. Anything else comes back as an explicit status (`ambiguous`, `stale`, `blocked`, `failed`, `unknown`, ...), never as a silent guess.

This is a **release candidate**. Some gates fail and are listed openly in [docs/RESULTS.md](docs/RESULTS.md) and [docs/RELEASE_NOTES.md](docs/RELEASE_NOTES.md).

![A flower drawn by Claude in MS Paint through the runtime](docs/showcase/flower.png)

*A drawing made by Claude in MS Paint through this runtime (one attempt, 148 turns; recognisable but angular and off-centre; see [docs/RESULTS.md](docs/RESULTS.md)).*

## Key properties

- **Background by default.** Actions use UIA patterns and window messages addressed to the control itself. The user's foreground window, keyboard focus and mouse are not touched, so the person can keep working. A step that would need the foreground is refused with `needs_foreground` instead of being forced.
- **Verified results.** Every step carries an `expect` postcondition. Success is what an independent re-read of the UI says, not what the action call returned.
- **Fail closed.** Ambiguous targets, disabled controls, missing ids and unrepresentable values (for example a slider level that does not exist) are refused with evidence; they are not "best-effort" clicked.
- **Owner-controlled access.** The agent cannot grant itself access: allow, revoke and shutdown are CLI commands, not MCP tools. Only processes the owner allowed with `cua allow <pid>` can be acted on.
- **Physical input only behind a lease.** Drag, freehand strokes, chorded shortcuts and similar steps use real input; they run only in the foreground, take a single input lease, and need the owner's explicit approval.
- **Fast on the typical path.** Median resolve+act+verify in the background is about 15 ms on the regression mix (p50 14.7 ms); the slow tail is dominated by a fixture's deliberate 400 ms delayed-state timer (see limitations).
- **Small surface.** Nine MCP tools: `cua_doctor`, `cua_windows`, `cua_observe`, `cua_resolve`, `cua_run`, `cua_verify`, `cua_status`, `cua_stop`, `cua_skill`. There is no shell, script or code execution in the program language.

## Components

| Binary | Role |
|---|---|
| `cua-mcp` | stdio MCP server (autostarts the daemon next to it) |
| `cua-daemon` | named-pipe daemon: policy, lease, executor, audit |
| `cua-uia-worker` | UIA worker process (mutations and reads, with a watchdog) |
| `cua` | CLI: `doctor`, `windows`, `status`, `allow <pid>`, `revoke <pid>`, `stop`, `shutdown`, `run`, `send` |

Design notes: [docs/architecture.md](docs/architecture.md). Third-party dependencies: [docs/dependencies.md](docs/dependencies.md).

## Requirements

- Windows 10/11, x64. All measurements were made on one Windows 11 machine at 100 % DPI (96 DPI), single monitor.
- To build from source: Rust 1.95.0 (pinned by `rust-toolchain.toml`), MSVC build tools with a Windows 11 SDK, and `scripts\cg.cmd` (it loads the MSVC environment; set `VCVARS64` if Visual Studio is not in the default location).
- To run the benchmarks: Python 3 and the test fixtures (built with `scripts\build_fixture*.cmd`). See [bench/README.md](bench/README.md).

## Install

Nothing is registered globally, no admin rights are needed, and nothing is added to PATH or autostart.

**From a release zip** (`cua-runtime-1.0.0-rc2-windows-x64.zip`, with a `.sha256` file next to it):

```powershell
Get-FileHash .\cua-runtime-1.0.0-rc2-windows-x64.zip -Algorithm SHA256   # compare with the .sha256 file
Expand-Archive .\cua-runtime-1.0.0-rc2-windows-x64.zip -DestinationPath C:\Tools\cua-runtime
powershell -ExecutionPolicy Bypass -File C:\Tools\cua-runtime\scripts\install.ps1
```

**From source:**

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

This builds the release binaries and creates `dist\` with `bin\*.exe`, `skill\cua\SKILL.md`, `mcp-config.snippet.json` and `SHA256SUMS`. Verify with `scripts\smoke_dist.ps1` (no GUI needed; `-Gates` adds fmt, clippy and tests). Remove with `scripts\uninstall.ps1`.

In both cases the script only prints the MCP snippet and a `claude mcp add` line; you run it yourself.

## Connect to Claude Code

Either run the printed command, for example:

```powershell
claude mcp add cua --scope project -e CUA_PIPE=cua-runtime-v2 -e CUA_SKILLS=C:/Tools/cua-runtime/skills -- C:/Tools/cua-runtime/bin/cua-mcp.exe
```

or paste this into a project `.mcp.json` (adjust the path):

```json
{
  "mcpServers": {
    "cua": {
      "command": "C:/Tools/cua-runtime/bin/cua-mcp.exe",
      "args": [],
      "env": { "CUA_PIPE": "cua-runtime-v2", "CUA_SKILLS": "C:/Tools/cua-runtime/skills" }
    }
  }
}
```

`cua-mcp` autostarts `cua-daemon` from the same folder (set `CUA_NO_AUTOSTART=1` to disable; `CUA_PIPE` changes the pipe name). To give the agent the usage guide, copy `skill\cua` (or `.claude/skills/cua` from this repository) into your project's `.claude/skills/cua`.

## Quick usage

1. Start the target app and find its process id, then allow it **as the owner**:

   ```powershell
   cua allow <pid>
   cua doctor        # health and boundaries
   cua status
   ```

2. Ask the agent to work in that window. A typical program the agent sends through `cua_run`:

   ```json
   {"version":1,"session":"s1","target_window":"w123456","delivery":"background","deadline_ms":10000,
    "steps":[
     {"id":"a1","op":"set_value","target":{"role":"Edit","automation_id":"Name"},"value":"hello",
      "guard":{"unique":true,"enabled":true},"expect":{"value_equals":"hello"}},
     {"id":"a2","op":"invoke","target":{"role":"Button","name":"Apply"},
      "expect":{"exists":{"role":"Text","name":"Applied"}}}
    ]}
   ```

3. Read the status of each step: `verified_success` is done; `ambiguous` means narrow the selector; `stale` means observe again; `blocked`, `timeout`, `failed` are reported to you with evidence. The full agent guide is in [.claude/skills/cua/SKILL.md](.claude/skills/cua/SKILL.md).

If something is wrong: `cua doctor` and `cua status` show daemon and worker health, and every binary supports `--version`. "Pipe busy" means another daemon owns `cua-runtime-v2`; stop it or set `CUA_PIPE`.

## Safety model

- **No focus stealing.** Background delivery never activates a window, takes keyboard focus or moves the real mouse. Foreground changes were monitored in every benchmark run; the counts are in [docs/RESULTS.md](docs/RESULTS.md).
- **Allow-list by the owner.** Targets are identified by process id plus creation time. `blocked` means ask the owner; the agent must not work around it.
- **Physical input only behind an explicit lease.** Real mouse/keyboard input (drag, strokes, modifier chords, legacy list selection) is foreground-only, needs the single input lease and the owner's OK, and strokes are hit-tested against the canvas before any button is pressed.
- **Verified, fail-closed results.** Postconditions are re-read independently; an `unknown` side effect stops the batch before any committing step.
- **No code execution.** The program language has no shell or script step; skills replay saved programs and are re-validated on every run.

## Limitations

- Latency gate FAILS: p95/p99 of the regression mix are about 411-414 / 425-427 ms against the targets of 150 / 350 ms (the tail is set by a 400 ms delayed-state timer in the fixture; p50 is about 15 ms). This is why this is `rc2`, not `1.0.0`.
- Not supported in the background (refused, not faked): HTML `<select>` popups in Chrome, drawing on a canvas (Paint activates itself on background input; drawing exists only as foreground `Op::Stroke`, verified at 96 DPI only), and launching classic Calculator, Explorer or Settings (the launch itself steals focus).
- One known FAIL in the Claude test: WordPad zoom of exactly 200 % (`R4-wp-04`: the slider positions give 196 % or 204 %).
- Elevated (admin) windows, DPI other than 100 %, multi-monitor and games are not validated. Windows only; one machine; one Chrome build.
- All benchmarks are small samples on our own task lists; read the caveats before drawing conclusions.

## Results at a glance

Details, formulas and caveats: [docs/RESULTS.md](docs/RESULTS.md). Raw (scrubbed) data: [results/raw/](results/raw/).

- Pre-registered holdout v5: 89/90 passed, 0 steals, 0 false successes (95 % Clopper-Pearson lower bound 0.940, single run).
- Head-to-head (41 frozen tasks, adapters without an LLM): ours 41/41, cua-driver 0.38 30/41, Windows-MCP 0.9.1 23/41, open-computer-use 1.1.1 17/41. Our own task list, n=41.
- With Claude Sonnet, 30 tasks: first run 23/30 (stock cua-driver 21/30; 0 vs 15 foreground steals; $1.14 vs $2.85). After fixes made *after seeing those failures*, our arm re-run scored 29/30 with 0 steals; that re-run is not out-of-sample and the competitor was not re-run.
- Regression: 1260/1260 background mix, 4160 strict-equivalence resolves with 0 mismatches.

## License

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE). Copyright 2026 Roman Martynenko.
