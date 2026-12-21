# Components and primitives cheatsheet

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

## Core primitives

| Primitive | Constructor and key properties |
| --- | --- |
| `Rect` | `Rect((width, height))`, e.g. `Rect((16%, 9%))`; `color`, `stroke`, `stroke_width`, `corner_radius`, `fill_opacity`, `stroke_progress`, `stroke_start`, `stroke_end`, `scale_x`, `scale_y`, `at` |
| `Circle` | `Circle(radius)`, e.g. `Circle(5%)`; shorthand for an `Ellipse` with equal radii |
| `Ellipse` | `radius_x` / `radius_y`, or `size: (width, height)`; arc/wedge/ring sector via `start_angle`, `end_angle` (radians), `inner_radius`; same paint properties as `Rect` |
| `Line` | `Line(from, to)`; stroke-oriented: `stroke`, `stroke_width`, `at` |
| `Arrow` | `Arrow(from, to)`; `stroke`, `stroke_width`, `head_size` (default 10), `at`; endpoints accept `actor.anchor` |
| `Brace` | `Brace(from, to)`; curly brace annotation with `label`, `direction` (`auto` \| `up` \| `down` \| `left` \| `right`), `sharpness` (default 0.5), `standoff` (default 18), `stroke`, `stroke_width`, `stroke_start`, `stroke_end` |
| `Path` | `commands: {move_to(...), line_to(...), quad_to(...), curve_to(...), close()}`; or `icon: "<name>"` with `scale`; `color`, `stroke`, `stroke_width`, `fill_opacity`, `stroke_progress`, `at` |
| `Text` | `Text("...")`; `font_size`, `color`, `at`, `role` (`roles::eyebrow \| title \| body \| note \| metric \| formula`), `text_anchor` (`left \| center \| right`), `text_align`, `text_max_width`, `fit_min_size`, `fit_max_lines`, `backdrop*` |
| `Math` | `Math, text: "a^2 + b^2 = c^2"` or `$$ ... $$`; `font_size` default 48, `color`, `text_max_width`, `highlight_color`, `highlight_opacity`, `highlight_padding`, `highlight_radius` |
| `Code` | `Code("...")`; `text` (alias `code`), `language`, `font_size` default 24 |
| `Counter` | `Counter(value)`; `value`, `prefix`, `suffix`, `decimals` default 0, `comma` default false, `font_size`, `color`, `at` |
| `Image` | `Image("path.png")`; `url` (alias `src`/`source`), `size` (alias `extent`), `fit` (`contain \| cover \| fill`), `crop: (x, y, w, h)`, `corner_radius`, `at`, `anchor`, `offset`. Missing files report build diagnostics; source changes are discrete. |
| `Svg` | `Svg("icon.svg")`; `url` (alias `src`), `scale`, `at`, `anchor`, `offset`. Supports timed keyframe transitions (midpoint snap). |
| `Video` | `Video, source: "clip.mp4"`; `in_point` (`0s`), `out_point`, `size`, `fit` (`contain \| cover`), `crop: (x, y, w, h)` normalized, `volume` (`0..1`), `playback_rate`, `end_behavior` (`hide \| hold`). |
| `Audio` | `Audio, source: "vo.wav"`; `volume` (default `1.0`), `loop`, `fade_in`, `fade_out`, `playback_rate`, `duck_under`, `duck_gain`, `transcript` (`.speech.json`, Whisper JSON, `.vtt`, `.srt` → enables `#label@marker` and `#label["word"]`). Bare `[5s]` trims; `delay: 1s` shifts start. |
| `Captions` | Speech-synced subtitles from `Cue` children, `transcript: "file"`, or `source: <audio_label>`; `caption_mode` (`karaoke \| karaoke_sweep \| pop \| line \| word \| block`), `active_color`, `inactive_color`, `backdrop*`, `pop_scale`, `font_size` (32), `text_max_width`, `max_lines` (2), `transition_time`, `caption_enter`, `caption_exit`, `caption_page_transition`, `at` (default `(w/2, h*0.85)`). |
| `Callout` | Leader line + arrowhead + label. Manual (`from`/`to`) or targeted (`target: actor`, `place: top \| bottom \| left \| right \| auto`, `standoff`, `to_offset`); `label`, `label_at`, `head_size`, `color`, `stroke`, `stroke_width`. |
| `Connector` | Live orthogonal connector following actor anchors: `from`, `to` (`actor.right`, `actor`, or `(x, y)`), `routing` (`elbow \| l_bend \| straight`), `arrow` (`true`), `corner_radius` (8), `head_size` (10), `stroke`, `stroke_width`. |
| `Graph` | `x_domain`, `y_domain`, `size`, `x_ticks`, `y_ticks`, `grid`, `ticks`, `tick_labels`, `at`; plotting children use math coordinates. |
| `PlotCurve` | `kind: cartesian \| polar \| parametric \| implicit`; `func`, `x_domain`, `y_domain`, `t_domain`, `color` / `stroke`, `width` / `stroke_width`, `fill_to` (`none` \| `axis` \| `bottom` \| `top` \| number), `fill_opacity`, `tolerance`, `max_depth`, `resolution`. |
| `ScatterPlot` | `points` or `data` (`List<Vec2>` or `List<Vec3>` for color-mapped values); `point_radius` (default 4), `point_shape` (`circle` \| `square` \| `diamond` \| `cross` \| `ring`), `palette`, `color_domain`, `color`, `stroke`. |
| `BarChart` | `data: {(key, value), ...}` or `zip(labels, values)`; `size`, `bar_width`, `gap`, `bar_colors`, `show_axis`, `show_labels`, `direction`, `max_value`, `color`, `stroke`, `stroke_width`, `at`. |

**`Graph` child coordinates:** `PlotCurve`, `ScatterPlot`, and `BarChart` inside a `Graph` automatically use math coordinates, and a child `PlotCurve` inherits the parent `Graph`'s `x_domain`. Place annotation primitives (`Line`, `Arrow`, `Circle`) in scene space and position them with `graph.map(x, y, space: "scene")`. When `x_domain` spans `0` (e.g. `(-4, 4)`), the Y-axis sits at `x = 0` in the center rather than on the left border.

## Containers & Filter effects

| Container | Behavior |
| --- | --- |
| `Group` | Structural wrapper and transform parent; no layout algorithm. Children keep authored positions and sizes. |
| `Row` | Horizontal auto-layout: `gap`, `padding`, `align: start \| center \| end`. |
| `Col` | Vertical auto-layout: `gap`, `padding`, `align: start \| center \| end`. |
| `Grid` | 2D layout container: `cols`, `gap`, `padding`. |
| `Stack` | Overlapping layers around one origin: `align: start \| center \| end`, `padding` (`gap` is ignored with a warning). |
| `Filter` | Compositing scope with ordered effect children before content. Supports optional `bounds: (x, y, w, h)` or backdrop mode (`BackdropBlur`, `BackdropColorGrade` with `size`/`corner_radius`). |
| `Space3D` | 2D canvas actor holding a 3D model space. `view: "iso"`, `ortho(az, pitch)`, or `perspective(az, pitch, distance)`; `at`, `scale`. Model X right, Y toward observer, Z up. |

**Built-in `Filter` effects (17 kernels):** `Blur`, `Bloom`, `ColorGrade`, `ChromaticAberration`, `Sharpen`, `Vignette`, `MotionBlur`, `Grain`, `Levels`, `DropShadow`, `Duotone`, `Edge`, `LensDistortion`, `Posterize`, `Atmosphere`, `Shimmer`, `Pixelate`. Labels inside every `Filter` scope are scene-global — keep them unique!

`Row`, `Col`, `Grid`, and `Stack` accept `backdrop: true`, `backdrop_color`, `backdrop_radius`, `backdrop_stroke`, and `backdrop_stroke_width`.

## 3D primitives (`Space3D`)

| Primitive | Key properties and orientation |
| --- | --- |
| `Box3D` | `size: (w, d, h)`, `xyz`, `rotate_deg`, `color`, `stroke`; six named artwork face slots (`@front`, `@back`, `@left`, `@right`, `@top`, `@bottom`) |
| `Cylinder` | `radius`, `top_radius`, `height`, `xyz`, `rotate_deg`, `color`, `stroke`; upright along local **+Z** axis, with `@top` / `@bottom` artwork caps |
| `Cone` | `Cone(radius, height)`; built-in alias for `Cylinder` with `top_radius: 0` (also accepts `top_radius` for frustums), `xyz`, `rotate_deg`, `color`, `stroke` |
| `Sphere` | `radius`, `xyz`, `color`, `stroke`; solid sphere centered at `xyz` |
| `Plane` | `xyz`, `rotate_deg`, `mount: "front" \| "back" \| "left" \| "right" \| "top" \| "bottom" \| "camera"`, `double_sided`; local 2D `+y` maps to 3D `+Y` |
| `Tube` | `func: (u) => (x, y, z)`, `t_domain`, `radius`, `color`; circular solid swept along a 3D parametric curve |
| `SurfacePlot` | `func: (x, y) => z` (`x_domain`, `y_domain`) or `(u, v) => (x, y, z)`, `resolution`, `color` |
| `Mesh3D` | `source: "model.glb"` (or `.stl`), `xyz`, `rotate_deg`, `scale` |
| `Anchor` | `xyz`; non-visual named 3D reference point |

Common GPU post-processing effects (`effects: [...]`) include `Blur`, `Glow`, `DropShadow`, `Outline` (`width`, `softness`, `color`, `opacity`), `Wave` (`amplitude`, `wavelength`, `phase`, `angle_deg`, `radial`, `center`), and `ChromaKey` (`amount`, `key_color`, `tolerance`, `softness`, `spill`).

## Icons

`Path, icon: "<name>"` accepts 25 Lucide-derived stroke marks: `arrow-down`, `arrow-down-left`, `arrow-down-right`, `arrow-left`, `arrow-left-to-line`, `arrow-right`, `arrow-right-to-line`, `arrow-up`, `arrow-up-left`, `arrow-up-right`, `check`, `chevron-down`, `chevron-left`, `chevron-right`, `chevron-up`, `code`, `menu`, `minus`, `move-horizontal`, `move-vertical`, `plus`, `slash`, `trending-down`, `trending-up`, `x`. Scale with `scale: size / 24`; trace on with `draw_in`.

## Component exports and attachment points

- `pub self.<child>.<prop> as <alias>` exposes a child's property or named point on the instance.
- `pub default self.<child>.<prop> [as <alias>]` sets the direct-assignment target (`caption = "Next"`, `tile[0] = "9"`).
- Named anchors include `actor.left`, `actor.right`, `actor.top`, `actor.bottom`, `actor.center`, and nested forms such as `metric.card_label.right`.
- For visibility, timing, `evolve` blocks, variable tracks, broadcasts, and `with_alpha`, see `references/engine-essentials.md`.
