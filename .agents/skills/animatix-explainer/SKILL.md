---
name: animatix-explainer
description: Turn an existing article into paired animations (Mode A), turn a topic or rough notes into an illustrated explainer article with animations (Mode B), or revise a single figure in place, including lightweight brief intake, sensible defaults, 3-tier visual triage, and multi-figure assembly. Use for full explanation planning and article pairing, not standalone single-scene AMX edits.
metadata:
  version: "0.11.0"
---

# Animatix explainer

Own planning, brief intake, visual triage, storyboard alignment, and final article assembly. Hand individual scene production to `animatix-scene` and shared reusable widgets to `animatix-component`. Do not write production AMX or run scene tools during planning.

## 0. Pick the mode

| Mode | Trigger | Core job |
| --- | --- | --- |
| **Mode A — Article Companion** | User provides a finished article, draft, paper, or blog post | Protect original prose verbatim; triage beats into animated / static / text; produce style-consistent figures and embed them cleanly at explicit anchors. |
| **Mode B — From-Scratch Explainer** | User provides a topic, concept, or question without an article | Clarify key preferences (or apply defaults); plan narrative + paired figures together; produce verified scenes and assemble the complete illustrated article. |
| **Quick routes** | User provides **rough notes/outline** to expand, OR asks to **revise/add one figure** in an existing project | *Notes expansion*: run Mode B using the user's outline as the spine. *Single-figure revision*: touch only the targeted `.amx`, asset, and anchor—leave untouched scenes and prose intact. |

## 1. Brief intake & sensible defaults

Do **not** interrogate the user with a long questionnaire, and do **not** silently guess high-leverage delivery choices when a 1-round check would prevent rework.

- **Ask at most 1 concise intake round** with **2–3 high-leverage questions** covering only unspecified choices that materially change output (typically: publish target/format, light vs. dark theme, and—for broad Mode B topics—target depth).
- **State transparent defaults** for every remaining dimension so the user can reply "use defaults" and start immediately.
- **Fast-track / single-turn override:** If the user explicitly asks for full end-to-end delivery in one turn or says "use defaults", skip the intake pause and blueprint approval gate, apply the defaults below, proceed straight to `animatix-scene` and assembly, and report the applied defaults + `auto-proceeded (unapproved)` in the final summary so any choice can be adjusted in one follow-up.

| Dimension | Options | Sensible default when unspecified |
| --- | --- | --- |
| **Audience & depth** | Intuition / Engineer (practical + key math) / Academic derivation | Mode A: infer from source prose. Mode B: **Engineer** (clear intuition + mechanism/equations + concrete production trade-offs, not textbook boilerplate). |
| **Publish target & format** | GitHub/Static Markdown (GIF + poster) / WeChat or Zhihu (compact GIF `<= 5 MB`, no relative links) / Self-hosted Web HTML (`<video poster>` MP4) / Video | Mode A: **non-destructive copy in source format + `assets/` GIF & PNG poster**. Mode B: **Markdown + GIF & PNG poster** (switch to `<video>` MP4 for self-hosted HTML). |
| **Visual theme (`colorscheme`)** | `paper`, `default-light`, `editorial-dark`, `default-dark`, `vivid`, `neon-night` | Light blogs/docs/papers: **`paper`**. Dark web/video/slides: **`editorial-dark`**. |
| **Canvas & pacing** | `960×540` (article embed), `1280×720` (video/slides), `720×1280` (vertical) | Article-embed GIF: **`960×540`**, 6–10 s, 12–15 fps (target `< 1.5 MB`). Video/slides: **`1280×720`**, 8–12 s. |
| **Figure budget** | Light (1–2) / Standard (3–4) / Deep (5+) | Mode A: **~1 figure per 600–800 words** (cap **3–4**). Mode B: **3 figures** (mix animated + static as needed). |
| **Language & terms** | Match user / source language | **Match user/source language**; keep domain abbreviations (`KV Cache`, `gRPC`) and exact terminology identical between prose and figure titles. |

## 2. Mode A — Article Companion (existing article → paired figures)

1. **Protect the author's prose:** Treat the provided article as read-only source of truth. Never silently rewrite the author's voice, claims, or section order unless explicitly asked.
2. **3-tier visual triage:** Classify sections cleanly instead of forcing every visual to animate:
   - **Animated figure (GIF/MP4):** causal chains, state transitions, algorithmic steps, derivations, waveforms, or 3D geometry where motion reveals what static text cannot.
   - **Static PNG figure (`animatix render image`):** parameter trade-off curves (e.g., $p(k)$ U-curves, scaling thresholds) or clean structural maps that clarify math/architecture without needing motion.
   - **Prose-only:** pure definitions, short lists, rhetorical transitions, and qualitative trade-offs.
3. **Single Blueprint Approval:** Present one compact **Article Visual Blueprint** listing:
   - Applied defaults (publish target, format, `colorscheme`, canvas, budget).
   - Proposed insertion table: `Figure ID | Type (Anim/Static) | Insertion anchor | Source claim | Why visual earns its keep | Key visual beat`.
   - Shared Style Bible plan (`shared/theme.amx`, typography, reusable components).
   Wait for user approval (they can add, drop, or tweak rows) unless overridden by fast-track.
4. **Produce & assemble:** Hand off approved scene cards (`assets/scene-card.md`) to `animatix-scene`, then deliver the non-destructive embedded article copy and standalone assets per `references/article-assembly.md`.

## 3. Mode B — From-Scratch Explainer (topic → article + figures)

1. **Define the viewer question:** Choose one concrete question the piece answers and how far it goes. Use realistic domain examples where possible, keep terminology identical between prose and figures, and anchor engineer-level articles with real production details rather than generic boilerplate.
2. **Unified Blueprint Approval (single gate for page-first articles):** Present one combined **Explainer Blueprint** containing:
   - Applied defaults (audience, publish target/format, `colorscheme`, canvas, budget).
   - Section-by-section article outline (stable section IDs + key claim per section).
   - Mapped scene cards (`assets/scene-card.md`): for each animated or static figure, state the viewer inference, visible sequence, and how surrounding prose leads into and interprets it.
   Wait for one approval before AMX production (unless overridden by fast-track).
   - *Timed narration exception:* When producing a **narrated/voiced video**, keep separate approval of the exact spoken script before locking timed storyboard cuts, since speech duration dictates cue timestamps.
3. **Produce & assemble:** Hand off approved scene cards to `animatix-scene`, verify all figures, then write and assemble the complete explainer article per `references/article-assembly.md`.

## 4. Shared Style Bible & handoff to `animatix-scene`

When an article contains **2 or more figures**, establish a **Shared Style Bible** before producing individual scenes (see `references/article-assembly.md`):
- Pin one `colorscheme` and canvas size across all figures.
- Put shared color tokens or reusable cards/nodes in `shared/theme.amx` (via `animatix-component` when reused across figures) so visual hierarchy stays cohesive.

Send `animatix-scene` the approved cards (or `auto-proceeded (unapproved)` cards under fast-track), Shared Style Bible, publish target/canvas constraints, and component ownership. Preserve approved claims; report blockers instead of substituting a different story. Reopen approval if a core claim or beat changes.

For fragile inferences, run the First-look check in `references/internal-review.md`. If the runtime cannot spawn an isolated multimodal reviewer, report `blind review pass: skipped (no isolated multimodal reviewer)` instead of claiming a pass.
