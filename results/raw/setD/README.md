# Set D results (12.12.2026)

31 tasks, Claude Sonnet driving each tool with the same prompt, success decided by hidden checks of the saved files / app state.
The task texts and hidden checks are kept private so the set stays usable for unbiased comparisons; only per-task outcomes are published.

- `results_first_run.jsonl` - first run, all tools (`arm`: `ours`, `cua` = cua-driver, `winmcp` = Windows-MCP).
  Our `D-wp-02` row was re-checked after a bench bug (the WordPad bold check rejected correct files); the competitors' `D-wp-02` rows were removed and not re-run.
- `results_rerun_fixed.jsonl` - our 13 Excel/Notepad/WordPad tasks re-run on the 1.0.0 build (Excel false "done" fixed).
- `steals` counts foreground changes seen during a task; `used_foreground`/`fg_marked_runs` show whether the runtime declared them.
