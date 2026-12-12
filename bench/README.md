# Benchmarks: how to reproduce

The harnesses are Python scripts that drive the real daemon against fixture apps and real Windows apps (Notepad, WordPad, Paint, Chrome) and write one JSON record per action or task. Results in `results/raw/` were produced this way on one Windows 11 machine (100 % DPI, single monitor). Your numbers will differ with hardware and Windows build.

Prerequisites: Windows 10/11, Python 3, the release binaries (`scripts\install.ps1`, which creates `dist\`), and the fixtures:

```
scripts\build_fixture.cmd        # WinForms fixture
scripts\build_fixture_wpf.cmd    # WPF fixture
scripts\build_canvas.cmd         # canvas app for the stroke gate
```

Run from the repository root with the daemon built and nothing else using the foreground (the harnesses monitor foreground changes and count them as steals). Run each harness with `--help` or read its docstring for exact options.

| What | Command |
|---|---|
| Background mix (1260 actions) | `python bench/m5_mix.py --seeds 101-135 --delivery background --out results/raw/mix.jsonl` |
| Strict equivalence | `python bench/m2_equiv.py out.jsonl [iters_per_seed] [seeds]` |
| Latency | `python bench/m2_latency.py --out results/raw/latency.jsonl [--n 1000]` |
| Holdout v5 | `python bench/m16_holdout_v5.py <mode> --out results/raw/v5.jsonl` (older holdouts: `m9`..`m14` scripts) |
| R7 head-to-head | `python bench/r7_headtohead.py <mode> --backend ours --out results/raw/r7_ours.jsonl` (competitor backends need those tools installed) |
| R7 numbers from raw | `python bench/r7_final_numbers.py` |
| R4 with Claude | `python bench/m14_r4_real.py --arm <ours|base> --out results/raw/r4.jsonl` (needs the Claude CLI and an account; costs money) |
| Stroke gate | `python bench/r18_stroke_gate.py` |

Frozen task lists and their sha256 files are in `bench/holdout/`; the harnesses refuse to run if the hash differs. Raw outputs are one JSON object per line; `docs/RESULTS.md` says which file backs which number.

Note on `r25_tasks_B.json`: its task prompts and checks contain absolute paths under `E:\CUA-Runtime\build\r25\work`. The file is frozen (sha-checked by `r25_compare.py`), so the paths were kept; clone the repo to `E:\CUA-Runtime` or edit a copy and the freeze hash to reproduce. Hidden sets C/D are read from `%CUA_HIDDEN_SETS%` and are not published.
