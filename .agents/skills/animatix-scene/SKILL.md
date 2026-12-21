---
name: animatix-scene
description: Write, revise, or verify Animatix AMX scenes from a settled brief or approved storyboard. Use for scene composition, cue timing, component integration and visual QA of a scene.
metadata:
  version: "0.11.0"
---

# Animatix scene

Preserve the approved claim, timing, format and unrelated behavior. This is a production state machine, not a manual: pick a template, audit, repair, deliver.

## Routing

| Scene type | Start from / route |
| --- | --- |
| 2D process or flow | `assets/templates/flow-2d.amx` |
| Math derivation | `assets/templates/math-derivation.amx` |
| 3D mechanism | `assets/templates/mechanism-3d.amx` |
| Data chart | `assets/templates/data-chart.amx` |
| Multi-scene / transitions | `references/transition-overlap.md`; verify with `animatix storyboard <file> --transition-from <Scene>` and `--cuts` |
| Narrated / launch video | `animatix init --template narrated` (see Mode C in `../animatix-explainer/SKILL.md`), `animatix narration` (`voices`, `build`, `audition`, `retake`, `normalize`, `subtitles`, `audio`), `#voice@marker` cues |

Prefer the **built-in standard library** (`import "std/layout"`, `"std/diagram"`, `"std/media"`, `"std/fx"`; customize locally with `animatix eject std/<module>`). Read `references/components-cheatsheet.md` and `references/actors-cheatsheet.md` for `std/*`, `assets/layout-kit.amx`, built-in actors, and coordinate/clipping conventions. Open on demand: `properties-cheatsheet.md` for property types, enum variants, and `[AS]/[I]` flags; `effects-cheatsheet.md` for `Filter` post-processing & backdrop stages; `stdlib-cheatsheet.md` for built-in math, `phys::`, `stats::`, `curve::`, and timeline signatures; `geometry-and-clearance.md` for attachments, icons and flat clearance; `3d-depth-and-clearance.md` for z separation, orbit-safe captions and linkage sweeps; `math-notation.md` for AsciiMath and `@term{...}`; `transition-overlap.md` for cross-dissolve midpoints; `layout-data-qa.md` for charts, readouts and state by color; `colors.md` for themes, appearances, and `theme.color.*` tokens; `engine-essentials.md` for `config` keys, timing, `evolve`, and visibility; `acceptance-card.md` for fragile claims.

**When to extract a component:** Hand off to `animatix-component` when an object will be reused across multiple scenes or needs its own public property/export contract; keep one-off helpers local inside the scene file.

## Stage 0 — zero-probe start

Do not idle-run `animatix doctor`, `animatix --help`, or read engine source. Pick the matching template by scene type and write the first `.amx` draft directly.
- Run `animatix doctor --format json` only when a render step fails for a missing adapter or environment.
- If a CLI flag or syntax version mismatch occurs, running `animatix --version` or `animatix <subcommand> --help` to verify installed capabilities is permitted.

## Stage 1–2 — audit loop

Immediately run:

```sh
animatix audit <scene.amx> --brief --run-dir <dir>
```

Read ONLY the `--brief` JSON stdout, `storyboard.png`, and any `crops/` paths named in `anchors`. Never `cat`, open, or dump `receipt.json` or non-`--brief` full audit JSON; one full `receipt.json` can exceed 250 KB / 65k tokens. Always check `next_action` in the `--brief` JSON (including `"rollback_best_round"`).

For any `Space3D` scene, run once:

```sh
animatix audit <scene.amx> --candidates --brief --run-dir <dir>
```

This catches Info-level solid penetration and coplanar faces; 2D-caption-over-3D overlaps already emit Warnings in the default `--brief` pass.

Short-circuit static build errors first: while `failed_stage` is `"build"`, fix the reported source and rerun. Once static checks pass, inspect only the returned `storyboard.png` and, on demand, `crops/` from the returned paths. Never dump raw logs. Judge the actual paint against the approved beat.

## Stage 3 — repair, rollback and blind review

- **Bounded repair:** Track each persistent finding by `(code, target)`. Allow at most 2 focused fix rounds per persistent issue; if it still fails, report it instead of thrashing.
- **Rollback on regression:** Keep the best round. When `next_action` is `"rollback_best_round"` (or a new Error appears / total defects worsen versus `best_round`), restore from `best_round.source_snapshot`. Note that `best_round.source_snapshot` is a **directory** (`round-N/source_snapshot/`), so copy the `.amx` files back by their relative paths rather than treating it as a single file.
- **No blind waivers:** Never insert `// layout: allow-overlap`, `// layout: allow-overflow`, or other `allow-*` waiver comments just to silence audit unless the overlap/overflow is visually verified as intentional and explicitly approved by the human.
- **Blind review:** For a key explanatory frame, follow the First-look check protocol in `../animatix-explainer/references/internal-review.md` (fresh multimodal reviewer, rendered PNG(s) only, neutral question, record answer before comparing). If the runtime cannot spawn an isolated multimodal reviewer, report `blind review pass: skipped (no isolated multimodal reviewer)`.
- **Exact frame verification:** When exact frame timing or integrity matters, run:

```sh
animatix audit <scene.amx> --verify-frames <plan.json> --run-dir <dir> --brief
```

## Delivery

Format the final source before exporting:

```sh
animatix fmt <scene.amx>
```

Export final media according to format:
- **Static image (PNG/WebP):** `animatix render image <scene.amx> --time <rest_s> -o <output.png>` (or `animatix render <scene.amx> --time <rest_s> -o <output.png>`) — always pass `--time <rest_s>` (the default `--time 0.0` renders t=0, where delayed entrants are still hidden!).
- **Animated GIF:** `animatix render gif <scene.amx> --export-preset article-gif --poster-time <rest_s> -o <output.gif>` — exports `960×540` @ 12 fps delta GIF + resting-frame PNG poster.
- **Video (MP4/WebM/MOV):** `animatix render video <scene.amx> -o <output.mp4>` (add `--incremental` for multi-chapter compositions to re-render only changed chapters). If FFmpeg is missing, check `animatix setup ffmpeg --status` or install via `animatix setup ffmpeg -y`.
- **Theme/appearance override:** add `--theme <studio|paper|chalk|blueprint> --appearance <dark|light|auto>` to export light and dark variants from one source.
- **Full-resolution visual check:** Before concluding, inspect a full-resolution frame at the key beat (`animatix render image <scene.amx> --time <key_t> -o <check.png>`), not just the smaller storyboard contact sheet.

Report the **audit pass**, **visual review pass**, and **blind review pass** separately. Any visual or blind check not executed is `skipped`, never `passed`. Never dump intermediate logs.
