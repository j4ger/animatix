---
name: animatix-explainer
description: Turn an existing article into paired animations (Mode A), turn a topic or rough notes into an illustrated explainer article with animations (Mode B), or produce a narrated/launch video with native TTS, word-timestamp cues, storyboard gate, and incremental MP4 assembly (Mode C). Use for full explanation planning, article pairing, and multi-chapter video production, not standalone single-scene AMX edits.
metadata:
  version: "0.13.0"
---

# Animatix explainer

Own planning, brief intake, visual triage, storyboard alignment, and final article or video assembly. Hand individual scene production to `animatix-scene` and shared reusable widgets to `animatix-component`. Do not write production AMX or run scene tools during planning.

## 0. Pick the mode

| Mode | Trigger | Core job |
| --- | --- | --- |
| **Mode A — Article Companion** | User provides a finished article, draft, paper, or blog post | Protect original prose verbatim; triage beats into animated / static / text; produce style-consistent figures and embed them cleanly at explicit anchors. |
| **Mode B — From-Scratch Explainer** | User provides a topic, concept, or question without an article | Clarify key preferences (or apply defaults); plan narrative + paired figures together; produce verified scenes and assemble the complete illustrated article. |
| **Mode C — Narrated & Launch Video** | User wants a voiced explainer, product launch video, or multi-chapter MP4 | Script & lock narration audio with word-timestamp markers (`animatix narration`), gate cuts via storyboard, audit each scene individually, and render an incremental MP4. |
| **Quick routes** | User provides **rough notes/outline** to expand, OR asks to **revise/add one figure** in an existing project | *Notes expansion*: run Mode B using the user's outline as the spine. *Single-figure revision*: touch only the targeted `.amx`, asset, and anchor—leave untouched scenes and prose intact. |

## 1. Brief intake & sensible defaults

Do **not** interrogate the user with a long questionnaire, and do **not** silently guess high-leverage delivery choices when a 1-round check would prevent rework.

- **Ask at most 1 concise intake round** with **2–3 high-leverage questions** covering only unspecified choices that materially change output (typically: publish target/format, light vs. dark theme, and—for broad Mode B/C topics—target depth or voice/duration).
- **State transparent defaults** for every remaining dimension so the user can reply "use defaults" and start immediately.
- **Fast-track / single-turn override:** If the user explicitly asks for full end-to-end delivery in one turn or says "use defaults", skip the intake pause and blueprint approval gate, apply the defaults below, proceed straight to `animatix-scene` and assembly, and report the applied defaults + `auto-proceeded (unapproved)` in the final summary.

| Dimension | Options | Sensible default when unspecified |
| --- | --- | --- |
| **Audience & depth** | Intuition / Engineer (practical + key math) / Academic derivation | Mode A: infer from source prose. Mode B/C: **Engineer** (clear intuition + mechanism/equations + concrete trade-offs). |
| **Publish target & format** | GitHub/Static Markdown (GIF + poster) / WeChat or Zhihu (compact GIF `<= 5 MB`, no relative links) / Self-hosted Web HTML (`<video poster>` MP4) / Video (MP4) | Mode A: **non-destructive copy in source format + `assets/` GIF & PNG poster**. Mode B: **Markdown + GIF & PNG poster**. Mode C: **1080p30 or 720p30 MP4**. |
| **Visual theme (`theme` × `appearance`)** | `studio`, `paper`, `chalk`, `blueprint` (or custom themes in `animatix.toml` / `themes/*.toml`) × `dark`, `light`, `auto` | Light blogs/docs/papers: **`theme: "paper", appearance: light`**. Dark web/video/slides: **`theme: "studio", appearance: dark`**. |
| **Canvas & pacing** | `960×540` (article embed), `1280×720` (video/slides), `1920×1080` (1080p), `1080×1920` (shorts) | Article-embed GIF: **`960×540`**, 6–10 s, 12–15 fps (`< 1.5 MB`). Video/slides: **`1280×720`**, 8–12 s per beat. |
| **Figure budget** | Light (1–2) / Standard (3–4) / Deep (5+) | Mode A: **~1 figure per 600–800 words** (cap **3–4**). Mode B: **3 figures**. Mode C: **3–6 chapters**. |
| **Language & terms** | Match user / source language | **Match user/source language**; keep domain abbreviations (`KV Cache`, `gRPC`) identical across prose, voiceover, and titles. |

## 2. Mode A — Article Companion (existing article → paired figures)

1. **Protect the author's prose:** Treat the provided article as read-only source of truth. Never silently rewrite the author's voice, claims, or section order unless explicitly asked.
2. **3-tier visual triage:** Classify sections cleanly instead of forcing every visual to animate:
   - **Animated figure (GIF/MP4):** causal chains, state transitions, algorithmic steps, derivations, waveforms, or 3D geometry where motion reveals what static text cannot.
   - **Static PNG figure (`animatix render --at <t>`):** parameter trade-off curves or clean structural maps that clarify math/architecture without needing motion.
   - **Prose-only:** pure definitions, short lists, rhetorical transitions, and qualitative trade-offs.
3. **Single Blueprint Approval:** Present one compact **Article Visual Blueprint** listing:
   - Applied defaults (publish target, format, `theme` / `appearance`, canvas, budget).
   - Proposed insertion table: `Figure ID | Type (Anim/Static) | Insertion anchor | Source claim | Why visual earns its keep | Key visual beat`.
   - Shared Style Bible plan (`shared/theme.amx`, typography, `std/*` components).
   Wait for user approval unless overridden by fast-track.
4. **Produce & assemble:** Hand off approved scene cards (`assets/scene-card.md`) to `animatix-scene`, then deliver the non-destructive embedded article copy and standalone assets per `references/article-assembly.md`.

## 3. Mode B — From-Scratch Explainer (topic → article + figures)

1. **Define the viewer question:** Choose one concrete question the piece answers and how far it goes. Use realistic domain examples and keep terminology identical between prose and figures.
2. **Unified Blueprint Approval (single gate):** Present one combined **Explainer Blueprint** containing:
   - Applied defaults (audience, publish target/format, `theme` / `appearance`, canvas, budget).
   - Section-by-section article outline (stable section IDs + key claim per section).
   - Mapped scene cards (`assets/scene-card.md`): viewer inference, visible sequence, and surrounding prose lead-in/interpretation.
   Wait for one approval before AMX production (unless overridden by fast-track).
3. **Produce & assemble:** Hand off approved scene cards to `animatix-scene`, verify all figures, then write and assemble the complete explainer article per `references/article-assembly.md`.

## 4. Mode C — Narrated & Launch Video (multi-chapter MP4)

When speech drives timing, lock the spoken script and audio **before** polishing visuals:

1. **Scaffold project & script:**
   - Initialize from a Markdown script with `animatix init <dir> --from <SCRIPT.md>` (generates `chapters/*.json`, offline stub `chapters/*.speech.json` for immediate `check`/`audit` before TTS, starter `animatix.toml`, and `main.amx` with `Audio, source: ...`), or use `animatix init <dir> --template narrated` / `--template launch`. When Animatix MCP is connected, switch immediately back to MCP `check_scene(path: "<dir>/main.amx")` → `apply_patch` (`allow_drop_narration: false`) for all edits to `main.amx`; in CLI-only mode, use `animatix spec syntax-card` (or `animatix spec <symbol>`) before editing `main.amx`.
   - Refine per-chapter JSON manifests with sentence IDs, spoken text, and markers.
2. **Native narration pipeline (`animatix narration` + flat `render`):**
   - `animatix narration voices --filter en-US` — list available voices from the active TTS provider (configured in `animatix.toml` `[narration]`).
   - `animatix narration audition <manifest.json> --sentence <id> -o <dir> alloy@-5% nova` — compare `VOICE` or `VOICE@RATE` candidates (`comparison.wav` + `audition.json`).
   - `animatix narration build [INPUT] [-o PREFIX]` — synthesize `<chapter>.wav` + word-timed `<chapter>.speech.json` (defaults to batch-building `chapters/` in `.`; cached takes live in `<cache_dir>/narration-takes`).
   - `animatix narration retake <manifest.json> --sentence <id> -o <prefix> [--from-audition <dir> --candidate 1 --update-manifest]` — re-record one sentence and report affected marker deltas.
   - `animatix narration normalize <transcript> [--edits <edits.json>] -o <out.speech.json>` — normalize external Whisper/SRT/VTT transcripts into `.speech.json`.
   - `animatix render <scene.amx> [--track <label>] -o <out.srt|out.vtt>` — export SRT/WebVTT caption files without rendering video.
   - `animatix render <scene.amx> -o <out.m4a>` — export mixed audio only without rendering frames.
3. **Anchor cues to speech:** Bind `Audio, source: "...", transcript: "...speech.json"` (leave `>= 1.5s` tail buffer in `config { duration }`), drive semantic staggered beats with `#voice@marker [semantic, stagger: 0.08s]` (and `clear(frame.main) [stagger: 0.06s]` between visual stages), and keep spoken prose in `Captions, source: "voice"` rather than duplicating narration paragraphs inside `@main`.
4. **Storyboard gate:** Review pacing and chapter handoffs with:
   - `animatix storyboard <film.amx> --mode plan`
   - `animatix storyboard <film.amx> --mode animatic -o review.html`
   - `animatix storyboard <film.amx> --mode cuts` (or `--mode cuts --scene <Scene>`)
5. **Single-chapter repair loop:** With Animatix MCP connected, use `apply_patch` (preserves narration anchors), `check_scene(path: "<film.amx>", scene: "<NAME>")`, and `inspect_visual` for fast per-chapter iteration; without MCP (or for `--run-dir` rollback snapshots and `crops/`), run `animatix audit <film.amx> --scene <NAME> --format brief` for a zero-file JSON check of one chapter (portrait canvases automatically check `layout.platform-safe-area` under the default policy), or add `--run-dir <dir>` (or `--evidence <dir>`) to emit `storyboard.png`, `crops/`, and multi-round rollback snapshots for inspecting failing beats.
6. **Incremental MP4 export:** Format with `animatix fmt`, then render:
   ```sh
   animatix render <film.amx> --preset 1080p30 -o out/film.mp4
   animatix render <film.amx> --preset shorts-1080p -o out/shorts.mp4
   ```
   Multi-scene MP4 renders use `--incremental=auto` by default, caching unchanged chapters in `<cache_dir>/chapters` so retiming or fixing one chapter only re-renders that chapter before muxing.

## 5. Shared Style Bible & handoff to `animatix-scene`

When a project contains **2 or more figures or chapters**, establish a **Shared Style Bible** first (`shared/theme.amx`, see `references/article-assembly.md`):
- Pin one `theme` + `appearance` and canvas size across all scenes.
- Prefer built-in `import "std/layout"`, `"std/diagram"`, `"std/media"`, `"std/fx"` (eject with `animatix eject std/<module>` when customizing).
- Put shared color tokens or reusable widgets in `shared/theme.amx` (via `animatix-component`).

Send `animatix-scene` the approved cards (or `auto-proceeded (unapproved)` cards under fast-track), Shared Style Bible, publish target/canvas constraints, and component ownership. When `animatix` MCP is connected, `animatix-scene` and `animatix-component` run their authoring, audit, and visual QA loops directly inside MCP, while project scaffolding (`animatix init`), Mode C narration (`animatix narration`), `animatix storyboard --mode animatic`, and final multi-chapter MP4/GIF exports (`animatix render`) stay on CLI. Preserve approved claims; report blockers instead of substituting a different story.

For fragile inferences, run the First-look check in `references/internal-review.md`. If the runtime cannot spawn an isolated multimodal reviewer, report `blind review pass: skipped (no isolated multimodal reviewer)` instead of claiming a pass.
