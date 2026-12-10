# Part 5 Iteration Results: Validation, Audit Hints, Reference Cards, and Traced Benchmark (2026-12-10)

This page records the follow-up implementation and empirical re-measurement of the
**Adopt** recommendations from [exploratory extension experiments](2026-12-extension-experiments.md),
executed on top of `a19836ec` across commits `595b4617` through the v2 baseline refresh.
Offline single-file HTML delivery remains **Deferred** and `animatix skill install` remains
**Dropped** for this cycle.

## Landed changes

| Workstream | Commit(s) | Scope |
| --- | --- | --- |
| Linux source snapshot fix + history index | `a19836ec` | Added `"xtask"` to `SOURCE_DIRS` in `tools/release/native/linux/source-package.py` so `native-package-tests` passes in CI; indexed prior December reports. |
| Math AsciiMath/LaTeX validation | `595b4617` | Rejected LaTeX `\<cmd>` outside `"..."`/`text(...)` and LaTeX `_{...}`/`^{...}` script braces with AsciiMath replacements in `crates/animatix-text/src/math/`; preserved ordinary `Text(...)` literals and `@term{...}` highlights. |
| Audit rules + machine opacity hint | `ccf36e93`, `37f30972` | Added machine-actionable `add_reveal` `FixHint` to `actor.opacity-never-positive`; added transition midpoint sampling and `transition.overlap` (`Warning`); added public `Timeline::spatial_actor_box` and `spatial.clearance` (`Info`); updated `docs/audit.md` and `repair-rounds`. |
| Targeted scene reference cards | `c1d4458d`, `2ee3be41` | Added `.agents/skills/animatix-scene/references/math-notation.md`, `3d-depth-and-clearance.md` (with `--candidates` note), and `transition-overlap.md`; expanded `acceptance-card.md` and updated `SKILL.md` routing (`21` total files in `.agents/skills/`, `0` external `../../../` links). |
| Trace-enabled OMF harness | `55ddf998` | Added `package --trace` / `prepare-prompts --trace` stdlib wrapper (`ANIMATIX_TRACE_DISABLE=1` during harness eval), `receipt.json` read attribution in `evaluate`, and `## Trace Summary` in `aggregate`. |

## Repair-rounds before vs after

All runs executed deterministically with `--verify-repeatability` (`repeatability: ok`):

| Metric | v1 (`ffbb709b`) | v2 (`37f30972`) | Delta |
| --- | ---: | ---: | ---: |
| Total cases | 12 | 12 | - |
| First-round exposure rate | 91.67% | 91.67% | 0.00% |
| Late discovery rate | 0.00% | 0.00% | 0.00% |
| Rule actionability rate | 66.67% | **75.00%** | **+8.33%** |
| Message-derived repairs | 3 | 3 | 0 |
| Convergence rate | 91.67% (11/12) | **100.00% (12/12)** | **+8.33%** |
| Mean convergence rounds | 2.0909 | **2.0833** | -0.0076 |
| Total brief bytes / est. tokens | 44,320 B / 12,029 | 46,226 B / 12,449 | +1,906 B / +420 |

Adding `FixHint` (`kind: "add_reveal"`) on `actor.opacity-never-positive` and teaching
`benchmarks/repair-rounds/run.py` to insert the reveal inside the declaring keyframe resolved
`opacity_never_positive_06` cleanly in 2 rounds, bringing deterministic repair convergence to 12/12.

## Ordinary-model-floor before vs after (GPU deep audit + zero-context blind review)

Every v2 run used the traced isolated 21-file skill package under `/tmp/omf-run-v2/`,
evaluated with GPU-backed `animatix audit --tier deep` (`gpu_unavailable: false`, `0` errors,
`0` warnings on all 7 runs) plus strict zero-context blind review on staged PNGs only
(including a `4.1s` mid-motion pose for `04_mechanism_3d` and exact `3.65s` dissolve
midpoint for `05_multi_scene_transition`):

### Math (`02_math_derivation`) turnaround and A/B token attribution

| Run | Audit deep | Narrative | Visual | First-pass usable | Rounds | Traced CLI tokens | Receipt reads | Total tokens |
| --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: |
| v1 `codex-local` | `passed` | `failed` | `failed` | no | 5 | n/a | unlogged | 1,692 |
| v2 `codex-local` | `passed` | `passed` | `passed` | **yes** | 3 | 617 | 0 (0 B) | **617** |
| v1 `hydrogen-flash-lite` | `passed` | `failed` | `failed` | no | 3 | n/a | unlogged | 54,739 |
| v2 `hydrogen-flash-lite` (default) | `passed` | `failed` | `failed` | no | 5 | 1,329 | 0 (0 B) | **1,329** |
| v2 `hydrogen-flash-lite-brief-only` | `passed` | `passed` | `passed` | **yes** | 1 | 230 | 0 (0 B) | **230** |

All three v2 `02_math_derivation` runs read `references/math-notation.md` and emitted valid
AsciiMath (`frac(...)`, `lim_(h->0)`) with zero raw LaTeX backslashes or curly braces.
Default `hydrogen-flash-lite` still failed visual/narrative review due to a `@root` highlight
box overlapping the denominator above (`4a^2`) and its takeaway fading in only at `7.5s`.

On the token-outlier mechanism:
- Checking `hydrogen-flash-lite` round 5 on disk measured a full visual `receipt.json` at
  **83,557 bytes** (~20,890 tokens), while `--brief` audit stdout was **818–1,312 bytes**
  (205–328 tokens) per round — an **~64x–102x** reduction per round. Neither `flash_lite`
  transcript in v2 opened `receipt.json` contents (`1,329` and `230` tokens vs v1 `54,739`).
- Conversely, in v2 `codex-local/03_data_chart` legitimately read `audit-final/round-1/receipt.json`
  (**268,300 bytes**, verified in worker transcript), jumping its observable token cost from
  **439 CLI stdout tokens** to **67,514 tokens** (82.7% of all 81,602 v2 tokens) — directly
  confirming the single-receipt-read spike mechanism in live traces.

### Full `codex-local` v1 vs v2 matrix

(`hydrogen-flash` v1 `2/2` on `01_flow_2d` and `03_data_chart` was not re-run in v2.)

| Task | v1 first-pass usable (rounds / tokens) | v2 first-pass usable (rounds / traced / total tokens) | v2 blind-review summary |
| --- | --- | --- | --- |
| `01_flow_2d` | **yes** (2 / 493) | **yes** (2 / 790 / 790) | Clean staged pipeline, directional arrows, and hold. |
| `02_math_derivation` | no (5 / 1,692) | **yes** (3 / 617 / 617) | Clean 4-step `d/dx x^2` AsciiMath derivation and takeaway. |
| `03_data_chart` | **yes** (3 / 1,492) | no (2 / 439 / 67,514) | Narrative passed; visual failed due to off-center bar labels overhanging bars, label crossing `90` gridline, cramped title/axis margins, and one `268,300 B` `receipt.json` read. |
| `04_mechanism_3d` | no (4 / 1,006) | no (5 / 1,020 / 1,020) | 2D caption collision over mounting block (`10T IDLER . 8T OUTPUT`), lower-bolt penetration, clipped baseplate corner, gear-tooth Z occlusion; agent ran `--brief` without `--candidates`, leaving `spatial.clearance` Info findings unseen. |
| `05_multi_scene_transition` | no (4 / 1,117) | no (4 / 10,102 / 10,102) | `transition.overlap` caught initial round-1 headline bounds collision (`4,406 B` brief down to `818 B`), but `3.65s` midpoint still showed half-opacity dual-scene ghosting, transient anchor ring dropout (`4.35s`), and unbalanced Scene B framing. |

Aggregate `codex-local` stayed **2/5** `firstPassUsable` (`mean_rounds` improved `3.60` -> `3.20`;
`narrative_passed` improved `2/5` -> `3/5`). Across all 7 v2 runs, deep audit still passed **7/7**
while blind visual review passed **3/7**, reinforcing that automated audit remains necessary
but insufficient without pixel inspection.

## Remaining honest gaps and next levers

1. **`spatial.clearance` visibility**: Kept at `Info` because `canonical-audit` has intentional
   embedded assemblies, so default `audit --brief` hides it unless `--candidates` is passed.
   Promoting strictly non-ancestor `caption_overlap` (2D `Text` colliding with `Space3D`
   projected bounds) to `Warning` or passing `--candidates` automatically for `Space3D` scenes
   would surface caption collisions without breaking canonical scenes.
2. **Chart and transition aesthetics**: `03_data_chart` failed on label centering/padding around
   author-placed value text, and `05_multi_scene_transition` showed that disjoint title placement
   alone does not stop mid-dissolve visual clutter without explicit pre-transition fade-out of
   outgoing text.
3. **`receipt.json` Discipline**: Harness tracing caught `codex-local/03_data_chart` reading a
   `268,300 B` receipt even when `--brief` was available; continuing `--brief`-only discipline
   cuts audit context overhead by >95%.
