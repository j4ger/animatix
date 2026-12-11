# Components and primitives cheatsheet

Every fact here is local to this skill; no repository import is needed.

## Layout components

These signatures match the shared layout module. `theme.*`, `roles::*`, and palette tokens such as `surface.primary`, `stroke.default`, and `text.primary` are engine tokens. The helpers `unit()`, `content_width()`, and `takeaway_y()` are ordinary functions; a standalone scene either copies them beside the component body or imports a project-local copy of the module.

| Component | Exact signature | Public interface |
| --- | --- | --- |
| `MetricCard` | `MetricCard(label: Str, value: Str, detail: Str, width: Num, height: Num, ink: Color = text.primary, raised: Bool = false)` | `pub self.card_label.text as label`; `pub self.card_value.text as value`; `pub self.card_detail.text as detail` |
| `SceneCaption` | `SceneCaption(text: Str, level: Str = roles::body, plate: Bool = false, placement: Vec2 = (scene_width / 2, takeaway_y()))` | `pub default self.caption.text`; `pub fn enter(motion: Str = "subtle")` |
| `SequenceTile` | `SequenceTile(value: Str, extent: Vec2, face: Color = surface.primary)` | `pub default self.digit.text as value`; `pub self.tile.color as face` |
| `CaptionPlate` | `CaptionPlate(text: Str, level: Str = roles::body, width: Num = content_width())` | `pub default self.label.text` |
| `SignalLane` | `SignalLane(extent: Vec2, domain: Vec2, span: Vec2)` | Contains `graph: Graph` with a `@slot`; no public exports |

Use a layout component only when it removes work. Instance placement, scale, and ordinary size properties stay on the caller. `SignalLane` expects plotted children inside its slot.

### Using a layout component standalone

Copy the component body and every helper it references into the scene file, or place them in a local module next to the scene and import that local file. Keep the original parameter order and defaults so callers can still bind positionally or by name. Do not reach outside the skill directory.

## Core primitives

| Primitive | Constructor and key properties |
| --- | --- |
| `Rect` | `Rect((width, height))`, e.g. `Rect((16%, 9%))`; `color`, `stroke`, `stroke_width`, `corner_radius`, `fill_opacity`, `stroke_progress`, `at` |
| `Circle` | `Circle(radius)`, e.g. `Circle(5%)`; shorthand for an `Ellipse` with equal radii |
| `Ellipse` | `radius_x` / `radius_y`, or `size: (width, height)`; same paint properties as `Rect` |
| `Line` | `Line(from, to)`; stroke-oriented: `stroke`, `stroke_width`, `at` |
| `Arrow` | `Arrow(from, to)`; `stroke`, `stroke_width`, `head_size` (default 10), `at`; endpoints accept `actor.anchor` |
| `Path` | `commands: {move_to(...), line_to(...), quad_to(...), curve_to(...), close()}`; or `icon: "<name>"` with `scale`; `color`, `stroke`, `stroke_width`, `fill_opacity`, `stroke_progress`, `at` |
| `Text` | `Text("...")`; `font_size`, `color`, `at`, `role`, `text_anchor`, `text_align`, `text_max_width`, `fit_min_size`, `fit_max_lines` |
| `Math` | `Math, text: "a^2 + b^2 = c^2"` or `$$ ... $$`; `font_size` default 48, `color`, `text_max_width`, `highlight_color`, `highlight_opacity`, `highlight_padding`, `highlight_radius` |
| `Code` | `Code("...")`; `text` (alias `code`), `language`, `font_size` default 24 |
| `Counter` | `Counter(value)`; `value`, `prefix`, `suffix`, `decimals` default 0, `comma` default false, `font_size`, `color`, `at` |
| `Graph` | `x_domain`, `y_domain`, `size`, `x_ticks`, `y_ticks`, `grid`, `ticks`, `tick_labels`, `at`; children use math coordinates |
| `PlotCurve` | `kind: "cartesian" | "polar" | "parametric" | "implicit"`; `func`, `x_domain`, `y_domain`, `t_domain`, `color` / `stroke`, `width` / `stroke_width`, `tolerance`, `max_depth`, `resolution` |
| `BarChart` | `data: {(key, value), ...}`; `size`, `bar_width`, `gap`, `bar_colors`, `show_axis`, `show_labels`, `direction`, `max_value`, `color`, `stroke`, `stroke_width`, `at` |

`BarChart` accepts literal data or `zip(labels, values)`. Assigning `chart.data` at a keyframe interpolates heights by key. A standalone chart sizes its scale from the largest positive value; inside a `Graph` it uses the graph's x/y domains. Keep `max_value: "auto"` and fix `y_domain` when comparing states.

## Containers

| Container | Behavior |
| --- | --- |
| `Group` | Structural wrapper and transform parent; no layout algorithm. Children keep authored positions and sizes; auto axes publish the placed content union. |
| `Row` | Horizontal auto-layout: `gap`, `padding`, `align: "start" | "center" | "end"`. |
| `Col` | Vertical auto-layout: `gap`, `padding`, `align: "start" | "center" | "end"`. |
| `Stack` | Overlapping layers around one origin: `align: "start" | "center" | "end"`, `padding`; `gap` is accepted but ignored with a build warning. |
| `Space3D` | 2D canvas actor holding a model space. `view: "iso"`, `ortho(az, pitch)`, or `perspective(az, pitch, distance)`; `at`, `scale`. Model X points right, Y faces the observer, Z points up. Children use `xyz` and `rotate_deg`. |

`Row`, `Col`, and `Stack` accept `backdrop: true` plus `backdrop_color`, `backdrop_radius`, `backdrop_stroke`, and `backdrop_stroke_width`. Root layout containers default to `scene.center`.

## Icons

`Path, icon: "<name>"` accepts these 25 stroke marks, derived from Lucide: `arrow-down`, `arrow-down-left`, `arrow-down-right`, `arrow-left`, `arrow-left-to-line`, `arrow-right`, `arrow-right-to-line`, `arrow-up`, `arrow-up-left`, `arrow-up-right`, `check`, `chevron-down`, `chevron-left`, `chevron-right`, `chevron-up`, `code`, `menu`, `minus`, `move-horizontal`, `move-vertical`, `plus`, `slash`, `trending-down`, `trending-up`, `x`.

Icons use a 24×24 grid with its origin at the top left and are not auto-centered. To display one at `size` pixels, set `scale: size / 24`. Aligning an icon's center with a text center takes half its displayed grid height. Trace it on with `draw_in`.

## Exports, assignment, and visibility

- `pub self.<child>.<prop> as <alias>` exposes a child's property or named point on the component instance. Callers use `instance.<alias>`.
- `pub default self.<child>.<prop> [as <alias>]` makes that child property the component's direct-assignment target, so `caption = "Next"` or `tile[0] = "9"` works while the named form still works.
- Attachment points are named edges and centers such as `actor.left`, `actor.right`, `actor.top`, `actor.bottom`, `actor.center`, and nested forms such as `metric.card_label.right`.
- Use the two-section skeleton: delayed entrants before the first keyframe (seeded hidden, no `opacity: 0` needed) and first-frame-visible actors inside `#0s`. An entrance (`fade_in`, `wipe_in`, `draw_in`, `reveal_in`) or an explicit `opacity` reveals a hidden actor; an actor declared inside a keyframe is visible immediately.
- An explicit `opacity: 0` is a seed that an entrance lifts to 1.0; other authored opacities are where the actor settles.
- Multi-target calls take an actor list: `fade_in({a, b}) [0.5s]`; a user timeline function whose first parameter is `Actor` auto-lifts the same way (`soft_entrance({a, b}) [delay: 60ms]`). Animate a variable track with `let phase = 0` then `phase += pi [6s, in_out]`; use compound property assignments (`dot.at += (80, 0) [0.6s]`, `card.scale *= 1.15 [0.3s]`) outside `always`.
- Round-trip with `[0.4s, out, yoyo]` or `[0.5s, out, hold: 0.1s, yoyo]` (`dur` is the full trip; only continuously interpolatable properties and variable tracks). Broadcast keyframe assignments with `arr[*].opacity = 1 [0.4s]` or `arr[0..=3].opacity = 0.25` (inclusive `..=`).
- `with_alpha(color, 0)` replaces a color's alpha while keeping its RGB; prefer it over rebuilding an `rgba(...)` tuple.
