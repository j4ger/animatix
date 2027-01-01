# Primitives

> [!NOTE]
> Quick reference for all Animatix primitives. For the full language specification, see [`spec.md`](spec.md). For the complete property registry, see [`properties.md`](properties.md).
>
> Each built-in primitive is defined once by a `PrimitiveInfo` identity card (`PrimitiveArchetype`, `PrimitiveCapabilities`, and actor-exclusive `own_properties`) in `crates/animatix-core/src/builtins/catalog/info_impl.rs` and paired 1-to-1 by symbol with its runtime behavior in `BUILT_INS`; see [`architecture.md`](architecture.md#14-primitive-architecture) for the unified Effect / Property / Actor model.

## Contents

- [1. Scene Primitives](#1-scene-primitives)
- [2. Graph Primitives](#2-graph-primitives)
- [3. Containers](#3-containers)
- [4. Annotations](#4-annotations)
- [5. Common Animated Properties](#5-common-animated-properties)
- [6. Known Media Gaps](#6-known-media-gaps)

---

## 1. Scene Primitives

### Text

**Properties:**
- `text`: String
- `font_size`: Number
- `color`: Color
- `at`: Tuple `(x, y)`

**Shorthand:** `title: Text("Hello World")` (positional constructor) and `title: "Hello World"` both set `text: "Hello World"`; direct assignment `title = "Updated"` updates `text` (`value_prop: text`).

`Text` content is always literal Unicode, including markup-looking characters
such as `$`, `#`, and backticks (except double-quoted string interpolation `{expr}` in source literals; escape literal braces as `{{` / `}}`). Use `Math` for AsciiMath formulas or `Code`
for monospace/syntax-highlighted source code. This behavior is the same in
native and web builds. In the browser, faces come from the SDK font manifest and
any TTF/OTF files provided by the embedding page; browser-installed fonts are
not scanned. The player loads required faces before building a scene and reports
missing glyphs in build diagnostics; see the [web player guide](../web/README.md).

**Example:**
```animatix
title: Text("Hello World"), font_size: 24, at: (640, 120)
```

Timed `text` assignments cross-fade source and target glyph sets on `Text` and
`Code`, and run smooth term-matched transitions on `Math`.

### Math

`Math` renders mathematical formulas using a pure-Rust AsciiMath parser and
OpenType `MATH` table layout (`Fira Math` bundled by default, shaped directly
with `ttf-parser` and `rustybuzz`). Supports inline named terms `@name{expr}`,
inline `color(spec, expr)` / `color(spec)(expr)`, and literal text spans
`"..."` / `text(...)`. See [Math & Graphs](spec.md#14-math--graphs) for full
AsciiMath syntax. [Live numbers in an equation](../examples/comparisons/manim/original/tex-and-numbers.amx)

**Properties:**
- `text`: String — AsciiMath formula source (supports `@name{expr}` named terms)
- `font_size`: Number (default `48.0`)
- `color`: Color
- `max_width`: Number — when positive, proportionally scales the rendered formula down to fit
- `at`: Tuple `(x, y)`
- `highlight_color`: Color — whole-actor highlight overlay color (action default `white`, behavior fallback blue)
- `highlight_opacity`: Number — opacity of whole-actor highlight, 0 = hidden, 1 = full (default `0.0`)
- `highlight_padding`: Number — padding around highlight box in local units (default `4.0`)
- `highlight_radius`: Number — corner radius of highlight rectangle (default `3.0`, or `2.0` via highlight cues)

**Shorthand:** `$$ ... $$` creates a `Math` actor from the trimmed formula body. A label is required. Modifiers are supported.

```animatix
eq: $$ x^2 + y^2 $$                    // desugars to: eq: Math, text: "x^2 + y^2"
eq: $$ x^2 $$ [2s, ease: bounce_in]    // with modifiers
```

**Actions & Transitions:**
- `highlight(target: eq, color: C, blend: B, padding: P, radius: R, outline: O, duration: D, ease: E)` — highlight the whole `Math` actor (or add `term: "name"` to target a single `@name{expr}` term independently)
- `unhighlight(target: eq, term: "name", duration: D, ease: E)` — fade out whole-actor highlight (or the named term when `term:` is given)
- `eq.text = "..." [dur]` — smooth formula morph: matched `@name{expr}` terms translate cleanly to their new positions (and crossfade when their geometry changes), while unmatched terms crossfade

**Example:**
```animatix
eq: Math, text: "E = @mc{m c^2}", font_size: 56, at: (640, 360)

#2s
  highlight(target: eq, term: "mc", color: yellow, blend: difference, duration: 800ms)

#4s
  eq.text = "E = @mc{m c^2} + p c" [600ms]

#5s
  unhighlight(target: eq, term: "mc", duration: 400ms)
```

### Code

Renders literal code using DejaVu Sans Mono by default (`font_size: 24.0`). Tabs
advance to four-column stops. Setting `language` to a supported tag activates
the built-in lightweight zero-regex lexer for syntax highlighting (case-insensitive:
`"rust"`, `"c"`, `"cpp"`, `"java"`, `"cs"`, `"go"`, `"js"`, `"ts"`, `"jsx"`,
`"tsx"`, `"swift"`, `"kotlin"`, `"wgsl"`, `"glsl"`, `"amx"`, `"python"`,
`"sh"`, `"toml"`, `"yaml"`, `"ruby"`, `"json"`, `"html"`, `"css"`, `"sql"`,
`"diff"`, plus common aliases). A raw multiline string (`r#"..."#`) preserves
indentation, quotes, and backslashes as written.
Token colours follow the active theme (`keyword`→`theme.color.danger`,
`function`→`theme.color.accent`, `string`→`theme.color.ok`, `number`→`theme.color.accent_2`,
`comment`→`theme.color.ink_muted`, `interpolation`→`theme.color.info`, `escape`→`theme.color.info`,
`annotation`→`theme.color.ink_secondary`), resolved at build like any other primitive's
`color`. Un-highlighted text keeps the actor's `color`, and glyph metrics (and
thus layout) are unchanged. An empty or unrecognized `language` warns (if
non-empty) and renders plain without failing the build.

**Properties:**
- `text`: String — source code to render (`code` is also accepted for compatibility)
- `language`: String — highlighting language tag (`"rust"`, `"python"`, `"cpp"`, …; case-insensitive)
- `font_size`: Number
- `color`: Color
- `at`: Tuple `(x, y)`
- `anchor`: Scene anchor
- `offset`: Tuple `(x, y)`

**Example:**
```animatix
snippet: Code, text: "let velocity = x + 1", language: "rust", font_size: 28, at: (640, 360)
```

### Counter

An animated rolling counter. Digit glyphs are prebaked and rolled vertically, and every digit column shares the widest digit's advance so proportional fonts do not jitter as the value changes.

**Properties:**
- `value`: Number — the displayed number; animate or assign it to roll the digits (default `0`)
- `prefix`: String — text prepended to the number
- `suffix`: String — text appended to the number
- `decimals`: Number — decimal places to display (default `0`)
- `comma`: Boolean — insert thousands-grouping commas (default `false`)
- `font_size`: Number
- `color`: Color
- `at`: Tuple `(x, y)`

`value`, `decimals`, `comma`, `prefix`, and `suffix` are sampled every frame,
including overrides from `always`. Prefix/suffix changes reuse cached text
compilation; typography changes rebuild the matching digit and symbol glyphs.
The digit-slot clip follows the sampled glyph metrics and affix widths, and
a `Counter` inside a layout container (`Row`, `Col`, `Grid`, `Stack`)
automatically updates its layout extent per frame as its value, decimals, or
affixes change. Serialized scene carry restores the authored tracks and rebuilds
derived Counter glyphs in the destination timeline, including subsequent affix
updates.

**Example:**
```animatix
kpi: Counter(1250), font_size: 48, color: accent.primary, suffix: " req/s", comma: true, at: center

#2s
kpi = 8490 [3s, in_out]   // `value_prop: value` also accepts `kpi.value = 8490`
```

### Svg

**Properties:**
- `source`: String — positional constructor `Svg(source)`
- `scale`: Number
- `at`: Tuple `(x, y)` or scene-relative percent tuple `(72%, 38%)`
- `anchor`: Scene anchor
- `offset`: Tuple `(x, y)`

**Example:**
```animatix
icon: Svg("web/logo.svg"), scale: 1.5, at: (640, 600)
```

Note: Missing files or invalid SVG contents report build diagnostics. `Svg.source` supports timed keyframe transitions like `Image.source`; SVG path sets snap at the midpoint of a timed assignment and update measured size.

### Image

**Properties:**
- `source`: String — positional constructor `Image(source)`
- `at`: Tuple `(x, y)` or percent tuple `(30%, 38%)`
- `anchor`: Scene anchor
- `offset`: Tuple `(x, y)`
- `size` (alias `extent`): Optional tuple `(width, height)` — defaults to intrinsic pixel size

**Example:**
```animatix
photo: Image("checker.png"), at: center, size: (180, 180)
```

Note: Missing files report build diagnostics. Source changes are discrete (crossfade requires manual opacity layering).

### Emitter

An `Emitter` can draw an authored vector component with `particle_shape`, or use the bubble, dust and spark presets. To animate the component during flight, pass a closure to `particle_animation`. Each particle plays the returned Timeline over its own lifetime. [See the component method and its caller](../examples/learn/particle-lifecycle.amx). Set `rate` for a continuous stream, call `burst` for one batch, or use `emit_pulse` for repeated batches. An origin such as `nozzle.top` follows an actor as it emits. Each particle continues from its own birth position. See the [authoring example and property meanings](spec.md#particle-emitters).

### Video

A video clip placed on the scene timeline. Declare it at the keyframe
where it should start, then animate its position, size, opacity or original
sound level with the regular actor properties.

| Property | Type | Default | Behavior |
| --- | --- | --- | --- |
| `source` | Str | Required | MP4 or MOV path relative to the scene file. The Web player also accepts a video URL. |
| `in_point` | Duration | `0s` | Inclusive start on the source clock. |
| `out_point` | Duration | End of the video stream | Exclusive end on the source clock. |
| `size` | Vec2 | Source display size | Width and height of the viewport in scene units. |
| `fit` | Enum | `contain` | `contain` fits the crop inside the viewport. `cover` fills the viewport and trims the excess. |
| `crop` | Vec4 | `(0, 0, 1, 1)` | Source rectangle `(x, y, width, height)` normalized to the display-oriented source, with its origin at the top left. |
| `volume` | Num | `0` | Original audio gain on native hosts, from 0 to 1. Keyframe it independently of the visual opacity. |
| `end_behavior` | Enum | `hide` | `hide` makes the picture transparent at the end. `hold` keeps the final in-range frame through the scene. Both stop the original sound. |

```animatix
#2s
  demo: Video, source: "recording.mp4", in_point: 3s, out_point: 10s,
    at: (540, 820), size: (900, 680), fit: cover,
    crop: (0.05, 0.10, 0.90, 0.80), volume: 0.25

#+500ms
  demo.volume = 0.1 [300ms]
```

The clip in this example plays from scene time `2s` to `9s`. An absolute,
relative or speech-anchored keyframe can set the start. The source, range, fit,
crop and end behavior are declaration-time settings. Use another actor to play
a different clip, even when it references the same file. Clips draw through
the ordinary scene compositing path, so groups, masks, overlays and scene
transitions can combine them with other actors.

See [Video clips](video.md) for playback and export requirements.

### Audio

A non-visual actor: it embeds an audio file into the exported video and can anchor keyframes to its transcript. It draws nothing.

**Properties:**
- `source`: String — path to the audio file, relative or absolute; a missing source warns and plays nothing (default `""`)
- `volume`: Number — playback volume multiplier (default `1.0`)
- `transcript`: String — path to a transcript file (Universal JSON, Whisper JSON, WebVTT, or SRT); its word and marker timings become keyframe anchors `#label@marker` and `#label["word"]`

**Timing modifiers:** the first bare time literal (for example `[5s]`) trims playback to that duration — without it the whole file plays; `delay: <time>` shifts the start on the global timeline. Named `duration:` modifiers are rejected.

All `Audio` actors in a scene (or composition) are mixed together during export, respecting each clip's `volume` and start offset.

**Example:**
```animatix
voice: Audio, source: "voiceover.mp3", transcript: "voiceover.speech.json", volume: 0.8
```

### Rect

**Properties:**
- `size` (alias `extent`): Tuple `(width, height)` — general rectangle dimensions (positional `Rect((width, height))`)
- `color`: Color
- `stroke` / `stroke_color`: Color
- `stroke_width`: Number
- `fill_opacity`: Number
- `stroke_progress`: Number
- `at`: Tuple `(x, y)`

**Examples:**
```animatix
// Rectangle with explicit size
r: Rect((160, 80)), color: blue, at: (400, 300)

// Square
sq: Rect((120, 120)), color: green, at: (400, 500)
```

### Ellipse (and `Circle` shorthand)

**Properties:**
- `size` (alias `extent`): Tuple `(width, height)` — bounding box dimensions
- `radius`: Number — equal horizontal & vertical radius (`Circle(r)` expands to `Ellipse` with `radius: r`)
- `color`: Color
- `stroke` / `stroke_color`: Color
- `stroke_width`: Number
- `fill_opacity`: Number
- `stroke_progress`: Number
- `at`: Tuple `(x, y)`

**Examples:**
```animatix
// Circle shorthand (radius 50 => 100x100 diameter)
c: Circle(50), color: red, at: (200, 200)

// Ellipse with explicit radii
halo: Ellipse, size: (180, 80), color: #00ffff, at: (640, 360)

// Ellipse via size tuple
halo: Ellipse, size: (180, 80), color: #00ffff, at: (640, 360)

// Dot
dot: Circle(3), color: #ffd700, at: (320, 240)
```

### Line

Stroke-oriented — no fill property. Supports positional `Line(from, to)`.

**Properties:**
- `from`: Tuple `(x, y)` in local actor coordinates
- `to`: Tuple `(x, y)` in local actor coordinates
- `stroke` / `stroke_color`: Color
- `stroke_width`: Number
- `at`: Tuple `(x, y)`

**Examples:**
```animatix
// Plain line
axis: Line((-120, 0), (120, 0)), stroke: white, stroke_width: 4, at: center
```

### Arrow

Stroke-oriented like `Line`, but with a filled triangular arrowhead. The head is painted with the same stroke color, so there is no separate fill.

**Properties:**
- `from`: Tuple `(x, y)` in local actor coordinates
- `to`: Tuple `(x, y)` in local actor coordinates
- `head_size`: Number — arrowhead length in scene pixels, clamped to at least 1 (default 10)
- `stroke` / `stroke_color`: Color — shaft and arrowhead
- `stroke_width`: Number
- `at`: Tuple `(x, y)`

`from` and `to` also accept an `actor.anchor` reference (for example `to: box.left`), resolved against the target's bounds each frame. Anchor names are the `scene.*` vocabulary: `top_left`, `top`, `top_right`, `left`, `center`, `right`, `bottom_left`, `bottom`, `bottom_right`.

**Example:**
```animatix
arrow: Arrow, from: (-40, 20), to: (40, -20), stroke: accent.primary, stroke_width: 4, head_size: 16
```

### Polygon

**Properties:**
- `points`: Tuple/list of point tuples — explicit vertex list
- `color`: Color
- `stroke` / `stroke_color`: Color
- `stroke_width`: Number
- `fill_opacity`: Number
- `stroke_progress`: Number
- `at`: Tuple `(x, y)`

**Examples:**
```animatix
// Explicit vertex list
badge: Polygon, points: {(-80, 0), (0, -70), (90, 0), (0, 80)}, color: #00ffff, at: (640, 360)

// Regular hexagon
hex: Polygon, points: {(-70, 0), (-35, -60), (35, -60), (70, 0), (35, 60), (-35, 60)}, color: #00ffff, at: (640, 360)
```

### Path

Uses structured commands (`move_to(...)`, `line_to(...)`, `quad_to(...)`, `curve_to(...)`, `close()`).

**Properties:**
- `commands`: Tuple/list of path commands
- `color`: Color
- `stroke` / `stroke_color`: Color
- `stroke_width`: Number
- `fill_opacity`: Number
- `stroke_progress`: Number
- `at`: Tuple `(x, y)`

**Example:**
```animatix
guide: Path, commands: {
  move_to(-120, 0),
  line_to(-40, -80),
  curve_to(20, -120, 80, 40, 140, -10),
  close()
}, stroke: white, stroke_width: 4, at: (640, 360)
```

A keyframed `commands` assignment morphs between authored paths. Assign
`shape.commands` inside `always` to compute the geometry from the current
frame, for example when a deformation follows a simulation clock. The
frame value takes precedence over a keyframed path on the same actor.
Stroke styling, trimming and use as a mask clip apply to the resulting path.

#### Mapping points and tangents

`path_map(commands, function, handle_scale: 0.01)` returns a new command list.
The function receives a point in the input path’s local coordinates and returns
a finite `Vec2` in the output path’s local coordinates. The actor’s `at` and
other transforms apply when the path is drawn. A timed assignment interpolates
to a mapped shape. Assign `commands` inside `always` to recompute the mapping
at each frame. A mapped list can also serve as the `along` route of a `move` call.

```animatix
let guide = {move_to(-60, 0), curve_to(-48, -40, -28, 30, 0, 0), quad_to(22, -30, 50, 5)}
let bend = (p) => (p.x, p.y + p.x * p.x / 80)
#0s
line: Path, at: (100, 65), commands: guide, stroke: white, stroke_width: 3, fill_opacity: 0
line.commands = path_map(guide, bend) [2s, ease: linear]
```

Each line, quadratic or cubic segment produces one cubic. Lines use handles
at one and two thirds of their length. Quadratics use exact degree elevation.
For an anchor `a`, its handle `h`, the mapping `f` and scale `s`, the
output anchor is `f(a)` and its handle is `f(a) + (f(a + s * (h - a)) - f(a)) / s`.
The default samples near each anchor to approximate the change in its tangent.
At `handle_scale: 1`, the function maps each handle directly. Affine maps
preserve the exact curve at every scale, up to numerical precision. For
a nonlinear map that changes rapidly along a long segment, add input segments
where you need the transformed curve to follow its pointwise image more closely.

The five structured commands use absolute coordinates. Every nonempty list
starts with `move_to`. An open subpath stays open. A new `move_to` starts a
separate subpath, and `close()` maps the return edge and closes the contour.
A segment after `close()` starts at that contour’s first point. The scale
must be finite and in `(0, 1]`. Invalid commands, raw SVG path strings, and
nonfinite coordinates reject the entire mapping.

[Open curve example](../crates/animatix/tests/fixtures/amx/animation/path-map-open.amx) · [Complex exponential on a closed square](../examples/comparisons/manim/community/warp-square.amx)

### Captions

Container for speech-synced subtitles. Cues come from `Cue` children or from a transcript file; the container draws the active cue and styles it, and only while a cue is active does anything render.

**Properties:**
- `transcript`: String — path to a transcript file (`.json`, `.vtt`, `.srt`); times are scene-relative and used when the container has no `Cue` children
- `source`: String — label of an `Audio` actor whose transcript supplies cues when the container has no `Cue` children or explicit transcript. The cues and word timings follow the clip start and respect its authored trim.
- `caption_mode`: Enum — `karaoke`, `karaoke_sweep`, `pop`, `line`, `word`, or `block`
- `active_color`: Color — color of the current word (in `karaoke`, also of words already spoken)
- `inactive_color`: Color — color of the not-yet-spoken words
- `backdrop`: Boolean — draw a rounded backdrop box behind the cue text
- `backdrop_color`: Color — backdrop fill
- `backdrop_radius`: Number — backdrop corner radius (default 8)
- `backdrop_padding`: Tuple `(x, y)` — padding around the text inside the backdrop (default `(16, 8)`)
- `pop_scale`: Number — scale multiplier applied to the current word in `pop` mode
- `font_size`: Number — cue text size (default 32)
- `max_width`: Number — wrap width in pixels for the cue text; `0` (default) leaves it on one line
- `max_lines`: Integer — lines per page, default `2`; `0` displays the entire cue at once. Both authored and wrapped lines count
- `transition_time`: Duration — fade-in duration from a cue's own start; `0s` (default) snaps
- `caption_enter`, `caption_exit`: Duration — fade durations at the cue boundaries. Both default to `0s`. A positive `caption_enter` takes precedence over `transition_time`.
- `caption_page_transition`: Duration — duration on each side of a page change. The outgoing page fades down before the boundary and the incoming page fades up after it. The default `0s` switches immediately.
- `color`: Color — base text color, used by `line` mode
- `at`: Tuple `(x, y)` — defaults to the lower part of the scene, `(width / 2, height * 0.85)`

Word timings for a `Cue` child are distributed evenly across its text.
Word-timed transcripts use their original timestamps. SRT and ordinary
WebVTT cues retain their explicit line breaks and use cue-level display.
When a cue has multiple pages, pages follow word timings where available
and otherwise split the cue time between them.
`karaoke_sweep` advances the highlight through shaped clusters over each
recorded word's interval. Captions without recorded word timings use the
cue's base text color. Fades apply to the text and its backdrop together.

**Example:**
```animatix
voice: Audio, source: "narration.mp3", transcript: "narration.speech.json"
subs: Captions,
  at: (640, 580),
  source: "voice",
  caption_mode: karaoke,
  active_color: accent.primary,
  inactive_color: text.muted,
  font_size: 28,
  backdrop: true,
  backdrop_color: (0.05, 0.08, 0.14, 0.92),
  backdrop_radius: 14,
  backdrop_padding: (28, 14),
  pop_scale: 1.15
```

### Cue

A leaf subtitle cue inside a `Captions` container. Rendering is entirely the container's — a `Cue` never draws on its own — so its styling (`font_size`, colors, backdrop) comes from the parent.

**Properties:**
- `text`: String — the cue's subtitle text
- `start`: Duration — cue start time
- `end`: Duration — cue end time
- `active_color`: Color — per-cue override of the container's `active_color`

`start` and `end` are both required: a cue is shown only while `start <= t < end`, and both default to `0s`, so a cue that omits either one is never visible.

**Example:**
```animatix
subs: Captions, at: (640, 580), caption_mode: pop, font_size: 28 {
  cue1: Cue, text: "Welcome to Animatix.", start: 0s, end: 2.4s
  cue2: Cue, text: "Captions follow every word.", start: 2.4s, end: 5s
}
```

---

## 2. Graph Primitives

### Icon names

`Path` also accepts `icon: icons::<snake_name>` (or `icon: "<name>"`) as build-time sugar for an authored
`commands:` list — 25 Lucide-derived stroke marks on a 24×24 grid, origin at the
top-left. Trace them on with `draw_in`; size them with `scale:`. See
[`spec.md`](spec.md) §Recipes for the full name list and the arc exclusion.

### Graph

A coordinate container that maps child actor positions to math coordinates. Use when you need to plot data (curves, vectors, etc.) with automatic coordinate mapping.

**Properties:**
- `x_domain`: Tuple `(min, max)`
- `y_domain`: Tuple `(min, max)`
- `size`: Tuple `(width, height)`
- `at`: Tuple `(x, y)`
- `x_ticks`, `y_ticks`: Brace lists of numeric tick values, for example `x_ticks: {0, 1, 2}`. Values inside the domain feed the marks, grid lines and enabled labels. An empty list suppresses ticks and labels for that axis.
- `grid`: Boolean — draw grid lines at tick positions
- `ticks`: Boolean — draw tick marks on axes
- `tick_labels`: Enum (`auto | both | x | y | none`) — draw numeric labels on axes

The `math-explainer` style spaces automatic major ticks according to the
declared graph dimensions and a conservative estimate of numeric label
width. The selected values drive the grid, marks and labels together.

### PlotCurve

Single-stroke curve plot. The `kind` property selects the sampling strategy.

**Properties:**
- `kind`: Enum (`cartesian | polar | parametric | implicit`)
- `func`: Closure — signature depends on `kind`
  - `cartesian`: `(x) => y`
  - `polar`: `(theta) => r`
  - `parametric`: `(t) => (x, y)`
  - `implicit`: `(x, y) => scalar`
- `x_domain`: Tuple `(min, max)`
- `y_domain`: Tuple `(min, max)`
- `domain`: Tuple `(min, max)` — used by `polar` and `parametric`
- `color` / `stroke`: Color
- `width` / `stroke_width`: Number
- `tolerance`: Number — adaptive subdivision threshold
- `max_depth`: Number — max recursion depth for adaptive sampling
- `resolution`: Number — sampling grid resolution for `implicit`

A curve inside a `Graph` uses the host’s plotting area and domains, including
during camera pans and zooms. Animate its canvas stroke with `stroke` (or
`color`) and `stroke_width`. For example, `graph.wave.stroke = red [1s]`
can run alongside a `func` transition, including an opacity blend.

For an ordinary drawing animation, animate `stroke_progress` from 0 to 1.
For a trace synchronized with a moving point, use a fixed `domain` and
advance the tip with the point’s clock. [Worked example](spec.md#14-math--graphs)

**Function Transitions**

All plot primitives support animated transitions between functions using timed `func` assignments:

```animatix
curve: PlotCurve, kind: cartesian, func: (x) => sin(x), stroke: accent.primary

#2s
curve.func = (x) => cos(x) [1s, ease: ease_in_out]
```

The default transition blends evaluated outputs at each sample point: `y = lerp(from(x), to(x), progress)`. This works for cartesian, polar, parametric, and implicit `PlotCurve`, plus `VectorField`, `Heatmap`, and `ContourSet` (their scalar/vector fields are blended per sample).

To cross-fade the two rendered plot outputs instead of blending function values, add `blend: opacity` to the assignment:

```animatix
curve.func = (x) => cos(x) [1s, blend: opacity]
```

`blend: output` is the default and can be written explicitly.

**Overlapping transitions:** If a new transition starts before the previous completes, the system freezes the current blend state and chains to the new target:

```animatix
#1s
curve.func = (x) => cos(x) [2s]  // 1s to 3s

#2s
curve.func = (x) => x^2 [1s]  // freezes at 50%, chains to x^2
```



### VectorField

Grid-sampled vector field rendered as arrows.

**Properties:**
- `func`: Closure `(x, y) => (dx, dy)` — returns a vector at each point
- `density`: Number — grid resolution (default 16)
- `x_domain`: Tuple `(min, max)`
- `y_domain`: Tuple `(min, max)`
- `size`: Tuple `(width, height)`
- `color` / `stroke`: Color

### Heatmap

Pixel-level scalar field visualization using colored rectangles.

**Properties:**
- `func`: Closure `(x, y) => scalar`
- `resolution`: Number — grid resolution (default 96)
- `x_domain`: Tuple `(min, max)`
- `y_domain`: Tuple `(min, max)`
- `size`: Tuple `(width, height)`
- `color`: Color — used as the "hot" color (alpha varies by scalar value)

Each sample pass automatically normalizes its finite values from minimum
(transparent) to maximum (the authored color's alpha). A constant finite field,
including zero or a negative constant, uses the midpoint alpha. NaN and infinite
samples are transparent and do not contribute to the range; an entirely
non-finite field is transparent. Very small and very large finite ranges retain
their relative intensity. This automatic range is local to each heatmap and each
frame; it does not preserve an absolute color scale across changing fields.

### ContourSet

Multiple level-set curves for a scalar function.

**Properties:**
- `func`: Closure `(x, y) => scalar`
- `levels`: Tuple of numbers — e.g. `(-2, 0, 2)`
- `resolution`: Number — sampling grid resolution (default 96)
- `x_domain`: Tuple `(min, max)`
- `y_domain`: Tuple `(min, max)`
- `size`: Tuple `(width, height)`
- `color` / `stroke`: Color

### Colorbar

A standalone color-scale legend bar with gradient ramp, ticks, and optional title/unit labels. Can bind live to a `Heatmap`, `ContourSet`, `VectorField`, or `Graph` via `target`, or define its own `palette` and `color_domain`.

**Properties:**
- `target`: Actor reference — optional color-mapped plot actor to inherit `palette` and `color_domain` from
- `palette`: Color scale / palette name or custom stop list
- `color_domain`: Tuple `(min, max)` — scalar value range mapped across the bar
- `orientation`: Enum — `vertical` (default) or `horizontal`
- `title`: String — optional scale heading
- `unit`: String — optional unit suffix appended to tick labels
- `tick_count`: Number — number of tick labels along the bar (default `5`)
- `size`: Tuple `(width, height)`
- `at`: Tuple `(x, y)`
- `font_size`: Number — tick and title font size
- `label_color`: Color — tick and title text color

**Example:**
```animatix
cb: Colorbar, target: field_graph.heat, orientation: vertical, title: "Temp", unit: "K", tick_count: 5, at: (1080, 360)
```

### NumberPlane

A standalone visual coordinate plane with auto-generated axes, grid lines, and tick marks. Use when you need a visual background grid/axes without hosting child plots.

**Properties:**
- `x_domain`: Tuple `(min, max)` — visible x-axis range
- `y_domain`: Tuple `(min, max)` — visible y-axis range
- `x_domain`: Tuple `(min, max)` or `(min, max, step)` — x range and optional grid/tick step
- `y_domain`: Tuple `(min, max)` or `(min, max, step)` — y range and optional grid/tick step
- `size`: Tuple `(width, height)`
- `at`: Tuple `(x, y)`
- `stroke` / `stroke_color`: Color — axis and grid color

Grid lines are drawn at each step interval within the specified range. Axes (horizontal at y=0, vertical at x=0) are drawn with thicker strokes. Tick marks appear at each step interval on both axes.

**Example:**
```animatix
plane: NumberPlane,
  x_domain: (-6, 6), y_domain: (-6, 6),
  x_domain: (-6, 6, 2), y_domain: (-6, 6, 2),
  size: (400, 400), at: (640, 360)
```

**Example:**
```animatix
graph: Graph, x_domain: (-5, 5), y_domain: (-10, 30), size: (400, 400), at: (400, 300), grid: true, ticks: true {
  parabola: PlotCurve, kind: cartesian, func: (x) => x^2 + 3, color: red, width: 2,
  rose: PlotCurve, kind: polar, func: (t) => 3 * sin(4 * t), domain: (0, 6), stroke: green, width: 2
}

graph: Graph, x_domain: (-2, 2), y_domain: (-2, 2), size: (360, 360), at: (640, 360) {
  lissajous: PlotCurve, kind: parametric, func: (t) => (sin(2 * t), cos(3 * t)), domain: (0, 6.28), stroke: #00ffff, width: 3
}

graph: Graph, x_domain: (-2, 2), y_domain: (-2, 2), size: (360, 360), at: (640, 360) {
  circle: PlotCurve, kind: implicit, func: (x, y) => x * x + y * y - 1, resolution: 96, stroke: #00ffff, width: 3
}
```

---

### BarChart

A bar chart / column chart primitive for data visualization. Produces a set of
rectangular bars whose heights represent data values, with an optional baseline
axis. Supports standalone (pixel coordinates) and `Graph`-child (math coordinates)
modes.

**Properties:**
- `data`: List of `(key, value)` pairs. A literal, variable or expression such
  as `zip(labels, values)` works in both declarations and timed assignments.
  Heights interpolate by key and captions follow the dataset order.
- `size`: Tuple `(width, height)` — chart visual bounds
- `bar_width`: Number or bare `auto` — per-bar width (default auto-distributes)
- `gap`: Number or bare `auto` — spacing between bars (default auto)
- `bar_colors`: bare `auto`, one color, or a brace list of colors — per-bar fill colors. A variable or pure function may also provide a color list. Use values such as `hex_color("ff2d55")`, RGBA tuples, or scheme tokens such as `accent.danger`.
- `show_axis`: Bool — show baseline axis (default `true`)
- `show_labels`: Bool — show bar labels (default `true`)
- `direction`: `vertical` — bar orientation (default). `horizontal` is reserved and produces a diagnostic; charts continue as vertical bars.
- `max_value`: positive Number or bare `auto` (default) — a number is the value
  for one full plot height. Auto uses the parent linear `Graph`'s y-domain
  or the largest positive value for a standalone chart.
- `color`: Color — fallback bar fill color
- `stroke` / `stroke_color`: Color — bar outline color
- `stroke_width`: Number — bar outline width
- `x_domain`: Tuple `(min, max)` — math x-range (inherited from parent `Graph`)
- `y_domain`: Tuple `(min, max)` — math y-range (inherited from parent `Graph`)
- `at`: Tuple `(x, y)` — chart position
- `opacity`: Number — chart opacity

**Standalone example:**
```animatix
spectrum: BarChart,
  data: {("2 Hz", 1.0), ("5 Hz", 0.55), ("9 Hz", 0.3)},
  size: (600, 260),
  bar_colors: {accent.danger, accent.success, accent.warning},
  show_axis: true,
  show_labels: true,
  at: (640, 420)
```

**Inside a Graph:**
```animatix
graph: Graph, x_domain: (0, 12), y_domain: (0, 1.1), size: (700, 300) {
  spectrum: BarChart,
    data: {(2, 1.0), (5, 0.55), (9, 0.3)},
    bar_width: 0.8,
    show_axis: false,
    show_labels: false,
    bar_colors: {accent.danger, accent.success, accent.warning}

  envelope: PlotCurve,
    kind: cartesian,
    func: (x) => exp(-0.2 * x),
    color: text.muted
}
```

The engine builds hosted charts in the Graph's math coordinate frame, and the
`hosted_bar_chart_spans_graph_axis` regression checks the resulting path extent
and baseline. The [roadmap](roadmap.md) still tracks end-to-end visual
validation of this case; the geometry test alone does not retire that review.

---

## 3. Containers

Auto-layout-first model: containers compute initial placement at build time and automatically reflow per frame for any container whose children animate size, text, `Counter` values, or order (`swap`/`reorder`), while static containers keep their build-time fast path. Explicit `at` opts into handcrafted placement.

### Row

**Properties:**
- `gap`: Number
- `padding`: Number
- `align`: `start | center | end`

### Col

**Properties:**
- `gap`: Number
- `padding`: Number
- `align`: `start | center | end`

### Group

Participates in scene graph and transform inheritance. Does not run a layout algorithm.
Definite authored or parent-resolved axes provide the basis for children's
explicit `fill`/percentage sizes. Child positions and fixed sizes remain
authored; auto/fit axes publish the placed content union. A relative child axis
without a definite basis emits `layout-size-fallback` and keeps its earlier
measurement. See [nested layout sizing](spec.md#text-wrapping--overflow) for the
bounded declaration-time policy.

Ordinary roots and sibling subtrees follow source/insertion order, depth-first.
`Group` is a structural wrapper, not an isolated paint layer. Its children
inherit its transform and opacity, but a child cannot paint above a later
sibling subtree. To keep a note or connector above a component, declare it at
the scene root after the component and target the component's nested actor;
actor anchors follow the target's parent transforms. The reverse order puts
connectors behind content. Mask and content filters keep their children inside the
scope. A backdrop filter applies a post-render composite and can cover later
siblings, so source order alone does not define overlays crossing a backdrop
scope. See
[`painter_order_annotations.amx`](../crates/animatix/tests/fixtures/amx/layout/painter_order_annotations.amx).

By default, opacity on a Group or component instance multiplies into each
descendant's opacity, so overlapping children can accumulate alpha.
With `isolate_opacity: true`, a Group composites its children together
before applying the Group's opacity. Nested isolated Groups each apply their
opacity once. Backdrop filters require the viewport backdrop and cannot be placed
inside an isolated Group.

### Coordinate domains

Canvas is the outer drawing area. Model uses 3D coordinates and Surface uses
2D coordinates attached to a model face or Plane. The placement column
describes the actor itself. The child column describes its authored slots.
Planar actors such as Text can be used both on the canvas and on a surface.

<!-- generated-spatial-table:start -->
| Actor | Placement | Child coordinates |
|-------|-----------|-------------------|
| `Line` | Canvas, Model, Surface | No child slots in Model |
| `Arrow` | Canvas, Model, Surface | No child slots in Model |
| `Text` | Canvas, Surface | — |
| `PlotCurve` | Canvas, Model, Surface | No child slots in Model |
| `ScatterPlot` | Canvas, Model, Surface | No child slots in Model |
| `Group` | Canvas, Model, Surface | Default → inherits placement |
| `Mask` | Canvas, Surface | Default, `@clip` |
| `Callout` | Canvas, Surface | `@label` |
| `Brace` | Canvas, Surface | `@label` |
| `Space3D` | Canvas | Default → Model |
| `Light` | Model | No child slots |
| `Plane` | Model | Default → Surface |
| `Box3D` | Model | `@front`, `@back`, `@left`, `@right`, `@top`, `@bottom` → Surface |
| `Sphere` | Model | No child slots in Model |
| `SurfacePlot` | Model | No child slots in Model |
| `Cylinder` | Model | `@top`, `@bottom` → Surface |
| `Tube` | Model | No child slots in Model |
| `Anchor` | Canvas, Model, Surface | No child slots |
| `Mesh3D` | Model | Default → Model |
| `Torus` | Model | No child slots in Model |
| `Extrude` | Model | Default, `@top`, `@bottom` → Surface |
| `Lathe` | Model | Default → Surface |
| `Sweep` | Model | Default → Surface |
| `Loft` | Model | Default → Surface |
| `Boolean` | Canvas, Model, Surface | Default → inherits placement |
<!-- generated-spatial-table:end -->

### Space3D

A model space placed inside the 2D scene. Place and scale it like a Group. Set `view:iso`, a named face, `ortho(az, pitch)` (`ortho(azimuth:…, pitch:…)`), or `perspective(az, pitch, distance)` (`perspective(azimuth:…, pitch:…, distance:…)`) to choose its camera; sub-fields `space.view.pitch`, `space.view.azimuth`, and `space.view.distance` can be animated individually. Perspective distance uses model units. A model color with alpha contributes each visible surface in default depth order. Inside it, a Group moves its children with `at` and `rotate`. Declare `section_normal` on the space or a model Group to cut its descendants. Animate `section_offset` to move the cut in local model units. [Moving section](../examples/labs/micro-section.amx) · [Perspective and material alpha](../examples/comparisons/manim/community/rotating-different-axis.amx) · [Hinged hatch](../examples/reference/hinged-hatch.amx)

### Anchor

Place a named point on the canvas with `at:(x,y)`, on a mounted surface with
`at:(x,y)`, or in a model with `at:(x,y,z)`. The Anchor has no paint, pick
region, content, or children. Read its projected scene-space `.center` to
position a canvas annotation; the point follows its parent surface and the
active Space3D camera. [Shaft tip example](../examples/reference/cylinder-tip.amx)

### Box3D

A centered solid with `size:(width, depth, height)`. The six named face slots accept ordinary 2D artwork. Use `@front { … }` to mount a label. A slot's origin follows the face center when the box moves, turns, or changes size. Use `box.faces.front.center` for the projected center.

### Sphere

A centered solid with a positive `radius`. Use `at` to position the center. Sphere and Box3D support `color` and the `matte` and `flat` shading modes.

### Cylinder

A solid of positive `radius` and full axial `height`, centered on its local Z axis.
Set optional `top_radius` (`>= 0`) to taper the solid into a frustum (`0 < top_radius < radius`)
or a cone (`top_radius: 0`), with smooth keyframe interpolation between cylinder, frustum, and cone.
Use `at` and `rotate` for placement. Artwork in `@top` and `@bottom` moves with
the cap and clips to a circle. Cylinder sides and caps share depth with other solids.
Use `stem.faces.top.center` for the projected center of a cap.
[Model-space syntax](spec.md#orthographic-model-spaces)

### Plane

A 2D drawing surface in model space. Declarations inside the surface use their usual 2D coordinates. Orient and position it with `at:(x,y,z)` and `rotate:(rx,ry,rz)`, or attach 2D artwork to a solid's face with `@top { ... }`, `@front { ... }`, etc. [Coordinates and face directions](spec.md#orthographic-model-spaces) · [Playable instrument demo](assets/space3d-orbit.mp4)

### Mesh3D

Use `source:"part.stl"` or `source:"part.glb"` inside a Space3D or model-space Group.
Relative paths resolve from the declaring file. STL uses Animatix's +Z-up convention.
GLB imports the default scene's static triangle primitives, preserving node transforms
and converting +Y up to +Z up. Both formats retain the model origin. Set a positive
`unit_scale` to convert units, then animate `at` and `rotate` to place the mesh.
Mesh3D shares depth with other actors in the space.

To animate a GLB part on the ordinary timeline, declare another Mesh3D actor with
`node:"Rotor"`, using its exact case-sensitive GLB node name. The selected node keeps
its GLB rest transform and pivot; its `at` and `rotate` keyframes apply in that
node's local frame. A selected Mesh3D draws only that node's primitives, so a
`texture:"finish.png"` replacement affects that part alone. The node must have a mesh
and a unique name in the GLB; duplicate names are diagnosed, and node-path selection
is not supported. Empty transform nodes cannot be selected. Ancestor transforms are
included in the selected node's rest pose. Mesh3D child actors inherit that pose, so
an `Anchor` child can expose a point for a canvas annotation. Put independently
selected nodes beside one another inside a `Group` (or under identity Group wrappers):
the GLB ancestor transforms are already included in each node's rest pose, so nesting
one selected part under another applies both poses. Child `Anchor.xyz` values use
the node's local axes and model-space units after `unit_scale`. Multiply source-unit
coordinates by that scale when matching a point in the imported geometry.

```animatix
#0s
  rig: Space3D, at:(320,200), view:iso {
    assembly: Group {
      body: Mesh3D, source:"valve.glb", node:"Housing"
      handle: Mesh3D, source:"valve.glb", node:"Handle" {
        tip: Anchor, at:(0,24,0)
      }
    }
  }
#1s
  handle.rotate = (0,90,0) [1s]
```

An unselected Mesh3D still imports and draws the whole GLB as one static actor.
STL imports remain single meshes and do not accept `node`.

STL uses `color`. Opaque GLB materials use their base color and embedded PNG or
JPEG textures. The base mip level honors the model's nearest or linear sampler
filters; mipmap chains are not generated. Set `texture:"finish.png"` to replace
the base-color image on a GLB with UVs on every primitive. The actor's `color`
tints the result and
`shade` selects `matte` or `flat`. The mesh uses face lighting.
Web playback and the desktop presentation mode use the GPU depth layer for
supported spaces, reusing mesh and texture uploads during camera animation.
Picking, authored blending, and spaces outside the GPU raster or texture
limits use the reference raster. Geometry and texture references are fixed at declaration.
[Three-way comparison scene](../examples/reference/mesh-import.amx) · [Animated GLB parts and anchor](../examples/reference/mesh-parts.amx)

### Model-space strokes

Inside Space3D or a model-space Group, Line and Arrow use Vec3 `from` and `to` coordinates. PlotCurve samples a Vec3-valued parametric closure. Use `stroke_progress` to reveal any of them by model length, including when the view is moving. Set `hidden_stroke` to a color in depth order to draw occluded portions as dashes. [Hidden-line example](../examples/reference/hidden-line.amx) · [Syntax and sampling properties](spec.md#orthographic-model-spaces)

### Tube

Sweep a circle along a model-space centerline. Supports positional `Tube(func, domain)` (`func` and optional `domain`). The centerline function accepts one parameter and returns a finite Vec3. `radius` sets the cross-section in model units. Sampling uses the PlotCurve model sampler (32 seed intervals, at most five subdivision levels: 1,024 segments); the sweep uses 12 sides. `stroke_progress` trims by sampled centerline arc length and caps the advancing end. The generated model mesh is cached across camera changes while its samples, radius and progress stay the same. [Tube example](../examples/learn/orbit-a-coil.amx)

### SurfacePlot

Draw a height field with `func:(x,y)=>z` or a parametric surface with `func:(u,v)=>(x,y,z)`. The two domains bound the arguments in declaration order. To close a periodic surface, use endpoints with matching positions. `resolution` chooses the number of samples per axis. Set `color` and `shade` as for Box3D and Sphere. Return `null` where samples should be omitted. [Syntax and limits](spec.md#orthographic-model-spaces)

### Torus

A closed 3D torus lying in the local XY plane (axis along Z) inside `Space3D` or a model-space `Group`.
Set major `radius`, cross-section `tube_radius`, and tessellation `segments` (default `48`).
Supports standard 3D shading, material properties, and section planes.

### Extrude

Extrudes 2D profile children (such as `Rect`, `Ellipse`/`Circle`, `Polygon`, `Path`, or a 2D `Boolean`) symmetrically along local Z in `Space3D`.
Set `depth` (extrusion thickness) and optional `bevel` (chamfered edge width, default `0`). Holes and multi-contour profiles are preserved as watertight manifolds. Alongside default 2D profile children, `Extrude` accepts `@top` and `@bottom` face slots (`Surface` coordinates) for mounting cap artwork or labels.

### Lathe

Revolves a 2D `(r, z)` profile child around the local Z axis in `Space3D`.
Set `sweep` in `(0, 360]` (default `360`) and `segments` (default `48`). Partial sweeps (`sweep < 360`) automatically generate watertight planar start and end caps.

### Sweep

Sweeps a 2D closed profile child (`Rect`, `Circle`/`Ellipse`, `Polygon`, `Path`, `Boolean`) along a 3D spine path in `Space3D` using Rotation-Minimizing Frames (double-reflection parallel transport) to avoid flips at inflection points.
- `spine`: callable `(t) => (x, y, z)` or polyline list `{(x, y, z), ...}`
- `domain`: `(t0, t1)` parameter range (default `(0, 1)`)
- `segments`: spine sample count (default `32`)
- `twist`: progressive roll in radians (default `0`)
- `taper`: end cross-section scale multiplier (default `1.0`)
- `closed`: loop the spine back to the start (default `false`)
- `caps`: triangulated start/end caps when open (default `true`)

### Loft

Smoothly lofts a watertight 3D solid across two or more ordered 2D profile children placed at distinct 3D poses (`at`, `rotate`, `scale`) in `Space3D`. Contours are resampled by normalized arc length and aligned with minimum-twist cyclic shift.
- `segments`: longitudinal subdivisions between consecutive sections (default `16`)
- `interpolation`: `linear` or `smooth` (Catmull-Rom cubic, default `smooth`)
- `closed`: loop back to the first section (default `false`)
- `caps`: earcut-triangulated start/end caps when open (default `true`)

See [Sweep and Loft example](../examples/reference/sweep-and-loft.amx).

### Boolean

Domain-adaptive constructive geometry container with `op: union | subtract | intersect` (bare identifiers required).
- In **Canvas** or **Surface** domains, combines 2D shape children into a single vector path (which can also feed `Extrude`, `Lathe`, `Sweep`, or `Loft`).
- In **Model** (`Space3D` / model `Group`) domains, runs 3D manifold CSG across child solids with BVH acceleration, crease-aware normals, per-operand color batches, and cached GPU mesh uploads. [Roof-cut CSG example](../examples/reference/boolean-roof-cut.amx)

### Grid

Structured two-dimensional layout with `cols` and `gap` for deterministic declaration-order placement.

**Properties:**
- `cols`: Number
- `gap`: Number
- `padding`: Number

### Stack

Layered composition. Overlaps layout-managed children around a shared origin.
The Stack sizes to the union of its children's measured extents (largest layer
per axis, padding included), so a nested Stack publishes a real box to its
parent. `align` positions each layer against that box: `start` = top-left,
`center` = shared origin, `end` = bottom-right.

**Properties:**
- `align`: Enum (`start | center | end`)
- `gap`: Number (accepted but ignored — Stack is an overlap container; the build emits an `ignored-stack-gap` warning naming the container)
- `padding`: Number

Root layout containers can omit `at` and default to `scene.center`. Scene-relative placement via `anchor: scene.*`, `offset`, and percentage-based `at` is supported.

Row, Col, Grid, and Stack accept `backdrop: true` to paint their resolved
layout box before their children. Style it with `backdrop_color`,
`backdrop_radius`, `backdrop_stroke`, and `backdrop_stroke_width`. Use the
existing `shadow` and `shadow_color` for optional elevation. The backdrop
uses the result of layout and does not occupy a child slot.

Plain `Text` accepts the same backdrop paint properties and
`backdrop_padding: (horizontal, vertical)`. Its plate follows the painted
glyph bounds after wrapping. The padding expands paint bounds. To reserve
padding in a surrounding layout, place the text in a padded layout container
and give that container the backdrop.

### Filter

A compositing scope with an **ordered effect chain**. Declare effects as
labelled children before the content; they are not actors and do not render on
their own:

```animatix
bg: Filter, bounds: (0, 0, 1280, 720) {
  soft: Blur, radius: 10
  warm: ColorGrade, contrast: 1.15
  photo: Image, source: "photo.jpg", size: fill
}
#1.5s
bg.soft.radius = 24 [1.5s, ease: ease_out]
```

Effects apply in declaration order; a stage whose parameters are all at their
identity values (or whose `enabled` is `false`) is skipped. If every stage is
skipped, the offscreen round-trip is skipped too. Content renders into a
region-sized offscreen target, is filtered, and composites back at the region
origin. An optional `bounds: (x, y, w, h)` (scene pixels) sets the processed
region; without it, the region is derived from the content subtree's bounds,
padded by the chain's worst-case spatial support, and clamped to the scene.
Without a GPU filter backend the effects are skipped, the children render
unfiltered, and a runtime diagnostic is emitted.

Built-in effects (17 kernels): `Blur`, `Bloom`, `ColorGrade`, `ChromaticAberration`,
`Sharpen`, `Vignette`, `MotionBlur`, `Grain`, `Levels`, `DropShadow`, `Duotone`,
`Edge`, `LensDistortion`, `Posterize`, `Atmosphere`, `Shimmer`, `Pixelate`. See [`effects.md`](effects.md) for
parameters, identity values, ROI rules, and the GPU ABI.

> **Labels are scene-global.** Give every child of every `Filter` scope a
> unique label (`img_blur`, `img_grade`, …). Reusing a child label such as
> `img` across two Filter scopes re-parents the single shared entity into the
> later scope, so the earlier scope silently renders empty. `animatix check`
> reports this as `duplicate-label`.

#### Backdrop mode

A direct `BackdropBlur` or `BackdropColorGrade` effect child selects backdrop
input for the scope's whole chain. Use `size` and `corner_radius` to define the
clip, and place any sharp foreground content inside the scope.

```animatix
card: Filter, at: (640, 360), size: (560, 240), corner_radius: 24 {
  frost: BackdropBlur, radius: 18
  heading: Text, text: "Backdrop blur", font_size: 40, at: (0, 0)
}
```

See [backdrop filters](spec.md#backdrop-filters) for input selection and migration.

### Snapshot

A `Snapshot` displays a transparent vector exposure of an existing actor. Declare it on the shutter beat. Use `photo.capture()` on a later beat to replace the image in place.

```animatix
#0s
  wheel: Group, at: (180, 160) {
    spoke: Line, from: (0, 0), to: (0, -40), stroke_width: 4
  }
  always { wheel.rotation = t * 2 }

#750ms
  photo: Snapshot, source: wheel, at: (180, 160)
  photo.at = (480, 160) [480ms, ease: ease_in_out]

#2s
  photo.capture()
```

The photograph holds the 750 ms pose while it moves. At 2 s its content updates at its current position. Declare a second photo to keep both poses and crossfade them independently. See the [exposure clock and supported sources](spec.md#snapshot-exposures).

### Mask

Clips its children to a shape. By default the clip is the Mask's own rectangular
bounds. Set `clip` to reference a direct child that supplies the clip geometry:

```animatix
m: Mask, size: (120, 90), at: (400, 300), clip: window {
  window: Ellipse, size: (60, 60)
  content: Rect, size: (300, 220), color: accent.primary
}
```

Each instance resolves its own clip child, including in reusable components and plans.
A reference outside the Mask is a build error. You can also place the clip geometry in a `@clip { ... }` slot, or omit `clip` and name the child `clip_shape`. The selected child is used only for clipping. Its own transform applies to the clip
region, so `at`, `anchor`, `offset`, `rotate`, and `scale` on it move and scale the
clip. Any primitive that produces vector geometry can be a clip shape — the built-in
shapes (`Rect`, `Ellipse`, `Polygon`, `Path`, `Line`, `Arrow`, `Svg`) and extension
primitives that implement `clip_path`. A shape that produces no geometry (for example
`Text`) makes the Mask warn and fall back to a rectangular clip. Plot geometry is not
a clip provider — `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`,
`NumberPlane`, and `BarChart` are time-varying/`stroke_progress`-trimmed, so using one
as a `clip_shape` warns and falls back to a rectangular clip.

The Mask clips the complete descendant subtree. Children draw in their normal
hierarchy order inside that clip; an annotation declared as a scene-root actor
is outside the Mask and will not be clipped by it.

---

## 4. Annotations

### Callout

A leader line with an arrowhead and an optional text label. In manual mode `from`/`to` set the endpoints; in targeted mode `target` attaches the tip to a named actor's edge automatically.

**Properties:**
- `from`: Tuple `(x, y)` — tail, manual mode
- `to`: Tuple `(x, y)` — arrow tip, manual mode
- `head_size`: Number — arrowhead length in scene pixels (default 10)
- `label`: String — label text drawn near the tip (an empty label draws nothing)
- `label_at`: Tuple `(x, y)` — label offset from the tip (default `(0, 50)`)
- `color`: Color — label text color
- `stroke` / `stroke_color`: Color — leader line and arrowhead
- `stroke_width`: Number
- `at`: Tuple `(x, y)`
- `target`: Actor reference — targeted mode: resolve the tip onto this actor's bounds (an unknown name is a build-time `CalloutTargetNotFound` diagnostic). Actor arrays use source syntax, e.g. `target: bars[2]`
- `place`: `top | bottom | left | right | auto` — which edge of the target the tip attaches to (default `right`; `auto` currently resolves to the right edge)
- `standoff`: Number — gap in scene pixels between the tip and the target edge (default 40)
- `to_offset`: Tuple `(x, y)` — fine adjustment applied after placement (default `(0, 0)`)

Target resolution composes the target's full ancestor transform chain, so a callout attaches correctly to a nested, scaled, or rotated actor. Label text compiles at 24 pt by default. Both `Callout` and `Brace` also accept a `@label { ... }` slot for rich label actors (`Text`, `Math`, `Group`, etc.).

**Example:**
```animatix
box1: Rect, at: (300, 200), size: (120, 60), color: (0.2, 0.6, 0.9, 1.0)

note: Callout {
  from: (500, 400),
  target: box1,
  place: bottom,
  standoff: 8,
  to_offset: (0, 0),
  label: "Tracked Actor",
  label_at: (0, -20),
  stroke: accent.primary
}
```

### Connector

An orthogonal connector between two actor anchors (or explicit points). Endpoints are resolved against the targets' bounds each frame, so a connector follows actors as they move.

**Properties:**
- `from`: Endpoint — a named point such as `actor.right`, an `actor` (auto side), or `(x, y)` (default `(0, 0)`)
- `to`: Endpoint — same forms as `from` (default `(100, 100)`)
- `routing`: Enum — `straight`, `elbow` (default), or `curved`
- `arrow`: Boolean — draw an arrowhead at `to` (default `true`)
- `corner_radius`: Number — fillet radius at each bend (default 8)
- `head_size`: Number — arrowhead length in scene pixels (default 10)
- `stroke` / `stroke_color`: Color
- `stroke_width`: Number
- `at`: Tuple `(x, y)`

An actor endpoint such as `to: database` automatically selects the side facing the other endpoint. Named points use the layout-box anchors plus `origin` and `centroid`. The legacy `(actor, anchor)` syntax remains accepted.

**Example:**
```animatix
client: Rect, at: (340, 420), size: (160, 80)
database: Rect, at: (940, 420), size: (160, 80)

conn: Connector,
  from: client.right,
  to: database.left,
  routing: elbow,
  corner_radius: 8,
  arrow: true,
  stroke: accent.primary,
  stroke_width: 2
```

### Legend

An annotation that auto-generates a color-coded legend from the scene's color-bearing actors. Entries are collected after the build; actors opt in or out with the generic `legend` property, and an auto label is derived from the actor label.

**Properties:**
- `at`: Tuple `(x, y)` — top-left corner of the legend (default `(100, 100)`)
- `title`: String — optional heading above the entries
- `font_size`: Number — label font size in points (default 14)
- `label_color`: Color or `auto` — label color; `auto` picks a contrasting color from the scene background
- `swatch_size`: Number — color swatch size in scene units (default 16)
- `gap`: Number — vertical gap between rows and between title and entries (default 8)
- `max_width`: Number — label wrap width, `0` disables wrapping (default 240)

The scan includes color-bearing leaf actors (shapes, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `BarChart`) and excludes structural actors (graphs, grids, containers, other legends) and full-viewport backgrounds. An actor sets `legend: "Label"` to name its entry, `legend: false` to opt out, and `legend: true` to force inclusion.

**Example:**
```animatix
line_a: Line, from: (100, 100), to: (200, 100), color: red, stroke_width: 4, legend: "Series A"
line_b: Line, from: (100, 150), to: (200, 150), color: green, stroke_width: 4, legend: "Series B"

legend: Legend, at: (320, 100), title: "Series", swatch_size: 16, gap: 8, max_width: 240
```

---

## 5. Common Animated Properties

Runtime supports explicit assignment for: `color`, `stroke`, `stroke_width`, `stroke_progress`,
`fill_opacity`, `size`, `at`, `from`, `to`, `scene.background_color`, `Space3D.view.{pitch, azimuth, distance}`,
direct value assignment (`value_prop` on built-ins like `Text`/`Counter`/`Image` and `pub default` on components), and the paint/compositing set below. Relative placement uses `at: target.<port>` with `anchor` and `offset` to position an actor next to another actor without manual pixel arithmetic.

**Stroke and compositing vocabulary** (see [`properties.md`](properties.md#style) for the full
rows):

| Property | Applies to | What it does |
|----------|-----------|--------------|
| `dash_pattern` | stroke paths | Brace list of alternating segment/gap lengths in scene pixels — `dash_pattern: {8, 6}` |
| `dash_offset` | stroke paths | Phase into the pattern; animating it is the marching-ants idiom |
| `blend` | everything | CSS mix-blend mode name (`screen`, `multiply`, …); composites the actor's whole subtree against what is behind it |
| `fill_gradient` | shapes except `Line`, and text-like actors (`Text`, `Math`, `Code`, `Counter`) | Ramp replacing the solid fill: `linear(angle, stops)`, `radial(center, radius, stops)`, `sweep(angle, stops)` |
| `stroke_gradient` | stroke paths | Same, on the stroke |
| `gradient_extend` | shapes, text-like actors, and stroke paths | `pad` (default), `repeat`, `reflect` |
| `gradient_space` | shapes, text-like actors, and stroke paths | `oklab` (default — no dark band across saturated hue ramps) or `srgb` |

Gradient geometry is normalized to the painted actor's bounding box (for text,
the combined bounding box across all glyphs), so a ramp follows an actor that
resizes. Ramps interpolate between keyframes when the two values share a kind and
stop count.

Both dash and gradient ride *outside* the shape-command memo — an animated dash
offset or ramp would otherwise be served stale from a cached encoding, which is
why a scene that uses neither pays nothing for them.

`stroke_progress` (what `draw_in` writes) trims stroke-only geometry by arc
length on any shape, not just plots; closed and filled shapes keep the
fill-reveal semantics instead.

Text/Math/Code use text-path keyframes; shapes use vector-path keyframes.

Nested property targeting via dotted paths works on both sides: `left.badge.color = red`
(assignment) and `copy.at = left.badge.at` (read). Component reads like `source.at.x`
are supported.

Geometry inputs (`points`, `commands`) are now fully animated tracks; assignments with
duration trigger path morphing via `vector_paths` interpolation.

Unsupported assignments report build diagnostics rather than silent ignore.

For bracket modifier details (`duration`, `delay`, `ease`, morphing strategies), see
[`spec.md`](spec.md).

---

## 6. Known Media Gaps

- `Svg.url` source assignment now supports timed keyframe transitions like `Image.url`; SVG path sets snap at the midpoint of a timed assignment and update measured size.
