---
name: animatix-scene
description: Write, revise, or verify Animatix AMX scenes from a settled brief or approved storyboard. Use for scene composition, cue timing, component integration and visual QA of a scene.
metadata:
  version: "0.12.0"
---

# Animatix scene

Preserve the approved claim, timing, format and unrelated behavior. This is a production state machine, not a manual: pick a template, edit, audit, visually inspect, repair, deliver.

## Routing

| Scene type | Start from / route |
| --- | --- |
| 2D process or flow | `assets/templates/flow-2d.amx` |
| Math derivation | `assets/templates/math-derivation.amx` |
| 3D mechanism | `assets/templates/mechanism-3d.amx` |
| Data chart | `assets/templates/data-chart.amx` |
| Multi-scene / transitions | `references/transition-overlap.md`; verify with `animatix storyboard <file> --mode cuts --scene <Scene>` and `--mode cuts` |
| Narrated / launch video | `animatix init --template narrated` or `--from <SCRIPT.md>` (see Mode C in `../animatix-explainer/SKILL.md`), `animatix narration` (`voices`, `build`, `audition`, `retake`, `normalize`), `animatix render -o *.srt/*.vtt/*.m4a`, `#voice@marker` cues |

Prefer the **built-in standard library** (`import "std/layout"`, `"std/diagram"`, `"std/media"`, `"std/fx"`; customize locally with `animatix eject std/<module>`).

**Reference split (avoid duplicate reads):**
- **Syntax, actors, properties, `std/*`, colors, effects, stdlib & engine specs:**
  - **MCP connected (default):** Call `lookup_spec()` once (default `topic: "syntax-card"`) and query other `lookup_spec` topics with a targeted `filter` only on demand. Do **not** also read the duplicate local `references/*-cheatsheet.md`, `colors.md`, or `engine-essentials.md` files.
  - **CLI-only (no MCP):** Read `references/components-cheatsheet.md` and `references/actors-cheatsheet.md`; open on demand `properties-cheatsheet.md`, `effects-cheatsheet.md`, `stdlib-cheatsheet.md`, `colors.md`, and `engine-essentials.md`.
- **Workflow & visual craft guides (local `references/`, open on demand in both MCP and CLI modes):** `geometry-and-clearance.md` (attachments, icons, flat clearance), `3d-depth-and-clearance.md` (z separation, orbit-safe captions, linkage sweeps), `math-notation.md` (AsciiMath and `@term{...}`), `transition-overlap.md` (cross-dissolve midpoints), `layout-data-qa.md` (charts, readouts, state by color), `acceptance-card.md` (fragile claims).

**When to extract a component:** Hand off to `animatix-component` when an object will be reused across multiple scenes or needs its own public property/export contract; keep one-off helpers local inside the scene file.

## Execution backend (MCP-first, CLI fallback)

When the `animatix` MCP server is connected, keep the authoring, audit, and visual QA loop inside MCP; reserve CLI for heavy disk/delivery steps:

- **Inspect state & specs (MCP):** Call `get_studio_state` first (if `is_dirty: true`, call `check_scene(include_source: true)` or read `animatix://studio/active-source` before patching so you never patch stale disk text). Call `lookup_spec()` once (`topic: "syntax-card"`) plus at most one matching template before writing your first draft.
- **Edit safely (MCP):** Use `replace_scene` (creates or rewrites `.amx` files) or `apply_patch` for targeted edits—both enforce compile-before-commit, return compact `audit.brief` + `source_sha256`, protect narration anchors, and support single-step Ctrl+Z undo + auto-seek in Live Studio.
- **Check & audit (MCP):** Call `check_scene()` directly when re-checking without editing (`candidates: true` for `Space3D`, `include_source: true` for unsaved Live Studio buffers, `scene: "<NAME>"` for single-chapter checks, or `entry_path: "<main.amx>"` after editing an imported module).
- **Visual check (MCP):** Call `inspect_visual(mode: "storyboard")` (samples semantic beats automatically) and `inspect_visual(mode: "frame", time_sec: <key_t>, max_width: 1920)` for full-resolution key-frame verification (add `format: "png"` and `output_path` when a lossless PNG on disk is needed); use `seek_preview` to scrub Live Studio.
- **CLI fallback & delivery:** Use CLI for `animatix audit --run-dir <dir> --format brief` (multi-round `best_round.source_snapshot` rollback and `crops/`), `--verify-frames <plan.json>`, `animatix storyboard --mode cuts|animatic`, `animatix narration`, `animatix init`/`eject`, `animatix fmt`, and final `animatix render` exports (MP4/GIF/PNG/SRT/M4A).

## Stage 0 — zero-probe start

Do not idle-run `animatix doctor`, `animatix --help`, or read engine source. Pick the matching template by scene type and write the first `.amx` draft directly (`replace_scene` via MCP, or write file in CLI-only mode).
- Run `animatix doctor --format json` only when a render step fails for a missing adapter or environment.
- If a CLI flag or syntax version mismatch occurs, running `animatix --version` or `animatix <subcommand> --help` to verify installed capabilities is permitted.

## Stage 1–2 — compile, audit & visual QA loop

### MCP path (default when connected)
1. **Compile + audit on edit:** `replace_scene` and `apply_patch` already run compile + zero-GPU `audit.brief` on commit—do **not** run a redundant shell `animatix audit` after an MCP edit. Short-circuit compile errors first before inspecting visuals.
2. **3D clearance check:** For any `Space3D` scene, run `check_scene(path: "<scene.amx>", candidates: true)` once after compile succeeds to catch solid penetration and coplanar faces (2D-caption-over-3D overlaps already emit Warnings in the default audit pass).
3. **Visual QA capture:** Call `inspect_visual(path: "<scene.amx>", mode: "storyboard")` to review all semantic beats, then `inspect_visual(path: "<scene.amx>", mode: "frame", time_sec: <key_t>, max_width: 1920)` on the climax/resting beat.

### CLI-only fallback (no MCP, or when `--run-dir` rollback snapshots / `crops/` are needed)
Immediately run:

```sh
animatix audit <scene.amx> --format brief
```

Read ONLY the `--format brief` JSON stdout (plus `storyboard.png` and any `crops/` paths named in `anchors` when `--run-dir <dir>` is passed). Bare `animatix audit --format brief` writes no files on disk; pass `--run-dir <dir>` whenever you need `storyboard.png`, `crops/`, or multi-round rollback snapshots (`best_round.source_snapshot`), or pass `--storyboard <png>` / `--evidence <dir>` individually. Never `cat`, open, or dump `receipt.json` or full `--format json` audit output; one full `receipt.json` can exceed 250 KB / 65k tokens. Always check `next_action` in the brief JSON (including `"rollback_best_round"`).

For any `Space3D` scene in CLI mode, run once:

```sh
animatix audit <scene.amx> --candidates --format brief
```

Short-circuit static build errors first (`failed_stage == "build"`). Once static checks pass, inspect only the returned `storyboard.png` and, on demand, `crops/` from the returned paths.

### 5-point visual QA self-check (apply on every visual pass)
When inspecting `inspect_visual` frames or `storyboard.png`, judge the actual paint against the approved beat:
1. **Text & connector clearance:** Zero clipped, truncated, or overlapping text; arrows and callouts leave clean padding around boxes and labels.
2. **Margins & hierarchy:** Comfortable safe margins from canvas edges, clear visual hierarchy (title → focal diagram/subject → supporting annotation), and balanced whitespace.
3. **Theme & contrast:** Consistent `theme.color.*` tokens and bare `roles::*` enums, strong foreground/background legibility, no clashing hardcoded RGB values.
4. **3D framing & occlusion (`Space3D`):** Camera keeps the whole mechanism comfortably in frame with no unintended solid penetration, coplanar z-fighting, or 2D captions obscuring the active 3D focal point.
5. **Pacing & resting frame:** Beats reveal cleanly without simultaneous clutter; the final resting frame (`t = rest_s`) is self-contained and readable on its own.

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

- **AMX authoring via MCP (no video/GIF export requested):** Your full-resolution `inspect_visual(mode: "frame", time_sec: <key_t>, max_width: 1920)` call completes visual verification without needing a shell render. Run `animatix fmt <scene.amx>` only if the CLI is on `PATH` and formatting is needed.
- **Media export via CLI:** Format first with `animatix fmt <scene.amx>`, then export according to target format:
  - **Static image (PNG/WebP/JPG):** `animatix render <scene.amx> --at <rest_s> -o <output.png>` — always pass `--at <rest_s>` (the default `--at 0s` renders t=0, where delayed entrants are still hidden!). Omit `-o` to write sibling `<stem>_<t>s.png` beside the input.
  - **Animated GIF:** `animatix render <scene.amx> --preset article-gif --poster-time <rest_s> -o <output.gif>` — exports `960×540` @ 12 fps delta GIF + resting-frame PNG poster.
  - **Video (MP4/WebM/MOV):** `animatix render <scene.amx> -o <output.mp4>` (multi-chapter compositions use `--incremental=auto` by default, caching under `<cache_dir>/chapters`). If FFmpeg is missing, run `animatix doctor` or install via `animatix doctor --install -y`.
  - **Theme/appearance override:** add `--theme <studio|paper|chalk|blueprint|custom> --appearance <dark|light|auto>` to export light and dark variants from one source.
  - **Full-resolution visual check (CLI-only):** Before concluding, inspect a full-resolution frame at the key beat (`animatix render <scene.amx> --at <key_t> -o <check.png>`), not just the smaller storyboard contact sheet.

Report the **audit pass**, **visual review pass**, and **blind review pass** separately. Any visual or blind check not executed is `skipped`, never `passed`. Never dump intermediate logs.
