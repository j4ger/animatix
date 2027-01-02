---
name: animatix-scene
description: Write, revise, or verify Animatix AMX scenes from a settled brief or approved storyboard. Use for scene composition, cue timing, component integration, motion choreography, and visual QA of a scene.
metadata:
  version: "0.17.0"
---

# Animatix scene

Preserve the approved claim, timing, format and unrelated behavior. This is a production state machine, not a manual: pick a template, craft motion & composition, edit, audit, visually inspect, polish, deliver.

## Routing

| Scene type | Start from / route |
| --- | --- |
| Algorithm trace / pointer walkthrough | `assets/templates/algorithm.amx` (`animatix init --template algorithm`) |
| System architecture / 2D pipeline flow | `assets/templates/architecture.amx` (`animatix init --template architecture`) |
| Code walkthrough + state sync | `assets/templates/code.amx` (`animatix init --template code`) |
| Step-by-step math derivation | `assets/templates/derivation.amx` (`animatix init --template derivation`) |
| Math & science explainer (graph + formula) | `assets/templates/explainer.amx` (`animatix init --template explainer`) |
| Metrics / benchmark comparison | `assets/templates/metrics.amx` (`animatix init --template metrics`) |
| 3D mechanism / exploded parts | `assets/templates/mechanism-3d.amx` (`animatix init --template mechanism-3d`) |
| 9:16 portrait short-form explainer | `assets/templates/shorts.amx` (`animatix init --template shorts`) |
| 1:1 square feed / card explainer | `assets/templates/square.amx` (`animatix init --template square`) |
| Documentary / scoped-motion frame | `assets/templates/documentary.amx` (`DocumentaryFrame` with `@slot [semantic, exit: fade_out, stagger: 0.08s]`) |
| Minimal / article companion | `animatix init --template minimal` or `animatix init --template article` |
| Multi-scene / transitions | `references/transition-overlap.md` |
| Narrated / launch video | `animatix init --template narrated`, `animatix init --template launch`, or `--from <SCRIPT.md>` (Mode C in `../animatix-explainer/SKILL.md`) |

Prefer the built-in standard library (`import "std/layout"`, `"std/diagram"`, `"std/media"`, `"std/fx"`, `"std/mech"`; customize locally with `animatix eject std/<module>`). For 3D assemblies, `Sweep` and `Loft` build curved/lofted solids directly and `animatix convert <in.stl|step> -o <out.glb> [--emit-amx]` converts CAD assets. Hand off to `animatix-component` when an object will be reused across scenes or needs its own public property contract.

**Pre-draft read budget (avoid spec sprawl):**
- **MCP connected (default):** Call `get_studio_state` and `lookup_spec()` **once** (defaults to `syntax-card`), read **at most 1** matching template from `assets/templates/` plus **at most 1–2** craft guides (`motion-and-aesthetics.md` and, if 3D/math/chart/transition, its matching guide), then **draft immediately via `replace_scene`** and let `replace_scene` / `check_scene` compiler diagnostics act as your exact lookup oracle instead of chaining repeated spec queries. Query other `lookup_spec` topics (`actors`, `properties`, `components`, `effects`, `stdlib`, `colors`, `engine`) with a targeted `filter` only when a specific diagnostic or feature genuinely requires it; never bulk-read extra `assets/*.amx` files.
- **CLI-only (no MCP):** Run `animatix spec` **once** (defaults to `syntax-card`; search any symbol/module/topic on demand with `animatix spec <query>`, `animatix spec <topic> <query>`, or `animatix spec --list [topic]` only when a compiler error or specific feature requires it), read **at most 1** matching template from `assets/templates/` plus **at most 1–2** craft guides, then draft immediately.
- **Craft guides (`references/`, on demand):** `motion-and-aesthetics.md` (depth, hierarchy, choreography), `geometry-and-clearance.md` (attachments, flat clearance), `3d-depth-and-clearance.md` (z separation, orbit-safe captions), `math-notation.md` (AsciiMath and `@term{...}`), `transition-overlap.md` (dissolve midpoints), `layout-data-qa.md` (charts, readouts), `acceptance-card.md` (fragile claims).

## Stage 0–2 — zero-probe draft, audit & visual QA

Do not idle-run `animatix doctor`, `animatix --help`, create throwaway probe `.amx` files, or read engine source (iterate directly on the target scene; run `doctor` only on render adapter failure).

### MCP path (default when connected)
1. **Sync & draft:** If `get_studio_state` reports `is_dirty: true`, call `check_scene(include_source: true)` before patching. Always create/edit `.amx` files with `replace_scene` or `apply_patch` (never generic host write/edit tools)—both enforce compile-before-commit, return compact `audit.brief` + `source_sha256` automatically (no redundant shell `animatix audit`), and protect narration anchors. If `replace_scene` rejects a brand-new file with `COMPILE_FAILED`, the file is not created on disk—fix the errors and call `replace_scene` again (not `apply_patch`). Pass the last returned `source_sha256` as `expected_sha256` on follow-up edits in `studio_live` mode so concurrent user edits fail fast with `STALE_SOURCE` instead of being clobbered.
2. **Re-check, layout bounds & 3D clearance:** Use `check_scene()` for read-only checks (`include_layout: true` whenever fixing overlap, margins, or alignment to get exact zero-GPU actor screen bounds, centers, sizes, and source lines; `candidates: true` once for `Space3D` solid penetration/coplanar checks; `policy: "shorts" | "site" | "default"`, `times: [...]`, and `display_width` as needed; `entry_path: "<main.amx>"` after editing an imported component — use the returned `target_source_sha256` as `expected_sha256` when patching `path`; `scene: "<NAME>"` for single-chapter checks). Short-circuit compile errors before visual inspection.
3. **Visual QA:** Call `inspect_visual(path: "<scene.amx>", mode: "storyboard", count: <2*chapters_up_to_9>)` to check multi-beat mid-motion + resting progression, then `inspect_visual(path: "<scene.amx>", mode: "frame", time_sec: <key_t>, max_width: 1920, include_layout: true)` on the climax/resting beat and key mid-action/transition frames.

### CLI-only fallback (no MCP, or when `--run-dir` rollback snapshots / `crops/` are needed)
Run `animatix audit <scene.amx> --format brief` (add `--candidates` once for `Space3D`; default `audit` auto-fails fast on structural errors before GPU rendering; pass `--no-gpu` for zero-GPU static-only checks or `--deep` for final paint-probe verification—always run `--deep` or inspect a rendered frame whenever `info_counts` shows `overlap.undeclared` or `connector.border-clearance`, since `text.occluded` only runs under `--deep`; pass `--run-dir <dir>` only when `storyboard.png`, `crops/`, or `best_round.source_snapshot` rollback snapshots are needed). Never open `receipt.json` or full `--format json` output. For multi-chapter scenes, start visual QA with a chapter storyboard (`animatix storyboard <scene.amx> --max-frames <2*chapters> --cols 2 -o qa_storyboard.png` to pair each chapter's mid-motion and resting beat in one sheet, or `--max-frames <chapters>` for resting frames only—never rely on `@rest` alone for moving mechanisms, as mid-stroke collisions and detached parts only appear mid-action), then render targeted full-resolution frames (`animatix render <scene.amx> --at <key_t> -o <check.png>`) where the storyboard or `audit` flags a visual defect.

### 6-point visual & aesthetic QA self-check
1. **Clearance:** Zero clipped, truncated, or overlapping text; clean connector padding.
2. **Margins & hierarchy:** `>= 6%` outer margins, clear 3-tier hierarchy (eyebrow → title → focal subject → footer), balanced negative space.
3. **Theme & contrast:** Consistent `theme.color.*` tokens and bare `roles::*` enums, quiet inactive borders (`line_subtle`), unmistakable active highlights.
4. **3D framing (`Space3D`):** Grounded lighting (`studio_pbr` / `cyber_rim`), no penetration or z-fighting, and 2D captions/HUDs declared *after* `Space3D` and clear of the 3D silhouette across the whole orbit.
5. **Choreography:** Prefer scoped semantic motion (`#t [semantic, stagger: 0.08s]` and `@slot [semantic, exit: fade_out, stagger: 0.08s]`, plus `clear(container) [stagger: 0.06s]` for clean exits) with per-actor overrides (`[pop_in]`, `[none]`) rather than uniform plain `fade_in` or un-animated mid-scene hard cuts.
6. **Resting-frame poster quality:** Atmospheric depth (`std/fx` `Backdrop` / `Atmosphere` declared first at the very top of the scene before any pre-`#0s` delayed actors), crisp alignment, standalone hero graphic at `t = rest_s`.

## Stage 3 — repair, rollback & blind review

- **Bounded repair:** Track persistent findings by `(code, target)` and allow at most 2 focused fix rounds per issue. Once technical warnings are clean, allow 1 targeted aesthetic polish `apply_patch` if the visual self-check flags flat/cramped composition or weak motion contrast.
- **Rollback on regression:** If `next_action` is `"rollback_best_round"` or defects worsen, restore `.amx` files from `best_round.source_snapshot/` (CLI `--run-dir` mode) or revert via git / Studio undo before re-patching with a fresh `expected_sha256` (MCP mode). Never insert `// layout: allow-*` waivers unless visually verified and explicitly approved.
- **Blind review (mandatory when supported):** For complex or 3D scenes, delegate a zero-context multimodal reviewer subagent (pass only the rendered frames, never the `.amx` source or author intent) following `../animatix-explainer/references/internal-review.md`—author blindness routinely misses clipping, detached parts, and occlusion. If no isolated multimodal reviewer is available, report `blind review pass: skipped (no isolated multimodal reviewer)`.
- **Exact frame verification:** Use `animatix audit <scene.amx> --verify-frames <plan.json> --run-dir <dir> --format brief` when frame-exact timing matters.

## Delivery

- **AMX authoring via MCP (no video/GIF export requested):** Your full-resolution `inspect_visual(mode: "frame", ...)` call completes visual verification. Run `animatix fmt <scene.amx>` only if needed.
- **Media export via CLI:** Format with `animatix fmt <scene.amx>`, then render:
  - **Still (PNG/WebP/JPG):** `animatix render <scene.amx> --at <rest_s> -o <out.png>` (always pass `--at <rest_s>`, not default `0s`).
  - **Animated GIF:** `animatix render <scene.amx> --preset article-gif --poster-time <rest_s> -o <out.gif>`.
  - **Video (MP4/WebM/MOV):** `animatix render <scene.amx> -o <out.mp4>` (supports `--theme` / `--appearance` overrides and automatic incremental chapter caching). For CPU-bound multi-chapter 3D scenes, render chapters concurrently with `--scene <NAME>` (e.g. `animatix render <scene.amx> --scene <CH> -o ch.mp4`) and concatenate if wall-clock latency is tight.

Report **audit pass**, **visual review pass**, and **blind review pass** separately (`skipped` if not run). Never dump intermediate logs.
