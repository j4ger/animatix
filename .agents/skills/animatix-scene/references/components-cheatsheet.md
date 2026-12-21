# Components and Authoring Conventions Cheatsheet

For complete, auto-generated built-in catalogs (synced from engine SSOT via `cargo xtask sync-docs`), consult:
- `actors-cheatsheet.md` — all 2D/3D built-in actors, positional constructors, direct-assignment targets (`[=prop]`), child slots, and actor-exclusive properties.
- `effects-cheatsheet.md` — all 17 `Filter` GPU post-processing & backdrop effect stages, parameters, pixel units, and identity values.
- `properties-cheatsheet.md` — all properties with authored types, enum variants, animation/assignability flags (`[AS]` / `[A]` / `[S]` / `[I]`), and applicable actors.
- `stdlib-cheatsheet.md` — all built-in functions, domain namespaces (`phys::`, `stats::`, `curve::`, `list::`, `color::`), and timeline actions (`fade_in`, `draw_in`, `wipe_in`, etc.).

Start from the **built-in standard library (`std/*`)** — zero external files or copy-paste required:

<!-- BEGIN GENERATED: std-modules -->
- `std/layout`
- `std/diagram`
- `std/media`
- `std/fx`
<!-- END GENERATED: std-modules -->

Import any module directly (`import "std/layout"`). To customize a module locally, run `animatix eject std/<module>` (e.g. `animatix eject std/diagram -o shared/diagram.amx`). All built-in components use bare enum roles (`roles::eyebrow`, `roles::title`, `roles::body`, `roles::note`, `roles::metric`, `roles::formula`) and the 16 `theme.color.*` tokens.

## Built-in standard library (`std/*`)

### `std/layout` — responsive layout
Helpers: `unit()`, `content_width()`, `is_stacked()`.
- `Frame(eyebrow: Str = "", title: Str = "")` — editorial header, `@slot` main stage, `@slot` footer
- `Split(ratio: Num = 0.56, gap: Num = theme.gap, width: Num = content_width(), height: Num = h - 2 * theme.margin)` — side-by-side or stacked based on aspect ratio
- `Focus(inset: Num = theme.inset, face: Color = theme.color.surface, border: Color = theme.color.line_subtle, border_width: Num = unit(), raised: Bool = false)` — centered surface card with optional shadow
- `GridStage(cols: Num = 3, compact_cols: Num = 2, gap: Num = theme.gap, padding: Num = theme.inset)` — responsive column count
- `Overlay(hud_inset: Num = theme.margin, scrim_height: Num = 128 * unit(), scrim_color: Color = theme.color.bg)` — full-bleed stage with top-left HUD row and bottom caption scrim

### `std/diagram` — diagrams & annotations
- `Node(label: Str, sublabel: Str = "", width: Num = 210 * u(), height: Num = 84 * u(), face, border, accent, ink)` — labeled node with top accent stripe
- `Edge(from: Vec2 = (0, 0), to: Vec2 = (120, 0), label: Str = "", ink, width, head_size)` — directed arrow with optional midpoint pill label
- `Badge(label: Str = "TAG", tint, face, border, ink)` — status/category pill with accent dot
- `Callout(title: Str = "", body: Str = "", width: Num = 320 * u(), tint, face, border)` — annotated card with eyebrow title and body copy

### `std/media` — framed media & formulas
- `CodeFrame(code: Str, language: Str = "rust", title: Str = "", width: Num = 560 * u(), font_size: Num = 18 * u(), line_numbers: Bool = true, face, header_face, border)` — syntax-highlighted code window
- `FormulaCard(formula: Str, caption: Str = "", width: Num = 480 * u(), font_size: Num = 38 * u(), face, border, ink)` — elevated math display card
- `SubtitleBar(text: Str, width: Num = w - 2 * theme.margin, face, border, ink)` — glass-backed lower-third/narration caption bar
- `BrowserFrame(url: Str = "https://example.com", width: Num = 640 * u(), face, header_face, border)` — browser chrome with traffic dots, URL pill bar, and `@slot` content stage
- `TerminalFrame(title: Str = "terminal", width: Num = 600 * u(), face, header_face, border)` — terminal prompt window wrapping `@slot` (`Code` or custom actors)
- `WindowFrame(title: Str = "", width: Num = 640 * u(), face, header_face, border)` — clean desktop application window chrome wrapping `@slot`
- `SpotlightBox(label: Str = "", width: Num = 240 * u(), height: Num = 120 * u(), accent, scrim)` — accent callout highlight ring with optional label badge

### `std/fx` — atmosphere & glass
- `Atmosphere(glow_color, glow_strength, glow_center, glow_reach, blend, vignette_amount, vignette_radius, vignette_softness, vignette_color, grain_amount, grain_animated)` — stage backdrop composed of `Vignette`, `Grain`, floor `Rect`, and radial glow `Ellipse`
- `GlassPanel(size, radius, fill, border, border_width, inset, align, gap)` — translucent glass surface with border and ambient shadow

## Local supplementary kit (`assets/layout-kit.amx`)

Kept for legacy/template scenes that need `MetricCard`, `SceneCaption`, `SequenceTile`, `CaptionPlate`, or `SignalLane` (plus `unit()`, `content_width()`, `tall()`, `takeaway_y()`, `soft_entrance()`, `Panel`). Copy the component body into your scene or import `assets/layout-kit.amx` locally.

| Component | Exact signature | Public interface |
| --- | --- | --- |
| `MetricCard` | `MetricCard(label: Str, value: Str, detail: Str, width: Num, height: Num, ink: Color = theme.color.ink, raised: Bool = false)` | `pub self.card_label.text as label`; `pub self.card_value.text as value`; `pub self.card_detail.text as detail` |
| `SceneCaption` | `SceneCaption(text: Str, level: Str = roles::body, plate: Bool = false, placement: Vec2 = (w / 2, takeaway_y()))` | `pub default self.caption.text`; `pub fn enter(motion: Str = "subtle")` |
| `SequenceTile` | `SequenceTile(value: Str, extent: Vec2, fill: Color = theme.color.surface)` | `pub default self.digit.text as value`; `pub self.tile.color as fill` |
| `CaptionPlate` | `CaptionPlate(text: Str, level: Str = roles::body, width: Num = content_width())` | `pub default self.label.text` |
| `SignalLane` | `SignalLane(extent: Vec2, domain: Vec2, span: Vec2)` | Contains `graph: Graph` with a `@slot`; no public exports |

### Theme accent hues (`studio` dark/light)

- **`theme.color.accent` and `theme.color.info` are both sky-blue/cyan hues** in `studio`. Do not use them to distinguish two competing series or states.
- Pair `theme.color.accent` with `theme.color.accent_2` (violet), `theme.color.ok` (emerald), `theme.color.warn` (amber), or `theme.color.danger` (coral).
- For inactive borders, prefer `theme.color.line_subtle` (low-alpha hairline) rather than `theme.color.line` so inactive frames do not overpower active elements. See `references/colors.md` for all 16 tokens and 4 built-in themes.

## Coordinate, Clipping & 3D Conventions

- **`BarChart` scaling:** Accepts literal data or `zip(labels, values)`. Assigning `chart.data` at a keyframe interpolates heights by key. Standalone charts scale from the largest positive value; inside a `Graph` they use the graph's x/y domains. Keep `max_value: "auto"` and fix `y_domain` when comparing states.
- **`Graph` child coordinates & clipping:** `PlotCurve`, `Heatmap`, `ContourSet`, `VectorField`, and `BarChart` inside a `Graph` use math coordinates (`PlotCurve` inherits parent `x_domain`). `x_ticks` / `y_ticks` accept either an explicit `{...}` list or an integer count (`0` hides ticks). Set `overflow: clip` on `Graph` to clip plotted children to the padded plot box while keeping outer axis tick labels unclipped. Place annotations (`Line`, `Arrow`, `Circle`) in scene space via `graph.map(x, y, space: "scene")`.
- **`Mask` vs `overflow: clip`:** Use `overflow: clip` on `Graph`, `Group` (with optional `corner_radius`), `Row`, `Col`, `Stack`, or `Grid` (auto-matches `backdrop_radius` when `backdrop: true`) for rectangular/rounded clipping. Use `Mask` for arbitrary vector shapes (`clip: <direct_child>` — accepts shapes, `Boolean`, `Text`, `Math`, `Code`, `Counter`, or `Svg`), rounded box masks (`size` + `corner_radius`), spotlight cutouts (`invert: true`), or framed windows where the clip shape also paints its own fill/stroke (`keep_clip: true`).
- **`Filter` labels:** Labels inside every `Filter` scope are scene-global — keep effect stage labels unique across the scene.
- **`Space3D` axes & primitives:** Model X points right, Y toward observer, Z up; `Cylinder` stands upright along local **+Z**; `Plane` maps local 2D `+y` to 3D `+Y`. `SurfacePlot` supports native quad wireframes via `stroke` + `stroke_width`. There is no built-in `Cone` (approximate with `Cylinder` `top_radius: 0`, a parametric `SurfacePlot`, `Lathe`, or `Mesh3D`).

## Icons

`Path, icon: "<name>"` accepts 25 Lucide-derived stroke marks: `arrow-down`, `arrow-down-left`, `arrow-down-right`, `arrow-left`, `arrow-left-to-line`, `arrow-right`, `arrow-right-to-line`, `arrow-up`, `arrow-up-left`, `arrow-up-right`, `check`, `chevron-down`, `chevron-left`, `chevron-right`, `chevron-up`, `code`, `menu`, `minus`, `move-horizontal`, `move-vertical`, `plus`, `slash`, `trending-down`, `trending-up`, `x`. Scale with `scale: size / 24`; trace on with `draw_in`.

## Component exports and attachment points

- `pub self.<child>.<prop> as <alias>` exposes a child's property or named point on the instance.
- `pub default self.<child>.<prop> [as <alias>]` sets the direct-assignment target (`caption = "Next"`, `tile[0] = "9"`).
- Named anchors include `actor.left`, `actor.right`, `actor.top`, `actor.bottom`, `actor.center`, and nested forms such as `metric.card_label.right`.
- For visibility, timing, `evolve` blocks, variable tracks, broadcasts, and `with_alpha`, see `references/engine-essentials.md`.
