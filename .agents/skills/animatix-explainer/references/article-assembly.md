# Multi-figure style consistency & article assembly

Use this guide whenever delivering an article with 1 or more paired Animatix figures (both Mode A Article Companion and Mode B From-Scratch Explainer).

## 1. Standard project layout

Keep source, shared style, rendered media, and article copy cleanly separated so figures can be re-exported (e.g., switching `paper` ↔ `editorial-dark`) without rewriting prose:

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
    ├── fig1_<slug>_poster.png    # Resting-frame static fallback / preview
    ├── fig2_<slug>.gif
    └── fig2_<slug>_poster.png
```

## 2. Shared Style Bible (`shared/theme.amx`)

For any article with 2+ figures, create `shared/theme.amx` first and `import "../shared/theme.amx"` in every scene so all figures share one visual language:
- **Theme alignment:** Match the reading surface—use `colorscheme: "paper"` or `"default-light"` for light-background blogs, Markdown docs, and academic notes; use `colorscheme: "editorial-dark"` for dark web essays, videos, and slide decks.
- **Consistent semantic colors:** Bind domain roles once (e.g., `pub let col_input`, `pub let col_highlight`, `pub let col_warning`) so "active state" or "write path" means the same color in Figure 1 and Figure 3.
- **Reusable primitives:** If multiple figures share the same card, node, or badge layout, extract a `pub component` in `shared/` following `animatix-component`.

## 3. Export presets by delivery target

Format every `.amx` with `animatix fmt` before exporting, and always export a resting-frame PNG poster (`--time <rest_s>`) alongside animated files so readers in static PDFs/RSS/slow networks still see the clearest keyframe:

- **Article-embed GIF (Markdown, Blog, WeChat, Zhihu):**
  - Canvas: `canvas_size: (960, 540)` (readable typography at article column width while keeping GIF file size compact), duration `6–10s`.
  - Commands:
    ```sh
    animatix render gif scenes/fig1.amx --fps 15 -o assets/fig1.gif
    animatix render image scenes/fig1.amx --time <rest_s> -o assets/fig1_poster.png
    ```
- **Web / Video / Slides (MP4 or WebM):**
  - Canvas: `canvas_size: (1280, 720)`, duration `8–12s`.
  - Commands (if FFmpeg is missing, run `animatix setup ffmpeg -y` once):
    ```sh
    animatix render video scenes/fig1.amx -o assets/fig1.mp4
    animatix render image scenes/fig1.amx --time <rest_s> -o assets/fig1_poster.png
    ```

## 4. Embedding & prose integration rules

- **Mode A (non-destructive):** Keep the original article text verbatim in `article_with_animations.md`. Insert only the figure block + concise caption at each approved anchor, and provide a short manifest listing each figure's anchor and files so the author can paste them into CMS platforms if preferred.
- **Mode B (cohesive prose):** Write each section so the paragraph immediately before a figure frames the concrete question and the paragraph after interprets what the motion showed—never dump raw animation descriptions ("as we can see in this animation, a blue box moves right").
- **Markdown embed template:**
  ```markdown
  ![Figure 1: <concise accessible description of what the animation shows>](assets/fig1_slug.gif)
  *Figure 1 — <one-sentence takeaway matching the surrounding section>. ([Static keyframe](assets/fig1_slug_poster.png))*
  ```
- **HTML embed template (for standalone HTML explainers or web blogs):**
  ```html
  <figure>
    <video src="assets/fig1_slug.mp4" poster="assets/fig1_slug_poster.png" autoplay loop muted playsinline width="960"></video>
    <figcaption>Figure 1 — One-sentence takeaway matching the surrounding section.</figcaption>
  </figure>
  ```
