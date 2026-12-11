---
name: animatix-scene
description: Write, revise, or verify Animatix AMX scenes from a settled brief or approved storyboard. Use for scene composition, cue timing, component integration and visual QA of a scene.
metadata:
  version: "0.10.0"
---

# Animatix scene

Preserve the approved claim, timing, format and unrelated behavior. This is a production state machine, not a manual: pick a template, audit, repair, deliver.

## Routing
| Scene type | Start from |
| --- | --- |
| 2D process or flow | `assets/templates/flow-2d.amx` |
| Math derivation | `assets/templates/math-derivation.amx` |
| 3D mechanism | `assets/templates/mechanism-3d.amx` |
| Data chart | `assets/templates/data-chart.amx` |

Read `references/components-cheatsheet.md` for component and primitive signatures. Open on demand: `geometry-and-clearance.md` for attachments, icons and flat clearance; `3d-depth-and-clearance.md` for z separation, orbit-safe captions and linkage sweeps; `math-notation.md` for AsciiMath and `@term{...}`; `transition-overlap.md` for cross-dissolve midpoints; `layout-data-qa.md` for charts, readouts and state by color; `colors.md` for color syntax; `engine-essentials.md` for timing and visibility; `acceptance-card.md` for fragile claims. Use `animatix-component` for a reusable object shared across scenes.

## Stage 0 — zero-probe start
Do not idle-run `animatix doctor`, `animatix --help`, or read engine source. Pick the matching template by scene type and write the first `.amx` draft directly. Run `animatix doctor --format json` only when a render step fails for a missing adapter or environment.

## Stage 1–2 — audit loop
Immediately run:

`animatix audit <scene.amx> --brief --run-dir <dir>`

Read ONLY the `--brief` JSON stdout, `storyboard.png`, and any `crops/` paths named in `anchors`. Never `cat`, open, or dump `receipt.json` or non-`--brief` full audit JSON; one full `receipt.json` can exceed 250 KB / 65k tokens.

For any `Space3D` scene, run once:

`animatix audit <scene.amx> --candidates --brief --run-dir <dir>`

This catches Info-level solid penetration and coplanar faces; 2D-caption-over-3D overlaps already emit Warnings in the default `--brief` pass.

Short-circuit static build errors first: while `failed_stage` is `"build"`, fix the reported source and rerun. Once static checks pass, inspect only the returned `storyboard.png` and, on demand, `crops/` from the returned paths. Never dump raw logs. Judge the actual paint against the approved beat.

## Stage 3 — repair, rollback and blind review
Track each persistent finding by `(code, target)`. Allow at most 2 focused fix rounds per persistent issue; if it still fails, report it instead of thrashing. Keep the best round. If a new Error appears or total defects worsen versus `best_round`, restore `best_round.source_snapshot` before continuing.

For a key explanatory frame, run a clean-context independent blind review: give a fresh reviewer only the rendered PNG(s) and neutral comprehension questions. Do not provide the `.amx`, script or expected answer. Record the answer before comparing it with the intent.

When exact frame timing or integrity matters, run:

`animatix audit <scene.amx> --verify-frames <plan.json> --run-dir <dir> --brief`

## Delivery
Export final media with:

`animatix render <scene.amx> -o <output>`

Inspect the final rendered `animatix render <scene.amx> -o <output>` image at full delivery resolution, not just the smaller storyboard contact sheet, before concluding.

Report the **audit pass**, **visual review pass** and **blind review pass** separately. Any visual or blind check not executed is `skipped`, never `passed`. Never dump intermediate logs.
