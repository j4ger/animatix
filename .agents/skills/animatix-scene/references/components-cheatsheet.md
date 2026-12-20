# Components and primitives cheatsheet

Every component and helper below is bundled locally in `assets/layout-kit.amx`; no repository import is needed.

## Layout components (`assets/layout-kit.amx`)

`theme.*`, `roles::*`, and palette tokens (`theme.color.surface`, `theme.color.line`, `theme.color.ink`, etc.) are engine tokens. The helpers `unit()`, `content_width()`, and `takeaway_y()` (plus internal helpers `tall()`, `soft_entrance()`, and `Panel`) live in `assets/layout-kit.amx`.

| Component | Exact signature | Public interface |
| --- | --- | --- |
| `MetricCard` | `MetricCard(label: Str, value: Str, detail: Str, width: Num, height: Num, ink: Color = theme.color.ink, raised: Bool = false)` | `pub self.card_label.text as label`; `pub self.card_value.text as value`; `pub self.card_detail.text as detail` |
| `SceneCaption` | `SceneCaption(text: Str, level: Str = roles::body, plate: Bool = false, placement: Vec2 = (w / 2, takeaway_y()))` | `pub default self.caption.text`; `pub fn enter(motion: Str = "subtle")` |
| `SequenceTile` | `SequenceTile(value: Str, extent: Vec2, fill: Color = theme.color.surface)` | `pub default self.digit.text as value`; `pub self.tile.color as face` |
| `CaptionPlate` | `CaptionPlate(text: Str, level: Str = roles::body, width: Num = content_width())` | `pub default self.label.text` |
| `SignalLane` | `SignalLane(extent: Vec2, domain: Vec2, span: Vec2)` | Contains `graph: Graph` with a `@slot`; no public exports |

Use a layout component only when it removes work. Instance placement, scale, and ordinary size properties stay on the caller. `SignalLane` expects plotted children inside its slot.

### Using `assets/layout-kit.amx` standalone

Copy the needed component body and its helpers from `assets/layout-kit.amx` into your scene file, or copy `assets/layout-kit.amx` beside your scene and import it locally. Keep original parameter order and defaults so callers can still bind positionally or by name.

### Theme accent hues (`editorial-dark` / `editorial-light`)

- **`theme.color.accent` and `theme.color.info` are both sky-blue hues** (nearly identical in `editorial-dark` and close blues in light themes). Do not use them to distinguish two competing series or states.
- For distinct categorical or semantic hues, pair `theme.color.accent` (blue) with `theme.color.accent_2` (violet), `theme.color.ok` (mint/green), `theme.color.warn` (amber/gold), or `theme.color.danger` (coral/red).
- **`theme.color.line` in `editorial-dark` is high-contrast pure white.** For idle or inactive borders, use a low-saturation slate gray (e.g. `#4b5563` or `lerp(theme.color.surface, theme.color.ink_secondary, 0.3)`) so inactive frames do not visually overpower active elements.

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
| `Text` | `Text("...")`; `font_size`, `color`, `at`, `role`, `text_anchor` (`"left" \| "center" \| "right"`, plus compat aliases `"start" \| "end"`), `text_align`, `text_max_width`, `fit_min_size`, `fit_max_lines` |
| `Math` | `Math, text: "a^2 + b^2 = c^2"` or `$$ ... $$`; `font_size` default 48, `color`, `text_max_width`, `highlight_color`, `highlight_opacity`, `highlight_padding`, `highlight_radius` |
| `Code` | `Code("...")`; `text` (alias `code`), `language`, `font_size` default 24 |
| `Counter` | `Counter(value)`; `value`, `prefix`, `suffix`, `decimals` default 0, `comma` default false, `font_size`, `color`, `at` |
| `Graph` | `x_domain`, `y_domain`, `size`, `x_ticks`, `y_ticks`, `grid`, `ticks`, `tick_labels`, `at`; plotting children use math coordinates |
| `PlotCurve` | `kind: cartesian \| polar \| parametric \| implicit`; `func`, `x_domain`, `y_domain`, `t_domain`, `color` / `stroke`, `width` / `stroke_width`, `fill_to` (`none` \| `axis` \| `bottom` \| `top` \| number), `fill_opacity`, `tolerance`, `max_depth`, `resolution` |
| `ScatterPlot` | `points` or `data` (`List<Vec2>` or `List<Vec3>` for color-mapped values); `point_radius` (default 4), `point_shape` (`circle` \| `square` \| `diamond` \| `cross` \| `ring`), `palette`, `color_domain`, `color`, `stroke` |
| `BarChart` | `data: {(key, value), ...}`; `size`, `bar_width`, `gap`, `bar_colors`, `show_axis`, `show_labels`, `direction`, `max_value`, `color`, `stroke`, `stroke_width`, `at` |
| `Image` | `url` (alias `source`), `size`, `fit` (`contain` \| `cover` \| `fill`), `crop: (x, y, w, h)`, `corner_radius`, `at` |

`BarChart` accepts literal data or `zip(labels, values)`. Assigning `chart.data` at a keyframe interpolates heights by key. A standalone chart sizes its scale from the largest positive value; inside a `Graph` it uses the graph's x/y domains. Keep `max_value: "auto"` and fix `y_domain` when comparing states.

**`Graph` child coordinates:** `PlotCurve`, `ScatterPlot`, and `BarChart` inside a `Graph` automatically use math coordinates, and a child `PlotCurve` inherits the parent `Graph`'s `x_domain`. Place annotation primitives (`Line`, `Arrow`, `Circle`) in scene space and position them with `graph.map(x, y, space: "scene")`. When `x_domain` spans `0` (e.g. `(-4, 4)`), the Y-axis sits at `x = 0` in the center rather than on the left border.

## Containers

| Container | Behavior |
| --- | --- |
| `Group` | Structural wrapper and transform parent; no layout algorithm. Children keep authored positions and sizes; auto axes publish the placed content union. |
| `Row` | Horizontal auto-layout: `gap`, `padding`, `align: "start" \| "center" \| "end"`. |
| `Col` | Vertical auto-layout: `gap`, `padding`, `align: "start" \| "center" \| "end"`. |
| `Stack` | Overlapping layers around one origin: `align: "start" \| "center" \| "end"`, `padding`; `gap` is accepted but ignored with a build warning. |
| `Space3D` | 2D canvas actor holding a model space. `view: "iso"`, `ortho(az, pitch)`, or `perspective(az, pitch, distance)`; `at`, `scale`. Model X points right, Y faces the observer, Z points up. Children use `xyz` and `rotate_deg`. |

`Row`, `Col`, and `Stack` accept `backdrop: true` plus `backdrop_color`, `backdrop_radius`, `backdrop_stroke`, and `backdrop_stroke_width`. Root layout containers default to `scene.center`.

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

`Path, icon: "<name>"` accepts these 25 stroke marks, derived from Lucide: `arrow-down`, `arrow-down-left`, `arrow-down-right`, `arrow-left`, `arrow-left-to-line`, `arrow-right`, `arrow-right-to-line`, `arrow-up`, `arrow-up-left`, `arrow-up-right`, `check`, `chevron-down`, `chevron-left`, `chevron-right`, `chevron-up`, `code`, `menu`, `minus`, `move-horizontal`, `move-vertical`, `plus`, `slash`, `trending-down`, `trending-up`, `x`.

Icons use a 24×24 grid with its origin at the top left and are not auto-centered. To display one at `size` pixels, set `scale: size / 24`. Aligning an icon's center with a text center takes half its displayed grid height. Trace it on with `draw_in`.

## Component exports and attachment points

- `pub self.<child>.<prop> as <alias>` exposes a child's property or named point on the component instance; callers use `instance.<alias>`.
- `pub default self.<child>.<prop> [as <alias>]` sets the component's direct-assignment target (`caption = "Next"`, `tile[0] = "9"`) while keeping the named form.
- Named attachment points include `actor.left`, `actor.right`, `actor.top`, `actor.bottom`, `actor.center`, and nested forms such as `metric.card_label.right`.
- For visibility, timing, multi-target shorthands, variable tracks, broadcasts, and `with_alpha`, see `references/engine-essentials.md`.
