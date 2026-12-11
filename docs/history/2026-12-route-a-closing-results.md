# Route A Closing Results: Spatial Caption Warnings, Skill Polish, and v3 Benchmark (2026-12-11)

This note records the Route A hardening pass executed on top of the merged AMX v2 evolution
(`2f552672`), covering `spatial.clearance` dynamic severity promotion, `AllowOverlap` waiver
parity, `animatix-scene` skill/template refinements, and a full traced five-task
[`ordinary-model-floor`](../../benchmarks/ordinary-model-floor/README.md) v3 benchmark
with independent zero-context blind visual review.

For the earlier P5 iteration baseline (`ffbb709b` → `76eda3f6`) and the deferred/dropped
extension verdicts, see [Part 5 iteration results](2026-12-p5-iteration-results.md) and
[exploratory extension experiments](2026-12-extension-experiments.md).

## Landed changes (`main` at `a5f793b7`)

| Workstream | Commit(s) | Scope |
| --- | --- | --- |
| Upstream AMX v2 integration | `2f552672` | Merged AMX v2 M1–M5 syntax/skill updates (`arr[*]`, multi-target `fade_in({...})`, dynamic `always` indexing) cleanly alongside Route A changes. |
| Spatial caption warning & opacity fix | `a5e9edb5`, `335bc9c9` | Promoted `spatial.clearance` `overlay-silhouette` (2D caption overlapping projected 3D actors) to `Warning` while keeping `solid-penetration` / `coplanar-depth` at `Info`; ranked caption conflicts ahead of `MAX_ISSUES` truncation; fixed `WaiverKind::AllowOverlap` to cover `spatial.clearance` and `transition.overlap`; multiplied `Space3D` descendant `SceneItem` opacities by enclosing `Space3D` ancestor opacity in [`facts.rs`](../../crates/animatix-cli/src/review/facts.rs) so hidden `Space3D` casts (`three-shadows.amx`) emit zero false warnings; updated [`audit.md`](../audit.md) and [`audit_p5_rules.rs`](../../crates/animatix-cli/tests/audit_p5_rules.rs). |
| Skill & template polish | `cbb7e02a`, `a5f793b7` | Added strict `--brief`-only discipline (never `cat` `receipt.json`), `Space3D` `--candidates` check, and full-res delivery inspection to [`SKILL.md`](../../.agents/skills/animatix-scene/SKILL.md); clarified `spatial.clearance` Warning vs Info + margin checks in [`3d-depth-and-clearance.md`](../../.agents/skills/animatix-scene/references/3d-depth-and-clearance.md); strengthened pre-dissolve fade-out and anchor continuity in [`transition-overlap.md`](../../.agents/skills/animatix-scene/references/transition-overlap.md); documented exact `Graph` + `BarChart` bar-center and padding math in [`layout-data-qa.md`](../../.agents/skills/animatix-scene/references/layout-data-qa.md); upgraded [`data-chart.amx`](../../.agents/skills/animatix-scene/assets/templates/data-chart.amx) and removed pin penetration from [`mechanism-3d.amx`](../../.agents/skills/animatix-scene/assets/templates/mechanism-3d.amx). |

Verification before the v3 benchmark rerun:
- `tools/ci/ci.sh gate scene-audit budget-audit canonical-audit`: all 37 canonical scenes passed with zero new warnings (`three-shadows.amx` clean).
- `python3 benchmarks/repair-rounds/run.py --verify-repeatability`: `repeatability: ok`, **12/12 convergence (100.00%)**, **75.00% actionability**, **2.0833 mean rounds**, `91.67%` first-round exposure, `46,226` brief bytes / `12,449` estimated tokens.

## `ordinary-model-floor` v1 → v2 → v3 (`codex-local`, traced + GPU deep audit + zero-context blind review)

Every v3 session ran in an isolated traced workspace with the self-contained 21-file skill
package (`escaping_relative_paths: 0`, `leaked_workspace_paths: 0`, zero repository file
reads verified in worker transcripts), evaluated with GPU-backed `animatix audit --tier deep`
(`gpu_unavailable: false`, `0` errors, `0` warnings across all 5 tasks), and judged by a fresh
zero-context reviewer inspecting staged PNGs only (including `4.5s` `mid_motion.png` for `04`,
exact `9.6s` `mid_transition.png` and `10.55s` `post_transition.png` for `05`, plus `out.png`
and `storyboard.png`).

| Metric | v1 | v2 (`76eda3f6`) | v3 (`a5f793b7` + Route A) | Delta (v2 → v3) |
| --- | ---: | ---: | ---: | ---: |
| `codex-local` first-pass usable | 2/5 | 2/5 | **2/5** | 0 |
| `audit_deep_gate` passed | 5/5 | 5/5 | **5/5** | 0 |
| `narrative_gate` passed | 2/5 | 3/5 | **4/5** | **+1** |
| `visual_review_gate` passed | 2/5 | 2/5 | **2/5** | 0 |
| `receipt.json` reads | unlogged | 1 (`268,300 B`) | **0 (`0 B`)** | **-1 (-268,300 B)** |
| `brief_only_compliant` | unlogged | 4/5 | **5/5 (100%)** | **+1** |
| Traced CLI stdout tokens | unlogged | 12,968 raw / 80,043 total | **27,588 total (20,772 net)** | **-65.5% total** |
| Mean audit rounds | 3.60 | 3.20 | 5.00 | +1.80 |

*(For reference, v2 also ran a `hydrogen-flash-lite` A/B test on `02_math_derivation` after P5:
default `0/1` at `1,329` tokens vs `--brief`-only `1/1` at `230` tokens. Those two single-task v2
runs are excluded from the uniform 5-task `codex-local` v3 [`baseline.json`](../../benchmarks/ordinary-model-floor/baseline.json). In v3, `6,816` of the `27,588` raw traced stdout tokens came from `25` `doctor` retries across tasks `01`/`03`/`04`/`05` caused by an initial `1.4.363.0` vs `1.4.341.0` Vulkan-loader path typo in the coordinator launch snippet.)*

### Per-task v3 outcomes and blind-review findings

| Task | v2 usable (rounds / total tok) | v3 usable (rounds / traced tok / net tok) | Gates (`N / A / V`) | Blind-review evidence |
| --- | --- | --- | --- | --- |
| `01_flow_2d` | **yes** (2 / 790) | no (2 / 1,436 / 673) | `P / P / F` | Causal four-stage pipeline (`Receive -> Queue -> Process -> Respond`) held cleanly, but visual review caught the `COMPLETE` connector label touching `Respond`'s left border, slightly mismatched stage-heading Y alignment, and tight bullet clearance in the footer pill. |
| `02_math_derivation` | **yes** (3 / 617) | **yes** (4 / 2,528 / 2,528) | `P / P / P` | Four equals-aligned AsciiMath limit steps for `d/dx (x^2) = 2x` with moving rail cursor and crisp takeaway hold. Zero overlaps, clipping, or notation errors. |
| `03_data_chart` | no (2 / 67,514) | **yes** (5 / 5,946 / 2,866) | `P / P / P` | **Turnaround from v2**: fixed off-center labels, gridline intersections, and card-edge collisions using exact `Graph` + `BarChart` geometry, and eliminated the `268,300 B` `receipt.json` read (`0` receipt reads). |
| `04_mechanism_3d` | no (5 / 1,020) | no (7 / 5,811 / 3,891) | `P / P / F` | **Narrative improved** (`F -> P`): 2D title and caption clear the 3D wind-turbine silhouette with zero overlap, and the author ran `--candidates` as instructed. Visual review caught stray disconnected diagonal struts in mid-air, an awkwardly merging vertical tower bar, downward blade sweep dipping below the plinth bottom, and a 3s static lead-in. |
| `05_multi_scene_transition` | no (4 / 10,102) | no (7 / 11,867 / 10,814) | `F / P / F` | Shared amber concentric anchor held solidly through `t_mid=9.6s` and `t_post=10.55s` without headline ghosting, and the 19.2s resting frame was crisp. However, holding Scene B's header and branch/card reveals until after `t_post` left `9.6s` with blank boxes and `10.55s` missing its title/caption. |

## Conclusions

1. **`--brief` discipline and chart guidance solved their targeted defects**: `receipt.json` reads
   dropped to **0/5** across the entire suite (`-65.5%` total tokens vs v2 even before
   discounting `doctor` retries), and `03_data_chart` turned around cleanly across all three gates.
2. **`spatial.clearance` caption warnings unblocked 3D legibility**: `04_mechanism_3d` kept all
   2D labels clear of the projected 3D assembly (`narrative_passed` reached **4/5**). Remaining
   failures in `04` (floating decorative struts, oversized rotor sweep) and `01`/`05` (connector-label
   clearance, delayed incoming Scene B headers across `t_mid`..`t_post`) are general authoring
   craft issues where pixel review caught what structural/deep audit does not measure.
