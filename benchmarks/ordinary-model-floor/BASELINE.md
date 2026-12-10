# Ordinary Model Floor Baseline

`firstPassUsable` requires the narrative gate, deep audit gate, and an independent visual-review verdict to all pass. A skipped visual review is not a pass.

## Model Matrix

| model | tasks_total | first_pass_usable | audit_deep_passed | narrative_passed | visual_passed | visual_skipped | mean_rounds | total_tokens |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| codex-local | 5 | 2 | 5 | 3 | 2 | 0 | 3.20 | 80043 |
| hydrogen-flash-lite | 1 | 0 | 1 | 0 | 0 | 0 | 5.00 | 1329 |
| hydrogen-flash-lite-brief-only | 1 | 1 | 1 | 1 | 1 | 0 | 1.00 | 230 |

## Failure Clusters

| cluster | count | models | tasks |
|---|---:|---|---|
| narrative_incomplete | 3 | codex-local, hydrogen-flash-lite | 02_math_derivation, 04_mechanism_3d, 05_multi_scene_transition |
| visual_review_failed | 1 | codex-local | 03_data_chart |

## Per-Task Detail

Gate cells use `passed`, `failed`, or `skipped` explicitly; `skipped` never contributes to `firstPassUsable`.

| model | task | narrative | audit_deep | visual_review | first_pass_usable | failure_cluster | rounds | tokens |
|---|---|---|---|---|---|---|---:|---:|
| codex-local | 01_flow_2d | `passed` | `passed` | `passed` | yes | none | 2 | 790 |
| codex-local | 02_math_derivation | `passed` | `passed` | `passed` | yes | none | 3 | 617 |
| codex-local | 03_data_chart | `passed` | `passed` | `failed` | no | visual_review_failed | 2 | 67514 |
| codex-local | 04_mechanism_3d | `failed` | `passed` | `failed` | no | narrative_incomplete | 5 | 1020 |
| codex-local | 05_multi_scene_transition | `failed` | `passed` | `failed` | no | narrative_incomplete | 4 | 10102 |
| hydrogen-flash-lite | 02_math_derivation | `failed` | `passed` | `failed` | no | narrative_incomplete | 5 | 1329 |
| hydrogen-flash-lite-brief-only | 02_math_derivation | `passed` | `passed` | `passed` | yes | none | 1 | 230 |

## Totals

- Models: 3
- Tasks per model: 5
- Runs: 7
- First-pass usable: 3
- Rounds: 22
- Tokens: 81602

## Trace Summary

| model | task | commands | audit_calls | brief_calls | non_brief_calls | traced_stdout_tokens | receipt_reads | receipt_read_bytes | brief_only_compliant |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|
| codex-local | 01_flow_2d | 8 | 2 | 2 | 0 | 790 | 0 | 0 | yes |
| codex-local | 02_math_derivation | 5 | 3 | 3 | 0 | 617 | 0 | 0 | yes |
| codex-local | 03_data_chart | 7 | 2 | 2 | 0 | 439 | 1 | 268300 | no |
| codex-local | 04_mechanism_3d | 10 | 5 | 5 | 0 | 1020 | 0 | 0 | yes |
| codex-local | 05_multi_scene_transition | 28 | 4 | 4 | 0 | 10102 | 0 | 0 | yes |
| hydrogen-flash-lite | 02_math_derivation | 7 | 5 | 5 | 0 | 1329 | 0 | 0 | yes |
| hydrogen-flash-lite-brief-only | 02_math_derivation | 2 | 1 | 1 | 0 | 230 | 0 | 0 | yes |
