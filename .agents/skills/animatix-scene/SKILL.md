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
| Multi-scene / transitions | `references/transition-overlap.md`; verify with `animatix storyboard <file> --mode cuts --scene <Scene>` and `--mode cuts` |
| Narrated / launch video | `animatix init --template narrated` or `--from <SCRIPT.md>` (see Mode C in `../animatix-explainer/SKILL.md`), `animatix narration` (`voices`, `build`, `audition`, `retake`, `normalize`), `animatix render -o *.srt/*.vtt/*.m4a`, `#voice@marker` cues |

Prefer the **built-in standard library** (`import "std/layout"`, `"std/diagram"`, `"std/media"`, `"std/fx"`; customize locally with `animatix eject std/<module>`). Read `references/components-cheatsheet.md` and `references/actors-cheatsheet.md` for `std/*`, `assets/layout-kit.amx`, built-in actors, and coordinate/clipping conventions. Open on demand: `properties-cheatsheet.md` for property types, enum variants, and `[AS]/[I]` flags; `effects-cheatsheet.md` for `Filter` post-processing & backdrop stages; `stdlib-cheatsheet.md` for built-in math, `phys::`, `stats::`, `curve::`, and timeline signatures; `geometry-and-clearance.md` for attachments, icons and flat clearance; `3d-depth-and-clearance.md` for z separation, orbit-safe captions and linkage sweeps; `math-notation.md` for AsciiMath and `@term{...}`; `transition-overlap.md` for cross-dissolve midpoints; `layout-data-qa.md` for charts, readouts and state by color; `colors.md` for themes, appearances, and `theme.color.*` tokens; `engine-essentials.md` for `config` keys, timing, `evolve`, and visibility; `acceptance-card.md` for fragile claims.

**When to extract a component:** Hand off to `animatix-component` when an object will be reused across multiple scenes or needs its own public property/export contract; keep one-off helpers local inside the scene file.

## Execution backend (MCP-first, CLI fallback)

When the `animatix` MCP server is connected, keep the authoring and verification loop inside MCP and fall back to CLI only for heavy disk/delivery steps:

- **Inspect state & specs:** Call `get_studio_state` first (if `is_dirty: true`, call `check_scene(include_source: true)` or read `animatix://studio/active-source` before patching so you never patch stale disk text). Call `lookup_spec()` once (default `topic: "syntax-card"`) plus at most one matching template before writing your first draft—do **not** dump all spec topics up front or also read the duplicate local `references/*-cheatsheet.md`, `colors.md`, or `engine-essentials.md` files when MCP is connected; only query other `lookup_spec` topics with a targeted `filter` when you need an unfamiliar actor/property or hit a compile error, and only open local `references/` for workflow/craft guides (`geometry-and-clearance.md`, `3d-depth-and-clearance.md`, `transition-overlap.md`, `layout-data-qa.md`, `acceptance-card.md`).
- **Edit safely:** Use `replace_scene` (also creates new `.amx` files) or `apply_patch` for targeted edits—both enforce compile-before-commit and narration-anchor protection, with single-step Ctrl+Z undo and auto-seek in Live Studio.
- **Check & audit:** `replace_scene` and `apply_patch` automatically return zero-GPU `audit.brief` + `source_sha256` on commit. Call `check_scene()` directly when re-checking without editing (audits by default; pass `include_source: true` to read unsaved Live Studio buffers, `candidates: true` for `Space3D` scenes, `scene: "<NAME>"` for single-chapter checks, or `entry_path: "<main.amx>"` after editing an imported module).
- **Visual check:** Call `inspect_visual(mode: "storyboard")` (samples semantic beats automatically) or `inspect_visual(mode: "frame", time_sec: <t>, max_width: 1920)` for full-resolution key-frame verification (add `format: "png"` and `output_path` when you need a lossless PNG for blind review); use `seek_preview` to scrub Live Studio.
- **Use CLI when needed:** `animatix audit --run-dir <dir> --format brief` (multi-round `best_round.source_snapshot` rollback and `crops/`), `--verify-frames <plan.json>`, `animatix storyboard --mode cuts|animatic`, `animatix narration`, `animatix init`/`eject`, `animatix fmt`, and final `animatix render` exports.

## Stage 0 — zero-probe start

Do not idle-run `animatix doctor`, `animatix --help`, or read engine source. Pick the matching template by scene type and write the first `.amx` draft directly.
- Run `animatix doctor --format json` only when a render step fails for a missing adapter or environment.
- If a CLI flag or syntax version mismatch occurs, running `animatix --version` or `animatix <subcommand> --help` to verify installed capabilities is permitted.

## Stage 1–2 — audit loop

Immediately run:

```sh
animatix audit <scene.amx> --format brief
```

Read ONLY the `--format brief` JSON stdout (plus `storyboard.png` and any `crops/` paths named in `anchors` when `--run-dir <dir>` is passed). Bare `animatix audit --format brief` writes no files on disk; pass `--run-dir <dir>` whenever you need `storyboard.png`, `crops/`, or multi-round rollback snapshots (`best_round.source_snapshot`), or pass `--storyboard <png>` / `--evidence <dir>` individually. Never `cat`, open, or dump `receipt.json` or full `--format json` audit output; one full `receipt.json` can exceed 250 KB / 65k tokens. Always check `next_action` in the brief JSON (including `"rollback_best_round"`).

For any `Space3D` scene, run once:

```sh
animatix audit <scene.amx> --candidates --format brief
```

This catches Info-level solid penetration and coplanar faces; 2D-caption-over-3D overlaps already emit Warnings in the default `--format brief` pass.

Short-circuit static build errors first: while `failed_stage` is `"build"`, fix the reported source and rerun. Once static checks pass, inspect only the returned `storyboard.png` and, on demand, `crops/` from the returned paths. Never dump raw logs. Judge the actual paint against the approved beat.

## Stage 3 — repair, rollback and blind review

- **Bounded repair:** Track each persistent finding by `(code, target)`. Allow at most 2 focused fix rounds per persistent issue; if it still fails, report it instead of thrashing.
- **Rollback on regression:** Keep the best round. When `next_action` is `"rollback_best_round"` (or a new Error appears / total defects worsen versus `best_round`), restore from `best_round.source_snapshot`. Note that `best_round.source_snapshot` is a **directory** (`round-N/source_snapshot/`), so copy the `.amx` files back by their relative paths rather than treating it as a single file.
- **No blind waivers:** Never insert `// layout: allow-overlap`, `// layout: allow-overflow`, or other `allow-*` waiver comments just to silence audit unless the overlap/overflow is visually verified as intentional and explicitly approved by the human.
- **Blind review:** For a key explanatory frame, follow the First-look check protocol in `../animatix-explainer/references/internal-review.md` (fresh multimodal reviewer, rendered PNG(s) only, neutral question, record answer before comparing). If the runtime cannot spawn an isolated multimodal reviewer, report `blind review pass: skipped (no isolated multimodal reviewer)`.
- **Exact frame verification:** When exact frame timing or integrity matters, run:

```sh
animatix audit <scene.amx> --verify-frames <plan.json> --run-dir <dir> --format brief
```

## Delivery

Format the final source before exporting (skip when working purely via MCP if `animatix` CLI is not on `PATH`):

```sh
animatix fmt <scene.amx>
```

Export final media according to format:
- **Static image (PNG/WebP/JPG):** `animatix render <scene.amx> --at <rest_s> -o <output.png>` — always pass `--at <rest_s>` (the default `--at 0s` renders t=0, where delayed entrants are still hidden!). Omit `-o` to write sibling `<stem>_<t>s.png` beside the input.
- **Animated GIF:** `animatix render <scene.amx> --preset article-gif --poster-time <rest_s> -o <output.gif>` — exports `960×540` @ 12 fps delta GIF + resting-frame PNG poster.
- **Video (MP4/WebM/MOV):** `animatix render <scene.amx> -o <output.mp4>` (multi-chapter compositions use `--incremental=auto` by default, caching under `<cache_dir>/chapters`). If FFmpeg is missing, run `animatix doctor` or install via `animatix doctor --install -y`.
- **Theme/appearance override:** add `--theme <studio|paper|chalk|blueprint|custom> --appearance <dark|light|auto>` to export light and dark variants from one source.
- **Full-resolution visual check:** Before concluding, inspect a full-resolution frame at the key beat (`animatix render <scene.amx> --at <key_t> -o <check.png>`), not just the smaller storyboard contact sheet.

Report the **audit pass**, **visual review pass**, and **blind review pass** separately. Any visual or blind check not executed is `skipped`, never `passed`. Never dump intermediate logs.
