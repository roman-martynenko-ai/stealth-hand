# Results (1.0.0-rc2)

Every number on this page was recomputed from the scrubbed raw files in [`results/raw/`](../results/raw/) (one JSON record per action or task), not copied from prose. Anything not measured is marked as such. The harnesses that produced the files are in [`bench/`](../bench/); see [`bench/README.md`](../bench/README.md).

General caveats that apply to everything below: one Windows 10 machine (22H2, build 19045), 100 % DPI, single monitor, one Chrome build; the task lists are our own; the samples are small; failures seen in earlier runs drove fixes that were then checked on later runs. "Steal" means the foreground window changed because of the run (monitored by `bench/fgguard.py`). Confidence intervals are exact Clopper-Pearson (CP95: two-sided 95 %, i.e. 2.5 % in each tail).

## 1. Holdouts v1-v5 (background control of real apps)

Each holdout is a frozen task list (sha256 in `bench/holdout/*.sha256`) with an independent oracle that reads the app state itself. They were run in sequence: failures of one holdout drove fixes that the next, fresh holdout then checked, so the holdouts are not independent of each other (only v5 was a single clean run against a task list the developers had not iterated on).

| Holdout | pass | rate | CP95 | steals | false_success | raw file |
|---|---|---|---|---|---|---|
| v1 | 114/118 | 0.966 | 0.915-0.991 | 0 | 0 | `m9_holdout_run1.jsonl` |
| v2 | 47/63 | 0.746 | 0.621-0.847 | 0 | 0 | `m10_holdout_v2_run1.jsonl` |
| v3 run 1 (oracle-blind, see below) | 55/71 | 0.775 | 0.660-0.865 | 0 | **12** | `m12_holdout_v3_run1.jsonl` |
| v3 re-evaluated with corrected oracle | 66/71 | 0.930 | 0.843-0.977 | 0 | 0 | `m12_holdout_v3_run2_oracle_fix.jsonl` |
| v4 | 85/92 | 0.924 | 0.849-0.969 | 0 | 0 | `m14_holdout_v4_run1.jsonl` |
| **v5** | **89/90** | 0.989 | **0.940**-1.000 | 0 | 0 | `m16_holdout_v5_run1.jsonl` |

Wrong-target actions: 0 in every run.

**v3 oracle-blind note.** In v3 run 1 the independent oracle could not see the state change of WordPad/Paint tabs and Paint shape selection, so 12 steps that the runtime had verified correctly were scored as `false_success` against us. We did not discard that result: both the original score (55/71, 12 false successes) and the re-evaluation with the repaired oracle (66/71, 0) are listed. The remaining 5 v3 failures are 4 tab steps that returned `noop_verified` and 1 Chrome combo.

**v5.** 89/90 with a two-sided CP95 lower bound of 0.940 (one-sided 95 % lower bound 0.948). That does **not** reach a 0.95 lower bound and we do not claim it; v5 is a single run. The single failure is a Chrome HTML `<select>` (`V5-chrome-008`).

What the failures were: v1: two WPF list/combo items (timeouts), one 5000-character Notepad string, one empty-after-text case; v2: WordPad zoom/tabs and Paint shapes/tabs that were still refused as `blocked` (needing the foreground) at that milestone, plus a Chrome combo; v4: 12000-character strings, Paint zoom levels and a Chrome select. Classes covered: Notepad/WordPad text (set_value, long strings), WordPad slider and tabs, Paint tabs/zoom/shape selection, Chrome fixture controls (button, textbox, checkbox, slider, duplicate-label groups, delayed state), and deliberate refusal tasks (ambiguous target, disabled control, missing id).

## 2. R7: head-to-head, 41 frozen tasks, no LLM

The task list is `bench/holdout/r7_tasks.json` (sha256 `914f2df7dffbd1e8fc958916ba0f92dbf467c31dd10e159d741dd4f441fb57d5`, checked by the harness before each run). One official run per tool, no reruns.

| Tool | pass | CP95 | steals (tasks) | false_success | median latency of passes | refusal tasks passed |
|---|---|---|---|---|---|---|
| ours (Stealth Hand) | 41/41 | 0.914-1.000 | 0 | 0 | 65 ms | 7/7 |
| cua-driver 0.38 | 30/41 | 0.571-0.858 | 7 | 9 | 663 ms | 4/7 |
| Windows-MCP 0.9.1 | 23/41 | 0.397-0.715 | 29 (in 27 tasks) | 1 | 1284 ms | 7/7 |
| open-computer-use 1.1.1 | 17/41 | 0.263-0.579 | 11 (in 9 tasks) | 10 | 3388 ms | 5/7 |

Raw: `r7_ours.jsonl`, `r7_cua.jsonl`, `r7_winmcp.jsonl`, `r7_ocu.jsonl`, `r7_pauses.jsonl` (idle pauses of the harness), `r7_ours.summary.txt`.

**Caveats, please read.** (1) The task list is our own and favours classes we are strong in. (2) The competitor adapters are thin deterministic resolvers with **no LLM**: they model how a model would call the tool, not an actual model; role words for open-computer-use and Windows-MCP were tuned by us on a separate dev seed, so competitor numbers are a lower estimate. (3) n=41, so the intervals are wide. (4) Windows-MCP's steals are a property of the tool (it needs the foreground), not a bug. (5) Versions are those named; other versions may differ.

## 3. R4: with Claude Sonnet, 30 tasks, same prompts, independent oracle

Model: `claude-sonnet-5-5` in all arms (from the Claude CLI result events). Cost is `cost_usd` summed over the 30 tasks; tokens are summed from the `usage` field.

| Arm / run | success | false claims | steals | tool calls | cost | output tokens | cache-read tokens |
|---|---|---|---|---|---|---|---|
| ours, first run (`m14_r4_ours.jsonl`) | 23/30 | 1 | 0 | 115 | $1.14 | 18,435 | 1,171,808 |
| stock cua-driver, first run (`m14_r4_base.jsonl`) | 21/30 | 1 | 15 (in 10 tasks) | 199 | $2.85 | 36,005 | 12,445,624 |
| ours, **rerun** (`m23_r4_ours.jsonl`) | **29/30** | 0 | 0 | 99 | $1.03 | 15,590 | 1,011,285 |

First run: 23 vs 21 successes out of 30 is not a statistically significant difference; the differences in steals, tool calls and cost are larger. Failures of our arm in the first run: `R4-wp-04, wp-05, wp-06, pt-02, pt-03, ch-05` (a false claim: it said DONE, the oracle disagreed) and `ch-07`.

**Rerun of our arm: read this.** The 29/30 rerun used the same 30 tasks and prompts after developers fixed the causes of the first-run failures. **The fixes were made after seeing the first-run failures on these very tasks, so the 29/30 is NOT out-of-sample**: it shows that the fixes work on the tasks they were made for, not how the runtime would do on unseen tasks. **The competitor arm (stock cua-driver) was not rerun**, so the 29/30 vs 21/30 comparison is not like for like and must not be quoted as a head-to-head. The one remaining failure is `R4-wp-04` (WordPad zoom of exactly 200 %: the available slider positions give 196 % or 204 %).

An intermediate check of the 8 previously failed/related tasks only (`m15_r4_postfix_ours.jsonl`) scored 8/8 with 0 steals; it is not a rerun of all 30.

## 4. Regression: mix and strict equivalence

- **Background mix** (`r19_mix_bg.jsonl`, current build; seeds 101-135, 36 tasks per seed): 1260/1260 pass, 0 false_success, 0 wrong_target, 0 steals. "Pass" means the outcome matches the task's expected outcome, which includes 70 deliberate refusals (35 `ambiguous`, 35 `failed`); the other 1190 records are `verified_success` (1110) or `noop_verified` (80). Earlier builds gave the same 1260/1260 (`m12_mix_bg.jsonl`, `m15_mix_bg.jsonl`; summary of a third in `m5_d9_mix_bg_summary.json`).
- **Strict equivalence** (`r19_equiv_strict.jsonl.summary.json`): 4160 randomised resolves (8 runs x 520: WinForms and WPF fixtures, seeds 501-504), state mutated between resolves, every fast/cached answer compared with a full slow walk: **4160 resolves, 0 mismatches, 0 errors**.

## 5. Latency gate history (FAIL)

Gate: p95 <= 150 ms and p99 <= 350 ms over the background mix. Measured over all 1260 records (linear-interpolated percentiles) and over the 1190 verified records (nearest-rank, the definition used in the earlier release notes):

| Run (file) | p50 | p95 | p99 | verified-only p95 / p99 |
|---|---|---|---|---|
| current build (`r19_mix_bg.jsonl`) | 14.7 ms | 410.6 ms | 425.5 ms | 412.6 / 425.8 ms |
| `m12_mix_bg.jsonl` | 14.1 ms | 413.2 ms | 426.9 ms | 414.0 / 427.4 ms |
| `m15_mix_bg.jsonl` | 17.7 ms | 414.8 ms | 475.7 ms | 416.9 / 478.3 ms |
| `m5_d9_mix_bg_summary.json` (summary only) | 13.9 ms | 414.8 ms | 428.3 ms | (verified-only) |

The gate fails: p95/p99 are about 414/427 ms against 150/350 ms. The tail is set by the fixture's 400 ms delayed-state timer (tasks that wait for the state to change); p50 is 14-18 ms. This is the main reason the release is `rc2`.

## 6. Op::Stroke gate history (foreground drawing)

`Op::Stroke` is physical, foreground-only, lease-protected and hit-tested against the canvas. It reports success only if an independent PrintWindow pixel diff shows changed pixels inside the stroke's bounding box and none outside. Gate: `bench/r18_stroke_gate.py`, n=24 strokes.

| Run | strokes | negative (border) strokes | note |
|---|---|---|---|
| run 0 (`r18_stroke_gate_run0_fail.jsonl`) | **8/24 FAIL** | - | 16 steps ended `unknown` (stray pixel from the previous dab) |
| run 1 (`..._run1_pre_border_fix.jsonl`) | 24/24 | - | after pre-positioning the pointer + 250 ms wait |
| run 2 (`..._run2.jsonl`) | 24/24 | **2/4** | negative strokes at the canvas border exposed a hit-test bug |
| run 3 (`..._run3.jsonl`) | 24/24 | 4/4 | after the canvas-only hit-test fix |

All runs: 0 foreground steals. The fixes were made after seeing the failures, so run 3 validates the fixes, it is not an independent test. Verified at 96 DPI only.

**Showcase.** `docs/showcase/flower.png` is a flower drawn by Claude in MS Paint through the runtime on its first recorded attempt (148 turns, about 9 minutes). A second attempt failed (a stroke at client x=0 hit the Paint frame and resized the window; that is what exposed the border hit-test bug), and a third was not accepted. Recognisable, but neat only up to a point: off-centre, angular curves.

## 7. Known FAILs and unsupported classes

1. **Latency gate FAIL** (section 5): p95/p99 about 414/427 ms vs 150/350 ms.
2. **R4-wp-04, WordPad zoom of 200 %** still fails in the rerun: the slider positions give 196 % or 204 %.
3. **HTML `<select>` in Chrome in the background is unsupported** (no verified background route found; `m13_select_neg.jsonl`).
4. **Launching classic Calculator, Explorer and Settings steals the foreground** (the launch itself; control of an already running instance is not validated; `m13_calc_launch_routes.jsonl`, `m13_calc_ctrl.jsonl`).
5. **Background canvas drawing is unsupported**: Paint self-activates on background input, so that route was measured and rejected; drawing exists only as foreground `Op::Stroke`.
6. v5 CP95 lower bound 0.940 < 0.95; one machine, one Chrome build, 96 DPI, no multi-monitor/high-DPI matrix; elevated windows and games not validated.

## 8. Raw data and what was left out

`results/raw/` contains the files cited above, scrubbed: the user profile path is replaced by `%USERPROFILE%`, a host app listing and window titles of the host's own apps are replaced by `<redacted>` markers, nothing else is changed. Window and control names that are Russian are the Russian-locale UI names of Windows apps (for example Notepad is "Блокнот") and test strings used by the fixtures. Raw transcript directories (`*.raw/`, full model streams) and scratch files are not included. To regenerate any number, run the corresponding harness (`bench/README.md`) on your own machine; your numbers will differ with hardware and Windows build.
