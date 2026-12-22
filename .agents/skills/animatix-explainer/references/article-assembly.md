# Multi-figure style consistency & article assembly

Use this guide whenever delivering an article with 1 or more paired Animatix figures (both Mode A Article Companion and Mode B From-Scratch Explainer).

## 1. Standard project layout

Run `animatix init --template article <project-dir>` (or create the layout below manually) so source, shared style, rendered media, and article copy stay cleanly separated and figures can be re-exported (e.g., switching `paper` / `light` ↔ `studio` / `dark`) or revised individually without rewriting prose:

```text
<project-dir>/
├── article.md                    # Mode B final article (or Mode A original copy)
├── article_with_animations.md    # Mode A non-destructive copy with figure embeds inserted
├── shared/
│   └── theme.amx                 # Shared Style Bible (pub let tokens + reusable components)
├── scenes/
│   ├── fig1_<slug>.amx
│   └── fig2_<slug>.amx
└── assets/
    ├── fig1_<slug>.gif           # Primary animated embed (or .mp4)
    ├── fig1_<slug>_poster.png    # Self-contained resting-frame static fallback
    ├── fig2_<slug>.png           # Optional static-only figure (e.g., trade-off curve)
    └── ...
```

## 2. Shared Style Bible (`shared/theme.amx`)

For any article with 2+ figures, create `shared/theme.amx` first and `import "../shared/theme.amx"` in every scene so all figures share one visual language:
- **Theme alignment:** Match the reading surface—use `theme: "paper", appearance: light` for light-background blogs, Markdown docs, and academic notes; use `theme: "studio", appearance: dark` for dark web essays, videos, and slide decks.
- **Custom brand themes vs `shared/theme.amx`:** Put project-wide brand palettes, `.light`/`.dark` polarity tables, and optional `default_render_style` in `<project-root>/animatix.toml` (`[themes.<name>]`) or `<project-root>/themes/<name>.toml`, and select them by bare name `config { theme: "<name>" }` (never a file path). Keep `shared/theme.amx` for semantic domain aliases (`pub let col_input = theme.color.accent`) and shared `pub component`s.
- **Consistent semantic colors:** Bind domain roles once (e.g., `pub let col_input`, `pub let col_highlight`, `pub let col_warning`) using `theme.color.*` tokens and distinguish **historical/baseline state** (muted tint) from **active/newly changed state** (accent).
- **Reusable primitives:** Prefer built-in `import "std/layout"`, `"std/diagram"`, `"std/media"`, `"std/fx"`. If multiple figures share a custom card, node, or badge layout, extract a `pub component` in `shared/` following `animatix-component`.

## 3. Companion figure design & readability rules

Article figures sit **next to prose** and are read on both desktop and mobile (`375–414px` width):
- **No PPT prose duplication:** Do **not** fill half the canvas with 3-bullet explanation cards that repeat the paragraph above. Give the visual mechanism, plot, or diagram the main canvas and keep text to concise labels and compact live readouts (e.g., `Initial 5.60 → Now 0.70`, not an unexplained `0.70 → 0`).
- **Self-contained resting-frame poster:** Never grab a half-story final frame whose title promises two phases (e.g., "Zero False Negatives & False Positives") while the frame only shows one half. Either keep a compact summary/contrast badge of the earlier phase visible at the resting keyframe, or distinguish prior vs. new state visually so static readers still grasp the full claim.
- **Typography, math & terminology parity:** Never write raw ASCII underscores (`x_A`, `x_B`, `h_1`) in visible labels—use `Math` or Unicode subscripts (`xₐ`, `xᵦ`, `h₁`) matching the prose. Keep axis tick labels legible on mobile (avoid tiny low-contrast ticks; include origin `0` and subtle gridlines where alignment matters). Match figure titles and legend symbols to the prose and geometry (e.g., use line swatches for lines, dots only for point markers).

## 4. Export presets by publish target

Format every `.amx` with `animatix fmt` before exporting, and always export a resting-frame PNG poster (`--at <rest_s>`) alongside animated files:

- **Article-embed GIF (Markdown, GitHub, WeChat, Zhihu):**
  - Canvas: `canvas_size: (960, 540)`, duration `6–10s`, `--fps 12` (or `15` for fast continuous curves). Check file size after rendering—target `< 1.5 MB` and strictly `< 5 MB` for WeChat/Zhihu compatibility.
  - Single-command preset (exports `960×540` @ 12 fps delta-compressed GIF + resting-frame `<stem>_poster.png` and prints size budget):
    ```sh
    animatix render scenes/fig1.amx --preset article-gif --poster-time <rest_s> -o assets/fig1.gif
    ```
  - **One-source dual-theme export (Light + Dark mode):** Author once with `theme.color.*` tokens (`theme.color.bg`, `theme.color.surface`, `theme.color.ink`, `theme.color.accent`, etc.)—avoid fixed hex values in `config { bg, accent, accent_2 }`, which persist across polarity flips—and override `--theme` and `--appearance` at render time:
    ```sh
    animatix render scenes/fig1.amx --preset article-gif --theme paper --appearance light -o assets/fig1_light.gif
    animatix render scenes/fig1.amx --preset article-gif --theme studio --appearance dark -o assets/fig1_dark.gif
    ```
- **Static diagram / trade-off curve (`animatix render --at <t>`):**
  - Canvas: `canvas_size: (960, 540)`, single clean frame:
    ```sh
    animatix render scenes/fig3_curve.amx --at 0.5s -o assets/fig3_curve.png
    ```
- **Interactive Web / Blog / Astro / MDX (One `.amx` → Three-State Output):**
  - Add `#cue:<chapter>` markers in the `.amx` scene for clickable chapter buttons, then generate a self-contained interactive `<amx-player>` HTML embed that auto-syncs `prefers-color-scheme` (`paper`/`light` ↔ `studio`/`dark`) and falls back gracefully to the delta GIF/poster on `<noscript>` or `amxerror`:
    ```sh
    animatix render scenes/fig1.amx --preset article-gif -o assets/fig1.gif
    animatix render scenes/fig1.amx --gif ./fig1.gif --poster ./fig1_poster.png -o assets/fig1.html
    ```
- **Self-hosted Web / HTML / MDX / Slides (MP4 preferred — 5–10× smaller than GIF):**
  - Canvas: `canvas_size: (960, 540)` for articles or `(1280, 720)` for video/slides. If FFmpeg is missing, run `animatix doctor --install -y` once:
    ```sh
    animatix render scenes/fig1.amx -o assets/fig1.mp4
    animatix render scenes/fig1.amx --at <rest_s> -o assets/fig1_poster.png
    ```

## 5. Embedding & prose integration rules

- **Mode A (non-destructive):** Keep the original article text verbatim in `article_with_animations.md`. Insert only the figure block + concise caption at each approved anchor, and provide a short manifest listing each figure's anchor and files so the author can paste them into CMS platforms if preferred.
- **Mode B (cohesive prose):** Write each section so the paragraph immediately before a figure frames the concrete question and the paragraph after interprets what the visual showed—never dump raw animation descriptions ("as we can see in this animation, a blue box moves right"). Ensure every example referenced in prose matches the exact entities and indices shown in the figure.
- **Platform-specific embed templates:**
  - *GitHub / Static Markdown (relative assets supported):*
    ```markdown
    ![Figure 1: <concise accessible description>](assets/fig1_slug.gif)
    *Figure 1 — <one-sentence takeaway matching the surrounding section>. ([Static keyframe](assets/fig1_slug_poster.png))*
    ```
  - *WeChat / Zhihu / Paste-into-CMS (no broken relative links):*
    ```markdown
    ![Figure 1: <concise accessible description>](assets/fig1_slug.gif)
    *Figure 1 — <one-sentence takeaway matching the surrounding section>.*
    ```
  - *Self-hosted Web / HTML / MDX (instant poster preview + tiny video payload):*
    ```html
    <figure>
      <video src="assets/fig1_slug.mp4" poster="assets/fig1_slug_poster.png" autoplay loop muted playsinline width="960"></video>
      <figcaption>Figure 1 — One-sentence takeaway matching the surrounding section.</figcaption>
    </figure>
    ```
  - *Dual-theme Light/Dark Markdown & HTML (GitHub / Docs / Blog with dark mode):*
    ```html
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="assets/fig1_slug_dark.gif">
      <img src="assets/fig1_slug_light.gif" alt="Figure 1: concise accessible description" width="960">
    </picture>
    ```
