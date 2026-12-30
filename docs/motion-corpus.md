# Portable Authoring Templates & Motion-Coverage Corpus

This document defines the multi-aspect template content budgets (`16:9`, `9:16`, `1:1`) enforced across `animatix init`, Studio's **New Project** workflow, and `.agents/skills/animatix-scene/assets/templates/`, together with the 4-category motion-coverage corpus recording **Native**, **Composed**, and **Unsupported** status per motion pattern.

## 1. Unified Multi-Aspect Starter Templates & Content Budgets

All starter templates live in a single canonical directory (`crates/animatix-render/src/delivery/`) and are mirrored byte-for-byte into `.agents/skills/animatix-scene/assets/templates/` (enforced by `tools/content/content-sync.sh`). Every portable scene template declares typed work-level parameters via `config { inputs: { ... } }` so variants can be previewed live in Studio's **Work Inputs** Inspector card or rendered in bulk via `animatix render --data`.

### Aspect Ratios & Safe-Area Envelopes

| Aspect | Canonical Canvas | Primary Starter(s) | Safe-Area & Reflow Contract |
| --- | --- | --- | --- |
| Landscape (`16:9`) | `1280 × 720` (`960 × 540` for `article`) | `explainer`, `metrics`, `algorithm`, `architecture`, `code`, `derivation`, `mechanism-3d`, `launch`, `narrated`, `minimal` | Symmetric `theme.margin` (`64 * unit()`); `Split` places `@primary` and `@secondary` side-by-side (`w >= 1.25 * h`). |
| Portrait (`9:16`) | `1080 × 1920` | `shorts` (plus automatic portrait reflow on all `std/layout` templates) | `shorts` applies `inset_right = max(theme.margin, w * 0.175)` and `inset_bottom = max(theme.margin, h * 0.16)` to clear platform action rails and caption chrome (`animatix audit --policy shorts`); `Split` and `AdaptiveFlow` stack vertically (`is_stacked()`). |
| Square (`1:1`) | `1080 × 1080` | `square` (plus automatic square reflow on all `std/layout` templates) | Symmetric `theme.margin` with `unit() = 1.5`; `is_stacked()` is `true` (`w < 1.25 * h`), stacking `Split` panes cleanly without horizontal cramping. |

### Typography & Character Content Budgets

Sizes scale proportionally with `unit() = min(w, h) / 720`. When `animatix audit` flags `text.overflow` or `actor.clipped` across `1280×720`, `1080×1920`, or `1080×1080`, trim copy to fit the character budget rather than shrinking below `fit_min_size`:

| Component / Slot | Field | Role & Floor (`fit_min_size`) | Max Lines (`fit_max_lines`) | Character Budget |
| --- | --- | --- | --- | --- |
| `Frame` (`std/layout`) | `eyebrow` (`kicker` input) | `roles::eyebrow` (`12–14 * unit()`) | `1` | `<= 32` chars (`<= 28` on `9:16` / `1:1`) |
| `Frame` (`std/layout`) | `title` (`headline` input) | `roles::title` (`30 * unit()`) | `2` | `<= 36` chars (`<= 34` on `9:16` / `1:1`) |
| `Frame` `@footer` | Takeaway `Text` | `roles::body` / `roles::note` (`14–16 * unit()`) | `1–2` | `<= 80` chars |
| `Node` (`std/diagram`) | `label` / `sublabel` | `roles::body` (`16 * u()`) / `roles::note` (`13 * u()`) | `2` / `1` | `<= 18` chars / `<= 24` chars at `210 * u()` width |
| `Badge` (`std/diagram`) | `label` | `roles::eyebrow` | `1` | `<= 28` chars |
| `CalloutCard` (`std/diagram`) | `title` / `body` | `roles::eyebrow` / `roles::body` (`15 * u()`) | `1` / `4` | `<= 28` chars / `<= 90` chars at `320 * u()` width |
| `SubtitleBar` (`std/media`) | `text` | `roles::body` (`18 * u()`) | `2` | `<= 65` chars per cue |

## 2. Motion-Coverage Corpus (`Native` / `Composed` / `Unsupported`)

The 4-category corpus in `examples/reference/corpus-*.amx` pins representative motion patterns across data, typography, and technical diagrams, and records which behaviors are first-class engine primitives (**Native**), idiomatic combinations of expressions/containers (**Composed**), or intentionally outside the declarative runtime (**Unsupported**).

| Category | Corpus Specimen | Motion / Visual Case | Status | Mechanism & Notes |
| --- | --- | --- | --- | --- |
| **1. Data reduction** | `examples/reference/corpus-data-reduction.amx` | Summary reductions (`mean`, `std_dev`, `min`, `max`, `cumsum`, `trapz`) & rolling numeric KPIs | **Native** | `stats::*` prelude/namespace functions, `Counter` (`roll: true`, `decimals`, `prefix`/`suffix`), and key-interpolated `BarChart.data`. |
| **1. Data reduction** | `examples/reference/corpus-data-reduction.amx` | N-to-1 sample-point collapse onto mean/centroid | **Composed** | `for` loop actors bound via `always` + `lerp(...)` + `graph.map(x, y, space: "scene")`. |
| **1. Data reduction** | — | External CSV/Parquet runtime file query inside `.amx` | **Unsupported** | `.amx` evaluation is sandboxed and deterministic; pass external datasets via `config { inputs }` + `animatix render --data`. |
| **2. Rank overtaking** | `examples/reference/corpus-rank-overtaking.amx` (`examples/comparisons/remotion/bar-chart-race.amx`) | Discrete container slot swaps & reorders | **Native** | `swap(a, b)` and `reorder({a, b, c})` timeline actions on layout container children. |
| **2. Rank overtaking** | `examples/reference/corpus-rank-overtaking.amx` | Continuous multi-series bar-chart race with smooth overtaking & live axis rescaling | **Composed** | Logistic soft-rank (`soft_gt`) over `list_map` / `list_max` / `sum` inside `always`, paired with a rolling `Counter`. |
| **3. Kinetic text** | `examples/reference/corpus-kinetic-text.amx` (`examples/comparisons/remotion/karaoke-captions.amx`) | Staggered character/word/line masked reveals, soft feathered mattes, text-on-path, and zero-reflow active-word caption pills | **Native** | `reveal_in` / `draw_in` (`by: char \| word \| line`, `stagger`, `mask: baseline`), `Mask` (`feather`, `mask_mode: clip \| alpha \| luminance`), `Text` (`text_path`, `path_offset`), and `Captions` (`caption_mode: pop \| karaoke_sweep`, `word_backdrop_transition`). |
| **3. Kinetic text** | — | Arbitrary glyph-outline topological morphing between unrelated words | **Unsupported** | Text glyphs shape through `harfrust`/`skrifa` rather than arbitrary Outline-to-Outline correspondence; use `@term{...}` spans in `Math` for cross-step symbol tracking or `shared_text_transition: fade_through` across scenes. |
| **4. Explanatory diagram** | `examples/reference/corpus-explanatory-diagram.amx` | Responsive framed layouts, surface nodes, elbow/curved anchor connectors, path tracing, and leader-line callouts | **Native** | `std/layout` (`Frame`, `Split`, `AdaptiveFlow`), `std/diagram` (`Node`, `Badge`, `CalloutCard`, `Edge`, `PlanarArrow3D`), `Connector` (`routing: straight \| elbow \| l_bend \| curved \| bezier`), `Callout`, and `draw_in`. |
| **4. Explanatory diagram** | `examples/reference/corpus-explanatory-diagram.amx` | Progressive causal spotlighting across pipeline stages | **Composed** | Timed keyframe dimming of inactive nodes (`opacity = 0.55`) paired with active border/face tinting and `pulse`. |
| **4. Explanatory diagram** | — | Automatic arbitrary-graph Sugiyama / force-directed obstacle-avoidance layout | **Unsupported** | Layout containers (`Row`, `Col`, `Grid`, `Stack`) are deterministic single-pass boxes; position multi-branch graphs on explicit grid slots or explicit coordinates with `Connector(routing: elbow)`. |
