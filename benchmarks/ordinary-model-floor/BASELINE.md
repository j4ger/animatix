# Ordinary Model Floor Baseline

`firstPassUsable` requires the narrative gate, deep audit gate, and an independent visual-review verdict to all pass. A skipped visual review is not a pass.

## Model Matrix

| model | tasks_total | first_pass_usable | audit_deep_passed | narrative_passed | visual_passed | visual_skipped | mean_rounds | total_tokens |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| codex-local | 5 | 2 | 5 | 2 | 2 | 0 | 3.60 | 5800 |
| hydrogen-flash | 2 | 2 | 2 | 2 | 2 | 0 | 2.50 | 1260 |
| hydrogen-flash-lite | 1 | 0 | 1 | 0 | 0 | 0 | 3.00 | 54739 |

## Failure Clusters

| cluster | count | models | tasks |
|---|---:|---|---|
| narrative_incomplete | 4 | codex-local, hydrogen-flash-lite | 02_math_derivation, 04_mechanism_3d, 05_multi_scene_transition |

## Per-Task Detail

Gate cells use `passed`, `failed`, or `skipped` explicitly; `skipped` never contributes to `firstPassUsable`.

| model | task | narrative | audit_deep | visual_review | first_pass_usable | failure_cluster | rounds | tokens |
|---|---|---|---|---|---|---|---:|---:|
| codex-local | 01_flow_2d | `passed` | `passed` | `passed` | yes | none | 2 | 493 |
| codex-local | 02_math_derivation | `failed` | `passed` | `failed` | no | narrative_incomplete | 5 | 1692 |
| codex-local | 03_data_chart | `passed` | `passed` | `passed` | yes | none | 3 | 1492 |
| codex-local | 04_mechanism_3d | `failed` | `passed` | `failed` | no | narrative_incomplete | 4 | 1006 |
| codex-local | 05_multi_scene_transition | `failed` | `passed` | `failed` | no | narrative_incomplete | 4 | 1117 |
| hydrogen-flash | 01_flow_2d | `passed` | `passed` | `passed` | yes | none | 1 | 250 |
| hydrogen-flash | 03_data_chart | `passed` | `passed` | `passed` | yes | none | 4 | 1010 |
| hydrogen-flash-lite | 02_math_derivation | `failed` | `passed` | `failed` | no | narrative_incomplete | 3 | 54739 |

## Totals

- Models: 3
- Tasks per model: 5
- Runs: 8
- First-pass usable: 4
- Rounds: 26
- Tokens: 61799
