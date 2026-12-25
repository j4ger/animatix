# Motion and Aesthetics Direction

Make every scene look like a crafted motion-graphics explainer, not a flat static slide. Keep every technique grounded in built-in Animatix DSL primitives and `std/*` modules.

## 1. Atmospheric Depth, Paint Order & Surface Craft
- **CRITICAL paint-order rule (`Backdrop` / `Atmosphere` FIRST inside `#0s`):** Always open `#0s` first and declare `bg: Backdrop(...)` and `atmo: Atmosphere(...)` as the **very first actors inside `#0s`**, BEFORE any titles, cards, graphs, or `Space3D`.
  - Never declare `Backdrop` before `#0s` (triggers `build.never-revealed` warnings).
  - Never declare titles/cards before `#0s` and `Backdrop` inside `#0s` (the opaque `Backdrop` will paint **on top** of earlier declarations and hide the entire scene!).
- **Verified `std/fx` recipes (copy-paste directly):**
  - Dark technical / studio explainers:
    ```amx
    import "std/fx"
    #0s
    bg: Backdrop("dot_grid"), opacity: 0.22        // or "cross_grid" / "blueprint_grid"
    atmo: Atmosphere(glow_color: theme.color.accent, glow_strength: 0.16, vignette_amount: 0.35)
    ```
  - Light editorial / paper explainers (`theme: "paper", appearance: light`):
    ```amx
    import "std/fx"
    #0s
    bg: Backdrop("paper_grain", grain_amount: 0.03)
    ```
  - Technical blueprint (`theme: "blueprint", appearance: dark`):
    ```amx
    import "std/fx"
    #0s
    bg: Backdrop("blueprint_grid"), opacity: 0.32
    atmo: Atmosphere(glow_color: theme.color.accent, glow_strength: 0.14, vignette_amount: 0.3)
    ```
- **Layered surfaces:** Separate canvas (`theme.color.bg`), cards (`theme.color.surface`), raised focal cards (`theme.color.surface_raised`), and inactive hairlines (`theme.color.line_subtle`, not loud `theme.color.line`). Use `with_alpha(theme.color.accent, 0.14)` for soft active badge/status fills.
- **Color restraint:** Use 1 neutral hierarchy + at most 2–3 distinct semantic hues (`accent`, `accent_2`, `ok`, `warn`, `danger`). Never pair `accent` and `info` as competing categories in `studio` (both are cyan).

## 2. Typography, Code & Visual Hierarchy
- **Three clear levels:** Uppercase tracked eyebrow (`accent` or `ink_muted`) → crisp primary title (`ink`) → concise body/annotations (`ink_secondary`).
- **Generous breathing room:** Keep at least `6%` outer canvas margin, `>= 24px` inner card padding, and clear separation between header band, focal stage, and footer takeaway. Let negative space frame the hero subject instead of cramming boxes edge-to-edge.
- **Short scannable copy:** Keep card titles to 1–3 words, subtitles to <= 6 words, and footer takeaways to a single crisp sentence.
- **Literal UTF-8 punctuation:** Write literal UTF-8 symbols (`·`, `×`, `°`, `→`, `—`) directly in AMX strings—never JavaScript `\uXXXX` escapes (AMX prints `\u00b7` verbatim).
- **Syntax-highlighted code blocks (`import "std/media"`):** Pass multi-line code using `\n` inside a single string to `CodeFrame`:
  ```amx
  import "std/media"
  #0s
  snippet: CodeFrame(code: "let s = String::from(\"hi\");\nlet t = s;\nprintln!(\"{}\", t);", language: "rust", title: "ownership.rs", width: 520, font_size: 18), at: (340, 360), opacity: 0
  ```

## 3. Motion Choreography (Verified Recipes — Stop Spamming Plain `fade_in`)
Match each entrance and emphasis motion to what the object *is*:
- **Titles & headlines:** `reveal_in(title) [0.55s, out]`
- **Arrows, connectors, rules & curves:** `draw_in(arrow) [0.45s, out]` (works on `Arrow`, `Line`, and `PlotCurve` too!)
- **Charts & panels:** `wipe_in(graph, direction: bottom) [0.65s, out]` — valid `direction` values are strictly `left | right | top | bottom` (never `up`/`down`).
- **Cards, badges & focal panels:** Declare with `opacity: 0, scale: 0.94`, then animate:
  ```amx
  fade_in(card) [0.35s, out]
  card.scale = 1.0 [0.45s, spring_snappy]
  ```
- **Progressive spotlighting (no `fade_in(..., to: ...)`!):** `fade_in` has **no `to:` parameter**. To dim inactive stages and spotlight the active stage, assign `.opacity` and `.scale` directly:
  ```amx
  other_card.opacity = 0.55 [0.3s, out]
  active_card.scale = 1.04 [0.35s, spring_snappy]
  ```
  Then restore `opacity = 1.0` and `scale = 1.0` on the final resting beat so the poster frame is balanced and legible.
- **Staggered rhythm:** Chain related elements with `#+0.12s`–`#+0.25s` staggers so the eye tracks one causal step at a time. Never dump 5+ objects simultaneously, and avoid dead 2-second pauses.
- **Math emphasis:** Mark sub-expressions with `@term{...}` and call:
  ```amx
  highlight(target: eq, term: "term", color: with_alpha(theme.color.accent, 0.24), blend: normal, padding: 6, radius: 5) [0.65s]
  ```

## 4. 3D Visual Polish (`Space3D`)
- **Paint order (critical):** Declare `Backdrop` → `Atmosphere` → `Space3D` → 2D headers & HUD cards inside `#0s`. Later declarations paint on top, ensuring rotating 3D floor plates or arms never clip over 2D telemetry cards.
- **Lighting & shadows:** Set `lighting: studio_pbr` (clean physical) or `cyber_rim` (dramatic rim-lit dark showcase) with `shadows: true` for grounded mechanical/architectural scenes (`shadows: false` only for flat schematic diagrams).
- **Purposeful camera motion:** Use smooth `[..., in_out]` azimuth/pitch sweeps to reveal depth while keeping the entire 3D silhouette outside the 2D title and HUD card regions across the full orbit.

## 5. Self-Critique Before Delivery
When inspecting `inspect_visual` (both `storyboard` and full-res `frame`), ask:
1. Does the storyboard show clear visual progression across beats, or do frames look nearly identical?
2. Is there a clear focal point and comfortable negative space, or does the canvas feel cramped/empty?
3. Are inactive borders subtle and active states unmistakable, with zero 3D-over-2D or text clipping?
4. Would the final resting frame (`t = rest_s`) stand on its own as a polished blog/keynote hero graphic?
