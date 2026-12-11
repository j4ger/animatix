# Ordinary Model Floor Baseline

`firstPassUsable` requires the narrative gate, deep audit gate, and an independent visual-review verdict to all pass. A skipped visual review is not a pass.

## Model Matrix

| model | tasks_total | first_pass_usable | audit_deep_passed | narrative_passed | visual_passed | visual_skipped | mean_rounds | total_tokens |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| codex-local | 5 | 2 | 5 | 4 | 2 | 0 | 5.00 | 0 |

## Failure Clusters

| cluster | count | models | tasks |
|---|---:|---|---|
| narrative_incomplete | 1 | codex-local | 05_multi_scene_transition |
| visual_review_failed | 2 | codex-local | 01_flow_2d, 04_mechanism_3d |

## Per-Task Detail

Gate cells use `passed`, `failed`, or `skipped` explicitly; `skipped` never contributes to `firstPassUsable`.

| model | task | narrative | audit_deep | visual_review | first_pass_usable | failure_cluster | rounds | tokens |
|---|---|---|---|---|---|---|---:|---:|
| codex-local | 01_flow_2d | `passed` | `passed` | `failed` | no | visual_review_failed | 2 | 0 |
| codex-local | 02_math_derivation | `passed` | `passed` | `passed` | yes | none | 4 | 0 |
| codex-local | 03_data_chart | `passed` | `passed` | `passed` | yes | none | 5 | 0 |
| codex-local | 04_mechanism_3d | `passed` | `passed` | `failed` | no | visual_review_failed | 7 | 0 |
| codex-local | 05_multi_scene_transition | `failed` | `passed` | `failed` | no | narrative_incomplete | 7 | 0 |

## Totals

- Models: 1
- Tasks per model: 5
- Runs: 5
- First-pass usable: 2
- Rounds: 25
- Tokens: 0

## Trace Summary

| model | task | commands | audit_calls | brief_calls | non_brief_calls | traced_stdout_tokens | receipt_reads | receipt_read_bytes | brief_only_compliant |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|
| codex-local | 01_flow_2d | 9 | 2 | 2 | 0 | 1436 | 0 | 0 | yes |
| codex-local | 02_math_derivation | 12 | 7 | 7 | 0 | 2528 | 0 | 0 | yes |
| codex-local | 03_data_chart | 23 | 5 | 5 | 0 | 5946 | 0 | 0 | yes |
| codex-local | 04_mechanism_3d | 19 | 7 | 7 | 0 | 5811 | 0 | 0 | yes |
| codex-local | 05_multi_scene_transition | 35 | 7 | 7 | 0 | 11867 | 0 | 0 | yes |
