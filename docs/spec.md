# Animatix Language Specification

> [!NOTE]
> This document describes the implemented language surface. Status callouts distinguish shipped runtime behavior from parser-only or planned syntax. Runnable examples are in `examples/README.md`.

## Contents

- [LLM Generation Checklist](#llm-generation-checklist)
- [Language Status Matrix](#language-status-matrix)
- [1. File Types](#1-file-types)
- [2. Core Syntax Symbols](#2-core-syntax-symbols)
- [3. Declarations](#3-declarations)
- [4. Timeline & Keyframes](#4-timeline--keyframes)
- [5. Color System](#5-color-system)
- [6. Callable Plans & Timing](#6-callable-plans--timing)
- [7. Morphing System](#7-morphing-system)
- [8. Containers & Layout](#8-containers--layout)
- [9. Primitive Types](#9-primitive-types)
- [10. Reactive System](#10-reactive-system)
- [11. Imports, Modules & Namespaces](#11-imports-modules--namespaces)
- [12. Components](#12-components)
- [13. Type Annotations](#13-type-annotations)
- [Scene styles and roles](#scene-styles-and-roles)
- [14. Math & Graphs](#14-math--graphs)
- [15. Expressions & Access](#15-expressions--access)
- [16. Known Gaps & Limitations](#16-known-gaps--limitations)
- [17. CLI Commands](#17-cli-commands)
- [18. Multi-Scene Composition](#18-multi-scene-composition)
- [19. Scene Persistence](#19-scene-persistence)
- [20. Wave 1–4 Semantics (Implemented)](#20-wave-14-semantics-implemented)
- [Appendix A: Source Formatting Specification](#appendix-a-source-formatting-specification)

---

## LLM Generation Checklist

<details>
<summary><strong>Expand LLM Generation Checklist</strong> — concise authoring rules for AI-assisted <code>.amx</code> generation</summary>

Use these rules when generating `.amx` files:

- Start with `config { theme: "studio", canvas: (1280, 720), ease: in_out }` unless the user asks otherwise (`canvas_size`, `duration`, `scene.background_color`, and `ease_in_out` remain supported legacy forms; when `duration` is omitted, timeline duration derives from the latest action + optional `tail`).
- Declare actors with `label: Type(pos...), prop: value` or `label: Type, prop: value`; animate later with keyframes (`#1s`, `#+1s`, `#>` / `#>0.5s` / `#>-0.2s` relative to previous block end) and assignments (`label.prop = value [800ms, out]` or `label = value [800ms]`).
- Use supported primitives only: `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Svg`, `Image`, `Audio`, `Video`, `Snapshot`, `Emitter`, `Graph`, `PlotCurve`, `ScatterPlot`, `BarChart`, `VectorField`, `Heatmap`, `ContourSet`, `Colorbar`, `NumberPlane`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Space3D`, `Plane`, `Box3D`, `Sphere`, `Cylinder`, `SurfacePlot`, `Tube`, `Anchor`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Sweep`, `Loft`, `Boolean`, `Light`, `Filter`, `Mask`, `Callout`, `Legend`, `Connector`, `Brace`, `Counter`, `Captions`, `Cue`.
- `Circle(r)` is a built-in shorthand alias for `Ellipse` (`radius: r`), and `Cone(r, h)` is a built-in shorthand alias for `Cylinder` (`top_radius: 0`). Avoid common hallucinations: `Triangle` (use `Polygon`) and `Chart`/`Diagram` (use `Graph`/`PlotCurve`).
- For a fixed custom color use hex literals `#ff2d55` or `#ff2d5580` (with alpha; `hex_color("...")` remains supported). Use `rgb(...)` or `rgba(...)` to compute a color from expressions. Prefer scheme tokens such as `accent.primary` when following a palette.
- Timeline operations use parentheses with positional or named arguments and accept optional trailing `[dur, ease]` modifiers: `fade_in(title) [1s, out]` or `title.fade_in() [1s, out]` (legacy `fade_in(target: title, duration: 1s, ease: ease_out)` remains supported).
- Use the two-section skeleton: declare delayed-entrance actors before `#0s` (hidden by default, no `opacity: 0` needed) and first-frame-visible actors inside `#0s`. Do: declare `title: Text, ...` before `#0s`, then under `#1s` write `fade_in(title) [0.6s]`. Don't seed `opacity: 0` on a pre-`#0s` actor or expect one to show without an entrance.
- Animate variable tracks and compound assignments: `let phase = 0`, then under `#0.5s` write `phase += pi [6s, in_out]`; also `dot.at += (80, 0) [0.6s]` and `card.scale *= 1.15 [0.3s]`. A timed assignment interpolates and advances `#>`; `+=`/`-=`/`*=` read the value at the statement start. Never use `+=`/`-=`/`*=` inside `always { ... }` — use a pure expression of `t` there.
- Target several actors at once: `fade_in({a, b}) [0.5s]` (`target` accepts an actor list; `targets:` still works) and user timeline functions with a first parameter `Actor` auto-lift over `List<Actor>` (`soft_entrance({a, b}) [delay: 60ms]`). Don't write one call per actor when a list suffices.
- Round-trip a value with `box[3].scale = 1.12 [0.4s, out, yoyo]` or add a peak plateau with `[0.5s, out, hold: 0.1s, yoyo]`. `dur` is the full round-trip total; only continuously interpolatable properties and variable tracks accept it. `hold:` requires `yoyo` and must be shorter than `dur`.
- Broadcast over actor arrays: `sorted[*].opacity = 1 [0.4s]` and `box[0..=3].opacity = 0.25 [0.35s]`. Write the inclusive `..=` (never `0:4` or `0..4`); broadcast is keyframe-only.
- Replace alpha without rebuilding a color: `with_alpha(color, 0)` or `with_alpha(c, 0.4)`, not `rgba(c[0], c[1], c[2], 0)`.
- Percentage sizes: `Rect((16%, 9%))` and `Circle(5%)`. In keyframe `size`/`radius` assignments a bare percentage resolves against the canvas (`radius` uses `min(w, h)`); only `always` bodies treat `%` as a numeric fraction.
- Double-quoted strings interpolate `{expr}` and `{expr:spec}` directly (`{{` / `}}` escape braces), supporting Python-style specifiers `[[fill]align][sign][0][width][,][.precision][f|d|%|e|E|x|X]` (e.g. `{t:.2f}`, `{n:02d}`, `{dx:+.1f}`, `{p:.0%}`, `{v:,d}`, `{b:02X}`) as well as Rust shorthands `{t:.2}` / `{n:02}`; `format(...)` remains supported. Logical dimensions `w`, `h`, and `center`, plus scene-root `%` coordinates `(50%, 85%)`, are built in.
- Use `sequence { ... }` to order plan statements and `stagger [150ms] { ... }` to offset them. A `#{ ... }` expression builds a local plan; actor declarations inside it belong to each plan mount.
- List literals use braces `{a, b, c}` (not `[a, b, c]`, which triggers a `{...}` fix-it diagnostic). Identifiers use `snake_case`; hyphens remain available inside strings such as display text and paths. Parameter types use `name: Type`, and defaults use `name: Type = value`.
- Relative media paths (`Image.url`, `Svg.url`, `Audio.source`, `Video.source`, and `transcript`) use the file that declares the property. From `scenes/`, a sibling asset is written `../assets/checker.png`.
- A string literal passed as a component argument uses the caller's file when forwarded directly into a media path. A literal parameter default uses the defining file. The parameter name has no effect. A computed path uses the file of the media property that consumes it.
- Absolute paths and `http(s)://` / `data:` URLs are used verbatim.

</details>

---

## Language Status Matrix

| Area | Surface | Parser | Runtime | Tests | Docs | Notes |
|---|---|---|---|---|---|---|
| Reactive | `always` | Yes | Runtime-real | Yes | Yes | Shipped stateless reactive model |
| Reactive | `for` | Yes | Runtime-real | Yes | Yes | Compile-time structural expansion |
| Reactive | `evolve` / `state` / `pub state` / `rk4` / `verlet` | Yes | Runtime-real | Yes | Yes | Pure-state pre-baked fixed-timestep simulation (`rk4`, `verlet`, `prev(x)`, `always` / `:=` projection) |
| Reactive | `loop` / `yield` / `stop` / `pause` / `resume` | Rejected | Removed | Yes | Yes | Explicitly removed |
| Components | `pub component` instantiation | Yes | Runtime-real | Yes | Yes | See the [component section](#12-components) |
| Components | parameter binding + nested-label isolation | Yes | Runtime-real | Yes | Yes | Module/timeline tests |
| Components | dotted assignment targets / rhs property lookup | Yes | Runtime-real | Yes | Yes | Nested-label writes; nonexistent targets report diagnostics |
| Components | timeline functions (`fn` in components) | Yes | Runtime-real | Yes | Yes | `fn` blocks inside components; expanded into scoped blocks at module load |
| Modules | `pub let` exports | Yes | Runtime-real | Yes | Yes | Exported values from `.amx` files. |
| Modules | `import ... as` namespaced imports | Yes | Runtime-real | Yes | Yes | Aliased imports create namespaces for qualified access (`theme::accent`). |
| Modules | Re-exports (`pub let x = c::x`) | Yes | Runtime-real | Yes | Yes | Re-export chains resolved transitively through namespace imports. |
| Expressions | literals / arithmetic / calls / paths / conditionals | Yes | Runtime-real | Yes | Yes | Stable expression core |
| Expressions | closures | Yes | Runtime-real | Yes | Yes | Used by plotting/reactive examples |
| Expressions | Member calls and namespace calls | Yes | Runtime-real | Yes | Yes | Methods use `receiver.method(...)`; imported values/functions use `alias::name` |
| Expressions | `Expr::Index` | Yes | Runtime-real | Yes | Yes | Array/vector/string index: `items[0]`, `pos[1]`, `text[0]` |
| Expressions | `Expr::Construct` | Yes | Runtime-real | Yes | Yes | Object construction: `Point { x: 10, y: 20 }` |
| Primitives | All shapes (`Text`, `Math`, `Svg`, `Image`, `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Mask`, etc.) | Yes | Runtime-real | Yes | Yes | See the [primitive reference](primitives.md) |
| Local 3D | `Space3D`, `Box3D`, `Sphere`, `Cylinder`, `Tube`, `Plane`, `SurfacePlot`, `Mesh3D` and model-space groups and strokes | Yes | Runtime-real | Yes | Yes | [Local model spaces](#orthographic-model-spaces) with animated orthographic and perspective views, depth-tested plots and mounted 2D artwork |
| Primitives | `Code` | Yes | Runtime-real | Yes | Yes | `language` activates the built-in lightweight zero-regex syntax highlighter; token colours follow the active theme (empty/unknown renders plain). See [math-and-code.amx](../examples/reference/math-and-code.amx) |
| Plotting | `Graph`, `PlotCurve`, `BarChart`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane` | Yes | Runtime-real | Yes | Yes | `PlotCurve` with `kind: cartesian|polar|parametric|implicit`. |
| Post-processing | `Filter` scope + ordered effect chain (17 built-ins) | Yes | Runtime-real | Yes | Yes | Effects are labelled child declarations of a `Filter` scope (`soft: Blur, radius: 10`); animate with `scope.stage.param = value`. GPU-only; no backend means skip + diagnostic. See the [effects reference](effects.md) |
| Morphing | re-declaration morphing + path/text interpolation | Yes | Runtime-real | Yes | Yes | Core morph path via re-declaration |
| Morphing | `strategy:auto\|match\|fade`, `path_arc`, `stretch` | Yes (scoped) | Runtime-real on timed path-morphing | Yes | Yes | |
| Callables | Motion: `move`, `shift`, `rotate`, `scale`; Entrance/exit: `fade_in`, `draw_in`, `wipe_in`, `reveal_in`, `fade_out`, `wipe_out`, `reveal_out`, `draw_out`; Effects: `shake`, `pulse`, `bounce`; Persistence: `persist`, `remove`; Reorder: `swap`, `reorder` | Yes | Runtime-real | Yes | Yes | Built-ins, user functions, and component methods share callable signatures |
| Composition | `sequence { ... }` | Yes | Runtime-real | Yes | Yes | Sequential composition; nested sequences and staggers supported |
| Composition | `stagger [150ms] { ... }` | Yes | Runtime-real | Yes | Yes | Shared interval offset; nested sequences and staggers supported |
| Colorscheme | `let name = Colorscheme { extends: "...", auto: (...) }` | Yes | Runtime-real | Yes | Yes | Source parser accepts construct keys including dotted token overrides |
| Components | `@slot` markers with named slot fills | Yes | Runtime-real | Yes | Yes | Component-internal containers with `@slot`; instantiation via `@slotname { items }` |
| Multi-Scene | `# SceneName` scene declarations | Yes | Runtime-real | Yes | Yes | Top-level scene markers; `group_scenes()` post-processing |
| Multi-Scene | `play SceneName [transition, duration]` | Yes | Runtime-real | Yes | Yes | Scene-level play statements with transition types |
| Multi-Scene | `BuildTarget::build_with_options()` | — | Runtime-real | Yes | Yes | Per-scene timeline building, edge resolution, global time mapping |
| Multi-Scene | CLI export (video/GIF/image) | — | Runtime-real | Yes | Yes | `render_*_composition` functions; auto-routing via `BuildTarget` |
| Multi-Scene | GUI scene list / composition timeline | Yes | Runtime-real | Yes | Yes | Scene navigation and composition tracks; edit scene definitions in source |
| Multi-Scene | Transition blending (dual render) | Yes | Runtime-real | Yes | Yes | Phase 7; `TransitionCompositor` + WGSL shader; wired in CLI preview, GUI preview, and export |
| Multi-Scene | Cross-file scene composition | Yes | Runtime-real | Yes | Yes | `import "file.amx" as alias` + `play alias::SceneName`; namespace scene registry |

**Key:** Parser=Yes (syntax accepted), Runtime-real (end-to-end execution), Tests=Yes (automated evidence exists).

---

## 1. File Types

- **`.amx`**: Main source files loaded via `import "..."`. Suffix conventions (`.actor.amx`, `.lib.amx`) are stylistic, not distinct runtime kinds.

**String literal escapes.** Quoted string literals (`"..."` and `'...'`) decode
the escape sequences `\n` (newline), `\r` (carriage return), `\t` (tab),
`\\` (literal backslash), and the matching quote delimiter (`\"` or `\'`).
Any other backslash sequence (for example `\$`) is preserved verbatim so
embedded payloads can carry their own escapes. An unescaped physical newline
ends a quoted string. Use raw strings (`r#"..."#`) when you need verbatim
multiline text without escape decoding.

---

## 2. Core Syntax Symbols

| Symbol | Use | Example |
|--------|-----|---------|
| `let` | Variable/actor declaration | `let x = 0` |
| `#hex` / `hex_color` | Compile-time RGB or RGBA color (`#RGB`, `#RRGGBB`, `#RRGGBBAA`) | `#fff1d6`, `hex_color("fff1d6")` |
| `:` | Actor binding + scene placement | `label: Text("OK")` |
| `#` | Keyframe (`#0s`, `#+1s`, `#>`, `#>0.5s`, `#>-0.2s`, `#2b`, `#voice@marker`, `#voice["word"]`) or scene declaration (`# SceneName`) | `#2.5s`, `#+1s`, `#>0.5s`, `# Intro` |
| `///` | Standalone narration paragraph and implicit timing | `/// Look at the card.` |
| `play` | Scene transition envelope | `play Diagram [fade, 300ms]` |
| `{ }` | Container children, list literals, string interpolation, block scopes | `Row { Item1, Item2 }`, `"{x:.1}"` |
| `@` | Slot marker / slot fill prefix | `@slot` (definition), `@header { ... }` (fill) |
| `[ ]` | Assignment/block/action timing, scoped beat/`@slot` motion defaults, `for [step:]`, `stagger` interval, and scene transition envelope | `value = 2 [1s, out]`, `#2s [settle_in, stagger: 0.1s]`, `@slot [pop_in]`, `#> [1s]` |
| `=` | Property or direct actor assignment (instant or animated) | `btn.color = red`, `caption = "Next"` |
| `,` | Separates object properties | `Type(arg), prop: val` |
| `()` | Constructor positional/named args, callable argument list | `Circle(40)`, `fade_in(btn) [1s]` |
| `.` | Member selection and method receiver | `container.child`, `button.pulse()` |
| `::` | Module namespace qualification | `theme::accent`, `alias::entrance()` |

---

## 3. Declarations

**Actor Declaration** (rendered objects):
```animatix
label: Type, property: value
label: Type(pos_arg, named: value), extra_prop: value
```
Built-in primitives and user components accept positional arguments matching their documented constructor parameter order (`Text("Hello")`, `Rect((160, 80))`, `Circle(44)`, `Line(a, b)`, `Image("pic.png")`, `Tube(helix, (0, tau))`). Aliases `Circle(r)` (for `Ellipse` with `radius: r`), `src` (for `url` on `Image`/`Svg`), and `extent` (for `size`) expand to canonical properties at build time. Primitives with a primary value property (and components declaring `pub default`) also support direct value assignment (`title = "Done"`, `tile[0] = "3"`).

**Variable Declaration** (computed, non-rendered):
```animatix
let name = expression
```

**Re-Declaration (Morph Trigger):**
Re-declaring an existing label at a later keyframe triggers morph transition.
```animatix
#0s
title: Text, text: "OK"

#2s
title: Text, text: "Submit" [2s]
```
> **Runtime note:** Re-declaration follows the same timing subset as other modifiers: positional duration shorthand + named `ease`. Unsupported modifier keys are reported explicitly.

**Pre-Keyframe Actor Declarations (Hidden by Default):**
Actors declared **before the first keyframe** are hidden by default (`opacity: 0`). They remain invisible until an entrance callable (e.g. `fade_in`) or an explicit `opacity` assignment makes them visible. No `opacity: 0` seed is needed for this; write the two-section skeleton with delayed entrants before `#0s` and first-frame-visible actors inside `#0s`.

```animatix
// These actors are hidden until fade_in runs
hello: Text, text: "Hello", font_size: 72, color: text.primary, anchor: scene.center
backdrop: Rect, size: fill, color: scene.background, anchor: scene.center

#0.5s
fade_in(target: hello, duration: 800ms, ease: ease_out)

#1s
fade_in(target: backdrop, duration: 600ms)
```

Actors declared **inside a keyframe** (including `#0s`) are visible by default (`opacity: 1`). To hide an in-keyframe actor, set `opacity: 0` explicitly.

```animatix
#0s
actor: Rect, size: (100, 100), opacity: 0   // explicitly hidden

#1s
fade_in(target: actor, duration: 500ms)
```

**Entrance callables and authored opacity.** An entrance callable settles on the
target's authored opacity: `opacity: 0.25` with `fade_in` leaves the actor at
0.25, it does not force 1.0. An authored `opacity: 0` is the one exception —
that reads as "start hidden", and all four entrance callables (`fade_in`,
`wipe_in`, `draw_in`, `reveal_in`) reveal it to 1.0. `wipe_in`, `draw_in` and
`reveal_in` preserve non-zero authored opacity. They reveal shapes by stroke
and fill progress and text by clipping or revealing glyphs.

A scheduled entrance owns its whole window: `draw_in(target: line, duration: 600ms)` at `#1s`
leaves the line unpainted from frame 0 until its start, even when `opacity: 1`
is authored. The authored opacity is the settled value, not a frame-0 stroke.

A single declaration is enough to express a resting translucency: write
`actor.opacity = 0.4 [300ms]` if you want an explicit fade to a partial value.

**Implicit Objects:**
```animatix
#0s
scene.background_color = black  // default

#2s
scene.background_color = white [2s]
```

---

## 4. Timeline & Keyframes

**Absolute:** `#0s`, `#2.5s`, `#500ms`  
**Relative-previous:** `#+1s` (from the previous effective keyframe's start)  
**Relative-end:** `#>`, `#>0.5s`, `#>500ms`, `#>-0.2s` (from the previous effective keyframe's **max action/animation end**, including statement `[dur]`/`delay:` and block default `[dur]`, clamped at `0s`)  
**Musical:** `#2b`, `#0.5b` — beats, resolved by `config { bpm: … }`

**Block defaults and automatic duration:** A keyframe header may carry a default timing modifier `[dur]` / `[dur, ease]` (for example `#>0.5s [0.8s, in_out]`), which supplies defaults to animated statements in that block unless overridden per statement. When `config { duration }` is omitted, scene duration is auto-derived from the latest ending animation/keyframe plus `config { tail: ... }` (default `0s`). Legacy explicit `duration:` always takes precedence and caps playback.

**Scoped motion inheritance:** A keyframe header may also declare birth-motion defaults for newly declared foreground actors in that block using an entrance verb (bare or `in:` with `settle_in | pop_in | grow_in | draw_in | reveal_in | wipe_in | fade_in | semantic | none`), an inherited default exit verb (`exit: fade_out | shrink_out | draw_out | wipe_out | reveal_out | none`), and a beat-level stagger interval (`stagger: <Duration>` or `each: <Duration>`), alongside optional duration, easing, and delay:

```animatix
#0.5s [settle_in, 0.45s, stagger: 0.12s, exit: fade_out]
title: Text("Scoped Motion"), at: (50%, 38%), font_size: 40
subtitle: Text("Inherited entrance, stagger, and exit"), at: (50%, 50%), font_size: 20
badge: Rect((120, 36)), at: (50%, 62%) [pop_in]
divider: Line((24%, 72%), (76%, 72%)) [none]

#2.5s
exit({title, subtitle, badge}) [0.35s]
```

Pure timing headers (`[dur]` / `[dur, ease]`) stay assignment/action-only and do not alter actor birth behavior. When a beat header specifies `in:` / a birth verb, `exit:`, or `stagger:` / `each:`, foreground actors declared inside that beat inherit those defaults; `semantic` picks an entrance matching the actor kind, while an explicit declaration modifier overrides individual slots (`in`, `exit`, `duration`, `ease`, `delay`, `stagger`) or opts out with `[none]`.

Equivalent whole-millisecond stamps such as `#8.04s` and `#8040ms` land
on the same timeline tick. A discrete change is visible on a frame sampled
at that tick, not on an earlier sample.

A timed export samples frame `n` at `n / fps`, excluding the end of the
export interval. Chapter boundaries select the first sample at or after a
scene starts, on the same full-video grid. GUI frame stepping uses its
configured step FPS on that grid. Explicit times (such as `render --at`,
`storyboard --at`, and Web seeks) are sampled directly; they are not
snapped to a frame grid. Interactive playback remains driven by elapsed time.
Chapter-local media timestamps may start at zero without changing which
global scene samples are rendered.
GIF rounds cumulative frame boundaries to its 10 ms delay unit, with a
minimum per-frame delay of 10 ms. Some players impose a higher minimum;
prefer 50 FPS or less for GIF when playback cadence matters.

A relative keyframe measures from the previous effective time header. An explicit
time header can establish the base with an empty body.

A beat stamp is a keyframe position expressed in the piece's own meter, so
retuning the tempo moves the whole arrangement without editing a single stamp:
with `config { bpm: 60 }`, `#2b` is 2 s; with `bpm: 120` it is 1 s. Without a
`bpm` declaration beats read at the default **120**. Beat *stamps* are supported;
beat *durations* are not accepted for assignment timing or callable `Duration`
parameters — write durations in `s`/`ms`.

```animatix
config { bpm: 96 }
#0s
fade_in(target: title, duration: 1.25s) // one bar at 96 bpm, written as clock time
#1b
fade_in(target: lyric, duration: 625ms, ease: expo_out)
#2b
fade_in(target: next_line, duration: 625ms, ease: expo_out)
```

Calls under the same keyframe execute **simultaneously**:
```animatix
#2s
fade_in(target: A, duration: 1s)
B.color = red [2s]
```

**Compound assignments.** Property and variable assignments accept `=`, `+=`,
`-=`, and `*=`. A compound form reads the target value at the statement's start
and writes the result, interpolating across `[dur]` like any other timed
assignment. `+=`/`-=` accept numbers, 2D/3D vectors, and durations; `*=`
requires a numeric right-hand side. Color values reject compound assignment.

```animatix
#0s
dot.at += (80, 0) [0.6s]
card.scale *= 1.15 [0.3s]
#0.5s
phase += pi [6s, in_out]
```

Compound assignment is rejected inside `always` blocks: that frame-time model is
stateless, so write a pure expression of `t` there instead.

**Yoyo and hold.** Add `yoyo` to an assignment modifier to animate out to the
assigned value and back to the starting value within the same duration. Add
`hold:` to keep the peak value before the return leg:

```animatix
box[3].scale = 1.12 [0.4s, out, yoyo]
badge.scale = 1.2 [0.5s, out, hold: 0.1s, yoyo]
```

`dur` is the full round-trip total, so the `#>` cursor resumes at its end (400ms
and 500ms above). `hold:` requires `yoyo` and must satisfy `0 <= hold < dur`.
Yoyo applies only to continuously interpolatable properties and timed variable
tracks. An explicit `yoyo` on a timeline call or a discrete property such as
`text` is an error; an inherited block-header `yoyo` is skipped on such targets.
A keyframe header `[dur, out, yoyo]` supplies the round trip to its assignments
only, never to timeline calls.

### Named time anchors

Add `#cue:name` below a scene time header to give that time a name. The
last consecutive time header before the cue sets the time for the cue and
any following actions. Earlier headers in the group are kept in the source
and skipped during the build. A relative header resolves from the previous
effective keyframe outside the group.

```animatix
#1s
#voice@intro
#cue:start
#cue:opening
  card.opacity = 1

#8s
#cue:summary
```

Here `start` and `opening` both use `voice@intro`. Move `#1s` below the
voice header to use one second. A cue can also name a time such as `summary`
with an empty body. These anchors leave the build clock and scene duration
as they were. The last definition of each name within its scene wins. Cues
beyond the playable duration produce a build warning and are omitted from
the playback landmarks.

**Speech & Voiceover Synchronization:**
Keyframes can be anchored to spoken markers or word timestamps from an `Audio`
track transcript. Word anchors require word-timed Universal JSON or Whisper JSON.
WebVTT and SRT supply cue timings for captions.
- Named marker: `#track@marker`, with optional offset: `#track@marker + 250ms`, `#track@marker - 100ms`
- Spoken word: `#track["word"]` (matches first occurrence), or `#track["word", 2]` (matches 2nd occurrence)
- Speech anchors lower to scene time at build time. The authored Audio start (including its delay) is added to the clip-relative transcript timestamp.

```animatix
voice: Audio, source: "voiceover.mp3", transcript: "voiceover.speech.json"
card: Rect, at: (960, 540), size: (400, 300)

#voice@intro:
    fade_in(target: card, duration: 300ms)

#voice["attention"]:
    card.color = accent.primary [200ms]

#voice@outro + 500ms:
    fade_out(target: card, duration: 400ms)
```

Standalone `///` lines form a narration paragraph at scene level. Consecutive
lines form one paragraph and a blank line separates paragraphs. Statements
following a paragraph share its spoken start until the next paragraph or
keyframe. An explicit time header attached to the actions controls their timing.
Declare the scene's `Audio` track with a transcript before the narrated actions.
Animatix looks for `narration`, then `voice`, then the only audio track with a
transcript. Without a voice take, paragraph-timed actions preview at scene start.

```animatix
narration: Audio, source: "lesson.wav", transcript: "lesson.speech.json"
card: Rect, opacity: 0

/// First, look at the card.
fade_in(target: card, duration: 300ms)

/// Now notice the change in its color.
#8s
card.color = accent.primary [200ms]
```

The workbench can insert `#narration@…` markers to bind an action
to the start or end of a paragraph or of a selected phrase within it. These
markers use the same narration audio track selection as paragraph timing.
They resolve from the transcript's segment and word timings. A repeated
phrase uses the selected occurrence within its paragraph. For Chinese, a
phrase boundary within a timed token uses that token's start or end. The
workbench carries bindings across unambiguous paragraph edits. If several
matches remain possible, select the intended phrase or a suggested match.

Managed transcripts identify their voiced paragraphs, including repeated
paragraphs. While drafting, a paragraph awaiting its take can use the last
resolved timing from the editing session, or the start of the scene. Production
builds warn when implicit paragraph timing is missing. Unresolved explicit
bindings warn in the draft preview and fail a production build.

The timeline maintains a hierarchical `scene_graph`; transforms/opacities cascade via depth-first search.

---

## 5. Color System

Theme color surface:
- `config { theme: "studio" | "paper" | "chalk" | "blueprint" | "<custom>", appearance: dark | light | auto }`
- Semantic tokens via `theme.color.*` on `color:` / `stroke:` / gradient declarations
- `color: auto` for deterministic automatic theme palette assignment
- Primitive-type defaults when no explicit color/stroke is provided

**Fixed colors.** Hex literals `#ff2d55` (RGB) and `#ff2d5580` (RGBA, alpha last), as well as 3-digit shorthand `#f55`, produce a `Color` constant directly. Legacy `hex_color("ff2d55")` (6 or 8 hex digits without `#`, one quoted literal) remains supported for backwards compatibility. Digits may be uppercase or lowercase. Invalid hex literals report errors at parse/build time.

**Computed colors.** `rgb(1, 0.2, 0.35)` and `rgba(1, 0.2, 0.35, 0.5)`
produce `Color` values and accept expressions such as `sin(t)`. All channels,
including alpha, must be in `0..1` (inclusive). No scale is inferred from channel
values. Divide computed byte channels by `255` before passing them, or use
`#ff2d55` for a fixed byte color. Out-of-range inputs are evaluation
errors; clamp expressions explicitly if they can overshoot.

```animatix
let ink = #fff1d6
packet: Rect((80, 48)), color: ink, opacity: 1

#0s
  always {
    packet.color = lerp_color_oklab(ink, rgb(1, (160 + 60 * sin(t)) / 255, 214 / 255), 0.5)
  }
```

Use `Color` values for color properties, gradient stops, and color
interpolation. Theme tokens such as `theme.color.accent` and bare names such as
`red` and `WHITE` also produce `Color` values. Color properties accept
normalized RGB and RGBA tuples. A standalone quoted string `"#f55"` has type `Str`
and causes a type error where a `Color` is expected — write bare `#f55` (or `#ff5555`).

**Built-in themes.** Five bipolar themes (`studio`, `paper`, `chalk`, `blueprint`, `print-neutral`) ship with the engine, each supporting `dark`, `light`, and `auto` polarities (defaulting to `studio` / `dark`). Every theme resolves the same 16 `theme.color.*` tokens plus a six-colour `color: auto` cycle.

**Custom themes.** Projects and users can define custom themes in TOML and select them with `config { theme: "<name>", appearance: dark | light | auto }`:
- Discovery order (lowest to highest precedence): built-in themes < `<config_dir>/themes/*.toml` < `<config_dir>/animatix.toml` (`[themes.<name>]`) < `<project_root>/themes/*.toml` < `<project_root>/animatix.toml` (`[themes.<name>]`), where `<project_root>` is the nearest ancestor containing `animatix.toml` or `.git`.
- Each custom theme may specify `extends` (a built-in or another custom theme; defaults to `"studio"`), optional `default_appearance`, `default_easing`, `default_render_style`, `shape_stroke`, `shape_spacing`, `motion_beat`, `motion_stagger`, and `[dark]` / `[light]` color overrides in `#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA` hex.
- **Relative-axis derivation:** When `bg` or `ink` is overridden for a polarity, any unspecified neutral token (`surface`, `surface_raised`, `surface_glass`, `scrim`, `line_subtle`, `line`, `ink_muted`, `ink_secondary`) is projected onto the base theme's `base.bg -> base.ink` RGB axis and remapped onto `new_bg -> new_ink` while preserving the base token's alpha channel. Explicit token overrides always win; when `accent` / `accent_2` are overridden without an explicit `auto_cycle`, slots `0` and `1` track the new brand accents.

**Color precedence (lowest to highest):**
1. Runtime hardcoded default (white)
2. Theme primitive-type defaults
3. Token declaration defaults (`color: theme.color.ink`)
4. `color: auto` from the active theme auto pool
5. Explicit declaration values
6. Later timed assignments
7. Frame-local `always` overrides

**Primitive-type defaults:** Text-like (`Text`, `Math`, `Code`) → `theme.color.ink`; shape fills → `theme.color.surface`; shape strokes (`Line`) → `theme.color.ink`; plot curves → `theme.color.accent`.

```animatix
config { theme: "studio", appearance: dark }
title: Text, text: "Hello"           // color: theme.color.ink
panel: Rect, size: (200, 100)       // color: theme.color.surface
badge: Ellipse, size: (40, 40), color: auto
```

For an RGBA tuple `(r, g, b, a)`, each component ranges from 0 to 1.

```animatix
tuple_red: Rect, color: (1.0, 0.0, 0.0, 1.0)
hex_red: Rect, color: #ff0000
// Fully transparent indigo
veil: Rect, color: #5e5ce600
```

**Theme color tokens** (always available from the active theme):
- Ground & surfaces: `theme.color.bg`, `theme.color.surface`, `theme.color.surface_raised`, `theme.color.surface_glass`, `theme.color.scrim`
- Ink & borders: `theme.color.ink`, `theme.color.ink_secondary`, `theme.color.ink_muted`, `theme.color.line`, `theme.color.line_subtle`
- Accents & status: `theme.color.accent`, `theme.color.accent_2`, `theme.color.info`, `theme.color.ok`, `theme.color.warn`, `theme.color.danger`

**Named colors** (case-insensitive): `RED`/`red`, `GREEN`/`green`, `BLUE`/`blue`, `BLACK`/`black`, `WHITE`/`white`, `YELLOW`/`yellow`, `ORANGE`/`orange`.

---

## 6. Callable Plans & Timing

Standard animations, user functions, and component methods share one call syntax,
parameter binding rule, and signature model. A call is an ordinary expression;
standard animation functions return an inert `Timeline` plan that the host adds
to the current scene or local plan.

```animatix
#0s
fade_in(title) [800ms, out]
move(badge, (120, -30)) [1s]
shift(badge, by: (40, -24)) [600ms]
rotate(badge, by: deg(90)) [500ms]
```

A function call always has parentheses. Positional arguments may precede named
arguments; each positional argument binds by declaration order and each named
argument binds by parameter name. Named arguments may appear in any order.
Built-in timeline action calls and component method calls written as timeline
statements also accept trailing `[dur]` / `[dur, ease]` / `[dur, delay: ..., ease: ...]`
timing modifiers (`title.fade_in() [800ms, out]`), equivalent to passing named
`duration:` / `ease:` / `delay:` parameters (duplicate named + trailing timing
specifications are diagnosed as errors). Square brackets also control property
transitions, keyframe block defaults, loop step size, and stagger interval:

```animatix
badge.opacity = 1 [400ms, out]
fade_in(title) [800ms, out]
#>0.5s [600ms, in_out]
for i in range(0, 4) [step: 100ms] { ... }
stagger [150ms] { ... }
```

`duration`, `ease`, and `delay` remain valid as ordinary named parameters in callable
signatures (for example `fade_in(target: title, duration: 800ms, ease: ease_out)` or
inside expression lambdas such as `(d) => fade_in(d, duration: 500ms)`).
No call-site modifier overrides internal timing inside an opaque returned `Timeline` plan unless wrapped by `fit_duration` / `stretch`.

**Standard timeline functions.** Single-target operations declare
`target: Actor | List<Actor>`: `target` accepts one actor or an actor list
(`fade_in({a, b})`), and the older named `targets: List<Actor>` form remains
accepted for backwards compatibility. `swap` takes `a` and `b`; `reorder`
takes `target` and `order`. The canonical signatures are declared by
`animatix_core::builtins::callable::callables()` and power parsing-time validation,
completion, hover, and runtime binding.

**Auto-lifting.** A user timeline function (no return annotation, or
`-> Timeline`) whose first parameter is declared `Actor` runs once per element
when it receives a list. Declare that parameter as `List<Actor>` to opt out and
pass the list through unchanged.

```animatix
fade_in(target: title, duration: 500ms)
fade_in({a, b}) [0.5s, out]
move(target: craft, along: {move_to(120, 420), curve_to(320, 60, 640, 60, 840, 420)}, duration: 2s)
draw_in(target: caption, by: word, duration: 2.4s)
reorder(target: row, order: {third, second, first}, duration: 500ms, ease: ease_out)
swap(a: first, b: second, duration: 500ms)
soft_entrance({a, b}) [delay: 60ms]  // fn soft_entrance(target: Actor, delay: Duration = 0ms)
```

Motion uses explicit parameters: `move` accepts `to` or `along`, `shift`, `rotate`,
and `scale` use `by`. Reveal operations use `by`, `stagger`, `offset_y`, and `mask`
where supported. On glyph-based text actors, `direction: left | right | top |
bottom` selects the anchored edge of the visible region for `wipe_in` and
`wipe_out`. The default is `left`. An entrance grows from that edge and an
exit shrinks towards it.
`draw_in` and `reveal_in` reveal complete glyph clusters, words, or visual lines
according to `by`. On a literal `Text` actor, `text_cursor: true` follows the
last displayed glyph cluster during a character reveal.

```animatix
#0s
prompt: Text, text: "What should we ship?", at: (120, 180),
  anchor: left, text_cursor: true, font_size: 36

#250ms
draw_in(target: prompt, by: char, duration: 1s, ease: linear)
```

With stagger, offset, or a baseline mask, every group has its own reveal interval. A duration-valued `stagger` measures time between starts.
Easing then applies within each interval. The engine shortens an interval
between starts if it would push groups past the action's end. `mask: baseline`
clips each glyph to the resting band of its own line, including descenders.
`draw_out` and `reveal_out` accept the same grouping, offset and mask options
for exits. `order: forward | reverse` sets the order in which groups enter
or leave. The default is forward for entrances and reverse for exits.
Text wipes and unanimated word and line steps are linear by default. An
explicit `ease` controls how the wipe or sequence advances.

Entrance and exit presets are ordinary timeline callables:
`fade_in`, `draw_in`, `wipe_in`, `reveal_in`, `settle_in`, `pop_in`, `grow_in`,
`fade_out`, `draw_out`, `wipe_out`, `reveal_out`, `shrink_out`, `exit`, and `clear`.
`exit(target)` animates one or more actors out using each actor's inherited `exit:` choreography (from its declaration, enclosing beat header, or component `@slot [...]`), falling back to `fade_out` (`260ms`, `in`) when no default exit was declared; trailing `[dur, ease]` modifiers override the inherited timing. `clear(container)` applies `exit` across the direct children of a container (supporting `[stagger: ...]` and `[dur, ease]` overrides) so a stage or slot can be cleared cleanly in one line. Other built-ins
include `shake`, `pulse`, `bounce`, `highlight`, `unhighlight`, `persist`,
`remove`, `swap`, `reorder`, `handoff`, `burst`, `emit_pulse`, and `capture`.

Standard functions are prelude-visible by their unqualified names. Explicit
qualification is also available as `std::fade_in(...)`. Imported public
functions use their import alias with `::`, for example `motion::entrance(...)`.
Component methods use a receiver and the same parentheses and argument rules:
`button.pulse(amount: 1.2, duration: 200ms)`. A method is callable across module
boundaries only when declared `pub fn`.

### Same-scene actor handoff

`handoff(target: proxy, from: source, to: destination, duration: 400ms)`
uses three predeclared Groups with matching local artwork. Set their initial
opacities to 0, 1, and 0 respectively. The proxy is a static root Group at
`(0, 0)` with identity transform. Declare it in the intended painter order.
At the cue the source yields to the proxy, then the destination takes over at
the end. Parent transforms are sampled at the two handoff times when the scene
is built. Only ordinary Group, Rect, and Text subtrees are accepted. Endpoints
support translation and positive uniform scale. The compiler reports unsupported
camera, live modifier, and compositing cases. Each actor participates in one
handoff.

### Easing

An easing is a scalar map over progress between two values. It modulates travel
along that segment; it cannot create a separate trajectory. Use a timeline
function or a `motion_offset` effect for arcs, orbits, and gravity. Easing values
accept concise short aliases (`in`, `out`, `in_out`, `linear`) as well as the full
`ease_in`, `ease_out`, `ease_in_out` identifiers. Inside `[...]`, a bare easing
after duration (`[1s, in_out]`) is shorthand for `[1s, ease: in_out]`.

| `ease` | Shape | Use it for |
|---|---|---|
| `linear` | constant | clocks and stroke draws |
| `in` (`ease_in`) | accelerates | exits |
| `out` (`ease_out`) | decelerates | arrivals |
| `in_out` (`ease_in_out`) | eases at both ends | travel between on-screen places |
| `expo_out` | leaves fast, settles long | snappy arrivals |
| `expo_in_out` | exponential at both ends | deliberate transitions |
| `spring(damping, frequency)` | overshoots once, rings down | objects coming to rest |
| `spring_snappy` | fast settle, minimal overshoot (`spring(10, 10)`) | crisp UI cards, indicator pops |
| `spring_smooth` | critically damped, zero overshoot (`spring(8, 0)`) | clean slides, technical reveals |
| `spring_gentle` | slower soft settle, zero overshoot (`spring(5, 0)`) | calm focus shifts, camera reframes |
| `spring_bouncy` | playful single overshoot (`spring(4.5, 11)`) | expressive callouts, playful accents |
| `spring_v0(damping, frequency, v0)` | spring with initial velocity `v0` | momentum-preserving handoffs and redirects |
| `elastic` (`elastic_out`) | multi-cycle overshoot at settle | rubbery arrivals |
| `elastic_in` | multi-cycle wind-up before launch | rubbery exits |
| `elastic_in_out` | symmetric elastic wind-up and settle | emphatic transitions |
| `back` | pulls back, then goes | anticipation |
| `expo` | accelerates hard | a slam |
| `bounce_in` | hops along the segment | settling onto a value |
| `cubic_bezier(x1, y1, x2, y2)` | custom curve | authored easing |

Every curve is anchored at both ends (`f(0)=0`, `f(1)=1`), allowing a keyframe
target value to remain the resting composition. Overshooting curves (`spring*`,
`elastic*`, `back`) preserve signed spatial overshoot on unconfined coordinates
and transforms while bounded scalar progress/opacity consumers clamp evaluated
samples to `[0, 1]`. Scalar curve helpers `elastic_in(x)`, `elastic_out(x)`, and
`elastic_in_out(x)` are also callable directly inside expressions. Parameterized
curves carry their arguments directly, such as `spring(6, 9)` and
`cubic_bezier(0.16, 1, 0.3, 1)`.

When timed scalar or vector assignments to the same property meet at a
keyframe, the earlier segment keeps its easing into that keyframe. Ordinary
`rotate`, `scale`, `move`, and `shift` calls follow the same rule unless the
next translation deliberately changes the start with anticipation.

### Plans, sequencing, and local time

A `#{ ... }` expression builds a local `Timeline` plan. It may contain actor
declarations and plan statements; actors declared there are local to each plan
mount. The scene body uses the same plan contents implicitly. `sequence { ... }`
composes child plans in order, and `stagger [interval] { ... }` offsets child
plans by the shared interval. Calls at the same keyframe are simultaneous unless
placed in a sequence.

```animatix
fn ticker(target: Actor, lane_y: Num) -> Timeline {
    return #{
        #0ms
        target.at = (140, lane_y)
        always { target.at = (140 + 960 * t, lane_y) }
        #+500ms
        target.at = (620, lane_y)
    }
}

#1s
stretch(animation: ticker(target: needle, lane_y: 300), factor: 2)
fit_duration(animation: ticker(target: satellite, lane_y: 480), duration: 900ms)
```

`stretch` and `fit_duration` are explicit ordinary functions that return
composed plans. They replace call-site `time_scale` and `clip_duration` modifiers.
Local absolute markers are measured from the plan's start; `#+` markers advance
from the preceding local marker. Timed assignments, delays, stagger intervals,
and `for [step: ...]` are scaled together. Nested plans compose their time
mapping. The compiler lowers them to ordinary scene tracks, so seeking does not
depend on playback history.

Within a locally timed `always`, free `t` reads the plan's local time in seconds.
The block runs from its start, inclusive, to its finite end, exclusive. Write an
explicit final keyframe when the property should hand back to the surrounding
scene track. Plot `func` expressions use local time clamped to the plan endpoints.
Plan timing must be statically measurable; unbounded local `always` blocks,
unsupported nested control-flow markers, and unbounded loops are diagnosed.

Computed keyframe markers use `#(duration_expr)` for an absolute local time and
`#+(duration_expr)` for an offset from the previous marker. For example,
`#(tick * 2)` and `#+(tick)` accept `Duration` expressions resolved during
build. The free `t` inside `always` remains the local-time value; it is not a
marker. Runtime inputs cannot choose keyframe positions, because the schedule
is compiled at build time. A local plan contains timeline statements and actor
declarations; scene `config` and `play` remain in the surrounding scene body.
The host resolves passed actor references and allocates plan-local actors for
each mount, then lowers the immutable plan into the host timeline. It does not
create a per-frame nested timeline scheduler.

Plan-local actors remain in the host scene after their plan finishes. Their
identities are private to that mount: source labels cannot address them from
outside the plan, and `persist` cannot carry them into another scene. Persisting
a surrounding caller-owned container carries its ordinary children but excludes
plan-local actors. Actors passed into the plan retain their caller ownership.

Build-time plan construction and mounting are limited to 16 nested levels;
exceeding that limit produces a `callable-evaluation-error`. Ordinary function
calls have a separate 32-call recursion limit.

A function may omit its result annotation when its returns unify to one static
type. The final bare expression is return syntax; other expression statements
must evaluate to `Unit`. Every reachable return contributes its result, and a
path that falls through contributes `Unit`. If those results have incompatible
types, declare their union (for example, `-> Num | Str`). Every function in a
recursive call cycle must declare `-> Type`. An explicit annotation is checked
against the inferred result and does not change execution phase. Exported
`pub fn` parameters should be annotated (or given typed defaults); unannotated
non-`pub` module helper functions are monomorphized per concrete call site (up
to 8 distinct instantiations per helper). Defaults use `=` and are evaluated in
the function's definition environment.

```animatix
pub fn entrance(target: Actor, duration: Duration = 500ms) {
    return #{ fade_in(target: target, duration: duration) }
}
```

A component method can capture `self` and is called through its instance:

```animatix
pub component Button {
    pub fn pulse(amount: Num = 1.2) {
        return #{
            self.scale = amount [100ms]
            self.scale = 1.0 [100ms]
        }
    }
}

button: Button
button.pulse(amount: 1.3)
```

## 7. Morphing System

**Automatic Morph:** Re-declaration at a new keyframe triggers path interpolation.
```animatix
#0s
circle: Ellipse, at: (0, 0)

#2s
circle: Ellipse, at: (100, 100) [2s]
```

> **Duplicate labels vs. morph.** Re-declaring a label at a *later* keyframe,
> under the same parent, is the morph form and is legal. Actor labels are
> scene-global in the runtime world: declaring the same label twice at one
> timestamp, or reusing a label under a different container, is a conflict and
> is flagged as a `duplicate-label` error by `animatix check`/the build (the
> analyzer also flags same-scope duplicates, and `// lint-disable:
> duplicate-label` suppresses the analyzer form). Reusing a label under another
> container re-parents the shared entity and leaves the old scope without that
> child. The build error points to the declaration that moves the actor and
> the declaration under its previous parent, including file and range when known.
> For a component instance, the generated Group points to the instance label.
> Studio can open either declaration in its source file. The web editor can
> select either location in the editable file and shows
> the module path for imported declarations. Scenes are separate namespaces: the same label may appear in different
> scenes.

> **Unused declarations.** A `let` binding nothing reads is a **warning**. An
> unreferenced *actor* is only a **hint**: declaring an actor is itself what puts
> it on screen, so the standing caption, the backdrop and the mask source that
> nothing animates are ordinary source rather than loose ends. (The distinction
> is recent — the actor case used to warn, and 347 of this repo's own files said
> so, which made the warning column unreadable.) Both share the `unused-label`
> code, so `// lint-disable: unused-label` covers both; `animatix check`
> folds hints out of its text output and prints how many were
> folded, and `--format json` still reports every one. For the failure an
> unreferenced actor can genuinely signal — declared but never shown — the build
> reports `never-revealed`, which does warn. The editor offers individual and bulk
> removal for unreferenced private top-level `let` bindings with complete source
> spans. Actor labels can be unreferenced even when their actors draw or affect
> playback, so the hint carries no removal edit.

> **A property the actor ignores.** `inapplicable-property` is a build **warning**
> for the case a typo check cannot see: the name is real, but this primitive never
> reads it, so the value disappears from a line that looks entirely correct
> (`stroke_width:` on a `Text`). `unknown-property` remains the misspelling case.
> Both carry the property's own source span, and `// lint-disable:
> inapplicable-property` suppresses them per file.

> **Icon and motion lints.** The analyzer warns at compile time when a `Path`
> `icon:` literal (`"<name>"` or `icons::<snake_name>`) is not in
> `animatix_core::stroke_icons` (`unknown-icon`; see [Icon names](primitives.md#icon-names)),
> when a literal `pulse(..., intensity: x)` argument has `x > 1.0`
> (`pulse-intensity-high`, since `pulse` scales multiplicatively to
> `start_scale * (1.0 + intensity)`), or when concurrent timed transitions at
> the same keyframe couple mismatched easing families on the same actor
> (`coupled-ease-mismatch`). Suppress per file with `// lint-disable: unknown-icon`,
> `// lint-disable: pulse-intensity-high`, or `// lint-disable: coupled-ease-mismatch`.

**Shipped morph modifiers** (timed path-morphing only):
```animatix
[2s, strategy: auto]     // Engine decides (default)
[2s, strategy: match]   // Force point alignment
[2s, path_arc: 1.57]    // Curved interpolation hint
[2s, stretch: true]     // Bounds-normalized interpolation
```
`strategy: fade` cross-fades between overlapping states by rendering both source and target path sets at partial opacity.

A timed re-declaration that changes the primitive type (`Rect` → `Ellipse`, `Polygon` → `Path`, …) morphs between the two outlines over its duration: the start and end geometry are sampled into path keyframes and drawn as an interpolated path for the switch window. `strategy: match` additionally aligns closed outlines by bearing, so a square→ellipse transition keeps its width rather than folding through corner-to-axis pairing. Endpoint frames still render the endpoint primitive exactly.

Timed `Text.text` and `Code.text` assignments cross-fade both endpoint glyph sets by default, so the swap does not hard-cut at the midpoint string snapshot. Timed `Math.text` assignments run smooth term-matched morphing over `@name{expr}` terms (see [Formula transitions](#formula-transitions)).

**Instant Change:** Zero duration or property assignment.
```animatix
title: Text, text: "New" [0s]
title.text = "New"
```

An instant text change at `#T` holds the previous glyphs and measured size for
samples before `T`, and selects the new content at `T`. Explicit `[0s]` follows
the same boundary rule. Future changes must not alter earlier frames, including
when seeking backwards. A nonzero text transition starts at its authored time
and runs for its declared duration.

**Property-Level Animation:**
```animatix
morpher.size = (100, 100) [2s, ease: ease_out]
```

> **Properties go before the children block.** In `Type, prop: value { ... }`
> the braces hold *children*; a bare property written inside the braces of a
> non-container actor has no actor to attach to and is silently dropped at
> parse time. The drop is surfaced as a `braced-property-silent-drop` warning
> by `check`/`lint`/LSP, so a missing `size:`/`color:` is visible instead of a
> silently wrong render.

---

## 8. Containers & Layout

> **See [`architecture.md`](architecture.md) §Layout System for full details.**

Implemented: `Row`, `Col`, `Grid`, `Stack`, `Group`, `Filter`, `Mask`.

- **Row and Col** accept a single `gap` or a `(row_gap, col_gap)` pair. Set `padding` to a single inset or to `(left, top, right, bottom)`. The `align` property positions children vertically in a Row and horizontally in a Col. Use `start` or `end` to align children with a padded edge, or `center` to center them between the two edges. A declared cross-axis size sets the alignment box. An intrinsic cross axis uses the measured content extent. For mixed-size text in a Row, set `vertical_align: baseline` to align the text baselines.
- **Grid:** `cols` + `gap` + `padding`
- **Stack:** Overlapping children around a shared origin; supports `padding`, `align` (`start` | `center` | `end`). A Stack sizes to the union of its children's measured extents (largest layer per axis, padding included); `align` positions each layer against that box — `start` puts its top-left on the box's top-left, `end` its bottom-right on the box's bottom-right.
- **Group:** Non-layout grouping/transform inheritance. A Group publishes the union of its children's placed extents to a parent layout, so `*_wrap: Group` wrappers only reserve the space their content actually uses.

**Paint order, `z_index`, and annotations:** Ordinary roots and siblings paint in
source/insertion order, depth-first: an actor's descendants draw before the
next sibling. Set `z_index` (signed integer, default `0`, keyframeable and
`always`-overridable) on any 2D actor to change its paint and hit-test order
among direct siblings of the same parent container (or among scene roots):
higher `z_index` draws on top, negative values draw behind default siblings,
and equal values preserve declaration order. `z_index` is strictly sibling-scoped
and never escapes its parent container (like Jetpack Compose `zIndex` / SwiftUI
`zIndex`). Put background connectors before content and root-level
annotations (or spotlight cutout `Mask`s) after content; actor targets and anchors
continue to follow nested actors' current world bounds. `swap` and `reorder`
change layout positions, not paint order—combine them with a temporary `z_index`
bump if a moving item should pass above stationary siblings. Group opacity
multiplies each child's opacity rather than isolating and fading a composited
image. Mask and content filters keep their content in their clipping/effect
scopes. A backdrop filter uses a post-render composite and can cover later
siblings, so source order alone does not define overlays that cross a backdrop
scope. See
[`painter_order_annotations.amx`](../crates/animatix/tests/fixtures/amx/layout/painter_order_annotations.amx).

**Declaration-time measure/place contract:** Layout containers consume each child's `size` track at timeline build; children with explicit `at` opt into manual placement instead.

When a container's children animate, layout slots automatically use the current sampled
layout size, including animations seeded with literal numeric dimensions.
Writing the same initial size as a literal or a variable does not select a
different reflow policy. Percentage/fill dimensions continue to resolve against
the parent content box. Visual transforms such as `scale` do not resize layout
slots; their painted bounds can therefore overlap neighboring slots.

**Warning:** Setting `at` on a child of a layout container (Row/Col/Grid/Stack) triggers a build-time warning. The container still owns the layout slot; the authored value is applied as a manual local offset on top of that slot, so the actor keeps its slot but can overlap its siblings. Use `transform` for visual offsets that leave the parent's layout algorithm untouched. A bare `offset` on a layout-managed child is ignored (it only modifies an `at`/`anchor` binding) and reported as `ignored-offset`.

```animatix
row: Row, gap: 12, padding: 20, align: center {
  Rect, color: red
  Ellipse, color: blue
}

// Per-axis gap and per-side padding
col: Col, gap: (8, 16), padding: (10, 20, 10, 20) {
  a: Rect, size: (100, 50)
  b: Rect, size: (100, 50)
}

// Stack with alignment
stack: Stack, align: center, padding: 24 {
  bg: Rect, size: (200, 100), color: surface.secondary
  label: Text, text: "Centered", color: text.primary
}

// Baseline alignment in a Row
badge_row: Row, vertical_align: baseline {
  icon: Text, text: "✦", font_size: 24
  label: Text, text: "Premium", font_size: 14
}
```

**Scene anchors:** `center` (shorthand for `(w / 2, h / 2)`), `scene.top_left`, `scene.top`, `scene.center`, etc.  
**Percentage placement:** `at: (82%, 76%)` (resolved relative to logical canvas `(w, h)` at scene root, or container cell when nested).  
**Relative placement:** Actors can position relative to another sibling or named actor using `at: target.top, anchor: bottom, offset: (0, -16)` (and similarly `bottom`/`top`, `left`/`right`, `right`/`left` with optional `offset: (dx, dy)`). Do not combine `%` scene bindings and pixel expressions on the same `.at` track across a tween if continuous interpolation in one coordinate system is desired.

### Phase 7: Percentage & Intrinsic Sizing

**Percentage child sizing:** Container children can use percentage dimensions:

```animatix
Row, gap: 0 {
    a: Rect, size: (50%, 40)    // 50% of parent width, 40px height
    b: Rect, size: fill          // fill remaining (100% width, auto height)
}
```

- Row/Col percentage axes retain the declared parent-dimension basis; padding
  and gaps are reserved separately. In a width-constrained Grid with relative
  children, percentage widths resolve within each cell after outer padding/gaps.
- Cross-axis `fill` uses the padded content box; main-axis `fill` takes the
  remaining space after the other children, padding and gaps.
- `size: fill` is shorthand for `size: (fill, auto)` — fills the available width.
- `size: auto` or `size: fit` on a layout container makes it shrink-wrap to its children's content.
- `size: auto` on a non-container primitive produces a build-time warning (only containers shrink-wrap).
- `size: fill` at the top level uses the logical canvas for its width.

**Intrinsic container sizing:** Containers with `size: auto` or `size: fit` compute their own size from children:

```animatix
// Row shrink-wraps to its children
row: Row, size: auto, gap: 10 {
    a: Rect, size: (100, 50)
    b: Rect, size: (200, 50)
}
// row.total_width ≈ 100 + 10 + 200 = 310px
```

- **Row:**  width = sum of child widths + gaps; height = max child height.
- **Col:**  width = max child width; height = sum of child heights + gaps.
- An intrinsic Col (omitted width, `auto`, or `fit`) keeps text at its natural
  width. Its measured glyph bounds are not fed back as a wrapping constraint.
  A fixed or parent-resolved `fill`/percentage width, or an authored
  `max_item_width` cap, constrains child text after horizontal padding.
  An explicit child `max_width` remains authoritative.
- **Grid:** derives intrinsic column widths and row heights from the largest
  measured child in each track. With a resolved width and `fill`/percentage
  children, columns share the width after padding and gaps; relative child
  widths resolve within their cell. Nested Col/Grid text measures against
  these widths, then wrapped heights propagate back to the parent rows.
- `size: fit` behaves identically to `size: auto` (both rely on intrinsic sizing).

**Min/Max constraints:** Clamp the resolved size of any actor (child or container):

```animatix
a: Rect, size: (500, 50), min_width: 100, max_item_width: 300, min_height: 20
```

- `min_width`, `min_height` — enforce a minimum size.
- `max_item_width`, `max_height` — enforce a maximum size.
- All four are optional (omit for no constraint).
- Constraints apply after percentage resolution: `min ≤ resolved ≤ max`.
- These are animatable (ASSIGNABLE).

**Important notes:**
- At the scene root, percentages resolve against the logical canvas (`Rect((16%, 9%))`, `Circle(5%)`; a single `radius` percentage uses `min(w, h)`). Container children use the parent dimension or Grid cell described above.
- A relative child needs a definite parent axis. A missing basis can produce a layout fallback diagnostic.
- In a keyframe `size`/`radius` assignment, a bare percentage literal resolves against the canvas: `box.size = (16%, 9%)` uses the canvas width and height, `box.radius = 5%` uses `min(w, h)`. Composite expressions keep ordinary fraction semantics, so `box.size = (scene_width * 50%, 40)` is half the canvas width in scene units. Only a frame-time `always` body treats `%` as a numeric fraction and emits a diagnostic for a bare percentage size.

---

## 9. Primitive Types

- **Shapes:** `Rect`, `Ellipse` (`Circle` alias for equal radii), `Line`, `Arrow`, `Polygon`, `Path`
- **Text-like:** `Text`, `Math`, `Code`, `Counter`
- **Media & capture:** `Svg`, `Image`, `Audio`, `Video`, `Snapshot`, `Emitter`
- **Plotting:** `Graph`, `PlotCurve`, `BarChart`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Colorbar`
- **Containers & scopes:** `Row`, `Col`, `Grid`, `Stack`, `Group`, `Filter`, `Mask`
- **Model spaces:** `Space3D`, `Box3D`, `Sphere`, `Cylinder`, `Plane`, `SurfacePlot`, `Tube`, `Anchor`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Sweep`, `Loft`, `Boolean`
- **Annotations & captions:** `Callout`, `Legend`, `Connector`, `Captions` (`Cue` children)

See [`docs/primitives.md`](primitives.md) and [`docs/properties.md`](properties.md) for the full primitive and property catalogs.

**Path commands:** `move_to(...)`, `line_to(...)`, `quad_to(...)`, `curve_to(...)`, `close()`, `polyline(points)` (converts a list of 2D points into `move_to` + `line_to` commands; returns an empty command list for fewer than 2 points)

```animatix
circle: Ellipse, size: (100, 100)
poly: Polygon, points: {(0,0), (100,0), (50,100)}
path: Path, commands: {move_to(0, 0), line_to(100, 100), close()}
arrow: Arrow, from: (0, 0), to: (120, 40), head_size: 18
img: Image, source: "checker.png", at: (100, 100), size: (200, 150)
```

**Common generation properties:**

| Actor kind | Useful properties |
|---|---|
| All actors | `at`, `anchor`, `offset`, `opacity`, `rotate`, `scale`, `transform`, `solo` |
| Sized actors | `size` |
| Drawables | `color` |
| Shapes | `stroke`, `stroke_width`, `fill_opacity`, `stroke_progress` |
| `Rect` | `corner_radius` |
| `Line` | `from`, `to` |
| `Arrow` | `from`, `to`, `head_size` |
| `Callout` | `from`, `to`, `head_size`, `label`, `label_at`, `@label` slot; targeted mode: `target: actor`, `place: top/bottom/left/right/auto`, `standoff`, `to_offset` |
| `Brace` | `from`, `to`, `direction`, `@label` slot |
| `Legend` | `at` |
| `Polygon` | `points: {(x, y), ...}` |
| `Path` | `commands: {move_to(...), line_to(...), curve_to(...), close()}` |
| `Text` / `Math` / `Code` | `text`, `font_size`, `font_family`, `font_weight`, `font_style`, `line_height`, `letter_spacing`, `word_spacing`, `max_width`, `text_align`, `anchor`, `overflow` (`Code.code` is also accepted for compatibility; on `Math`, positive `max_width` proportionally scales the formula down to fit) |
| `Image` / `Svg` | `source` |
| `Filter` | `bounds` (processed region); declares effect children (`Blur`, `ColorGrade`, `Sharpen`, `Vignette`, `MotionBlur`, `Grain`, `Levels`, …) whose parameters animate as `scope.stage.param` |
| `Graph` / plots | `x_domain`, `y_domain`, `func`, `kind`, `resolution`, `density`, `levels` |
| `Row` / `Col` / `Grid` / `Stack` | `gap` / `gap: (row, col)`, `padding` / `padding: (left, top, right, bottom)`, `align`, `vertical_align` (Row/Col), `cols` (Grid) |

> **Layout-managed children** (`Row`/`Col`/`Grid`/`Stack`): `at` triggers a build-time warning. Use `transform` for visual offsets inside managed layouts — it works seamlessly without disrupting the container's layout algorithm.

**Rounded rectangles.** `Rect` accepts `corner_radius` (default `0`, scene
pixels): the corners are rounded with that radius, clamped to half the shorter
side so an over-large value yields a stadium rather than a self-intersecting
path. It animates like any other property, and a `Rect` used as a `clip_shape`
clips to the rounded outline.

**Shape shadows.** Set `shadow: (offset_x, offset_y, blur, spread)` and
optionally `shadow_color` on a `Rect`, `Ellipse`, `Arrow`, `Polygon`, or
`Path`. All four distances use the actor's local scene units. Positive spread
expands the shadow and negative spread shrinks it. A rectangle casts the
shadow of its rounded box. Other shapes cast the silhouette of the visible
fill and stroke, including dash and stroke reveal. Soft edges are approximated
with several expanding outlines. Use the
[`DropShadow` effect](effects.md) for text or a group of actors.

**Solo.** `solo: true` (default `false`) is authored state, honoured by the
preview and every export path alike. While any actor in the scene declares
`solo: true`, only soloed actors draw, and the hiding is **recursive**: a
non-solo container is pruned whole rather than merely hidden itself, so its
children disappear with it. Ancestors of a soloed actor stay traversable (a
soloed actor nested inside a container still draws, at its ancestor's
transform), and multiple soloed actors simply show together. Hiding an actor
with `opacity: 0` or removing it with `remove` takes precedence over `solo`:
an explicitly hidden or removed actor is not drawn. `solo` is an authored property and round-trips through `.amx`.

**Callout targeted mode** places the arrow tip automatically on a named actor's edge. When `target` is set:

- `place` accepts `top`, `bottom`, `left`, `right` (default), or `auto`. `auto` currently resolves to the right edge.
- The engine resolves the target's world-space bounds by composing its full ancestor transform chain, so nested actors inside scaled or rotated containers attach correctly.
- `to_offset` adjusts the tip relative to the resolved edge. `standoff` (default `40.0`) sets the distance from the tip to the tail.
- A missing or unknown `target` name is reported as a build-time `CalloutTargetNotFound` diagnostic rather than a per-frame render warning.
- Array actors use source-level syntax: `target: bars[2]` in declarations, and `note.target = bars[i]` when `i` is bound in an assignment. Internal generated labels like `bars__2` are an implementation detail and should not appear in user source.
- **GUI:** Inspect the resolved callout and jump to its declaration; author `target`, `place`, `standoff` and manual endpoints in source. The workbench does not expose drag handles.

`Stack` is an overlap container: a declared `gap` is ignored and the build emits an `ignored-stack-gap` warning. `at` / `offset` on a layout-managed child are applied as manual local offsets on top of its slot and the build warns; prefer `transform` for visual offsets.

> **Anchoring text:** `at` / `anchor` position the **centre** of the text
> block. That is easy to miss for left-aligned copy: a title at
> `anchor: scene.top_left, offset: (80, 48)` is centred on x = 80, so half of it
> hangs off-screen. Set `anchor: left` (or `right`) to put the block's
> left/right edge on that point. `text_align` only aligns lines *inside* a
> wrapped box (`max_width`); it does not move a single line.
>
> **Grid `cols`:** a `Grid` without an explicit `cols` lays its children out
> in a **single column**. Always set `cols` for multi-column walls (e.g.
> `cols: 3` for six cards in two rows).

**Text shorthand:**
```animatix
title: "Hello"                    // desugars to: title: Text, text: "Hello"
title: "Hello" [2s, ease: expo_out] // with modifiers
```

**Math shorthand:**
```animatix
eq: $$ x^2 + y^2 $$                    // desugars to: eq: Math, text: "x^2 + y^2"
eq: $$ x^2 $$ [2s, ease: expo_out]       // with modifiers
```

A `$$ ... $$` block produces a `Math` actor with its trimmed AsciiMath body as
`text`. A label is required. Modifiers are supported.

Ordinary strings decode `\n`, `\r`, `\t`, `\\` and an escaped closing
quote. Other backslash sequences stay intact as authored; use `r"..."` for
literal backslashes (for example AsciiMath `\\` row breaks; set difference uses
`setminus`) or `r#"..."#` to include double quotes. Raw strings may span multiple
lines. Match the number of `#` characters at each end.

### Typography Properties

Text-like primitives (`Text`, `Math`, `Code`) support typography properties for fine-grained control over text appearance:

| Property | Type | Default | Description |
|----------|------|---------|-------------|
| `font_weight` | Num or Ident | `400` | Font weight. Numeric values 100–900, or bare keywords (`thin` through `black`, e.g. `normal` = 400, `bold` = 700). |
| `font_style` | Enum | `normal` | Font style. `normal`, `italic`, or `oblique`. |
| `line_height` | Num | `1.2` | Line height multiplier relative to font size. `1.0` = single-spaced, `1.5` = 1.5× spacing. |
| `letter_spacing` | Num | `0.0` | Additional spacing between letters in pixels. Positive values increase spacing; negative values tighten. |
| `word_spacing` | Num | `0.0` | Additional spacing between words in pixels. |

```animatix
label: Text, text: "Typography", font_size: 48,
  font_weight: bold, font_style: italic,
  letter_spacing: 2.0, line_height: 1.4
```

`font_weight` accepts numeric values (`100`–`900`) or bare keywords:
- `100`–`900`: standard CSS-like weight scale
- `thin` (100), `extralight` (200), `light` (300), `normal` / `regular` (400), `medium` (500), `semibold` (600), `bold` (700), `extrabold` (800), `black` (900)

How a weight becomes a drawing — measured on this repo, not inferred:

- **Variable weight axes:** bundled `Open Sans` ships variable pairs
  (`OpenSans-Variable.ttf` and `OpenSans-Italic-Variable.ttf`, spanning
  `wght 300–800`) alongside static faces. When shaping variable fonts, the
  text shaper instances `wght`, `ital`, and `slnt` axes via `ttf-parser` and
  `rustybuzz`, so `font_weight` animates continuously in-range and clamps at the
  axis bounds.
- **Static fallback:** when a requested family only provides static faces (no
  variable weight axis), selection matches style (`normal`/`italic`) first and
  picks the nearest available weight.
- Ordinary `Text` is literal Unicode; markup-looking characters such as `$`,
  `#`, and backticks are drawn as authored. Use `Math` for AsciiMath formulas
  or `Code` for syntax-highlighted code.
- Numeric weights reach the font stack directly, and keyword values
  (`normal`, `bold`, …) map to CSS numeric weights.

All typography properties are animatable via keyframes, and `font_weight` is a
number in the registry, so a weight can tween:

```animatix
#0s
label: Text, text: "Hello", font_weight: 400

#2s
label.font_weight = 700 [1s]
label.letter_spacing = 4.0 [1s]
```

The browser player uses the same language, text shaper, `Math` engine, and
`Code` lexer in the base Wasm runtime, loading font faces from the shipped SDK
manifest rather than scanning
host system fonts. Required faces are selected from text analysis and fetched
before building the scene; additional TTF/OTF files can be supplied by the
embedding page, and missing glyphs are reported during build analysis. See the
[web player guide](../web/README.md) for deployment and embedding details.

### Text Wrapping & Overflow

Text primitives support wrapping and overflow control for multi-line layout:

| Property | Type | Default | Description |
|----------|------|---------|-------------|
| `max_width` | Num | `0` | Maximum width in pixels for text wrapping. `0` = no wrapping (single line). |
| `text_align` | Enum | `left` | Horizontal alignment within the text box. `left`, `center`, `right`, or `justify`. |
| `overflow` | Enum | `visible` | `visible` wraps at word breaks and permits oversize ink. `clip` wraps and clips overhanging ink. `ellipsis` shortens each overlong authored line and adds `…`. |

```animatix
// Wrapped text with center alignment
desc: Text, text: "Long paragraph that wraps at 300px",
  max_width: 300, text_align: center, line_height: 1.5

// Single-line text with ellipsis overflow
trunc: Text, text: "Very long title that gets truncated",
  max_width: 200, overflow: ellipsis
```

**Automatic container-to-child width propagation:** When a `Text`/`Math`/`Code` actor is placed as a direct child of a `Col` or `Grid` container (i.e., a container that constrains its children along the cross axis), the child's `max_width` is automatically set to the container's content-box width if no explicit `max_width` is specified. On `Text` and `Code`, this wraps lines at the container's width without manual configuration; on `Math`, it scales the formula proportionally to fit when wider than the container:

```animatix
col: Col, gap: 8, padding: 16 {
  // max_width auto-set to col's content width
  title: Text, text: "Wrapped title inside a column", font_size: 24
  body: Text, text: "Body text that wraps naturally at the column's width"
}
```

> **Note:** `Row` does NOT propagate width to children (it places them side-by-side). Use `Col` or `Grid` when you want text to wrap at the container width.

Nested layout resolves widths from the parent down, then publishes intrinsic
heights from the leaves up. This is a bounded declaration-time pass, rather
than an iterative parent/child size solver. Fixed axes and explicit
`max_width` remain authoritative. A nesting depth beyond 64 emits a
`layout-size-fallback` warning and retains earlier descendant measurements.
Unbreakable content that exceeds the propagated width also emits this warning;
it keeps the authored overflow policy and font size.
A structural `Group` passes definite authored or parent-resolved size axes to
children that explicitly request `fill` or a percentage. It preserves child
positions and fixed sizes; it does not arrange or implicitly stretch children.
At the top level, relative Group axes resolve against the scene dimensions,
so full-screen component wrappers retain a definite backdrop box.
Auto/fit axes publish the placed content union. An unresolved relative axis
emits `layout-size-fallback` and retains the earlier intrinsic measurement,
rather than solving a circular parent/content constraint. Explicit percentages
compose at each authored Group boundary. For a component with a generated
Group wrapper, the root's relative size is applied at the wrapper once; its
inner root fills that resolved axis.

### Elevation and contact shadows

`elevation` lifts an actor and its descendants from the authored placement along
the parent’s negative Y axis. It defaults to zero and supports timed assignments.
A positive elevation moves the body even when the scene omits its shadow.
Negative values are sampled at ground level.

```animatix
#0s
  desk: Rect, at:(320,235), size:(400,65), corner_radius:8
  puck: Rect, at:(320,220), size:(50,22),
    contact_shadow: contact(receiver:desk, footprint:(65,16), point:(0,11))
#1s
  puck.elevation = 36 [650ms]
#2.5s
  puck.elevation = 0 [650ms]
```

Declare one receiving flat shape earlier in paint order. Rectangles (including
rounded corners), ellipses and filled polygon or path outlines supply the clip.
The caster owns the relation. Its local contact point defaults to its origin;
a center-origin puck uses its bottom edge. Give the footprint its resting
width and depth in local units. A model can export a function such as
`bolt_contact(receiver)` that returns `contact(...)` with its own measurements.

The receiver draws a soft elliptical mark immediately above its surface. It
uses the caster’s current ground position and the receiver’s current outline,
so sliding the surface out from under a fixed object progressively clips the
mark. Its opacity falls quadratically to zero at `fade_height`, a positive
distance in the same units as `elevation`. The default is one footprint
depth. Each relation is sampled at the requested time. The decorative
`shadow` property continues to describe the actor’s own offset drop shadow.

<a id="orthographic-model-spaces"></a>

### Local model spaces

Place a `Space3D` on the canvas with `at`. Its origin is the center of the model view.
Positive X points right in front view, positive Y faces the observer, and positive Z points up.
The default camera is orthographic. A perspective camera sits `distance` model
units from the origin in the view direction. Give it a positive finite distance.
At camera depth zero, one model unit projects to one canvas unit before the
Space3D's 2D transform. At depth `z` toward the camera, scale is
`distance / (distance - z)`. Geometry is clipped at `distance / 1024` in
front of the eye. Keyframes interpolate azimuth, pitch, and reciprocal
distance. Orthographic views have zero reciprocal distance, so keyframes can
transition continuously between projection types.

A model-space `Group` inherits its parent's axes. Translate it with `at:(x,y,z)` and rotate
it with `rotate:(x,y,z)` (in radians, or with `deg` literals) about local X, then Y, then Z.
A `Plane` supplies an ordinary 2D drawing surface. Children of a box face use
the same 2D coordinates with the origin at the face center.
The 2D `move`, `shift`, `rotate`, `scale`, `shake`, `pulse`, `bounce`, and scale
entrance/exit actions do not target model-space actors; use `at` and
`rotate` for model transforms. The outer Space3D remains a 2D canvas actor.
Cylinder requires model space. Its `@top` and `@bottom` slots accept 2D artwork,
including `Text` with the same `at` syntax used on the canvas.
[Coordinate domains](primitives.md#coordinate-domains) · [Cable reel example](../examples/reference/cylinder-reel.amx).

```animatix
#0s
  bench: Space3D, at:(320,200), view:iso {
    assembly: Group, at:(0,0,15) {
      block: Box3D, size:(130,80,45) {
        @front { serial: Text, text:"A-07", font_size:16 }
      }
      cap: Sphere, radius:24, at:(0,0,25)
    }
  }
#1s
  bench.view = ortho(75deg, 20deg) [1s]
  bench.view.pitch = 32deg [1s]
  assembly.rotate = (0,0,30deg) [1s]
```

| Actor | Geometry and rendering |
|---|---|
| Space3D | `view` accepts `iso`, the six face names, `ortho(az, pitch)` (`ortho(azimuth:…, pitch:…)`), or `perspective(az, pitch, distance)` (`perspective(azimuth:…, pitch:…, distance:…)`). Pitch ranges from −90° to 90°. Sub-fields `space.view.pitch`, `space.view.azimuth`, and `space.view.distance` can also be keyframed individually (`coil.view.pitch = 32 [0.85s]`). Dotted properties such as `hero.view` and `hero.light_dir` target the `Space3D` container itself, whereas descendant actors are addressed by their declared/component-qualified flat label (e.g. `store.ring1`; if two sibling containers in the same component declare the same local label, they are disambiguated by container chain such as `store.rip1_plane.ring`). Named destinations take the shortest azimuth turn. Numeric azimuths allow multiple revolutions. Each space has its own depth domain. |
| Group | Uses `at: (x, y)` on a 2D canvas or surface and `at: (x, y, z)` inside a model. Descendants inherit the group's pose. |
| Anchor | A named point. Use `at:(x,y)` on Canvas or Surface and `at:(x,y,z)` in Model. Read its projected scene-space `.center` to drive a canvas annotation. |
| Plane | A 2D drawing surface in model space placed with `at: (x, y, z)` and `rotate: (rx, ry, rz)` (or attached to a solid's face via `@top`, `@bottom`, `@front`, `@back`, `@left`, `@right` slots). Local artwork uses 2D actors. Set `double_sided: false` to hide the back. Edge-on surfaces disappear. |
| Box3D | `size:(width,depth,height)` gives the full positive edge lengths. Optional `@front`, `@back`, `@left`, `@right`, `@top` and `@bottom` slots clip artwork to the face. |
| Sphere | `radius` is positive. `at: (x, y, z)` places the center. The curved surface participates in depth tests against other geometry. |
| Cylinder | `radius` and full `height` are positive and animatable. The cylinder is centered at `at: (x, y, z)` along local +Z. Rotate it with `rotate`. Its side and two caps participate in depth tests. Fill `@top` or `@bottom` with artwork clipped to the disc. |
| Line and Arrow | Use local Vec3 endpoints `from:(x,y,z)` and `to:(x,y,z)`. Stroke width and arrowhead size are drawn in the projected plane. |
| PlotCurve | Use `func:(u)=>(x,y,z)` and optionally `kind:parametric`. The default `domain` is `(0, 2π)`. `tolerance` (default 0.5 model units) and `max_depth` (default 5, range 0–6) bound adaptive sampling. |
| Tube | `func:(u)=>(x,y,z)` defines a continuous centerline in model coordinates; `domain` defaults to `(0,2π)`. A positive `radius` sets the circular cross-section in model units. `stroke_progress` reveals it by sampled centerline arc length and caps the moving end. Sampling starts with 32 intervals and subdivides at most five levels (1,024 segments maximum); each section uses 12 sides. Static samples reuse the generated mesh when the view changes. |
| SurfacePlot | Return a height with `func:(x,y)=>z` or a model-space point with `func:(u,v)=>(x,y,z)`. `x_domain` and `y_domain` are the intervals for the first and second arguments. Both default to `(-1,1)`. `resolution` is the sample count per axis (default 33, range 2–65). Return `null` to omit a sample. |
| Mesh3D | Imports a whole static mesh from `source`, or selects one uniquely named GLB mesh node with `node`. Selected parts use ordinary `at` and `rotate` keyframes; `texture` replaces that node's UV-mapped base-color image. |
| Torus | A closed 3D torus in the local XY plane with major `radius`, cross-section `tube_radius`, and tessellation `segments` (default 48). |
| Extrude | Extrudes 2D profile children (`Rect`, `Ellipse`/`Circle`, `Polygon`, `Path`, or 2D `Boolean`) symmetrically along local Z with `depth` and optional `bevel` (default 0). Supports `@top` and `@bottom` face slots (`Surface` coordinates) alongside default profile children. |
| Lathe | Revolves a 2D `(r, z)` profile child around the local Z axis over `sweep` in `(0, 360]` (default 360) with `segments` (default 48); partial sweeps generate planar caps. |
| Sweep | Sweeps a closed 2D profile child along a 3D `spine` (`fn(t) -> (x, y, z)` or point list `{(x, y, z), ...}`) using rotation-minimizing frames, with `domain` (default `(0, 1)`), `segments` (default 32), `twist` (radians, default 0), `taper` (default 1.0), `closed` (default false), and `caps` (default true). |
| Loft | Smoothly lofts a watertight 3D solid across two or more ordered 2D profile children at distinct 3D poses (`at`, `rotate`, `scale`), with `segments` (default 16), `interpolation: linear \| smooth` (default `smooth`), `closed` (default false), and `caps` (default true). |
| Boolean | Domain-adaptive constructive geometry container with `op: union \| subtract \| intersect`; runs 3D manifold CSG across child solids inside `Space3D` or a model `Group`. |

```animatix
#0s
  model: Space3D, at:(320,200), view:iso {
    orbit: PlotCurve, func:(u)=>(70*cos(u),70*sin(u),16*u-50),
      stroke:hex_color("67d8cf"), stroke_width:3, stroke_progress:0
    axis: Arrow, from:(0,0,-60), to:(0,0,60), stroke:hex_color("e6d9bc"), stroke_width:2
    tag: Plane, at:(0,0,78) {
      label: Text, text:"Z", font_size:18
    }
  }
#500ms
  orbit.stroke_progress = 1 [2s]
  model.view = ortho(azimuth:135,pitch:25) [2s]
```

`stroke_progress` reveals a model stroke by its sampled model-space length.
The curves, arrowheads and height fields share depth with the solids. Use solid
colors for model strokes. Mount a 2D plot on a Plane for dashed or gradient strokes.
Sampling settings are fixed at declaration. A timed `func` transition interpolates the
sampled output. Place 2D actors such as Text on a Plane, a box face or the canvas.
[Helix source](../examples/reference/spatial-plot.amx) · [Watch the helix demo](assets/spatial-plot.mp4) · [Surface demo source](../examples/reference/spatial-surface.amx) · [Watch the surface demo](assets/spatial-surface.mp4).

Box face artwork uses the face's width and height for percentage sizing and text
wrapping. Animate `Box3D.size` with keyframes when that artwork must reflow.
A frame-time `always` update changes the geometric dimensions, attachment and
clip; layout uses the dimensions from the authored size keyframes. Cylinder cap
layout uses a square of side `2 * radius` before clipping to the disc.
Radius keyframes resize percentage-based artwork. A frame-time `always`
radius override changes geometry and clipping, but not cap layout.

Box3D, Sphere, Cylinder, Tube, SurfacePlot, Mesh3D, Torus, Extrude, Lathe, Sweep, Loft, and Boolean support `color` and `shade: matte` (default) or `flat`.
`Space3D` accepts a container-level `lighting` preset enum (`default | studio_pbr | cyber_rim | matte_draft | none`, bare identifier; aliases `studio`, `cyber`, `matte`, `dark` also accepted) that supplies a fallback `light_dir` and inheritable child `metallic`, `roughness`, and `rim` defaults; explicit `light_dir` on the space or material overrides on a child always win. `lighting: none` disables base directional, ambient, fill, rim, and directional shadows for darkroom scenes lit solely by `Light` actors and `emissive` materials.
`light_dir` on the space is a nonzero model-space vector pointing toward the light.
Directional shadows on `Space3D` are enabled by default (`shadows: true | false`, default `true`, automatically skipped under `lighting: none`), with light-space bias `shadow_bias` (default `0.0015`, clamped to `[0.0, 0.05]`) to prevent shadow acne or peter-panning.
Solids with `shade: flat` cast shadows without receiving them.
`Space3D` supports up to 4 active unshadowed local lights via declarative `Light` child nodes (`at`, `color`, `radius`, `intensity`; omnidirectional by default, or a directional spotlight when `cone > 0` with `spot_dir` and `penumbra` defaulting to `0.3`), inheriting parent `Group` transforms and `opacity`; all properties are animatable via keyframes and `always`. Derived `Space3D` viewports (`source:`) inherit active host-world `Light` nodes by default—even when scoped to a child subtree—while any light listed in `hide:` (within the `source` subtree) is suppressed for that viewport.
`Space3D` also supports atmospheric depth fog via `fog_color` (`Color`), `fog_density` (`Num`, exponential-squared mode), and `fog_near` / `fog_far` (`Num`, linear distance mode), with `emissive` punch-through so glowing beacons remain readable through haze.
Translucent smooth dielectrics (`opacity < 0.99`, `roughness < 0.35`, `metallic < 0.1`) receive a lightweight Schlick Fresnel grazing-angle opacity boost.
Metallic environment reflections follow the active `lighting` preset sky/ground tint, and analytic `Sphere` and `Cylinder` primitives share the same PBR, local-light, fog, and `emissive` shading model as meshed solids.
Alpha on a model color describes each surface. A closed transparent solid
contributes its visible entry and exit surfaces. These surfaces, model strokes
and Plane artwork are always composited in depth order. An opaque fragment
obscures surfaces behind it. In a scene with material alpha, equal-depth opaque
geometry is painted first, then translucent material, then Plane artwork.
Declaration order breaks ties within each stage.

Use `opacity`, `fade_out` or `fade_in` on a solid, Plane, model Group, or Space3D
to change its overall visibility. A whole-space fade uses one compositing
layer. Within a Space3D scene, solid and group opacity scale the combined
contribution of their model surfaces as a ray passes through the group.
A Plane applies opacity to its composited artwork. When a single fading model
scope contains mounted artwork and shares depth with other objects, the
reference samples the scene with and without that scope and blends the results
by its opacity. With multiple such scopes, backdrop effects, or hidden-stroke
overlays, the reference fades mounted artwork at its own depth.
To reveal a cross-section, declare a finite nonzero `section_normal` on a
`Space3D` or a model-space `Group`. The normal is normalized in the host's
local model coordinates. The retained half satisfies
`dot(normal, point) >= section_offset`. The signed offset defaults to zero
and accepts keyframes. Moving the group moves the cut with its geometry.
Nested cuts intersect and each group affects only its own descendants.
Box3D, Sphere and Cylinder expose a filled cut face using the solid's material.
Tube and SurfacePlot expose the edges of their clipped triangle meshes.
[Moving section](../examples/labs/micro-section.amx)

Set `hidden_stroke` on a model Line, Arrow or
PlotCurve to color the occluded parts of its stroke as dashes. Opaque solids and mesh triangles occlude the line. The effect applies
to an Arrow's shaft; its filled head uses ordinary depth rendering. Its ordinary
`stroke` still colors visible spans. Picking follows the visible geometry, so
an occluded stroke leaves the front solid selectable. [Hidden-line drawing](../examples/reference/hidden-line.amx)

A fixed face is an actor: `box.faces.front` selects the front of a box and
`stem.faces.top` selects a cylinder cap. Its `.center` is the geometric center
projected into scene space (Vec2). It follows the model and camera even when
the face is occluded or edge-on. Box3D has six faces; Cylinder has `top` and
`bottom`. Use `solid.face(name)` when the name is computed.

For a reusable component, declare `tip: Anchor, at:(0,0)` inside `@top`
and let the caller read `gauge.tip.center`. This is a scene-space position
that follows the part and camera, regardless of whether the face is visible.
The caller does not need the name of the solid or its face.
[Working shaft-tip example](../examples/reference/cylinder-tip.amx).

An upward-facing horizontal box face, cylinder cap, or shape on a horizontal
Plane in the same space can receive a contact shadow. Measure the footprint in model XY and the falloff in world Z.
The default contact point on a sphere is its lowest point. A model Group can supply
`point:(x,y,z)` relative to its origin.

```animatix
#0s
  bench: Space3D, at:(180,150), view:iso {
    plinth: Box3D, at:(0,0,-5), size:(130,85,10)
    ball: Sphere, at:(0,0,21), radius:21,
      contact_shadow:contact(receiver:plinth.faces.top, footprint:(37,37), fade_height:30)
  }
  pin: Ellipse, size:(5,5)
  always { pin.at = plinth.faces.front.center }
#1s
  ball.xyz = (0,0,51) [600ms]
```

To migrate the experimental fixed-pitch Group, use `Space3D, view:ortho(pitch:…)`.
Replace each `plane_z:h` drawing group with `Plane, at:(0,0,h)`. Put individual marks
inside a Plane or follow the projected origin of a model Group. A separate Space3D
provides a second camera. [Demo source](../examples/reference/space3d.amx) · [Watch the camera orbit](assets/space3d-orbit.mp4) · [Coordinate and depth reference](space3d-design.md).

### Transform Property

Canvas and surface actors support a `transform` property: a 6-element tuple `(a, b, c, d, tx, ty)` representing a full 2D affine matrix. This coexists with `rotate` and `scale` as independent transform layers.

```animatix
sheared: Rect, size: (100, 100), transform: (1, 0.5, 0, 1, 0, 0)
```

> **Layout compatibility:** Unlike `at`, `transform` works seamlessly inside managed layouts. A child of a `Row` or `Col` can use `transform` to offset itself visually without the container losing track of its layout slot.

```animatix
row: Row, gap: 8, padding: 10 {
  a: Rect, size: (40, 40)                    // normal layout slot
  b: Rect, size: (40, 40), transform: (1, 0, 0, 1, -5, 0) // shifted left 5px visually, still occupies its slot
}
```

Multiplication order (left to right, applied right-to-left to points):
```text
parent × translate(position) × transform(matrix) × rotate(rotation) × scale(scale)
```

Shorthand forms are accepted:
- `transform: (sx, sy)` → `[sx, 0, 0, sy, 0, 0]` (non-uniform scale)
- `transform: (a, b, c, d)` → `[a, b, c, d, 0, 0]` (linear map only)
- `transform: (a, b, c, d, tx, ty)` → full affine matrix

### Scene Camera

For a runnable portrait/landscape example and an interactive CLI storyboard, see [Authoring and reviewing camera moves](camera.md).

`camera` is a reserved assignment target — not an actor — naming one scene-wide
transform applied to every root node. It has three axes, each keyframable, each
defaulting to the identity:

| Write | Meaning | Unit |
|---|---|---|
| `camera.at` / `camera.position` / `camera.pan` | pan the frame | screen pixels |
| `camera.zoom` / `camera.scale` | magnify about the scene center | multiplier (`1` is no change) |
| `camera.rotation` / `camera.spin` | turn about the scene center | radians, like every actor's `rotate` |

```animatix
#0.5s
camera.zoom = 1.6 [800ms, ease: expo_out]
camera.at = (60, -20) [800ms]
#3s
camera.zoom = 1.0 [700ms]
```

`camera.focus = card [800ms, padding: 40]` samples the actor's transformed
layout bounds, including motion from `always`, at the start of the cue and generates pan and zoom keyframes
for the configured viewport. Framing accounts for the rotation already keyed
at the end of the cue and for the target root's parallax. Declare simultaneous
rotation before the focus assignment. A viewport-fixed target has no camera
motion to solve and receives a diagnostic. A later cue can reframe a moving actor.

Use a bounded follow shot to keep a moving point framed. The anchor is a
fraction of the viewport, with `(0, 0)` at its top left. It defaults to the
center. Each end of the shot spends the `ramp` fraction of the duration
easing into or out of the lock (0–0.5, default 0 for an immediate lock).

```animatix
#1s
camera.follow = marker.center [4s, anchor: (0.4, 0.5), ramp: 0.15, ease: ease_in_out]
camera.zoom = 1.8 [600ms]
```

Optional `lead: (96, 0)` reserves up to 96 screen pixels in the direction of horizontal travel. Each axis has an independent nonnegative limit. A centered 400 ms motion sample, clipped to the shot, smoothly recenters a stationary subject and is independent of playback order.

To move the composition while tracking the same subject, specify a destination:
`camera.follow = marker.center [1s, anchor: (0.4, 0.5), anchor_to: (0.6, 0.5), ease: ease_in_out]`.
The anchor interpolates across the shot duration. `lead_to` similarly changes
the pixel limits from `lead`; the next shot can hold the destination using
the same `anchor` or `lead`. Normal pan, zoom and rotation tracks remain independent.

Inside a shot, `smooth: 1.2s` eases the tracking position and directional lead
through turns, starts and stops. The time window samples neighboring poses
with a cubic spline and has no playback history. Longer windows make broader
turns and allow the subject to move farther from the base anchor. The review
aim includes this intentional displacement. Omit the modifier or use
`smooth: 0ms` for direct tracking. `ease` and `ramp` independently control
entry and exit. For an authored parameter change, give the assignment its own
duration, for example `camera.zoom = 1.6 [900ms, ease: ease_in_out]`.

The shot samples the named actor point after frame-local motion and uses the
current zoom, rotation and target layer's parallax. The authored pan is an
additional screen translation on the full-speed layer; it can carry a small
handheld offset. Shots require a positive duration, can meet end-to-start,
and cannot overlap. Outside the half-open interval the ordinary camera tracks
apply. A follow constraint is local to its scene, like a frame-local override.
[Moving camera on a graph](../examples/comparisons/manim/community/moving-camera-on-graph.amx)
uses one shot for approach, travel along the curve, and the return to a wide view.

Use `camera.frame = {orbit, tip} [5s, padding: 48, max_zoom: 1.8, ramp: 0.08]`
to fit two or more distinct full-speed actors. Their live layout bounds determine
pan and zoom in the rotated view. Padding is measured in viewport pixels (default
40, reduced on tiny canvases to leave at least one usable pixel) and `max_zoom` defaults to 2. Both `focus` and `frame` accept a padding expression such as `min(scene_width, scene_height) * 0.08`. During the ramp the result blends with authored
pan and zoom; the margin applies at full strength. If a target is not yet
available, the ordinary camera applies. Frame and follow intervals share the
same non-overlap rule. Optional `smooth: 900ms` eases the center and visible span, anticipating nearby subject positions. The current bounds still take priority to preserve the full-strength safety margin.

On a root, `parallax: 0.5` applies half the screen translation, half the
authored turn and half the change from unit zoom, all about the scene center.
For example, a 180° camera turn rotates that layer by 90° at unit zoom.

These are ordinary timed assignments, so everything that works on an actor
property works here: `[delay:]`, `ease:`, re-assignment in a later keyframe —
and `always`, which is how a handheld shake is written:

```animatix
always {
  camera.at = (noise(t * 1.7) * 5.0, seeded_noise(9.0, t * 2.3) * 5.0)
}
```

Limits worth knowing:

- `at` is applied *after* `zoom`, so centring something `d` px off the scene
  center while magnified `z`× takes `camera.at = (d * z, …)`. Panning 400 px at
  `zoom: 1.7` lands 680 px away from where it would at `zoom: 1`.
- The background fill stays put: a camera move carries the plate, not the paper.
- Everything in the scene graph moves with it, including scene-anchored actors
  (`anchor: scene.top`) — the transform composes outside every node. To pin one
  to the viewport instead, declare `camera_follow: false` on a **root** actor:
  the camera wraps each root subtree once, at the root, so that is where the
  opt-out is read and a nested declaration is reported
  (`inapplicable-property`) rather than doing nothing quietly.

  ```amx
  hud: Text, text: "04 / 12", camera_follow: false, at: (1150, 60)
  #0.5s
  camera.zoom = 1.6 [800ms, ease: expo_out]   // the plate pushes in, the HUD stays
  ```

  It is a build-time declaration like `icon`, not a keyframed property: an
  `always` or a timed write cannot toggle it (`unsupported-assignment-property`).
  An opted-out actor keeps its *authored* coordinates — it is outside the
  camera, not compensating for it — and if it is a `Filter` scope, its authored
  `bounds:` are read as screen coordinates like everything else it authors.
  A HUD can use a plate that
  pushes in under a badge and rule that never move.
- Static root subtrees can reuse their encoding at identity or once the camera
  holds the same pose across frames. A fixed HUD can reuse its encoding during
  a move. Each root checks its own transform before reusing drawing commands,
  hit regions or bounds, including after a seek.
- A `Filter` scope moves with the camera either way. When its region is derived
  from its own content the sub-scene, the region and the composite blit already
  share the camera's space; an authored `bounds: (x, y, w, h)` is a scene
  rectangle and is carried through the same affine the root subtrees were
  wrapped in. The `filter_bounds_follow_the_camera` regression checks the two
  agree before and after a push and pan.
- The transform can be handed to the next scene: `persist(target: camera)` carries `pan`,
  `zoom` and `spin` across a `play` edge, so a push-in continues instead of
  snapping back to identity at the boundary (§19, "Camera Carry"). A held inherited
  pose is eligible for the same static-root cache.
- The label `camera` is reserved: declaring `camera: Rect, …` draws the actor but
  warns (`reserved-label-prefix`), because every `camera.<axis> = …` write goes
  to the camera. Nested or indexed camera assignment targets emit a diagnostic
  instead of changing the scene camera.

### Legend

`Legend` is an **annotation primitive** that auto-generates a color-coded legend from scene content.
It renders color swatches with compiled text labels, positioned at a configurable location. Labels
automatically choose a contrasting color based on the sampled scene background.

```animatix
legend: Legend, at: (100, 100), title: "Series",
        font_size: 14, swatch_size: 16, gap: 8,
        max_width: 240
```

**Legend properties:**

| Property | Type | Default | Description |
|----------|------|---------|-------------|
| `at` | Vec2 | `(100, 100)` | Position of the top-left corner of the legend |
| `title` | Str | `""` | Optional title rendered above the entries |
| `font_size` | Num | `14` | Label font size in points |
| `label_color` | Color / `auto` | `auto` | Label color; `auto` selects contrast against the scene background |
| `swatch_size` | Num | `16` | Color swatch size in scene units |
| `gap` | Num | `8` | Vertical gap between rows and title/entries |
| `max_width` | Num | `240` | Maximum label width before wrapping; `0` disables wrapping |

**Legend entries** are auto-generated after the scene is built. The scan includes color-bearing leaf
actors such as shapes, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, and `BarChart`; structural
actors such as graphs, grids, containers, and other legends are excluded. Full-viewport background
shapes using `fill` or `100%` sizing are excluded automatically. Auto labels are derived from the actor
label (`line_a` → `Line A`).

Actors can opt into or out of legend scanning with the generic `legend` property:

```animatix
line_a: Line, color: red, legend: "Revenue"
axis: Line, color: text.muted, legend: false
```

`legend` accepts `Bool | Str`: `false` hides the actor, a string supplies an explicit label, an omitted
value leaves participation automatic, and `true` force-includes the actor even when a heuristic would
exclude it (for example, a full-viewport background).

### Graph Coordinate Mapping

Actors declared inside a `Graph` block have their `at`/`from`/`to` properties automatically mapped from math coordinates to screen pixels.

> **Labels are required inside a `Graph`.** An unlabeled child generates an
> internal `__anon_*` label that trips the reserved-label check at build
> time (`error[build:reserved-label-prefix]`). Give every hosted plot a
> label; add `// lint-disable: unused-label` if the label is never targeted
> by assignments or timeline callables.

```animatix
graph: Graph, at: (960, 540), size: (500, 500), x_domain: (-10, 10), y_domain: (-10, 10) {
  // These are math coordinates, mapped to screen automatically
  point: Ellipse, at: (2, 2), size: (10, 10)
  arrow: Line, from: (0, 0), to: (5, 5)
}
```

### Filter (Post-Processing)

`Filter` is a **compositing scope**. It renders its content children to an offscreen texture, applies its declared **effect chain** in order, and composites the result back. Effects are declared as labelled children of the scope, before the content; they are not actors and do not render on their own.

```animatix
bg: Filter, anchor: scene.center {
  soft: Blur, radius: 40
  warm: ColorGrade, contrast: 1.15, saturate: 0.9
  img: Image, source: "photo.jpg", size: fill
}

#1.5s
bg.soft.radius = 24 [1.5s, ease: ease_out]
```

Effect parameters animate like any other property, addressed as
`scope.stage.param = value`. Every effect also accepts an implicit
`enabled: Bool` (default `true`); a disabled or all-identity effect costs
nothing (the pass and the offscreen round-trip are skipped).

**Built-in effects:**

| Effect | Parameters | Description |
|--------|------------|-------------|
| `Blur` | `radius` (default 0) | Gaussian blur radius in px; two passes (H then V) |
| `Bloom` | `intensity` (0), `keep` (1.0), `threshold` (0) | Adds the chain's current state back onto the pre-chain original (ABI v2 binding 5). Identity is `intensity: 0` with `keep: 1.0`, so a bare `Bloom` contributes nothing and is skipped; positive `intensity` is an exposure lift. Meaningful *after* a `Blur` in the same scope: `blur: Blur, radius: 14` then `glow: Bloom, intensity: 0.8` is the glow; `Bloom` alone just lifts exposure. `keep` is how much of the untouched frame stays underneath; `threshold` gates the added light by the running result's luma (0 disables the gate, useful range 0..1) |
| `ColorGrade` | `brightness` (1.0), `contrast` (1.0), `saturate` (1.0), `hue_rotate` (0), `sepia` (0), `invert` (0) | Colour matrix, composed invert → sepia → hue → saturate → contrast → brightness |
| `ChromaticAberration` | `offset` (default 0) | Radial RGB channel separation in px; single pass through the linear sampler |
| `Sharpen` | `amount` (0), `radius` (0, px) | Unsharp mask: adds the pixel−local-average residual back at `amount` strength; box kernel of `radius` scene pixels |
| `Vignette` | `amount` (0), `radius` (0.9), `softness` (0.6), `color` (black), `center` ((0.5, 0.5)) | Darkens outward from an actor point or normalized texture coordinate. `radius` and `softness` are the start and spread of the falloff, in fractions of the shorter side. |
| `MotionBlur` | `length` (0, px), `angle` (0, degrees) | Directional smear sampled through the linear sampler; 0° = right, counter-clockwise |
| `Grain` | `amount` (0), `seed` (0), `monochrome` (false), `animated` (true), `size` (1) | Film grain follows the timeline clock by default. Set `animated: false` for a fixed pattern and increase `size` for a smoother texture. |
| `Levels` | `in_black` (0), `in_white` (1), `gamma` (1), `out_black` (0), `out_white` (1) | Black/white point remap + gamma per channel; the grading complement to `ColorGrade` |
| `Duotone` | `amount` (0), `shadow` (black), `highlight` (white) | Maps Rec. 709 luma onto a two-colour ramp; `amount` blends the ramp over the original |
| `Posterize` | `levels` (0) | Quantises each channel to `levels` steps (`2` = hard threshold); `0` means off |
| `Edge` | `amount` (0), `threshold` (0) | Sobel gradient magnitude normalised to 0..1, blended over the original; `threshold` drops weak edges |
| `LensDistortion` | `amount` (0, px) | Barrel/pincushion UV warp through the linear sampler; `amount` is the corner displacement, positive pulls samples inward |
| `DropShadow` | `offset` (0, 0, px), `softness` (0, px), `color` (black, opaque) | Offsets a copy of the silhouette behind the content; `color`'s alpha is the shadow strength and `softness` spreads the copy over a disc of that radius (0 keeps the hard shadow, bit-identical) |
| `Atmosphere` | `glow_amount` (0), `glow_radius` (0.75), `vignette_amount` (0), `vignette_radius` (0.75), `glow_color`, `vignette_color`, `center` ((0.5, 0.42)), `grain_amount` (0), `seed` (0) | Single-pass radial ambient spotlight, editorial vignette, and midtone-weighted film grain |
| `Shimmer` | `amount` (0), `position` (0.5), `width` (0.18), `angle_deg` (28), `color` (white) | Diagonal specular light sweep masked to non-transparent pixels |
| `Pixelate` | `size` (0, px), `organic` (0), `grid_opacity` (0), `grid_width` (0), `chroma_jitter` (0), `seed` (0) | Mosaic pixelation with optional morphing into Voronoi cellular grains, cell borders, and per-cell chroma jitter (`size <= 1` is passthrough) |

Chain order is declaration order; the chain is fixed at build time (effects
cannot appear or disappear over time). An effect declared outside a `Filter`
scope is a build diagnostic. Nested `Filter` scopes are allowed; each level adds
one offscreen pass. The GPU pass contract is specified in `docs/effects.md`.

Use an actor point to keep the clear area on moving content:

```animatix
config { canvas_size: (960, 540), duration: 2 }

#0s
  plate: Filter, at: (0, 0), bounds: (0, 0, 960, 540) {
    shade: Vignette, amount: 0.8, radius: 0.15, softness: 0.3, center: card_a.center
    card_a: Rect, anchor: scene.center, offset: (-220, 0), size: (200, 120), color: accent.primary
    card_b: Rect, anchor: scene.center, offset: (220, 0), size: (200, 120), color: accent.secondary
  }
#1s
  plate.shade.center = card_b.center [600ms, ease: ease_in_out]
```

A named point is sampled each frame. During a transition both endpoints can
move. A numeric pair such as `(0.72, 0.4)` remains relative to the filter texture,
with the axes running right and down. A transition can mix these two forms.

**Region of interest.** An optional `bounds: (x, y, w, h)` (scene pixels)
restricts the processed region — the sub-scene renders, seeds, dispatches, and
harvests only inside `bounds` expanded by the chain's worst-case effect support
(e.g. the blur radius), then composites back at the region origin. Without
`bounds`, the region is derived from the content subtree's world bounds, padded
by the same worst-case support and clamped to the scene; only a region that
covers the whole scene falls back to full-canvas textures.

### Backdrop filters

A `Filter` normally processes its content children. Declare `BackdropBlur` or
`BackdropColorGrade` as a direct effect child when you first declare the scope
to process **the rendered backdrop**. The entire effect chain samples the same
input and runs in declaration order. For example, adding a regular `ColorGrade`
after `BackdropBlur` grades the blurred backdrop. Content children composite
above the result and remain sharp.

```animatix
stripes: Group, …          // content behind the panel, moving

card: Filter, at: (640, 360), size: (560, 240), corner_radius: 24 {
    frost: BackdropBlur, radius: 0
    surface: Rect, size: (560, 240), corner_radius: 24,
        color: hex_color("ffffff1a"), stroke: hex_color("ffffff40"), stroke_width: 1.5
    heading: Text, text: "Backdrop blur", font_size: 40, at: (-180, -34)
}

#1.2s
card.frost.radius = 18 [900ms, ease: ease_in_out]
```

- A backdrop filter uses `at`, `size`, and `corner_radius` for its rounded
  clip. The `bounds` property applies to content filters. Add a `Rect` child
  for a tint or border. A scope with only effect children still paints the backdrop.
- The input is fixed when the scope is built. Animating `enabled` or starting
  a blur at zero keeps the same input and skips only the inactive stage.

To migrate the removed `Glass` primitive, declare a `Filter` and change an
existing `Blur` or `ColorGrade` stage to its backdrop spelling. Keep the
stage's label, properties, and chain position. If the chain uses other kernels,
`BackdropColorGrade` at its defaults selects backdrop input and contributes
no GPU passes.

### Video

A `Video` declaration schedules a video clip at its absolute, relative
or speech-anchored keyframe. It plays at 1× over the half-open source interval
`[in_point, out_point)`. An unconfigured scene includes the clip's end in
its inferred duration. An explicit scene duration limits both picture and
sound. The engine samples video presentation timestamps, including variable
frame rates. Native playback and export mix original audio with existing
`Audio` actors when `volume` is raised above its default of `0`. The Web
player displays the video picture in the same scene.

See [Video properties](primitives.md#video) and the [authoring guide](video.md).

### Audio

`Audio` is a non-visual actor that embeds an external audio file into the exported video.

```animatix
music: Audio, source: "background.mp3"
voice: Audio, source: "voiceover.wav", volume: 0.8 [5s, delay: 1s]
```

**Audio properties:**

| Property | Type | Default | Description |
|----------|------|---------|-------------|
| `source` | String | — | Path to the audio file (relative or absolute) |
| `volume` | F32 | 1.0 | Playback volume multiplier (0.0–1.0) |

**Timing modifiers:**
- First bare time literal (for example `[5s]`) trims playback to that duration. Without this, the full file plays.
- `delay: <time>` shifts the audio start time on the global timeline.
- Do not use `duration: 5s`; named `duration` modifiers are rejected.

During video export, all `Audio` actors from the current scene or scheduled composition scenes are mixed into one stereo track. Overlapping clips retain their timeline offsets, trims, and volume automation. Use `Captions, source: "voice"` to render captions from the `voice` actor on the same audio clock.

### Snapshot exposures

Declare a `Snapshot` in a keyframe to photograph its `source` at that time. Each `photo.capture()` schedules another exposure on the same actor. Exposures have zero duration. At any playhead position, the photo shows the latest exposure at or before that time, and is empty before its first exposure. Source tracks, layout within the subtree, and `always` expressions are evaluated at the shutter time. Captures inside a mounted or stretched plan use the resolved scene clock. Seeking directly to an exposure produces the same image as playing through it.

The source must be a previously declared actor in the same scene. The supported subtree consists of planar vector shapes (`Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`) and their `Group`, `Row`, `Col`, `Grid`, or `Stack` containers. Capturing another Snapshot, media, model-space content, or an effect subtree produces a build diagnostic. A photo and its source reference are local to their declaring scene.

The source's local origin becomes the photo's pivot. Its own rotation and scale are captured in parent coordinates. Supply an ancestor as `relative_to` to include transforms between that ancestor and the source. For example, `source: wheel.rotor.spokes, relative_to: wheel` retains the rotor's turn while leaving the wheel's placement to the live scene. Each photo has its own `at`, `scale`, `rotation`, and `opacity` tracks. When rendering with runtime inputs, the supplied input values also apply at shutter time.

### Common Confusions & Aliases

> **Not supported (common LLM hallucinations) & Aliases:**
> - `Circle` — built-in shorthand alias for `Ellipse` (`Circle(r)` sets `radius: r`; use `Ellipse` directly for unequal axes or `size`)
> - `Triangle` — use `Polygon` with 3 points
> - `Graph3D`, `Line3D`, `Polyhedron` — see the supported [orthographic model primitives](#orthographic-model-spaces)
> - `Chart`, `Diagram` — use `Graph`, `PlotCurve`, or `BarChart`

---

## 10. Reactive System

**`always`**: Evaluated from requested time + current sampled scene state.
```animatix
always {
  let x = slider_value
  ball.position = (x, x^2)
  label.text = format("y = {:.2}", x)
}
```

> `format`'s placeholders are `{}` (the next argument), `{:.N}` (the next
> argument at `N` decimal places), and `{:.Nf}` (the fixed-point spelling with
> `N` decimal places). Anything else between the braces — `{x}`, `{:d}`,
> `{:,}` — falls back to default formatting, and the build warns with the actor
> and the unsupported specifier instead of leaving the typo silent.

**`for`**: Compile-time structural expansion.
```animatix
for item in items {
  // generate repeated structure
}
```

**Conditionals** in expressions:
```animatix
color = if value > 0 { green } else if value < 0 { red } else { gray }
pulse.size = if (t % 1.0) < 0.5 { (120, 120) } else { (180, 180) }
```

`if` / `else` also work as build-time structural blocks around declarations:
the condition is evaluated during the build and only the taken branch is
instantiated, so `if banks == 2 { for i in {0, 1} { lane[i]: Rect, ... } }`
declares `lane__0` / `lane__1` exactly as the unconditional form would.
`match` blocks are structural in the same way.

Model: `for` for structure, keyframes for declarative timed animation, `evolve` for pre-baked stateful simulation, `always` for stateless runtime behavior.

### Stateful Simulation (`evolve`)

Use `evolve` for path-dependent physics, ODEs, and event-driven state machines that cannot be expressed as a closed-form function of `t`. Each `evolve` block runs a deterministic, constant-timestep integration pass at build time and bakes its exported `pub state` variables into uniformly sampled, seekable time series.

**Syntax:**

```animatix
evolve [dt: 1/240, from: 0s, to: 6s, sample_rate: 60] {
  pub state theta = 1.2
  state omega = 0.0

  omega += -9.81 * sin(theta) * dt
  theta += omega * dt
}
```

All header modifiers are **named** (positional modifiers are rejected):

| Modifier | Type | Default | Notes |
|---|---|---|---|
| `dt` | `Num` or `Duration` | `1/120` (seconds) | Constant integration step; must be finite and `> 0`. |
| `from` | `Num` or `Duration` | Enclosing timestamp (`0s` at top level) | Simulation start time (`>= 0`). |
| `to` | `Num` or `Duration` | Snapshotted scene duration (`config { duration }` or keyframes) | Simulation end time; mutually exclusive with `duration`. Emits a warning if omitted and resolved end `<= from`. |
| `duration` | `Num` or `Duration` | — | Simulation span from `from`; mutually exclusive with `to`. |
| `sample_rate` | `Num` (Hz) | `60` | Output sample rate for baked `pub state` series (clamped to `<= 1/dt`). |

**Pure-state rule:**
- `state` and `pub state` declarations must appear at the top of the `evolve` block before any update statements. Nested `evolve` blocks are not allowed.
- Inside `evolve`, only declared `state` variables and local `let` variables may be assigned (`=`, `+=`, `-=`, `*=`). Writing actor properties, mutating outer variables, or declaring scene/timeline constructs inside `evolve` is a build error.
- `pub state` bindings are exported into the enclosing scope as **read-only** baked time series and projected onto actors externally via `always` or reactive bindings (`:=`). Private `state` variables stay local to the block.

**Supported state types:** `Num`, `Vec2`, `Vec3`, and `Bool`. Baked `Num`, `Vec2`, and `Vec3` series linearly interpolate between output samples; `Bool` uses step-hold semantics. Outside `[from, to]`, reads clamp to the initial (`<= from`) or final (`>= to`) sample.

**Step semantics, `prev(...)`, and built-in step variables:**
- Statements execute top-to-bottom on each fixed `dt` step, so sequential updates (`omega += alpha * dt; theta += omega * dt`) naturally implement Symplectic Euler.
- `prev(state_var)` returns the value of a declared `state` variable at the start of the current step (before any mutations in that step), enabling symmetric or Jacobi-style updates.
- Three read-only numeric step variables are available inside `evolve`: `dt` (fixed timestep in seconds), `t` (scene time at step start), and `elapsed` (time elapsed since `from`).

**Higher-order integrators (`rk4` and `verlet`):**
- Scoped `rk4 { ... }` and `verlet (q1: v1, q2: v2, ...) { ... }` blocks can be placed inside an `evolve` body alongside regular imperative statements (such as post-step collision handling or state machines). Both are contextual keywords valid only inside `evolve`.
- **`rk4 { ... }` (Classical 4th-order Runge–Kutta):** Declare continuous derivatives with `d(state_var) = expr` (plus local `let` bindings and piecewise `if / else`). Targets must be numeric (`Num`, `Vec2`, or `Vec3`) declared `state` variables. Stage timestamps `t` and `elapsed` automatically advance across the four RK4 stages (`0`, `0.5 * dt`, `0.5 * dt`, `dt`), so non-autonomous forcing (`cos(t)`) and reads from upstream `evolve` series evaluate accurately at substeps.
- **`verlet (q1: v1, ...) { ... }` (Symplectic Velocity Verlet):** Declare explicit `(position: velocity)` pairs of matching numeric type and write accelerations with `d(v_i) = expr`. All pairs advance synchronously in a single kick–drift–kick step (`v_half = v + 0.5 * a(q, t) * dt`, `q_next = q + v_half * dt`, `v_next = v_half + 0.5 * a(q_next, t + dt) * dt`), preserving energy over long orbital/oscillatory horizons. Referencing a paired velocity inside `verlet` emits a warning (`evolve-verlet-velocity-dep`) recommending `rk4` for velocity-dependent forces.

**Coupling and component isolation:**
- `evolve` blocks bake in declaration order. A later block `B` can read a `pub state` exported by an earlier block `A` (`A -> B`), sampled at each step's `t` from full step-resolution transient buffers.
- Inside a `component`, `pub state` declarations are hygienically isolated per instance, so multiple component instances run independent simulations without colliding.

**Safety limits and diagnostics:**
- `dt` must remain a finite positive constant.
- **Divergence guard:** If any `state` becomes `NaN` or `Inf`, integration stops early at the last finite step with a build warning and retains only finite samples.
- **Step and memory budgets:** Default caps are `200,000` steps per block, `500,000` steps per scene on native (`100,000` on WASM and Draft builds), and `32 MiB` of baked series memory per scene on native (`8 MiB` on WASM). Exceeding a budget emits a warning and clamps or truncates the simulation cleanly.

**Example (RK4 pendulum projected via `always`, inheriting `config { duration }`):**

```animatix
config { duration: 6s }

evolve [dt: 1/240] {
  pub state theta = 1.4
  state omega = 0.0

  rk4 {
    d(theta) = omega
    d(omega) = -9.81 * sin(theta)
  }
}

let pivot = (640.0, 220.0)
let arm = 180.0
rod: Line(pivot, (640, 400)), stroke: theme.color.line, stroke_width: 3
bob: Ellipse, size: (28, 28), at: (640, 400), color: theme.color.accent

always {
  let pos = (pivot.x + arm * sin(theta), pivot.y + arm * cos(theta))
  rod.to = pos
  bob.at = pos
}
```

[Runnable stateful physics showcase](../examples/reference/stateful-physics.amx) (double pendulum + bouncing ball with restitution and impact flash).

### Typed work-level inputs (`config { inputs: { ... } }`)

Single-scene timelines and multi-scene compositions can declare a typed work-level
parameter schema in the top-level `config` block:

```animatix
config {
  inputs: {
    headline(type: str, default: "Q4 Report", description: "Card title"),
    bars(type: int, default: 3, min: 1, max: 8),
    accent_fill(type: color, default: #38bdf8),
    tone(type: enum, options: {"calm", "bold"}, default: "calm"),
    meta(type: object, default: Object { region: "APAC" })
  }
}
```

Supported input types are `num`, `int`, `bool`, `str`, `color`, `enum` (with
`options: {...}`), `vec2`, `vec3`, `list`, and `object`. Declared inputs seed the
build environment across every scene in a composition (without requiring a
duplicate `let` binding) and enforce one shared validation contract (`min`/`max`
bounds, integer exactness, enum membership, hex/named color parsing, and
required-without-default checks) across CLI (`--set`, `--vars-file`, `--inputs`,
`animatix render --data`), Studio (`DocumentSession` preview-only overrides and the
Inspector Work Inputs view), and Web (`LoadResultDto.input_schema`, `data-vars`,
and `player.setVars({...})`).

### Runtime numeric inputs

A single scene can expose explicitly named numeric frame-time inputs (either as
bare names/strings or with optional `default`, `min`, `max`, and `description` bounds):

```animatix
config { runtime_inputs: { gain(default: 1.0, min: 0.0, max: 3.0) } }
let gain = 1

wave: PlotCurve, func: (x) => gain * sin(x), opacity: 1
always { gain = 1 + 0.25 * sin(t) }
```

In a ready `<amx-player>`, `player.setInputs({ gain: 0.4 })` replaces the
complete live input snapshot and redraws at the existing playhead without a
document rebuild. `player.clearInputs()` removes all overrides and resumes
the automatic driver at that same time. Both methods are synchronous; errors
leave the last accepted snapshot intact. They preserve playing/paused state.
`setVars()` remains a separate asynchronous build-time override and rebuild.

For global variable reads, an external input wins over an `always` driver,
which wins over keyframe variable tracks and build defaults. Function/sample
parameters and lexical local bindings still shadow a global input of the same
name. Curves, markers, and readouts use the same resolved frame values.
A plain `let` variable track stays piecewise constant; exposure as an input
does not make it interpolate. A timed assignment does: `phase = pi [1s, out]`
and `phase += pi [6s, in_out]` tween from the value at the statement start to
the new value, advance the `#>` cursor to the tween end, and feed the
interpolated value to frame-time reads (including `always` blocks).

Input names must be declared, numeric, and suitable for frame-time use; values
must be finite. Inputs cannot change build-time structure such as loop counts,
structural conditions, or initial actor properties. Seed those properties
with fixed values and update them in `always`, or read the input in a plot
function. Runtime input editing currently supports single scenes only;
multi-scene calls report an error. A successfully installed replacement
document clears inputs; a failed replacement retains the prior document and
inputs. See [`shared_progress_math.amx`](../crates/animatix/tests/fixtures/amx/data/shared_progress_math.amx).

The [probability bar fixture](../crates/animatix/tests/fixtures/amx/lib/probability.amx) uses a common zero and width across categories. Pass `ProbabilityBar` a `value` and a `progress` fraction in [0, 1]. Its line endpoint and percentage label read the same fraction on every frame, including when seeking backward.

**BarChart** draws rectangular bars from a list of `(key, value)` pairs.
Use a literal such as `{("A", 12), ("B", 30)}`, a variable, or an expression
such as `zip(categories, values)`. The same forms work in a timed assignment.
Keys can be strings or numbers. The chart can stand alone in pixel coordinates
or use a parent `Graph`'s math coordinates.

`chart.data = zip(categories, next_values) [800ms]` matches heights by key
and interpolates them. The new order takes effect when the transition starts,
and captions follow their categories into the new slots. Added categories
grow from zero. Removed categories move after the new set, shrink to zero,
and disappear with their captions. A chart carried with `persist` keeps the
dataset visible at the scene boundary.

With `max_value: auto`, a chart hosted by a linear `Graph` uses the
full span of the graph's `y_domain`. Bars start at zero if it is in
the domain, or at the bottom of the plot otherwise. For example, in
`y_domain: (-6, 6)`, a value of `-4` extends one third of the plot
height below zero. A standalone chart instead scales to its largest
positive value in each frame. An explicit positive `max_value` overrides
auto scaling: a value equal to it extends one full plot height above
the baseline.

### Built-in Variables

The following variables are automatically available in `always` blocks and expression evaluation contexts:

| Variable | Type | Description |
|----------|------|-------------|
| `t` | `Num` | Scene-local time in **seconds**, starting at `0.0` when the scene begins. In multi-scene compositions, `t` resets to `0` at each scene boundary; it does **not** accumulate across scenes. |
| `w` / `scene_width` | `Num` | Logical canvas width in scene units (`w` is the short alias; both can be shadowed locally by `let w = ...`). |
| `h` / `scene_height` | `Num` | Logical canvas height in scene units (`h` is the short alias; both can be shadowed locally by `let h = ...`). |
| `center` / `scene.center` | `Vec2` | Scene midpoint `(w / 2, h / 2)` (`center` is also usable directly for `at:` / `anchor:` or expressions, and may be shadowed by `let center = ...`). |

**Scene anchor points** (available as `Vec2`):
```animatix
scene.top_left     scene.top       scene.top_right
scene.left         scene.center    scene.right
scene.bottom_left  scene.bottom    scene.bottom_right
```

**Actor points** are read-only members. The nine names in the scene grid select
points on the actor's transformed layout bounds. `label.origin` reads the
transformed local origin. `label.centroid` reads the area centroid of a
rectangle, ellipse, or simple polygon with explicit points. Other and degenerate
shapes use the bounds center. A point can refer to a nested actor, indexed actor, or
`Actor` parameter. A point read in `always` is a scene-space `Vec2`. An endpoint
on a line, arrow, connector, or vignette follows the point across frames and
resolves against the same geometry with the target's camera transform applied.

```animatix
always {
  cursor.at = n0.top + (0, -20)
  link.from = n0.right
  link.to = n1.left
}
```

**Actor property lookups:** Any actor label and property is accessible: `ball.position`, `title.color`, etc.

> **Note:** `always` is stateless — variables do not persist between frames. Use analytical expressions of `t` (e.g., `position = p0 + v0*t + 0.5*a*t²`) or keyframe tracks for closed-form motion, or use a pure-state [`evolve`](#stateful-simulation-evolve) block for path-dependent physics and ODEs.

### Built-in Functions for Motion

The functions that matter for lively motion, beyond the arithmetic and
trigonometry you would expect:

| Function | Signature | What it is for |
|----------|-----------|----------------|
| `noise` | `noise(x) -> Num` | 1-D value noise in `0..1` at a fixed seed — the organic wobble that a sine wave does not give you |
| `noise2` | `noise2(x, y) -> Num` | 2-D value noise, for drift and texture that varies across a surface |
| `seeded_noise` / `seeded_noise2` | `(seed, x[, y]) -> Num` | The same, with the seed as an argument, so each actor in a group gets its own independent wobble |
| `fbm` | `fbm(x, octaves) -> Num` | Fractal Brownian motion: several octaves of noise summed, for cloud/aurora/terrain-style motion |
| `seeded_fbm` | `(seed, x, octaves) -> Num` | `fbm` with an explicit seed |
| `lerp_color_oklab` | `(from, to, t) -> Color` | The same ramp interpolated perceptually: no dark band between two saturated hues, and the midpoint of red→green keeps its brightness instead of dropping |
| `with_alpha` | `(color, alpha) -> Color` | Keeps the RGB channels and replaces alpha (clamped to `0..1`): `with_alpha(accent.primary, 0)` makes a transparent copy without rebuilding the tuple |
| `format` | `(template, …) -> Str` | Legacy explicit `{}` formatting helper. Double-quoted string literals also interpolate expressions inline directly (`"View elevation {pitch}°"`, `"{radius^2:.2}"`, `"{{"` / `"}}"` to escape literal braces) in both build-time and `always` expressions |

Noise is deterministic and pure: the same arguments always give the same value,
on every platform and every frame, which is what keeps `always`-driven motion
reproducible. Never reach for an unseeded random.

```animatix
// A group of dots that each drift on their own, without any keyframes.
always {
  dot[i].at = dot[i].at + (fbm(i * 3.7 + t * 0.4, 4) * 6, seeded_noise(i, t) * 4)
}
```

### Recipes

**Count-up ticker.** `format` plus an `always` override is the whole trick — the
glyphs recompile per frame, so the number counts.

```animatix
kpi: Text, text: "0", at: (480, 270), font_size: 96

always {
  let p = clamp((t - 0.4) / 1.6, 0, 1)
  kpi.text = format("{:.0}%", p * p * (3.0 - 2.0 * p) * 100)
}
```

> Note on layout reflow: inside a layout container (`Row`, `Col`, `Grid`,
> `Stack`), live `Counter` values and `always`-overridden `Text` automatically
> remeasure and reflow per frame. For standalone uncontained `Text`, anchor it
> at the desired edge (`anchor`) or place it in a fixed-width container if
> you want neighboring labels to stay stationary as the digit count changes.

**Stroke icons.** `Path` accepts `icon: icons::<snake_name>` (with LSP completion
and compile-time validation; string literals `icon: "<name>"` remain supported)
as sugar for an authored `commands:` list, so a line icon can be traced on with
`draw_in` exactly like a hand-written path:

```animatix
tick: Path, icon: icons::check, stroke: accent.success, stroke_width: 2,
  fill_opacity: 0.0, at: (200, 180), scale: 6
#0.4s
draw_in(target: tick, duration: 600ms, ease: expo_out)
```

The set is 25 icons copied verbatim from [Lucide](https://github.com/lucide-icons/lucide)
(ISC; attribution ships with the `stroke_icons` module). Names:
`arrow-down`, `arrow-down-left`, `arrow-down-right`, `arrow-left`,
`arrow-left-to-line`, `arrow-right`, `arrow-right-to-line`, `arrow-up`,
`arrow-up-left`, `arrow-up-right`, `check`, `chevron-down`, `chevron-left`,
`chevron-right`, `chevron-up`, `code`, `menu`, `minus`, `move-horizontal`,
`move-vertical`, `plus`, `slash`, `trending-down`, `trending-up`, `x`.

Two things to know:
- The grid is **24 × 24 with the origin at the top-left**, so the mark extends
  down and to the right of `at` rather than being centered on it. Size it with
  `scale:`.
- Only path-data icons are bundled. Shapes that upstream draws with
  `<circle>`/`<rect>` and forms that need SVG arcs (`heart`, `star`) are not in
  the set — the shared path-data parser flattens arcs to chords, so bundling
  them would ship visibly wrong curves.
- An unknown name warns with the closest matches rather than drawing nothing.

#### Particle emitters

Use one `Emitter` per independently scheduled effect. Its particles render together in the emitter's paint order. A frame with more than 100,000 candidate particles in one emitter's lifetime window reports a render diagnostic before allocating geometry. An emitter and its live particles end at the declaring scene’s boundary. A finite pulse train contributes its final birth and maximum lifetime to the inferred scene duration. For a working moving-origin example, see [The moving valve](../crates/animatix/tests/fixtures/particles/moving-valve.amx).

```animatix
#0s
  nozzle: Rect, at: (140, 320), size: (32, 16)
  air: Emitter, origin: nozzle.top, particle_style: bubble, rate: 0,
    lifetime: 2s, particle_size: 5, speed: 80, seed: 42, opacity: 1
#1s
  burst(target: air, count: 12, track: "opening")
  air.rate = 8
#3s
  air.rate = 0
  emit_pulse(target: air, count: 4, groups: 5, period: 0.6, jitter: 0.08)
```

- `rate` is particles per second. A positive constant rate starts with a birth at its start boundary. Keyed steps and linear ramps integrate into one continuous count. Setting rate to zero stops the stream. Scheduled bursts, pulse trains and particles still in flight keep their own timing.
- `burst` emits one batch. `emit_pulse` emits `groups` batches of `count` with `period` seconds between nominal starts. Its optional `jitter` shifts a whole batch by at most the specified seconds (up to half a period). Emitter-level `jitter` applies to the rate stream; keys that leave the rate curve unchanged do not change its seeded birth times. An explicit `track` gives the call a repeatable random sequence even when moved on the timeline. Use distinct tracks for simultaneous calls.
- `origin` accepts a previously declared actor point, such as `nozzle.top`, or a position. With no origin, the emitter's own position supplies the birth point. Positions include the parent's transform at birth. Remaining flight takes place in scene space. The scene camera projects the current frame.
- `particle_style` accepts `bubble` (rising, gently swaying rings), `dust` (drifting dots), or `spark` (falling ballistic dots). `heading` is degrees clockwise from the right, default −90. `spread` is the full angular range, default 24°. `speed` is nominal scene units per second, `lifetime` is maximum seconds, and `particle_size` is nominal radius in scene units. Color and actor opacity use ordinary visual properties.
- `seed` is an optional unsigned 32-bit integer. The authored emitter label supplies a stable default. Separate random channels drive batch timing, lifetime, angle, speed, radius and wobble. Direct seeks and reverse scrubs reproduce the same frame for the same inputs. In the source editor, place the caret on a standalone Emitter declaration and choose **Reroll particle seed** in the source-view menu to write an undoable seed in the source.
- `spread_box: (width, height)` deterministically offsets each particle's birth position uniformly within a centered `(width, height)` box around the origin (default `(0, 0)`). Values must be non-negative and finite.
- `prewarm: true` shifts the continuous emission window backward by `lifetime` (default `false`) using the emitter's initial rate so particles are already in flight at `t = 0s` (or the emitter's start time), while remaining deterministic, seekable, and bounded by the 100,000-candidate limit.
- `field: <VectorField>` couples particle advection to an existing `VectorField` actor (`field_mode`: `velocity` (default) or `force`; `field_strength`: signed multiplier, default `1`, negative reverses flow). Particles transform into the field's math coordinate space and integrate deterministically per particle age (RK2 midpoint in `velocity` mode; Velocity Verlet / exponential-drag midpoint in `force` mode), preserving exact seek/scrub determinism and inheriting `VectorField` animated `func` morphs and `params` bindings. `field`, `field_mode`, and `field_strength` are declaration-time properties. [Vector-field particle advection example](../examples/reference/vector-field-particles.amx)

##### Custom particle shapes

A local or imported component can supply the geometry of one particle. Draw at natural size around local `(0, 0)`, the pivot for placement, scale and rotation. A component reference uses its parameter defaults. Qualified imports such as `art::Leaf` work too. The component can also be placed on stage as an ordinary actor.

```animatix
import "leaf.amx"
#0s
  leaves: Emitter, particle_shape: Leaf, motion: drift, heading: 90,
    rate: 4, lifetime: 3s, speed: 68, seed: 42,
    particle_scale: (0.5, 1.1), particle_angle: (-35, 45), particle_spin: (-90, 120)
```

- Static compositions of `Group`, `Path`, `Polygon`, `Rect`, `Ellipse`, `Line` and `Arrow` retain their paints, strokes and drawing order. An emitter builds the vector art once and reuses it for each birth. A component that runs actions or contains other actor types produces a diagnostic.
- Each range is an inclusive minimum and maximum. `particle_scale` multiplies the authored size (default 1 for custom shapes). `particle_angle` is the initial clockwise rotation in degrees. `particle_spin` is degrees per second. Both default to zero. Equal endpoints give a fixed value. Each attribute uses a separate seeded channel.
- `motion` accepts `linear` for straight flight, `drift` for horizontal sway and `ballistic` for downward acceleration. A custom shape defaults to linear flight. `heading` sets travel direction independently of the artwork's orientation. The component supplies custom particle colors and nominal size. `particle_style` and `particle_size` select and size the original presets.
- Optional stateless kinematics properties compose orthogonally with `motion`: `acceleration: (ax, ay)` supplies constant world-space acceleration in px/s² (gravity, buoyancy, or wind, overriding `motion`'s default acceleration when set), `drag` applies closed-form linear velocity damping (`0..=100`), and `align_to_velocity: true` adds the instantaneous flight heading `atan2(vy, vx)` to each particle's rotation. Nested `origin` paths (such as `rig.nozzle`) resolve alongside top-level actors.
- For stateless continuous motion in `always`, `damped_spring(t, damping, frequency)` evaluates the closed-form unit step response aligned with `spring(damping, frequency)`, `damped_osc(t, damping, frequency)` evaluates `exp(-damping * t) * cos(frequency * t)`, and `path_subdivide(commands, segments)` subdivides each path segment into `1..=256` equal-parameter pieces before `path_map` deformation. [Stateless physics example](../examples/reference/stateless-physics.amx)
- [The falling-leaves scene](../crates/animatix/tests/fixtures/particles/autumn.amx) uses [one authored leaf](../crates/animatix/tests/fixtures/particles/leaf.amx) for both the enlarged specimen and the falling particles.

##### Animating the particle component

Pass a one-argument closure to `particle_animation`. Its argument is the component instance supplied by `particle_shape`. The closure runs once when the emitter is built and returns a Timeline with a positive, finite duration. It can capture scene values and call a public component method with ordinary named arguments. In the example below, place the caller beside the [demo source](../examples/learn/particle-lifecycle.amx). The demo defines `Leaf.autumn(end_color)` with `pub fn`. It turns the blade, changes its face color and lightens its shadow over one authored second. You choose the method name and parameters for your component.

```animatix
import "particle-lifecycle.amx" as art
let russet = hex_color("a33832")
#0s
  leaves: Emitter, particle_shape: art::Leaf, rate: 4, lifetime: 3s,
    particle_animation: (leaf) => leaf.autumn(end_color: russet),
    particle_exit: none
```

Each particle samples the returned Timeline at `clip_duration × age / actual_lifetime`. The seed determines its actual lifetime. The component's local position (`at`, `position`, `shift`), rotation, scale, color and opacity can change. Ordinary keyframes, sequencing and retiming work inside the appearance plan. The local actions `fade_in`, `fade_out`, `move`, `shift`, `rotate` and `scale` can target the component or its children. External writes, actor creation and scene actions such as `persist` produce build diagnostics. The emitter applies flight, spin and size variation to the resulting artwork. The default `particle_exit: shrink` scales it down over the final 22% of its life. Use `none` when the component supplies its own exit.

A stretched plan scales the flight clock of an emitter it declares, including the rate of birth. A plan that schedules a burst on an existing emitter moves the burst in time; that emitter retains its own flight clock. The [side-by-side leaf example](../examples/learn/particle-lifecycle.amx) plays the same public method on an actor and on emitted leaves. [Watch the rendered comparison](assets/particle-lifecycle.mp4).

**Procedural particles drawn with shapes.** A particle's position, size, tint and life
are analytic functions of `(its seed, the elapsed time)`, so a burst needs no
emitter, no integrator, and no per-frame accumulation — and it stays frame-exact
under scrubbing and across platforms. The seeds come from the noise builtins,
which are pure:

```animatix
for i in {0, 1, 2, 3, 4, 5, 6, 7} {
  spark[i]: Ellipse, size: (7, 7), at: (640, 380), color: hex_color("ffd60a"), opacity: 1.0
}

always {
  let age = clamp(t - 0.6, 0.0, 2.4)
  for i in {0, 1, 2, 3, 4, 5, 6, 7} {
    let dir = seeded_noise(i * 1.37, 0.5) * 6.28318
    let reach = (180.0 + seeded_noise(i * 2.11, 9.0) * 340.0) * age
    spark[i].at = (640.0 + cos(dir) * reach,
                   380.0 + sin(dir) * reach + 260.0 * age * age)
    spark[i].opacity = clamp(1.0 - age / 2.4, 0.0, 1.0)
    spark[i].color = lerp_color_oklab(hex_color("ffe9c7"), hex_color("ff2d55"), age / 2.4)
  }
}
```

Gravity is `260 * age²` — the closed form of constant acceleration, not a
stepped velocity — so it is exact at any frame time. Give the burst a light source
(a `radial` ramp to a transparent stop with `blend: screen`) and it reads as
emitted rather than as moving dots. For looping ambient motes, sample noise
along a circle in noise space so a full turn returns to the original sample.

> Generated actors are addressed as `spark__0`, `spark__1`, … internally. A
> keyframe assignment can broadcast over them with `spark[*].opacity = 1 [0.4s]`
> or `spark[0..=3].opacity = 0.5 [0.3s]`, but a timeline call still needs
> concrete elements (or an actor list). Give them `opacity: 1.0` at declaration
> and drive their life from the `always` block when the motion is frame-time.

**Seamless loop.** A scene that replays must end where it started. Build the
motion out of `sin`/`cos` of `(t % period) / period * τ` (and integer multiples
of it) and it wraps by construction; declare `config { seamless_loop: true }` and
the build checks the keyframed half of that claim for you (see
`loop-not-seamless`).

**Light vocabulary in one line.** The combination that turns a flat dark scene
into a lit one: a `radial` gradient fading to a transparent stop, `blend:
screen` on the glowing actor, and a `dash_pattern` with an animated
`dash_offset` for a live edge.

```animatix
glow: Ellipse, size: (420, 420), at: (640, 360),
  fill_gradient: radial((0.5, 0.5), 0.5, {(0%, hex_color("5e5ce6")), (100%, hex_color("5e5ce600"))}),
  blend: screen
wire: Path, commands: {move_to(200, 500), line_to(1080, 500)},
  stroke: accent.primary, stroke_width: 2, fill_opacity: 0.0,
  dash_pattern: {8, 6}
#0s
wire.dash_offset = 0
#2s
wire.dash_offset = 140 [2s]
```

### Property References & State Queries

The `&` operator packages a property **slot** (not its value) into a
reference: `&actor.prop`, where the path is exactly `label.property`. The
reference is not a value — arithmetic, string interpolation, or conditions
that consume it directly are errors. Query functions accept it:

- `is_animating(&actor.prop)` — `true` while the property is strictly inside
  an interpolation segment: there is both a previous keyframe at
  `time <= current` and a next keyframe at `time > current`. It is `false` at
  exact keyframe times, before the first keyframe, and after the last one.

```animatix
always {
  // Only override opacity when no keyframe segment contains the current time
  if !is_animating(&circle.opacity) {
    circle.opacity = 0.5
  }
}
```

> **Why is the query based on interpolation segments?** The check reads the
> raw keyframe map: `prev(time <= t)` and `next(time > t)`, without inspecting
> easing. That means the query can return `true` even when both endpoint
> values are equal or the easing is `Linear`; it is a "between two keyframes"
> test, not a "visibly changing right now" test. Note also that a property's
> declaration position counts as a keyframe, so the span from an actor's
> declared position to its first assignment reads as `true`.

Query functions compose — combine multiple properties or write your own over
the same shape:

```animatix
always {
  if !is_animating(&ring.at) && !is_animating(&ring.scale) {
    // fully at rest: idle styling
  }
}
```

---

### Programmatic Actor Generation

**Status:** Implemented in parser and build.

Actors can be generated programmatically using `for` loops with an index variable
and array-indexed labels.

```animatix
for mag, i in magnitudes {
  bars[i]: Rect, size: (12, mag * 180), color: accent.primary
}
```

The `for item, i in list` form binds both the element value and a zero-based
index. Inside the body, `name[expr]: Type` declares an array actor element:
`bars[i]` produces labels `bars__0`, `bars__1`, etc.

`for i in range(0, 4)` visits `0`, `1`, `2` and `3` at build time or in an
`always` block. To bind motion for a set of generated actors, iterate the
same list when declaring them and when writing their `always` assignments.

A bound numeric pair such as `(0, 4)` also expands to an integer interval in
build-time loops. An `always` loop over that pair visits its two elements.

Generated actors are first-class timeline actors — they support re-declaration
morphing, property assignment, and all built-in timeline callables.

```animatix
#0s
for mag, i in zeros {
  bars[i]: Rect, size: (12, 0)
}

#2s
for mag, i in values {
  bars[i]: Rect, size: (12, mag * 180) [800ms]
}

#3s
bars[2].color = accent.danger
fade_in(target: bars[0], duration: 300ms)
```

Array-indexed declarations work inside containers (`Row`, `Col`, `Grid`,
`Graph`, etc.) and at the top level inside keyframes.

Each generated container owns its labeled children. For example, `cells[i]:
Stack { digit: Text, text: value }` gives each cell its own `digit`, and
`cells[0].digit.text = "new"` updates the first cell. An array declared in a
nested loop is also local to its generated container, so `cells[0].marks[2]`
and `cells[1].marks[2]` can coexist. Separate child containers inside a cell
can reuse a label and refer to their own child by that name. An explicitly
indexed child declared directly in the container, such as `digit[i]`, keeps
its existing array label and can still be addressed as `digit[0]`.

Component instances keep the same indexed identity as primitive declarations;
their child actors and component-internal references belong to that instance.
A callable target may index one segment of a dotted path, for example
`fade_in(target: cards[i].title_text, duration: 300ms)` or
`fade_in(target: panel.bars[i], duration: 300ms)`.

**Limitations:**
- Generated actor labels use `__` as an internal separator (reserved prefix).
- Array index expressions must evaluate to non-negative integers.
- Nested loops restore shadowed outer loop variables on exit. Reactive bodies
  declared inside a build-time loop capture its scalar/list locals and index;
  ordinary scene variables continue to be sampled each frame.
- `always` blocks reject actor declarations (array-indexed or otherwise).
- Very large generated arrays should prefer specialized primitives like
  `BarChart` for performance.

**Runtime-indexed assignment targets:** Inside `always`, an assignment target
may use a runtime index expression:

```animatix
always {
  bars[i].color = accent.danger
  bars[i].opacity = 1.0
}
```

The target resolves to `bars__{i}` at frame time and requires the matching
for-loop-generated actor set. Non-integer or out-of-range indices warn and are
skipped. Timeline callables remain build-time only.

**Broadcast assignment targets:** A keyframe assignment may address every
declared element of an array with `[*]`, or an inclusive index range with
`[start..=end]`:

```animatix
#0.4s
  bars[*].opacity = 1 [400ms]
  bars[0..=2].scale = 0.95 [300ms]
```

Broadcast targets expand at build time over the elements declared before the
assignment, in ascending index order. Each expanded assignment keeps the
operator, value, timing modifiers and easing, so `+=` and `yoyo` broadcast too.
Slice bounds must be non-negative integers evaluated at build time, the start
must not exceed the end, and every index in the range must be declared; `[*]`
requires at least one declared element. Write slices as `arr[start..=end]`
(inclusive): `arr[start:end]` and `arr[start..end]` are rejected with a fix-it
diagnostic. Broadcast targets are keyframe-only — `always` blocks address one
dynamic index.

### Localized messages

A `FluentResources` declaration loads a Fluent (`.ftl`) catalog. Declare it at the
top level, before the scene declarations in a composition. Each declaration
has its own name and message keys. Message values are read-only strings.

```animatix
copy: FluentResources, source: "wheel.ftl", default_locale: "en"
units: FluentResources, source: "units.ftl"

#0s
  title: Text, text: copy.followDot
  label: Text, text: copy["previous-frame"]
  speed: Text, text: units.wheelSpeed(rpm: 66)
```

```ftl
wheelSpeed = Wheel speed · { $rpm } rpm
```

Use dot access for identifier keys and bracket access for keys with hyphens.
A Fluent attribute uses the full key, for example `copy["frame-label.hint"]`.
Call a message with named string or numeric arguments to fill Fluent variables.
A bracket lookup such as `units["wheel-speed"]` accepts the same named
arguments as the dot lookup in the example. Keep each translated sentence together in its
catalog so the translator can reorder the arguments.

Place the catalogs in a `locales` directory beside the declaring AMX file, with
one subdirectory per language. With `source: "wheel.ftl"`, a build for
`zh-Hans` reads `locales/zh-Hans/wheel.ftl` and falls back to
`locales/en/wheel.ftl`. A source such as `"optics/wheel.ftl"` keeps that
subdirectory inside each language directory. The default locale is `en`
unless the declaration specifies `default_locale`. Supply a catalog at both
the selected and the default paths. The build reports missing files, invalid
Fluent, unknown keys, and unresolved variables. When the selected catalog is
missing an entry from the default catalog, the build warns and uses the default
entry.

CLI commands such as `check` and `image` accept `--locale zh-Hans`. The
same locale applies to every scene, including scenes played from imported files.
Commands that accept build variables can also use `--set 'locale="zh-Hans"'`.
On the web player use `data-vars='{"locale":"zh-Hans"}'` or
`player.setVars({ locale: "zh-Hans" })`. Serve the catalogs alongside the AMX files
so the player can fetch them and prepare the translated glyphs. Locale selection
is a build input and switching languages rebuilds the document.

---

## 11. Imports, Modules & Namespaces

**Non-aliased imports:** `import "path"` flattens the imported file's statements into the current scene. This is the backward-compatible behavior.

**Aliased imports:** `import "path" as name` loads the file but does NOT flatten its statements. Instead, it collects `pub let` exports and makes them available as `name::export_name`.

```animatix
import "./theme.amx" as theme

panel: Rect, size: (200, 100), color: theme::accent
```

**Exporting values:** Use `pub let` to export named values from a module:

```animatix
pub let accent = (0.38, 0.78, 1.0, 1.0)
pub let background = (0.04, 0.06, 0.09, 1.0)
```

Non-`pub` `let` declarations remain local to the file.

**Re-exports:** A module can re-export values from its own imports:

```animatix
// colors.amx
pub let primary = (0.38, 0.78, 1.0, 1.0)

// theme.amx
import "./colors.amx" as c
pub let accent = c::primary

// scene.amx
import "./theme.amx" as theme
panel: Rect, color: theme::accent
```

Re-export chains are resolved transitively. Nested aliased imports are available through arbitrary-depth paths such as `lib::inner::export_name`. Values are evaluated at build time in the importing scene's environment.

**The theme dual-import idiom.** A theme module typically carries BOTH a
colorscheme declaration (`pub let gallery = Colorscheme { ... }`) and token
exports (`pub let text_sm = ...`). The two halves travel differently:

- the **unaliased** import (`import "../lib/theme.amx"`) flattens the
  module's statements into the importing file — this is what registers the
  colorscheme;
- the **aliased** import (`import "../lib/theme.amx" as theme`) exposes the
  tokens as `theme::text_sm` without flattening.

Gallery demos therefore open with both lines. If a file already binds the
alias `theme` to another module, add only the unaliased form (two aliases
with the same name collide).

### Built-in `std/*` Standard Library Modules

Four virtual modules ship compiled into the engine and resolve without filesystem I/O:

| Module | Exports | Role |
|---|---|---|
| `import "std/layout"` | `Frame`, `Split`, `Focus`, `GridStage`, `AdaptiveFlow`, `Overlay` (+ responsive & portrait safe-zone helpers) | Page framing, split panes, spotlight focus, responsive grids/flows, and overlays |
| `import "std/diagram"` | `Node`, `Edge`, `Badge`, `CalloutCard`, `PlanarArrow3D` | Graph nodes, connecting edges, status badges, callout labels, and 3D planar arrows |
| `import "std/media"` | `CodeFrame`, `FormulaCard`, `SubtitleBar`, `BrowserFrame`, `TerminalFrame`, `WindowFrame`, `SpotlightBox` | Portrait-safe framed code, browser/terminal/window chrome, formula cards, and subtitle bars |
| `import "std/fx"` | `Atmosphere`, `Backdrop`, `GlassPanel`, `FlowStream` | Ambient washes, theme-aware grid/paper backdrops, frosted glass panels, and animated 3D flow conduits |

```animatix
config { theme: "studio", appearance: dark, canvas: (1280, 720) }
import "std/layout"
import "std/diagram"

#0s
stage: Frame, title: "Pipeline" {
  a: Node, label: "Parse"
}
```

Use `animatix eject std/<module>` (for example `animatix eject std/layout`) to copy a virtual module's `.amx` source into your project directory when you want to customize it locally.

**Current limitations:**
- `Text`/`Math`/`Code` content can be overridden inside `always`; glyph paths are recompiled per frame and explicit empty strings clear the previous content. The actor's `geometry.size`/layout size is not remeasured from the frame-time override, so callout/line anchors and managed-layout slots still use the authored size box.

---

## 12. Components

**Definition:**
```animatix
pub component MetricCard(title: Str = "Metric", value: Str = "0") {
    frame: Rect, size: (240, 120), color: blue
    title_text: Text, text: title, at: (0, -20)
    value_text: Text, text: value, at: (0, 24)
    badge: Ellipse, size: (24, 24), color: yellow
}
```

**Component bodies** are pure actor templates — not scene containers. Only the following are valid inside `component { ... }`:
- Actor declarations (`label: Type, props`)
- Custom timeline functions (`fn` blocks)
- Assignments (`actor.prop = value`)
- `let` declarations
- Control flow: `if`, `for`, `sequence`, `stagger`
- Reactive blocks: `always`
- Comments
- Nested `component` definitions

The following are **not allowed** in component bodies: `config { }`, keyframes (`#0s`/`#+1s`), `import`, `use`,
`play`, scene declarations (`# SceneName`), and `viewport` declarations.

**Import and instantiation:** `Button` is a component, not a built-in
primitive; it must be defined in the file or imported before instantiation.
```animatix
import "button.actor.amx"
btn: Button, text: "Submit"
```

**Shipped behavior:**
- `pub` required for cross-file visibility
- Instance positional arguments bind to component parameters in declaration order, followed by named parameter/forwarded props (`Comp("hello", width: 240)` or `Comp, label: "hello", width: 240`)
- Every instance has its own placement and transform (`at`/`anchor`/`offset` in 2D; `at`/`rotate` in model space). These compose with each part’s local transform.
- Instance `opacity` is a group opacity: it multiplies into the component subtree, including the root's own authored opacity (`0.5` on both renders at `0.25`)
- A component-body `let` can derive geometry from its instance parameters. Later actor declarations can use the value, including when the instance is a container child. A caller can use the same variable name independently.
- Named parts keep their names in the instance scope, even when the component has only one part. For example, `press.at` places the assembly, while `press.piston.stem.at` moves its rod locally. `self` names the instance; `self.stem` names the part. Adding another part does not change these paths.
- External dotted assignment: `left.badge.color = red`
- RHS dotted lookup: `echo.at = right.badge.at`
- Public property aliases & defaults: `pub self.legend.text` and `pub self.digits.value as reading` at the top level of a component body expose part properties as assignable instance properties (`meter.text = "Power"`, `meter.reading = 70 [1s, linear]`) without hiding direct part access (`meter.digits.value`). Declare at most one `pub default self.<child>.<prop> [as <alias>]` per component to enable concise direct instance assignment (`caption = "Next"`, `tile[0] = "9"`). Alias names cannot duplicate another export, shadow a component parameter, or collide with built-in `Group` properties.

**Non-existent nested targets** report `UnknownTargetPath` diagnostics and are ignored (no orphaned tracks).

### Callable functions and component methods

Built-ins, user functions, and component methods use one
signature and call syntax. Calls require parentheses; positional arguments
come first, followed by named arguments. Animation targets are explicit
parameters (`target` or `targets`), and timing is passed by name. A callable
that produces animation returns a `Timeline` plan instead of mutating the
current scene implicitly.

```animatix
pub fn ticker(target: Actor, lane_y: Num) {
    return #{
        #0ms
        target.at = (140, lane_y)
        always { target.at = (140 + 960 * t, lane_y) }
        #+500ms
        target.at = (620, lane_y)
    }
}

#1s
stretch(animation: ticker(needle, lane_y: 300), factor: 2)
fit_duration(animation: ticker(target: satellite, lane_y: 480), duration: 900ms)
```

Return annotations may be omitted when a compatible static result type can be
inferred; `-> Timeline` is checked when supplied. Exported `pub fn` parameters
should be typed (via annotations or defaults), while unannotated non-`pub`
module helpers are monomorphized at each concrete call site (up to 8 instances
per helper). Defaults use `=` and are evaluated in the function's definition
environment. `pub fn` exports a top-level
function from its module. Unqualified standard-library callables are in the
prelude; `std::fade_in(...)` is the explicit qualified form, and imported
exports use `alias::function(...)`.

Component methods have the same function shape. `self` refers to the receiving
component instance, and method visibility follows `pub fn`:

```animatix
pub component Button(text: Str = "OK") {
    pub fn pulse(amount: Num = 1.2) {
        return #{
            self.scale = amount [100ms]
            self.scale = 1.0 [100ms, delay: 100ms]
        }
    }
    frame: Rect, size: (100, 40)
}

btn: Button, text: "Click"
#0s
btn.pulse(amount: 1.3)
```

Functions compose as ordinary plans. Their local keyframes and `always` time
are scoped to the plan mount; explicit `sequence` and `stagger` expressions
control ordering. `stretch(animation: ..., factor: ...)` and
`fit_duration(animation: ..., duration: ...)` are regular plan-composition
functions that replace the removed `time_scale` and `clip_duration` call-site
modifiers. See `crates/animatix-syntax/tests/fixtures/amx/animation/local_tickers.amx` and
`crates/animatix/tests/fixtures/amx/projects/leetcode_sort_colors.amx`.

The installed project templates call `ChapterHeader.enter()` at the opening
keyframe. This method fades in the category and briefly lifts the title into
place. The math template fades in the figure and any formula notes together.
The narrated template uses word highlights and switches to `karaoke_sweep`
when the narration introduces caption synchronization. Set the starter's
`motion` variable to `"none"` for a static opening and ordinary word highlights
throughout the narrated template.

The shared layout library also provides `ExplainerLayout.enter()` and
`SceneCaption.enter()`. Pass `defer_takeaway: true` to the explainer's entrance
and call `reveal_takeaway()` at the desired beat to hold the conclusion back.
These methods accept `motion: "none"` so the settled layout is visible at once.

### 12.1 Slots

Slots allow component authors to declare fillable regions that can be customized at instantiation time.

**Declaring slots:** Place the `@slot` marker inside a container's children block.

```animatix
pub component SlideLayout {
  backdrop: Rect, size: fill, color: scene.background, anchor: scene.center

  // Required-style slot — empty if not filled:
  header: Col, anchor: scene.top {
    @slot
  }

  // Optional slot — non-@slot children serve as defaults:
  footer: Col, anchor: scene.bottom {
    @slot
    text: Text, text: "Default footer", font_size: 14
  }
}
```

**Filling slots:** Use `@slotname { items }` inside the component instantiation block.

```animatix
slide: SlideLayout {
  @header {
    title: Text, text: "My Title", font_size: 48
  }
  // footer uses the default "Default footer" text
}
```

**Shipped behavior:**
- `@slot` marks a container as fillable within a component definition, and optionally accepts scoped motion defaults (`@slot [settle_in, 0.4s, stagger: 0.1s, exit: fade_out]`) inherited by actors inserted into that slot
- Instance `@slotname { items }` fills the slot by container label
- Non-`@slot` siblings in the container act as defaults when the slot is not filled
- Slot content participates in the component's keyframe structure
- Components can be used as slot content (recursive expansion)
- `@slot` inside `for`, `if`, `always`, `sequence`, or `stagger` blocks is disallowed

**Current scope:**
- Slots are resolved at compile time during component expansion
- Unfilled required slots (no fill + no defaults) produce an empty container at build time
- Slots are matched by container label (named, positional-independent)
- An unknown or repeated slot fill reports an expansion error

---

## 13. Type Annotations

Animatix uses a **strict static type system** as its default and sole typing mode. Every expression, binding, homogeneous list, and `if`/`else` branch is resolved to a concrete static type at build time, with type inference, bidirectional closure parameter inference, and call-site monomorphization reducing annotation boilerplate while still catching type mismatches before execution.

### 13.1 Syntax

Parameter forms are:

```animatix
name
name: Type
name = default_value
name: Type = default_value
```

Type annotations appear after a colon in parameter declarations:

```animatix
pub component Button(size: Vec2, color: Color, label: Str) {
    bg: Rect, size: size, color: color
    text: Text, text: label
}
```

Function and component parameters follow the same syntax:

```animatix
pub component Badge(color: Color) {
    fn pulse(count: Num, intensity: Num) {
        // count and intensity are typed parameters
    }
}
```

Named type aliases make reusable annotations explicit:

```animatix
type LegendMode = Bool | Str
pub type Metric = Num | Str

pub component MetricCard(value: Metric) {
    // value accepts any alias-compatible type
}
```

Aliases are resolved before type checking, so they can wrap primitive types, unions, lists, tuples,
functions, and other aliases.
`pub type` aliases are exported by aliased module imports and must be referenced by `::`-namespaced
name in the importing scene, e.g. `types::Metric` after `import "./types.amx" as types`. Simple names
remain local to their defining file, avoiding cross-module collisions. Namespace-qualified names
always use the `::` separator.

Aliases may reference aliases declared later in the same file. An alias that references a missing
name or forms a cycle produces an `unknown-type-alias` diagnostic and recovers via an internal
error sentinel so typechecking can continue without cascading spurious diagnostics.

### 13.2 Available Types

| Type | Description | Literal Syntax |
|------|-------------|----------------|
| `Num` | Numeric values (integers and floats) | `42`, `3.14`, `-1.5` |
| `Str` | String literals | `"hello"`, `"path/to/file.amx"` |
| `Bool` | Boolean values | `true`, `false` |
| `Vec2` | 2D vector | `(100, 200)`, `(50%, 75%)` |
| `Vec3` | 3D vector | `(1, 2, 3)`, `(0.5, 0.2, 0.8)` |
| `Vec4` | 4D vector | `(0.5, 0.2, 0.8, 1.0)` |
| `Color` | RGBA color | `#61c7ff`, `#61c7ff80`, `hex_color("61c7ff")`, `rgb(0.38, 0.78, 1.0)` |
| `Actor` | Actor reference | `btn`, `self` |
| `Scene` | Scene reference | `scene` |
| `List<T>` | Homogeneous list of type `T` | `{1, 2, 3}` (inferred as `List<Num>`) |
| `Tuple<T, U, ...>` | Fixed-size heterogeneous tuple | `(100, "label")` |
| `Fn(T, U) => R` | Function with parameter and return types | `(x) => x * 2` |
| `A \| B` | Union of accepted types | `Bool \| Str`, `Num \| Str` |
| `Duration` | Time duration | `250ms`, `1.5s` |
| `Timeline` | Composable timeline block | `#{ ... }` |
| `Easing` | Easing curve | `in_out`, `expo_out`, `spring(6, 9)` |
| `Unit` | Empty / void return value | `()` |

Normal quoted string literals (`"..."` and `'...'`) decode `\n`, `\r`, `\t`,
`\\`, and the matching quote escape (`\"` or `\'`), while preserving any other
backslash sequence (such as `\$` or `\,`) verbatim. Raw strings (`r"..."` /
`r#"..."#`) preserve backslashes and newlines verbatim without escape decoding,
which is useful for `Math` payloads containing AsciiMath operators (such as
`setminus` for `∖`, `\,` spacing, or `\\` row breaks inside `r"..."` / `$$ ... $$`).
The formatter preserves those sequences on successive runs.

**Properties of `Color`** (inherited from `Vec4`):
| Accessor | Description |
|----------|-------------|
| `value.r` | Red channel |
| `value.g` | Green channel |
| `value.b` | Blue channel |
| `value.a` | Alpha channel |

### 13.3 Subtyping Rules

The subtyping relation `<:` is reflexive and transitive:

| Rule | Explanation |
|------|-------------|
| `Color <: Vec4` | A color **is** a 4D vector — all `Vec4` operations apply to `Color` values |
| `T <: T` | Identity — every type subtypes itself |
| `List<A> <: List<B>` iff `A <: B` | List subtyping is covariant with respect to element type |
| `(A1, ..., An) <: (B1, ..., Bn)` iff each `Ai <: Bi` | Tuple subtyping is covariant and arity must match |
| `Fn(P1, ..., Pn) => R <: Fn(Q1, ..., Qn) => S` iff each `Qi <: Pi` and `R <: S` | Function subtyping is contravariant in parameters and covariant in return type |
| `T <: A \| B` iff `T <: A` or `T <: B` | An actual type is accepted when it matches any union branch |

**Examples:**
- A `Color` value may be assigned where `Vec4` is expected: `button.tint = rgb(1, 0, 0)` for a field typed `Vec4`.
- A `List<Color>` may be passed where `List<Vec4>` is expected.

### 13.4 Type Inference

When no explicit type annotation is given, the type checker infers the type of common expressions:

| Expression | Inferred Type | Examples |
|------------|---------------|----------|
| Integer literal | `Num` | `42`, `0`, `-5` |
| Float literal | `Num` | `3.14`, `-0.5` |
| String literal | `Str` | `"hello"` |
| Hexadecimal color literal | `Color` | `#61c7ff`, `#61c7ff80`, `hex_color("61c7ff")`, `hex_color("61c7ff80")` |
| Boolean literal | `Bool` | `true`, `false` |
| Comparison or logical operation | `Bool` | `x > 0`, `!flag`, `a && b` |
| Tuple `(a, b)` | `Vec2` | `(100, 200)`, `(50%, 75%)` |
| Tuple `(a, b, c)` | `Vec3` when all elements are `Num` | `(1, 2, 3)` |
| Tuple `(a, b, c, d)` | `Vec4` when all elements are `Num` | `(0.1, 0.5, 0.8, 1.0)` |
| Heterogeneous tuple | `Tuple<...>` | `(100, "label")` |
| Closure `(x) => x * 2` | `Fn(T) => R` (parameter inferred from context) | `func: (x) => sin(x)` → `Fn(Num) => Num` |
| Function `rgb(r, g, b)` | `Color` | `rgb(0.38, 0.78, 1.0)` |
| Function `rgba(r, g, b, a)` | `Color` | `rgba(0.1, 0.5, 0.8, 0.5)` |
| Function `with_alpha(color, alpha)` | `Color` | `with_alpha(accent.primary, 0)` |
| Actor label | `Actor` | `btn`, `title` |
| List literal | `List<T>` (element-dependent) | `{1, 2, 3}` → `List<Num>` |

Closure parameter types use **bidirectional inference** from their expected context (for example,
a `PlotCurve` `func` property supplies `Num` to `(x) => sin(x)`), and the return type is inferred
from the body. A call to a closure bound by `let` returns the closure's inferred return type.
Comparisons and logical operations produce `Bool` values. `&&` and `||` short-circuit;
their right operand is evaluated only when needed.

### 13.5 Examples

**With type annotations:**
```animatix
pub component Card(title: Str, width: Num, height: Num, bg: Color) {
    frame: Rect, size: (width, height), color: bg
    label: Text, text: title
}
```

The type checker verifies these at instantiation:
```animatix
my_card: Card, title: "Stats", width: 200, height: 150, bg: rgb(0.9, 0.9, 0.95)
// ✓ "Stats" : Str, 200 : Num, 150 : Num, rgb(...) : Color
```

```animatix
my_card: Card, title: 42, width: 200, height: 150, bg: rgb(0.9, 0.9, 0.95)
// ✗ type mismatch: expected 'Str' for parameter 'title', got 'Num'
```

**With call-site monomorphization (non-`pub` helper):**
```animatix
// Unannotated non-pub helper specializes per concrete call site (up to 8 instances)
fn double(x) {
    x + x
}
```

**Example with `List`:**
```animatix
pub component Palette(colors: List<Color>) {
    // colors is a homogeneous list of Color values
    swatch1: Rect, size: (40, 40), color: colors[0]
    swatch2: Rect, size: (40, 40), color: colors[1]
    swatch3: Rect, size: (40, 40), color: colors[2]
}
```

**Example with `Tuple` and `Fn`:**
```animatix
pub component Mapper(pair: Tuple<Str, Num>, callback: Fn(Num, Num) => Num) {
    // pair accepts (Str, Num); callback accepts a closure returning Num
}
```
`Tuple` and `Fn` are annotation keywords, not expression literals. A tuple
default is written with `=`, for example `x = (20, 20)`; a colon introduces a
type annotation.

### 13.6 Strict Static Typing & Inference

Strict static typing is the **default and sole typing mode** in Animatix:

- **Homogeneous lists**: All elements of a list literal (`{a, b, c}`) must unify to a single concrete element type (`List<T>`).
- **Strict `if`/`else` unification**: Both branches of a value-producing conditional must produce compatible static types.
- **Bidirectional closure inference**: Closure parameters infer concrete types from the surrounding expected signature (e.g., `func: (x) => sin(x)` infers `x: Num`).
- **Call-site monomorphization**: Unannotated non-`pub` module helper functions specialize at each concrete call site (up to 8 distinct instantiations per helper).
- **Error recovery**: Type errors record an internal `Type::Error` recovery sentinel so checking continues cleanly without cascading spurious diagnostics.

---

## Scene styles and roles

### Built-in Themes & Appearance

Select a bipolar built-in theme and polarity with scene-scoped `theme` and `appearance` keys in `config`:

```animatix
config {
  theme: "studio",
  appearance: dark,
  canvas: (1280, 720),
}
```

| Theme | Dark polarity | Light polarity | Use it for |
|---|---|---|---|
| `studio` | Default studio dark | Gallery light | General explainers, UI demos, and technical motion |
| `paper` | Deep study dark | Warm cream light | Editorial essays, articles, and print-adjacent figures |
| `chalk` | Slate chalkboard dark | Whiteboard light | Lectures, proofs, and hand-drawn diagrams |
| `blueprint` | Drafting navy dark | Drafting white light | Architecture schematics and engineering layouts |

`appearance` accepts `dark`, `light`, or `auto` (follows the host/embed polarity when available, otherwise the theme's default polarity). Custom themes defined in `animatix.toml` or `themes/*.toml` (see §5 Custom Themes) expose the exact same token set.

**Unified theme tokens.** Active themes expose 16 color tokens alongside layout and motion tokens:

- **Colors:** `theme.color.bg`, `theme.color.surface`, `theme.color.surface_raised`, `theme.color.surface_glass`, `theme.color.scrim`, `theme.color.ink`, `theme.color.ink_secondary`, `theme.color.ink_muted`, `theme.color.line`, `theme.color.line_subtle`, `theme.color.accent`, `theme.color.accent_2`, `theme.color.info`, `theme.color.ok`, `theme.color.warn`, `theme.color.danger`
- **Shape & layout:** `theme.shape.margin`, `theme.shape.gap`, `theme.shape.inset`, `theme.shape.radius`, `theme.shape.stroke`
- **Motion rhythm:** `theme.motion.beat`, `theme.motion.stagger`

### Legacy Scene Styles & Roles

Select a scene style preset with `config { style: "editorial" }`. The style supplies
typography, spacing tokens, and graph defaults alongside the active `theme`.
Both settings are scene-scoped.

```animatix
config { canvas: (1280, 720), style: "editorial", theme: "paper" }
#0s
  title: Text, text: "Approximating cosine", role: title
  note: Text, text: "Near the origin", role: note, font_size: 28
  curve: PlotCurve, role: reference, func: (x) => cos(x)
```

The `role` property accepts these enum choices:

| Actor family | Roles |
|---|---|
| `Text`, `Math`, `Counter` | `title`, `body`, `note`, `formula`, `metric`, `eyebrow` |
| `PlotCurve` | `reference`, `focus` |

`role:` requires a bare identifier (or explicit `roles::title` qualification).
A local value of the same name takes precedence, and `roles::title` selects
the standard value explicitly. Roles describe declarations.
Animate the resulting properties such as `font_size` or `color` using the
ordinary assignment rules. An explicit actor property overrides that property's
style default.

At a 720 px short edge in a landscape scene, `editorial` uses 58 px titles,
32 px body text, 24 px notes, 60 px formulas, and 64 px metrics. `compact`
uses a tighter title, body, formula, and metric scale for denser scenes.
Both scale with the canvas and use a smaller scale in narrow compositions.
They place horizontal graph labels in the bottom margin.
`math-explainer` preserves the earlier math typography and graph defaults.
`default` uses the standard primitive appearance.

Reusable components can read `theme.margin`, `theme.gap`, `theme.inset`, and
`theme.radius` as numeric values. `scene_width` and `scene_height` expose the
logical canvas dimensions to expressions at build and frame time.

### Text fitting and paint ranges

Set `max_width`, `fit_max_height`, or `fit_max_lines` on a `Text`
declaration and use `fit_min_size` to allow the declaration's font size to
shrink. Fitting checks untruncated line advances, line metrics, and ink. Zero
height and line count leave those dimensions unconstrained. If the minimum
still exceeds a limit, the build warns and uses that size with the authored
overflow mode. Declare new fitted content as another `Text` keyframe declaration
to fit its own endpoint.

```animatix
#0s
heading: Text, text: "A heading that fits", font_size: 52,
  fit_min_size: 24, max_width: 320, fit_max_height: 110, fit_max_lines: 2
body: Text, text: "Show the result", text_cursor: true,
  text_spans: {{"result", 9, 15, rgba(0.2, 0.8, 1, 1), 1, true}},
  selected_span: "result", span_progress: 0
#1s
  body.span_progress = 1 [0.5s]
```

Each span is `{name, start, end, color, opacity, underline}`. Offsets count
Unicode scalar values from zero and exclude the end. A shaping cluster that
intersects a span is painted together. Later spans have priority on overlap.
`selected_span` chooses the range affected by `span_opacity`, `span_progress`,
and optional `span_color`. Span paint uses solid fills. A visible
`text_cursor` follows the logical end of the displayed glyph clusters.

### Project text resources

```animatix
config { font_files: {"fonts/Brand.ttf", "fonts/Brand-Bold.ttf"} }
#0s
example: Code, source: "snippets/current.rs", language: "rust",
  tab_width: 2, line_numbers: true, first_line: 10, focus_lines: (12, 14)
changes: Code, source: "snippets/current.rs", diff_file: "snippets/previous.rs"
#1s
  example.focus_lines = (15, 16)
```

Paths resolve from the entry `.amx` file. `source` is a UTF-8 alternative to
inline source on `Code`. `Code` uses logical source rows for `focus_lines` even
when a row wraps, counts blank rows, and dims the remaining rows with
`unfocused_opacity` (default 0.25). A range of `(0, 0)` clears focus.
`diff_from` takes inline previous code and `diff_file` reads previous code from
a file. The unified view compares complete lines and numbers its displayed rows.

Native and Web builds resolve these declarations before playback. Project font
files overlay the host's font set. Set `font_files_only: true` to use the
declared font set and its fallback order on every host. Include faces for every
writing system and math font (`Fira Math`) the project uses.

### Formula transitions

`Math` renders pure AsciiMath formulas with zero external typesetting runtime.
Mark addressable sub-expressions inline with `@name{expr}` (term names use
`[A-Za-z0-9_-]`, must be non-empty and unique within each formula, and cannot
be nested).

Timed `eq.text = "..." [dur]` assignments morph smoothly between formula states:
- Matched `@name{expr}` terms with identical geometry translate smoothly to
  their new positions.
- Matched `@name{expr}` terms whose content changes translate and cross-fade
  simultaneously.
- Unmatched added or removed expressions cross-fade cleanly, while stationary
  unmarked ink remains solid.
- Instant assignments (without duration or `[0s]`) snap at the keyframe.

```animatix
config { duration: 3 }
#0s
eq: Math, at: (480, 240), text: "@sample{x} + @offset{a}"
#1s
  eq.text = "@offset{a} + @sample{x}" [600ms]
```

Use `term:` in `highlight` / `unhighlight` cues to target a named `@name{expr}`
span independently (without `term:`, the cue highlights the entire `Math` actor).
Per-term highlights track their term's motion across formula transitions; if a
formula drops an active highlighted term, its highlight fades with the outgoing
glyphs and reappears if the term returns while the cue stays active.

```animatix
#0.4s
  highlight(target: eq, term: "sample", color: yellow, blend: normal,
    outline: 2, padding: 4, radius: 3, duration: 200ms)
#1.8s
  unhighlight(target: eq, term: "sample", duration: 200ms)
```

The `outline` width, `padding`, and `radius` use actor-local units before the
actor's transform. A positive `outline` strokes the padded bounds; the default
`0` fills them. Valid `blend` modes are the same 16 bare-identifier CSS blend modes accepted by
actor `blend` (`normal` default, `multiply`, `screen`, `overlay`, `darken`,
`lighten`, `color_dodge`, `color_burn`, `hard_light`, `soft_light`,
`difference`, `exclusion`, `hue`, `saturation`, `color`, `luminosity`). Inside `@name{...}` spans, double-quoted
strings still interpolate inner `{expr}` expressions while keeping the outer
`@name{` and `}` literal, and `Color` values format as `#rrggbb` (or `#rrggbbaa`
when alpha < 1), so `"@a{color({accent}, a)}^2"` works directly.

## 14. Math & Graphs

**`Graph`**: Container mapping logical domains to physical bounds. Supports axes, optional grid lines, ticks (`x_ticks` / `y_ticks`), and custom tick label lists (`x_tick_labels` / `y_tick_labels`, zipped with explicit tick values before domain filtering and sorting; empty strings suppress individual labels).
```animatix
graph: Graph, x_domain: (-5, 5), y_domain: (-10, 30), size: (400, 400)
```

Every `Graph` registers two frame-time methods:
- `graph.map(math_x, math_y)` maps a point using the graph's domains, scales,
  padding, and the geometry available to the expression evaluator.
- `graph.map_inverse(screen_x, screen_y)` returns `(math_x, math_y)`, the
  inverse mapping. Coordinates outside the padded plot area are extrapolated
  rather than clamped.

In `always`, pass `space: "scene"` to use the graph's evaluated layout and
all its transforms, including ancestors, before camera projection. This
option lets a root-level marker track a graph inside a container. A marker
that is itself a child of the graph can use the two-argument mapping.

```animatix
always {
  let position = graph.map(0, 5, space: "scene")
  marker.at = position
  let point = graph.map_inverse(position[0], position[1], space: "scene")
}
```

**`PlotCurve`**: Single-stroke curve plot. Supports `stroke_progress` animation
for incremental trace reveals. Set `stroke_progress: 0` at declaration, then
animate to `1`:

```animatix
signal: PlotCurve, kind: cartesian, func: (x) => sin(x),
  stroke: accent.primary, stroke_width: 4, stroke_progress: 0

#0.5s
fade_in(target: signal, duration: 500ms)
signal.stroke_progress = 1 [1.5s, ease: ease_out]
```

> Pre-keyframe declarations are hidden by default (see §3), so a curve that
> only animates `stroke_progress` still needs an entrance callable (or an
> in-keyframe declaration) to become visible. A `stroke_progress` assignment
> alone renders nothing.

**Keeping a trace in time with a moving point.** `stroke_progress` reveals a
fraction of the sampled path’s length. When the independent variable is time,
keep the parameter domain fixed and clamp the parameter at the current time.
Use that same time to position the marker. This preserves the spacing of
earlier samples while the tip follows the authored motion, including along
steep sections.

```animatix
config { canvas_size: (480, 240), duration: 7 }
let trace_end = 6
let elapsed = 0
let point = (u) => (u, sin(u))

#0s
  graph: Graph, at: (240, 120), size: (420, 180),
    x_domain: (0, trace_end), y_domain: (-1.2, 1.2), padding: 0 {
    trace: PlotCurve, kind: parametric, domain: (0, trace_end),
      func: (u) => point(min(u, elapsed)), stroke: hex_color("57C7D4"), stroke_width: 3
  }
  tip: Ellipse, size: (10, 10), color: yellow
  always {
    elapsed = min(t, trace_end)
    let p = point(elapsed)
    tip.at = graph.map(p.x, p.y, space: "scene")
  }
```

The [unit-circle example](../examples/comparisons/manim/community/sine-curve-unit-circle.amx)
uses the same clock for the orbit, projection and trace.

The `kind` property selects the sampling strategy:

**Runtime parameters:** PlotCurve closures can reference `let` variables
and declaration-time numeric properties. These are re-evaluated per frame,
so curves animate when the referenced values change:

```animatix
#0s
let freq = 2
curve: PlotCurve, kind: cartesian, func: (x) => sin(freq * x),
  stroke: accent.primary, stroke_width: 3

always {
  freq = 2 + 3 * sin(t * 0.5)  // sweep frequency over time
}
```

> The frame value shadows the build-time capture only when the curve is
> resampled per frame. A closure capturing a variable that an `always` block
> writes (and any closure referencing `t`) qualifies automatically. If the
> variable is *only* captured and never rewritten, prefer referencing `t`
> inline:
>
> ```animatix
> curve: PlotCurve, kind: cartesian, func: (x) => sin((2 + 3 * sin(t * 0.5)) * x)
> ```

Declaration-time numeric parameters can also be injected directly:

```animatix
curve: PlotCurve, kind: cartesian, func: (x) => sin(freq * x),
  freq: 2, stroke: accent.primary
```

> Declared parameters are re-injected per frame when animated via timed
> assignments (`curve.freq = 5 [1s]` writes a parameter keyframe). The
> analyzer may emit an informational `unknown-property` for the declaration
> form; it is valid.

| `kind` | Closure signature | Example |
|--------|-------------------|---------|
| `cartesian` | `(x) => y` | `func: (x) => x^2 + 3` |
| `polar` | `(theta) => r` | `func: (t) => 1 + sin(3*t)` |
| `parametric` | `(t) => (x, y)` | `func: (t) => (cos(t), sin(t))` |
| `implicit` | `(x, y) => scalar` | `func: (x, y) => x^2 + y^2 - 1` |

```animatix
parabola: PlotCurve, kind: cartesian, func: (x) => x^2 + 3, color: red
spiral: PlotCurve, kind: polar, func: (t) => t, color: blue
```

**Function transitions:** Plot actors support animated transitions between functions using output blending. The plot smoothly changes by interpolating function outputs at every sample point:

```animatix
#0s
curve: PlotCurve, kind: cartesian, func: (x) => sin(x),
  stroke: accent.primary, stroke_width: 3

#2s
curve.func = (x) => cos(x) [1s, ease: ease_in_out]
```

At any point during the transition, the rendered curve is `y = lerp(from_func(x), to_func(x), progress)`. This works for cartesian, polar, parametric, and implicit `PlotCurve`, and for `VectorField`, `Heatmap`, and `ContourSet`, whose scalar/vector fields are blended per sample.

As an alternative, `blend: opacity` renders the source and target plot outputs as separate opacity layers instead of blending function values:

```animatix
#2s
field.func = (x, y) => (-y, x) [1s, blend: opacity]
```

`blend: output` is the default and may be written explicitly.

**Overlapping transitions:** If a new transition starts before the previous one completes, the system uses record-and-chain: it freezes the current blend state and uses it as the starting point for the new transition.

```animatix
#0s
curve: PlotCurve, kind: cartesian, func: (x) => sin(x), stroke: accent.primary

#1s
curve.func = (x) => cos(x) [2s]  // starts at 1s, would end at 3s

#2s
curve.func = (x) => x^2 [1s]  // overlaps: freezes sin→cos at 50%, chains to x^2
```





**`VectorField`**: Grid-sampled arrows from `(x, y) => (dx, dy)`.
```animatix
field: VectorField, func: (x, y) => (y, -x), density: 12, color: accent.primary
```

**`Heatmap`**: Scalar field visualization with color-mapped rectangles.
```animatix
heat: Heatmap, func: (x, y) => sin(x) * cos(y), resolution: 32, color: red
```

**`ContourSet`**: Multiple level-set curves for a scalar function.
```animatix
contours: ContourSet, func: (x, y) => x^2 + y^2, levels: {1, 4, 9}, resolution: 96, color: blue
```

**Closures:**
```animatix
(x) => x^2           // single param
(x, y) => x + y      // multiple params
```

**Block-bodied closures** — `{ let … }` after `=>` opens a let-chain: bindings
evaluate in order with lexical shadowing, and the trailing expression is the
block's value. A `{` whose next token is not `let` remains a list literal
(`(x) => {1, 2}` returns a list). Statements other than `let` are not
supported inside the block — pure `fn` bodies cover statement-heavy
computation.
```animatix
func: (x) => {
  let n = clamp(floor(t), 0, 6)
  let deg = 2 * n + 1
  x - x^deg / factorial(deg)
}
```

**Built-in math:**
- **Elementary & hyperbolic:** `sin(x)`, `cos(x)`, `tan(x)`, `asin(x)`, `acos(x)`, `atan(x)`, `atan2(y, x)`, `sinh(x)`, `cosh(x)`, `tanh(x)`, `asinh(x)`, `acosh(x)`, `atanh(x)`, `sqrt(x)`, `cbrt(x)`, `exp(x)`, `exp2(x)`, `expm1(x)`, `ln(x)` (`log`), `log2(x)`, `log10(x)`, `log1p(x)` (`ln_1p`), `pow(x, y)`, `hypot(a, b)`, `deg(x)` (`deg_to_rad`), `rad(x)` (`rad_to_deg`).
- **Rounding, clamping & periodic mapping (Prelude):** `abs(x)`, `min(a, b)`, `max(a, b)`, `floor(x)`, `ceil(x)`, `round(x)`, `trunc(x)`, `fract(x)`, `signum(x)` (`sign`), `rem(a, b)`, `rem_euclid(a, b)` (`mod_euclid`), `step(edge, x)`, `clamp(val, min, max)`, `lerp(a, b, t)`, `inv_lerp(a, b, v)`, `remap(x, in_lo, in_hi, out_lo, out_hi)`, `remap_clamped(x, in_lo, in_hi, out_lo, out_hi)`, `smoothstep(edge0, edge1, x)`, `smootherstep(edge0, edge1, x)`, `wrap(x, lo, hi)`, `pingpong(t, len)`.
- **Special & probability functions:** `sinc(x)` (normalized $\sin(\pi x)/(\pi x)$), `sigmoid(x)`, `erf(x)`, `erfc(x)`, `gamma(x)`, `lgamma(x)`, `factorial(n)`, `comb(n, k)` (`binomial`), `normal_pdf(x, mu, sigma)`, `normal_cdf(x, mu, sigma)` (statistical/special functions are also accessible under `stats::`).
- **Vector geometry:** `dot(a, b)`, `cross(a, b)`, `length(v)`, `normalize(v)`, `distance(a, b)`, `rotate_vec2(v, angle)`, `reflect(v, normal)`, `project(a, b)`, `angle_between(a, b)`.
- **Statistics, interpolation & utilities:** `sum(list)`, `mean(list)`, `variance(list)`, `std_dev(list)`, `prod(list)`, `list_min(list)`, `list_max(list)`, `cumsum(list)`, `interp(x, xs, ys, easing?)`, `rand()`, `seeded_rand(seed)`, `curve_at(c, t)`, `curve_smooth(c, t, tau)`, `with_alpha(color, alpha)`, `format("template {}", value, ...)`.

**Domain namespaces (`phys::`, `stats::`, `curve::`):**
High-frequency math, vector, color, and timeline helpers remain unqualified in the global `std` prelude. Domain-specific physics, numerical statistics, and spline/waveform helpers live in three built-in namespaces (no `import` required):
- **`phys::` (kinematics, damping, optics & coordinates):** `phys::damp(current, target, lambda, dt)` (framerate-independent exponential damping for `Num`/`Vec2`/`Vec3`/`Color`), `phys::refract(v, normal, eta)` (Snell's law for `Vec2`/`Vec3`, zero vector on total internal reflection), `phys::angle_diff(from, to)` (shortest signed difference in $[-\pi, \pi]$), `phys::lerp_angle(a, b, t)`, `phys::clamp_length(v, max_len)` (`Vec2`/`Vec3`), `phys::rotate_vec3(v, axis, angle)` (Rodrigues' formula), `phys::from_polar(r, angle)` → `Vec2`, `phys::from_spherical(r, theta, phi)` → Y-up `Vec3`, plus `phys::damped_spring(t, damping, frequency)` and `phys::damped_osc(t, damping, frequency)`.
- **`stats::` (numerical integration, differentiation & distributions):** `stats::diff(values)` (first-order finite differences), `stats::trapz(xs, ys)` (trapezoidal integration), `stats::arg_min(values)`, `stats::arg_max(values)`, plus qualified aliases `stats::sum`, `stats::mean`, `stats::variance`, `stats::std_dev`, `stats::prod`, `stats::min`, `stats::max`, `stats::cumsum`, `stats::interp`, `stats::normal_pdf`, `stats::normal_cdf`, `stats::erf`, `stats::erfc`, `stats::gamma`, `stats::lgamma`, `stats::comb` (`stats::binomial`).
- **`curve::` (splines, pulses & waveforms):** `curve::bezier2(p0, p1, p2, t)`, `curve::bezier3(p0, p1, p2, p3, t)`, `curve::catmull_rom(p0, p1, p2, p3, t)` (all polymorphic over `Num`/`Vec2`/`Vec3`), `curve::gaussian(x, mu, sigma)` (peak-1 bell), `curve::smooth_pulse(t0, t1, ramp, x)`, `curve::triangle(t)`, `curve::sawtooth(t)`, `curve::square(t)` (unit-period waveforms in $[-1, 1]$), plus `curve::at(curve, t)` and `curve::smooth(curve, t, tau)`.

**Series helpers:**
- `factorial(n)` — factorial of a non-negative integer (`170` max before overflow); non-integer or negative arguments are errors.
- `sum({a, b, ...})` — sum of a numeric list (empty list → `0`).
- `sum_range(f, lo, hi)` — `Σ_{k=lo}^{hi} f(k)` for a single-parameter
  closure `f` and integer bounds (`lo > hi` → `0`, 100k-iteration cap).
  This is the series-construction primitive — e.g. a Taylor partial sum
  inside a plot closure:
  ```animatix
  func: (x) => sum_range((k) => (-1)^k * x^(2*k + 1) / factorial(2*k + 1), 0, floor((n - 1) / 2))
  ```

**Analytical curve helpers & scene statistics (STAT-1):**
- `curve_at(c, t)` — samples a piecewise-linear curve represented as a flat interleaved list `[t0, v0, t1, v1, ...]`. Uses binary search and clamps at endpoints (`t <= t0` → `v0`, `t >= tN` → `vN`).
- `curve_smooth(c, t, tau)` — evaluates the exact analytical 1-pole exponential response $y(t) = \frac{1}{\tau}\int_{t-5\tau}^t e^{-(t-u)/\tau} c(u) \, du$ over the linear segments in the smoothing window. When $v_0 == v_N$ on a seamless loop, the window wraps circularly to avoid transient edge jumps. When $\tau \le 0$, evaluates `curve_at(c, t)` directly.

**Scene Statistics (`scene.stats.*`):**
When referenced in any expression, the compiler bakes low-frequency piecewise-linear signals into the base environment:
- `scene.stats.motion` — instantaneous activity normalized by canvas area and duration: $\sum \|p_i'(t)\| \cdot s_i.w \cdot s_i.h \cdot o_i / (\text{canvas} \cdot \text{duration})$.
- `scene.stats.ink` — total visible content coverage: $\sum s_i.w \cdot s_i.h \cdot o_i / \text{canvas\_area}$.
- `scene.stats.focus_x`, `scene.stats.focus_y` — area-and-opacity-weighted centroid of active actors.
- `scene.stats.spread_x`, `scene.stats.spread_y` — weighted RMS distance from `focus`, normalized to canvas dimensions.
- `scene.stats.cast` — count of visible actors ($o_i(t) > 0$) at time $t$.

The build-time sampler automatically excludes non-content elements to prevent feedback loops and bias: structural `Group` containers, full-viewport background shapes (`size: (fill, fill)` or `(100%, 100%)`), actors explicitly marked non-content (`legend: false` / `hidden`), and actors whose spatial geometry or presence (`at`, `position`, `size`, `opacity`, `from`, `to`) is overwritten at runtime by an `always` block (pure style modifiers like `color` on keyframed actors do not disqualify them). Seamless loop scenes (`seamless_loop: true`) pin start and end values ($v_0 == v_N$) and verify closure. Unreferenced scenes pay zero build or frame-time overhead.

**Built-in constants:** `pi` (π), `tau` / `two_pi` (2π), `e` (Euler's number), `phi` (golden ratio φ = (1 + √5) / 2), `PI`, `TAU`, `E`, `PHI` (uppercase aliases).

**Easing helpers (for use in `always` blocks):** `ease_linear(t)`, `ease_in(t)`, `ease_out(t)`, `ease_in_out(t)`, `bounce_in(t)`, `elastic(t)`, `back(t)`, `expo(t)`, `expo_out(t)`, `expo_in_out(t)`, `spring_curve(t)` — each takes a progress value `t` in `[0, 1]` and returns the eased progress.

`linear_progress(value, from, to)` returns the linear fraction from `from` to `to`,
clamped to `[0, 1]`. A descending interval runs from `1` at lower values to
`0` at higher values. All three arguments must be finite numbers, and the
bounds must be distinct. With `t`, use seconds for both bounds.
`smoothstep(edge0, edge1, x)` applies a cubic ease to the clamped fraction
between its two bounds.

```animatix
always {
  label.opacity = ease_in_out(linear_progress(t, from: 1, to: 5))
}
```

### AsciiMath Syntax Reference

The `Math` primitive (and `$$ ... $$` shorthand) parses **pure AsciiMath**
extended with `@name{expr}` named terms and `color(...)` styling, rendered via
OpenType `MATH` layout (`Fira Math`). Set difference uses `setminus` (`∖`)
rather than `\\`, because `\\` now starts a new row in aligned formulas. Common
syntax vs LaTeX:

| LaTeX | Animatix AsciiMath | Notes |
|-------|--------------------|-------|
| `\frac{a}{b}` | `a / b` or `frac(a, b)` | Infix `a/b` or `frac a b` / `frac(a, b)`; also `binom(a, b)` |
| `\frac{a+b}{c}` | `(a + b) / c` or `frac(a + b, c)` | Grouping parens around compound numerator |
| `\lim_{x \to 1}` | `lim_(x -> 1)` | Subscript with parens and arrow |
| `\sum_{i=1}^{n}` | `sum_(i=1)^n` | Display limits stack above/below on big limit ops; override with `limits(op)` or `nolimits(op)` / `scripts(op)` |
| `\displaystyle`, `\textstyle` | `display(expr)`, `inline(expr)` | Force display or inline style; e.g. `limits(int)_0^1`, `nolimits(sum)_(k=1)^n` |
| `\sqrt{x}`, `\sqrt[n]{x}` | `sqrt(x)`, `root(n, x)` | Also `root n x` |
| `\pi`, `\alpha` | `pi`, `alpha` | Greek letters (`alpha`..`omega`, `Alpha`..`Omega`) are bare words |
| `\times`, `\cdot`, `\pm`, `\setminus` | `times`/`xx`, `cdot`/`*`, `pm`/`+-`, `setminus` | `setminus` (`∖`) replaces `\\`; binary/relation aliases include `!=`, `<=`, `>=`, `~=`, `=>`, `<=>`, `\|->`, `mid` (`∣`) |
| `x^2`, `x_{ij}` | `x^2`, `x_(ij)` | Scripts apply to the next atom or grouped expression |
| `\int_a^b`, `\infty` | `int_a^b`, `oo` / `infty` / `infinity` | Integrals `int`, `oint`, `iint`, `iiint` |
| `\begin{pmatrix} a & b \\ c & d \end{pmatrix}` | `mat(a, b; c, d)` or `((a, b), (c, d))` | Also `bmat(...)` / `[[...]]` (`[ ]`), `vmat(...)` / `\|(a, b), (c, d)\|` (`\| \|` determinant), `cases(expr, cond; expr2, cond2)` |
| `\begin{aligned} a &= b \\ &= c \end{aligned}` | `a &= b \\ &= c` or `aligned(a &= b \\ &= c)` | `\\` row breaks and `&` alignment tabs (top-level or `aligned(...)`, which also accepts `;`; use `r"..."` or `$$ ... $$` for literal `\\`) |
| `\overbrace{a+b}^{n}`, `\underbrace{a+b}_{n}` | `overbrace(a + b, n)` / `overbrace(a + b)^n`, `underbrace(a + b, n)` / `underbrace(a + b)_n` | Also `overset(top, base)` and `underset(bot, base)` vertical stacks |
| `\hat{x}`, `\vec{AB}`, `\cancel{x}` | `hat(x)`, `vec(AB)`, `cancel(x)` | Accents (`hat`, `widehat`, `bar`, `tilde`, `widetilde`, `vec`, `overrightarrow`, `dot`, `ddot`, `ul`/`underline`, `overline`, `cancel`); top accents auto-use dotless `ı`/`ȷ` (`hat(i)`, `vec(j)`) and `vec(AB)` widens |
| `\mathbb{R}`, `\mathbf{x}`, `\texttt{0}` | `bb(R)`, `bf(x)` / `bold(x)`, `tt(0)` | Built-in variants: `bb` (`bbb`), `bf`/`bold`, `rm`, `it`, `sf`, `tt` (subject to font coverage; `Fira Math` covers standard math/bold/italic/blackboard/mono and falls back cleanly) |
| `\left\| x \right\|`, invisible bracket | `norm(x)` or `\|\|x\|\|`, `{: ... :}` | Also `abs(x)`, `floor(x)`, `ceil(x)`, `(: ... :)` / `<< ... >>` |
| `\,`, `\:`, `\;`, `\!`, `\quad`, `\qquad` | `\,`, `\:`, `\;`, `\!`, `quad`, `qquad` | Thin, medium, thick, negative thin, 1 em, and 2 em math spacing |
| `\text{where }` | `"where "` or `text(where )` | Embedded literal text shaped in body font |
| `\color{red}{x}` | `color(red, x)` or `color("#ff2d55")(x)` | Named (`red`, `blue`, `green`, `yellow`, `orange`, `purple`, `cyan`, `magenta`, `white`, `black`, `gray`, `amber`, `pink`, `teal`, `indigo`) or hex |
| — | `@term_name{x^2}` | Named sub-expression for smooth `text` morphing and `highlight(..., term: "term_name")` |

**Additional symbols and layout notes:**

- **Named symbols:** `infinity` (`∞`, alongside `oo`/`infty`), `ell` (`ℓ`), `therefore` (`∴`), `because` (`∵`), `top` (`⊤`), `bot` (`⊥`, alongside `perp`/`_|_`), `square` / `qed` (`□`), `triangle` (`△`), `bullet` (`•`), `diamond` (`⋄`), `longrightarrow` / `-->` (`⟶`), `longleftarrow` / `<--` (`⟵`), `longmapsto` / `|-->` (`⟼`), `dots` (`…`, alongside `...`/`ldots`; plus `cdots`, `vdots`, `ddots`), and `mid` (`∣`).
- **Matrices & alignment:** `bmat(a, b; c, d)` and `[[a, b], [c, d]]` draw `[ ]`; `vmat(a, b; c, d)` and `|(a, b), (c, d)|` draw `| |` (use `||(a, b), (c, d)||` for `‖ ‖`); multi-line formulas use `\\` row breaks and `&` alignment tabs at top level or inside `aligned(a &= b \\ &= c)`. Remember that inside ordinary `"..."` strings `\\` decodes to a single `\`, so write multi-line formulas with `r"a &= b \\ &= c"`, `$$ a &= b \\ &= c $$`, or `"a &= b \\\\ &= c"`.
- **Accents & cancellation:** `cancel(expr)` strikes through its body, `widehat(expr)` / `widetilde(expr)` / `overrightarrow(expr)` stretch across wide expressions, `vec(...)` widens across multi-character spans like `vec(AB)`, and top accents (`hat(i)`, `vec(j)`, `dot(i)`, `tilde(j)`, etc.) automatically substitute dotless `ı`/`ȷ`.
- **Braces, stacks & limit overrides:** `overbrace(expr[, label])` / `overbrace(expr)^label` and `underbrace(expr[, label])` / `underbrace(expr)_label` attach centered horizontal braces with optional labels; `overset(top, base)` and `underset(bot, base)` stack annotations above or below a base; `display(expr)` / `inline(expr)` switch style locally; `limits(op)` (e.g. `limits(int)_0^1`) and `nolimits(op)` / `scripts(op)` (e.g. `nolimits(sum)_(k=1)^n`) control stacked vs side script placement.

> **Math highlight support:** `Math` actors support whole-actor highlight
> properties (`highlight_color`, `highlight_opacity`, `highlight_padding`,
> `highlight_radius`) and `highlight`/`unhighlight` callables either on the
> whole actor or scoped to a `@name{expr}` span via `term: "name"`.

---

## 15. Expressions & Access

### List vs Tuple

Animatix distinguishes between **fixed-size tuples** `(...)` and **variable-length lists** `{...}`:

| Syntax | Name | Usage |
|--------|------|-------|
| `(x, y)`, `(r, g, b, a)`, `(-6, 6)` | Tuple | Vec2, Vec4, colors, domain ranges (fixed arity) |
| `{a, b, c}`, `{1, 4, 9}` | List | Points, commands, levels, data, for-iterables (variadic) |

Tuples of length 2 are inferred as `Vec2`, length 3 as `Vec3`, and length 4 as `Vec4`. All other tuples produce a generic tuple type.
Lists always use brace syntax `{a, b, c}` and are inferred as `List<T>` (empty `{}` or single-element `{42}`). Writing `[a, b, c]` in an expression position where a list literal is intended produces a diagnostic with a `{...}` fix-it hint (`[...] ` is reserved for timing/loop modifiers and indexing).

This distinction holds at frame time too: brace lists keep their elements as
a `Value::List` (never coerced to a vector), while paren tuples of 2-4
numeric elements evaluate to `Vec2/3/4` — identical semantics on the
build-time tree-walker and the frame-time IR. At the **property boundary**
the two forms converge: an all-numeric brace list of matching arity
(`size = {40, 80}`, `color = {1, 0, 0, 1}`) is accepted wherever the paren
form is; heterogeneous or wrong-arity lists produce an
`invalid-property-value` warning instead of being silently dropped.

### Operators

Binary operator precedence, tightest to loosest:

| Operators | Associativity |
|-----------|---------------|
| `^` | Right |
| `*`, `/`, `%` | Left |
| `+`, `-` | Left |
| `==`, `!=`, `<`, `>`, `<=`, `>=` | Left |
| `&&`, `\|\|` | Left |

Unary `-` and `!` bind tighter than binary operators. Parenthesized
single expressions are grouping, not tuples: `(a + b)` is `a + b`, while
`(a, b)` is a two-element tuple.

```animatix
let clamped = t > 0 && t < 1 || flag
let value = a + b * c ^ d   // a + (b * (c ^ d))
```

### Dotted Paths

**Assignment targets** resolve to runtime actors; final segment = property name.
```animatix
left.badge.color = red
right.frame.size = (40, 40)
```

**Seeded property paths:** `node.at`, `node.size`, `node.color`, `scene.background_color`, `node.at.x`, `node.at.y`, `node.color.r/g/b/a`.

Use `object.member` to read a value, `object.method(args)` for an operation on
a receiver, and `function(args)` for a standard calculation, constructor or
timeline operation. Examples include `card.center`, `text.trim()`,
`graph.map(x, y)`, `abs(x)`, `radial(...)` and `fade_in(target: card)`.

**Unresolved rhs paths** report build diagnostics; host property keeps its default/fallback value.

### Index Access

Values can be indexed by position:

```animatix
let items = {10, 20, 30}
let first = items[0]    // 10

let text = "hello"
let ch = text[1]        // "e"

let pos = (100, 200)
let x = pos[0]          // 100
```

Supported: `List`, `Str` (char), `Vec2/3/4`, `Color`.

### Integer Sequences

`range(start, end, step: 1)` returns a `List<Num>` of integers. The first
element is `start`. With a positive step, values are strictly below `end`.
With a negative step, values descend and stay strictly above `end`.
Equal bounds or a step pointing away from the end produce an empty list.

```animatix
let indices = range(0, 4)              // {0, 1, 2, 3}
let odd = range(1, 8, step: 2)         // {1, 3, 5, 7}
let reversed = range(5, -1, -2)        // {5, 3, 1}
```

Bounds and step must be finite integers between `-(2^53 - 1)` and
`2^53 - 1`. A zero step or a result longer than 100,000 items produces an
evaluation error.

### List Mutation Helpers

`list_swap(list, i, j)` returns a new list with two elements swapped.
`list_set(list, i, value)` returns a new list with one element replaced. Both
are intended for build-time algorithm precomputation.

```animatix
let arr = {5, 2, 8}
let swapped = list_swap(arr, 0, 2)   // {8, 2, 5}
let replaced = list_set(arr, 1, 9)   // {5, 9, 8}
```

### List Construction and Selection

`linspace(start, end, count, endpoint: true)` returns exactly `count` evenly
spaced numeric samples between finite bounds. Both ascending and descending
intervals work. By default the series includes both endpoints when there are at
least two samples. Use `endpoint: false` to sample the half-open interval.
Zero samples gives an empty list, and one sample gives `{start}`.

`logspace(start, end, count, base: 10, endpoint: true)` generates `count`
samples spaced evenly on a logarithmic scale from `base^start` to `base^end`.
`repeat(value, count)` fills a list with `count` copies of a value. Counts for
these constructors must be integers between 0 and 100,000.

```animatix
let weights = linspace(0, 1, 5)        // {0, 0.25, 0.5, 0.75, 1}
let angles = linspace(0, tau, 8, endpoint: false)
let opacities = repeat(0, 4)           // {0, 0, 0, 0}
```

`list_slice(list, start: 0, end: list.length)` uses zero-based indices. It
includes `start` and excludes `end`. Bounds must be integers in order within
`[0, list.length]`. Equal bounds return an empty list.
`list_concat(left, right)` joins two lists in order, up to 100,000 elements.
`list_reverse(list)` returns the elements in reverse order. These functions
produce new list values and can run during construction or in `always`.

```animatix
let middle = list_slice({10, 20, 30, 40}, 1, 3) // {20, 30}
let joined = list_concat(middle, {50, 60})      // {20, 30, 50, 60}
let backward = list_reverse(joined)            // {60, 50, 30, 20}
```

`tabulate(count, function)` calls the function with each zero-based index.
`count` must be an integer from 0 through 100,000. `list_map(list, function)`
calls the function with each item. `zip(left, right)` pairs the corresponding
items and reports an error when the lengths differ. `scan(initial, list, function)`
passes the previous state and current item to the function. Its result contains
one state per input item, starting with the result of the first call.
`list_filter(list, predicate)` keeps only elements where `predicate(item)`
returns `true`, and `list_reduce(initial, list, function)` folds a list into a
single accumulated value. `interp(x, xs, ys, easing?)` (and `stats::interp`) performs piecewise-linear (or per-segment eased when an easing is passed)
interpolation of `x` against sorted `(xs, ys)` samples, clamping at the ends.

```animatix
let xs = tabulate(4, (i) => 100 + 80 * i)           // {100, 180, 260, 340}
let labels = list_map(xs, (x) => format("x = {}", x))
let rows = zip(labels, xs)
let totals = scan(0, {2, 5, 3}, (sum, n) => sum + n) // {2, 7, 10}
```

Use `stagger_each(list, interval, function)` to turn each item into a timeline
plan and offset each start from the previous one. It runs during timeline
construction. For example, after generating `dot[i]` actors, pass their references
as a list.

```animatix
let dots = tabulate(4, (i) => dot[i])
stagger_each(dots, 70ms, (dot) => fade_in(target: dot, duration: 400ms))
```

### Build-Time Algorithm Precomputation

Sequential algorithms (sorting, simulation steps, event lists) are expressed at
build time by shadowing a `let` binding inside a `for` loop. The later `let`
overwrites the variable track at the current keyframe time, and subsequent
statements in the same build pass read the new value. `if` and `match` bodies
are evaluated at build time inside keyframes, so they may emit timeline calls.

Callable and assignment targets accept a **leaf expression index** that resolves
against the build environment: `swap(bars[j], bars[j+1])` becomes the concrete
`bars__N` keys for each loop iteration. A `[step: ...]` modifier on a `for`
loop advances the build-time clock by that amount per iteration, so
loop-emitted events land on distinct keyframe times instead of colliding.
Nested loops compose: an inner loop's step is relative to the outer
iteration's time.

```animatix
#0s
let arr = {5, 2, 8, 1, 9, 3}
for i in {0, 1, 2, 3, 4} [step: 1200ms] {
  for j in {0, 1, 2, 3} [step: 300ms] {
    if arr[j] > arr[j+1] {
      swap(bars[j], bars[j+1], duration: 300ms)
      let arr = list_swap(arr, j, j+1)
    }
  }
}
```

This preserves the frame-time random-access guarantee: no per-frame mutable
state is introduced. Frame-time branching still uses `if`/`match` inside
`always`, and sequential algorithms are precomputed into an event list at build
time. See `crates/animatix/tests/fixtures/amx/projects/leetcode_sort_colors.amx` for a full Dutch
National Flag walkthrough authored this way.

### Match

Animatix supports Rust-style `match` as both an expression and a statement.
Patterns include literal values, ranges (`1..=3`), or-patterns (`0 | 2`), and
tuples. A `_` wildcard arm is required.

Match arms use one of two separator rules depending on the arm value:

- **Statement arms** (block values) may omit commas between arms. Commas are
  still accepted for backward compatibility and as trailing separators.
- **Expression arms** (value expressions) require comma separators, matching
  the Rust-style expression grammar.

```animatix
color = match floor(t) % 2 {
  0 => red,
  _ => blue,
}
```

```animatix
match floor(t) % 3 {
  0 => { bars[0].color = red }
  1 => { bars[1].color = red }
  _ => {}
}
```

### Properties and method calls

Read a field, count, or geometry point without parentheses. Use parentheses for
an operation or a selection that takes an input. This includes transformations
such as `trim()` that happen to take no arguments.

```animatix
let text = "hello,world"
let parts = text.split(",")     // List["hello", "world"]
let n = text.length             // 11 UTF-8 bytes
let chars = text.char_count      // 11 Unicode scalar values
let clean = "  hello  ".trim()  // "hello"
let has_hello = text.contains("hello") // Bool

let items = {1, 2, 3}
let len = items.length          // 3
let second = items.get(1)       // 2

let x = -42.5
let y = abs(x)                  // 42.5
```

Use `length` for a string's UTF-8 byte count or a list's element count. Use
`char_count` for a string's Unicode scalar value count. `contains` returns Bool
for strings and lists. `starts_with` and `ends_with` return Bool for strings.
List `get(index)` uses the same zero-based, non-negative integer indices as
bracket indexing.
Use the standard functions `abs(x)`, `floor(x)`, `ceil(x)` and
`round(x)` for arithmetic.
Numeric receiver methods such as `x.abs()` are also operations. A field holding
a function can be called; a plain field such as `point.x` cannot.
[Runnable property and method example](../examples/reference/read-and-call.amx).

**String methods:** `split(delim)`, `contains(substr) -> Bool`, `trim()`, `starts_with(prefix) -> Bool`, `ends_with(suffix) -> Bool`
**List methods:** `get(index)`, `contains(item) -> Bool`

### Object Construction

Named structs can be constructed with field syntax:

```animatix
let p = Point { x: 10, y: 20 }
```

Returns a `Value::Object` with typed fields. Field reads (`p.x`, `p.a.b`) are implemented; e.g. `p.x + p.y` works after `let p = Point { x: 10, y: 20 }`. Field writes (`p.x = 30`, `p.a.b = 10`) are supported for build-time variable tracks and frame-local `always` object variables.

---

## 16. Known Gaps & Limitations

- **Media source assignment:** `Image.url` and `Svg.url` assignments support timed keyframe animation. Image sources and SVG path sets snap between sources at the midpoint of a timed assignment; SVG assignments also update measured size. `Text`/`Code` assignment cross-fades glyph paths, and `Math.text` assignment morphs via `@name{expr}` term matching.
- **`--set` scope:** build-time overrides (`--set` and `--vars-file`) apply to both single-scene programs and multi-scene compositions (including cross-file imported scenes and carry-state rebuilds); each scene builds with its own isolated environment seeded from the shared prelude and overrides. Names that the file never declares also resolve fine at build time, but the analyzer has no way to know about them and may report `unresolved-variable`.
- **Frame-time text bounds:** Picking and precise audit bounds follow sampled
  glyph commands, including discrete content changes, `always` overrides and
  empty text. These changes do not remeasure `geometry.size`/layout size for the
  current frame; declaration-time layout remains separate from painted bounds.
- ~~**Static Geometry:** Structural geometry inputs like `Polygon.points` and `Path.commands` are declaration-time only and cannot be animated dynamically frame-by-frame.~~ Both now support timed assignments with path morphing.

---

## 17. CLI Commands

**Unified flat `animatix render [INPUT] [-o OUT]`** routes by `--format <mp4|webm|mov|png|webp|jpg|gif|html|srt|vtt|m4a|frames>` or the `-o` extension/directory. Passing a directory resolves `<dir>/main.amx` (or the single `.amx` in `<dir>` / `<dir>/scenes/`). When `-o` is omitted, output is derived beside the input file (`<input_dir>/<stem>.mp4`, `<stem>.png` or `<stem>_<t>s.png` with `--at`, `<stem>.gif` + `<stem>_poster.png` with `--preset article-gif`). Video export and audio mixing use the `ffmpeg` CLI sidecar (PNG, WebP, and GIF work without `ffmpeg`; run `animatix doctor --install` if needed):

| Flag | Default | Behavior |
|------|---------|----------|
| `--at <TIME>` | `0s` (image) | Unified timestamp (`1.5`, `1.5s`, `400ms`) for still PNG/WebP/JPG exports |
| `--duration` | *auto* | Omit to use timeline length + hold |
| `--hold <auto\|TIME>` | `auto` (`1.0s` single-scene, `0.0s` multi-scene) | Trailing hold; ignored when `--duration` is set |
| `--fps` | 30 (video), 15 (GIF) | Output framerate |
| `--width` / `--height` | Authored canvas, else 1280×720 (image/video), 640×360 (GIF) | Output pixels. One explicit axis derives the other from the canvas ratio. |
| `--preset` | *none* | Named preset: `720p30`, `1080p30`, `1080p60`, `4k30`, `shorts-1080p`, `square-1080p`, `article-gif`; automatically syncs logical `--canvas` when aspect orientation differs and `--canvas` is not explicitly set |
| `--codec` | `auto` | Video encoder: `auto`, `libx264`, `h264_nvenc`, `h264_vaapi`, `vp9`, or `prores_4444` (aliases `prores4444`, `prores`) |
| `--encode-speed` | `medium` | H.264 encoder speed (`ultrafast`..`veryslow`) |
| `--transparent` | *off* | Render with a transparent alpha background (`webm`, `mov`, `png`, `webp`, `gif`, `frames`; exits with code 2 on opaque-only targets) |
| `--incremental[=MODE]` | `auto` | Chapter cache mode: `auto` (default for multi-scene MP4), `always` (bare `--incremental`), or `never` |
| `--scene NAME` | whole composition | Export one named chapter (video) |
| `--no-audio` | include audio | Omit the audio track (video) |

**Export presets:** CLI and GUI share the named `ExportPreset` set. A document can
also declare `config { export_preset: "1080p30" }`; CLI export uses it
when no explicit `--preset` flag is provided. Explicit output dimensions
take precedence over the preset's dimensions. A different output aspect ratio
fits the logical canvas inside the frame with centered black padding, or transparent padding when `--transparent` is set (except
when `--preset` automatically syncs the logical canvas for portrait/square
presets). GUI export defaults to the canvas and lets you unlock the output aspect
ratio. Web playback adapts raster pixels to the displayed element and device
pixel ratio.

**Runtime validation:** Final image, video, and GIF exports reject any error
reported while evaluating their frames, including either side of a scene
transition. A failed render does not replace an existing destination. Preview
and visual audit can still inspect a frame with recoverable modifier errors.

**Auto-duration:** If `--duration` is omitted, the CLI builds the timeline, reads `Timeline::duration_seconds()` (the latest track, background, child-order, camera, or finite local invocation endpoint), and adds a trailing hold (configurable via `--hold`, default **`auto`**: `1.0s` for single-scene, `0.0s` for multi-scene). This prevents single-scene exports from cutting off bluntly at the last animation's end frame.

```bash
# Export full timeline + auto hold (sibling out.gif when -o is omitted with --preset article-gif)
animatix render examples/showcase/bezier-casteljau.amx -o out.gif

# Export with a 2-second trailing hold
animatix render examples/showcase/bezier-casteljau.amx -o out.gif --hold 2.0

# Export explicit 3-second slice (hold is ignored when --duration is set)
animatix render examples/showcase/bezier-casteljau.amx -o out.gif --duration 3.0
```

**Build-time overrides (`--set`, `--vars-file`, `--inputs`) and `animatix render --data`.**
`render`, `check`, `storyboard`, and `audit` accept a repeatable `--set NAME=VALUE`
and an optional `--vars-file <PATH>` (alias `--inputs <PATH>`, JSON object) that
seed build-time variables and validate against `config { inputs: { ... } }` when
declared:

```bash
animatix render reports/bar.amx --at 0s --set title="Q3 Revenue" --set rows="{4, 9, 6}" -o q3.png
animatix render reports/bar.amx --vars-file q3.json --set title="Q3 Final" -o q3.png
```

The value is parsed as an Animatix expression — the same grammar the file uses —
so tuples, lists, colors and numbers all work, not just strings. A `let NAME = …`
in the file is the template's **default**: an override shadows it, and the
override reaches properties that resolve during the walk. When both are passed,
`--vars-file` is loaded first and explicit `--set` flags take precedence.
Overrides apply to both single-scene programs and multi-scene compositions
(including cross-file imported scenes and carry-state rebuilds), with each scene
built in its own isolated environment.

For multi-variant production, `animatix render <INPUT> --data <FILE.json|FILE.csv> -o <TEMPLATE>`
ingests a JSON array (or `{"items": [...]}`) or RFC-4180 CSV table, validates every
row against `config { inputs: { ... } }` (`--out-bounds <reject|clamp>`), expands
path-safe output templates (`{index}`, `{index:04}`, `{id}`, `{stem}`, `{ext}`,
`{<input_name>}`), supports `--dry-run`, `--retries <N>`, `--resume` (SHA-256
source + effective-parameter + render-config fingerprint skip), graceful
`SIGINT`/`SIGTERM` cancellation, and writes atomic per-item provenance to
`batch-manifest.json` (`--manifest` / `--resume`).

**Parallel rendering:** Video and GIF exports render frames in parallel using all available CPU cores. Each thread gets its own GPU context and a cloned Timeline, then renders a chunk of frames. Encoding (GIF quantization / video muxing) remains sequential to preserve frame order and codec state. Video export writes both streams to the same container using the FFmpeg CLI sidecar. CLI and GUI warn when the selected duration cuts off known audio or caption content.

**WebM output:** Use the `--codec vp9` flag and a `.webm` output extension to export in WebM format with VP9 video and Opus audio. When `--codec auto` (default) is combined with a `.webm` output path, VP9 is auto-selected. Audio segments are muxed using `libopus` instead of `aac` for WebM output.

```bash
# Export to WebM with VP9
animatix render examples/learn/quiet-carriage.amx -o out.webm --codec vp9

# Auto-detect WebM from output extension (auto-selects VP9)
animatix render examples/learn/quiet-carriage.amx -o out.webm

# WebM with custom resolution and framerate
animatix render crates/animatix-web/tests/fixtures/amx/composition/14_multiscene.amx --width 960 --height 540 --fps 24 -o out.webm
```

```bash
# Low-FPS quick preview
animatix render examples/learn/quiet-carriage.amx -o out.gif --fps 10
```

**Transparent / alpha export (`--transparent`):** Preserves the scene's uncomposited alpha channel (clearing the canvas and any aspect-ratio padding to transparent instead of the theme background) across single scenes and multi-scene transitions. Supported targets are `.webm` (VP9 `yuva420p`), `.mov` (Apple ProRes 4444 `prores_ks` `yuva444p10le`, auto-selected when `--codec auto` is paired with `--transparent`), `.png`, `.webp`, `.gif` (1-bit transparent index with `DisposalMethod::Background`, plus transparent non-JPEG `--poster` frames), and `--format frames` (`png` or `webp`). Passing `--transparent` with opaque-only formats (`.mp4`, `.jpg`) or H.264 codecs exits with status code `2`.

```bash
# Transparent WebM (VP9 yuva420p) or MOV overlay (ProRes 4444 yuva444p10le)
animatix render overlay.amx -o overlay.webm --transparent
animatix render overlay.amx -o overlay.mov --transparent
```

**Image export (`animatix render --at <TIME> -o <file.png|webp|jpg>`):** Renders a single frame at `--at` (default `0s`). No trailing hold or parallelization applies. Use `--grayscale` to convert the final rendered RGB image to grayscale while preserving alpha; this works for single scenes and for the final composite of multi-scene compositions and transitions. Without the flag, image colors are unchanged. PNG, WebP, and JPG output are supported.

```bash
animatix render demo.amx --at 2s --grayscale -o frame.webp
```

**Frames, subtitles, audio, and HTML embeds:** Route directly through `animatix render`:
- Frames sequence: `animatix render demo.amx -o frames_dir/` or `--format frames` (with `--frame-format <png|webp>`, `--start`, `--end`, `--include-end`, `--pattern`, `--resume`, `--manifest`; overwrites cleanly by default).
- Subtitles: `animatix render scene.amx -o captions.srt` (or `.vtt`).
- Mixed audio only: `animatix render scene.amx -o audio.m4a`.
- Interactive HTML embed: `animatix render scene.amx -o embed.html`.

**Storyboard contact sheet (`animatix storyboard [INPUT] [-o OUT]`):** Renders keyframe beats and the resting frame into a single multi-panel contact sheet grid (PNG/WebP) for visual inspection, scene reviews, and AI agent feedback loops. Use `--mode <beats|plan|animatic|interactive|cuts>` (auto-inferred when omitted: `-o *.html` selects `animatic`, `--compare <BEFORE>` selects comparison PNG, otherwise `beats`). Automatically samples keyframe cues and the final resting frame, or accepts custom timestamps via `--at` (comma-separated, e.g. `--at 0,1.5s,3s`). Use `--mode cuts --scene SCENE` to inspect the scheduled handoff leaving a named scene; omit `--scene` with `--mode cuts` to inspect all chapter cuts. Accepts `--cols`, `--tile-width`, `--tile-height`, and `--max-frames`.

When a scene has no interior keyframes, automatic sampling spans the full playback duration. It includes the opening and rest and spreads the available tiles over different interior views. Consecutive identical tiles collapse, so a static scene produces one resting tile. With `--max-frames 1` the sheet shows the rest alone. Explicit `--at` retains every requested timestamp.

Use `animatix storyboard film.amx --mode interactive --fps 20 -o review.html` to inspect continuous movement. The CLI samples the entire document, including transitions and the exact last frame, and writes a self-contained HTML file. It supports scrubbing, frame stepping, looping, camera measurements and source inspection. Interactive sampling defaults to 20 fps and accepts 1–1000 fps.

For an entire composition, `animatix storyboard film.amx --mode cuts --fps 24 -o cuts.png` shows each chapter boundary in playback order. Each boundary row pairs the last output frame of the outgoing chapter on the left with the first output frame of the incoming chapter on the right. A timed transition shows its actual blend at that frame. The remaining tiles show the middle frame of each chapter. Each tile fits the full canvas at its original aspect ratio. Headers identify the chapter, global time and zero-based frame number. Sampling defaults to 30 FPS and includes the delivery hold. Set `--hold` to match a different delivery hold, or use `--hold 0` to stop at the authored duration. Chapters shorter than a frame can have no sample on that grid and are skipped. A composition with one sampled chapter produces one midpoint. Use the same FPS as the delivery video.

**GUI Preview Audio:** The `animatix-gui` preview panel plays audio segments from `Audio` actors in sync with the timeline during playback. Audio files are decoded via `rodio` and cached in memory. Playback automatically starts, seeks, and pauses in sync with the timeline controller. Missing or unplayable audio files produce a warning but do not block preview.

### Verification & Multi-Scene Export

| Command | Role |
|---------|------|
| `animatix check [PATHS...]` | Build/type/diagnostic gate (auto-discovers cascading `animatix.toml` `[lint]`) |
| `animatix audit [INPUT]` | Structure, pixel, typography, and timing validation (`--format text\|brief\|json\|facts`, zero default `.animatix-runs/`) — see [`audit.md`](audit.md) |
| `animatix init [DIR]` | Scaffold a project (`--template minimal\|article\|explainer\|algorithm\|architecture\|code\|derivation\|metrics\|mechanism-3d\|shorts\|square\|narrated\|launch` or `--from <SCRIPT.md>`, optional `--theme`, `--appearance`) |
| `animatix fmt [PATHS...] [--check]` | Format `.amx` source in place (always 2-space indent) |
| `animatix eject std/<module>` | Copy a built-in virtual `std/*` module (`layout`, `diagram`, `media`, `fx`) into the project for local editing |
| `animatix spec [QUERY...]` | Query or search the 8 binary-embedded DSL spec topics, `std/*` modules, or symbols (`--list [TOPIC]`, `--full`, `--filter <QUERY>`; defaults to `syntax-card`) |
| `animatix mcp` | Run the stdio MCP server (`--print-config [--format toml]`, `--headless`, `--studio-only`) |
| `animatix storyboard [INPUT]` | Contact sheet (`--mode beats\|plan\|animatic\|interactive\|cuts`) |
| `animatix render <INPUT> --data <FILE>` | Local JSON/CSV batch render queue with upfront schema validation, `--dry-run`, `--fail-fast`, and opt-in `--resume` / `--manifest` |
| `animatix doctor [--format text\|json]` | Diagnose environment and manage FFmpeg sidecar (`--install`, `--reinstall`, `--remove`, `-y`) |
| `cargo xtask baseline <file>` | PNG snapshot regression check |

Multi-scene compositions use the same export flags with `Composition::global_duration_s` auto-duration. Use `animatix render <file> --scene NAME -o chapter.mp4` (qualified as `intro::Title` for imported scenes; list scheduled names via `animatix audit INPUT --format facts`) to export one chapter with its incoming transition and mixed audio. See [§18 Multi-Scene Composition](#18-multi-scene-composition) for composition rules.

---

## 18. Multi-Scene Composition

> **Status:** Parser, composition engine, CLI export, transition blending, cross-file scene composition, GUI scene navigation and composition scene tracks are shipped. Scene editing is source-only in the workbench.

### Composition Invariants

The composition builder uses the following rules.

1. **`play` placement.** Place `play` at the top level of a scene body.
   The builder ignores `play` inside a keyframe. A preceding sibling keyframe
   does not schedule the transition. A transition overlaps the end of the
   outgoing scene by its configured duration. A standalone time header immediately
   before `play` contributes to the inferred outgoing duration. If that header
   matches neither the resolved scene end nor the start of the transition overlap,
   the builder reports the marker time and the scene end. For an
   exact cut at 4 seconds, set the outgoing scene's duration to 4 and use a cut.
2. **Config scope.** A `config` block inside a scene applies to that scene;
   a file-level `config` (before the first scene) is the file prelude. For
**cross-file scenes** (`import "file.amx" as alias` + `play alias::Scene`),
   the entry's shared prelude is prepended to the imported scene's own
   prelude — so theme imports and colorscheme declarations from the entry
   apply — and an explicit `duration:` is read from either config.
3. **Duration precedence.** Per scene: explicit `duration:` (scene-block
   config, then file-level config for cross-file scenes) → keyframe-derived
   inference → a floor of the incoming transition's duration (so a scene is
   never shorter than its own entrance).

Inspect the resolved scene graph by reading `target.scenes` from
`animatix audit <file> --format facts`.

### Scene Declarations

Scenes are declared using `# SceneName` at the top level:

```animatix
# Intro
title: Text, text: "Welcome"

#1s
fade_in(target: title, duration: 500ms)
```

### Transitions

The `play` statement defines the successor scene and transition:

```animatix
# Intro
title: Text, text: "Welcome"

#1s
fade_in(target: title, duration: 500ms)

play Diagram [fade, 300ms]

# Diagram
graph: Rect, size: (400, 400)
```

**Supported transitions (14):** `cut`, `fade`, `dip`, `wipe_left`, `wipe_right`, `wipe_up`, `wipe_down`, `push_left`, `push_right`, `push_up`, `push_down`, `iris`, `clock_wipe`, `zoom_through`. Transition blending uses a dual offscreen render path with the `TransitionCompositor` WGSL shader. `shared_id` is a cross-scene shared-element (FLIP) overlay, not a `play` transition id.

### Per-Scene Configuration

A scene may contain its own `config` block after the scene declaration. Scene-scoped keys (`theme`, `appearance`, `duration`) override the prelude; composition-scoped keys (`canvas_size`) are ignored with a warning. See [Config Merge Semantics](#config-merge-semantics) below.

**Position inside the scene does not matter.** A `config` block configures its
scene whether it is the first statement after the header or the last, and several
blocks in one scene merge. This was not always so: promotion used to require the
scene to still be empty, so writing an `import` — which belongs to the file, not
to a keyframe — in front of the block silently demoted it into the scene body,
and the scene lost its `duration` (the composition then inferred one from
keyframe spans, which is what the player wraps its clock on).

```animatix
# Intro
config { theme: "studio" }
title: Text, text: "Welcome"
```

> `import` is file-level. One written *inside* a scene is ignored by the build —
> put it above the first `# Scene` header, in the shared prelude.

### Shared Prelude

File-level imports, `let` bindings and `config` before the first scene are shared across named scenes. An unaliased import contributes its declarations in source order. Use `pub let` when the value should also be visible through a module alias.

```animatix
import "./theme.amx" as theme
pub let accent = theme::accent

config { canvas_size: (1280, 720) }

# Intro
title: Text, text: "Welcome", color: accent

# Diagram
graph: Rect, size: (400, 400)
```

### Cross-File Scene Composition

Scenes defined in imported files can be composed across modules using aliased imports:

```animatix
// effects.amx
# FadeIn
title: Text, text: "Welcome"
fade_in(target: title, duration: 500ms)

# WipeTransition
content: Rect, size: (400, 400)
```

```animatix
// main.amx
import "effects.amx" as effects

# Intro
title: Text, text: "Hello"
#1s
fade_out(target: title, duration: 300ms)
play effects::FadeIn [fade, 300ms]

# Diagram
graph: Rect, size: (200, 200)
play effects::WipeTransition [wipe_right, 500ms]
```

Cross-file scenes are referenced as `alias::SceneName` in `play` statements. Each imported scene retains its own file's prelude (shared components, `let` values, config) for timeline compilation.

- Non-aliased imports (`import "file.amx"`) still flatten their scenes into the current file (backward compatible).
- Scene-scoped config keys (`theme`, `appearance`, `duration`) in the imported file apply to its scenes.

### Config Merge Semantics

When both the shared prelude and a scene define `config` blocks, the **scene-level config takes precedence** for scene-scoped keys. The prelude provides base defaults; scene config overrides them.

```animatix
config { canvas: (1280, 720), theme: "studio" }

# Intro
config { theme: "paper" }  // overrides prelude theme
// Intro inherits the prelude canvas and selects its own theme.

# Diagram
// This scene inherits the canvas and theme from the prelude.
```

**Config key scopes:**

| Key | Scope | Scene override? | Notes |
|-----|-------|----------------|-------|
| `canvas_size` | Composition | ❌ No | Logical width and height as positive integer literals. Defaults to `(1920, 1080)`. Set once in the top-level config. |
| `canvas` | Composition | ❌ No | Short alias for `canvas_size`. Logical width and height as positive integer literals; declare either `canvas` or `canvas_size` at most once in the top-level config. |
| `font_files` | Program | ❌ No | Ordered project font files, resolved before any text is shaped. Later files take precedence over earlier faces of the same family. |
| `font_files_only` | Program | ❌ No | Restricts font resolution to the declared project font files. |
| `accent` | Scene | ✅ Yes | Override the active theme's primary accent color (`theme.color.accent` and syntax highlight palette). Scene-level overrides prelude. |
| `accent_2` | Scene | ✅ Yes | Override the active theme's secondary accent color (`theme.color.accent_2` and syntax highlight palette). Scene-level overrides prelude. |
| `appearance` | Scene | ✅ Yes | Polarity for the active theme (`dark`, `light`, or `auto`). Scene-level overrides prelude. |
| `bg` | Scene | ✅ Yes | Scene background color (e.g. `#202c39`). Scene-level overrides prelude. |
| `ease` | Scene | ✅ Yes | Default easing curve for animations in this scene (e.g. `in_out`, `out`). Scene-level overrides prelude. |
| `style` | Scene | ✅ Yes | Selects `"editorial"`, `"compact"`, `"math-explainer"`, or `"default"`. |
| `tail` | Scene | ✅ Yes | Extra hold time appended after the scene's last animation finishes. Scene-level overrides prelude. |
| `theme` | Scene | ✅ Yes | Selects a bipolar theme (built-in `"studio"`, `"paper"`, `"chalk"`, `"blueprint"`, or a custom theme from `animatix.toml` / `themes/*.toml`). Scene-level overrides prelude. |
| `render_style` | Scene | ✅ Yes | Selects the default vector stylization preset (`none`, `sketch`, `risograph`, `blueprint`, `ink`, or `chalk`). Inherited by stroke-path actors and overridable per `Group` or actor. |
| `duration` | Scene | ✅ Yes | Scene-only; sets explicit scene duration (overrides keyframe-inferred duration). A timeline never plays past it: keyframes beyond it are unreachable, and the build warns with `duration-shorter-than-content`. |
| `inputs` | Composition | ❌ No | Typed work-level parameter schema (`num`, `int`, `bool`, `str`, `color`, `enum`, `vec2`, `vec3`, `list`, `object`) with optional `default`, numeric `min`/`max` bounds, `options`, and `description`; validated across single- and multi-scene builds on CLI (`--set`, `--vars-file`, `--inputs`, `animatix render --data`), GUI, and Web (`data-vars` / `setVars()`). |
| `runtime_inputs` | Scene | ✅ Yes | Single-scene only; a brace-list of names that callers may override with finite numbers during frame evaluation. Runtime overrides are read-only and take precedence over global tracks and `always` assignments, while closure parameters and local `let` bindings still shadow them; clearing restores the frame's authored value. Direct use in a build-time `let`, branch/loop selector, actor property, or static config value is an error because those values are fixed during compilation. |
| `export_preset` | Composition | ❌ No | Preset name the CLI video/GIF paths pick up (e.g. `"1080p30"`); set once in the prelude. |
| `bpm` | Scene | ✅ Yes | Tempo in beats per minute. Resolves beat keyframe stamps (`#2b`, `#4b`) to milliseconds (modifier brackets use `s`/`ms`, not beats); absent, beats run at 120 bpm. |
| `seamless_loop` | Scene | ✅ Yes | Declares that the scene is replayed end-to-start. The build then samples every keyframed property at the first and last frame and warns with `loop-not-seamless` when a value does not wrap — the scene camera's three axes included, since they live outside the actor tracks. Values driven by `always` blocks or plot `func` transitions are frame-time computations, not keyframes, so v1 cannot see them and does not lint them. |
| `transition` | Composition | ❌ No | Default scene-to-scene transition for bare `play Next` statements (e.g. `cut`, `dip`, `fade`, `wipe_left`, `push_left`). Bare `play` defaults to `cut` when unset; explicit `play Next [...]` always overrides. |
| `transition_duration` | Composition | ❌ No | Default duration for the composition's `transition` (e.g. `600ms`); when omitted, uses the transition's built-in default duration. |

**Merge rules:**
- The shared prelude statements are prepended to every scene's body before timeline compilation.
- Scene-scoped keys such as `theme`, `appearance`, `style`, and `duration` override the prelude.
- Composition-scoped keys (`canvas_size`) are inherited from the prelude only; scene-level overrides produce a warning and are ignored.
- Properties present only in the prelude are inherited by all scenes.
- Properties present only in a scene's config apply only to that scene.

### Single-scene files

Files without `# SceneName` declarations are single-scene files. They use the same callable and plan syntax, with one implicit scene body; the timeline builder follows the single-timeline path. Call-site timing modifiers (`fade_in(card) [400ms, out]`) are supported. The old verb-first action syntax is removed and rejected by the parser.

### CLI Export

Multi-scene compositions are automatically detected and routed via `BuildTarget`. All export commands (`video`, `gif`, `image`) work identically for both single-scene and multi-scene files.

### Current Limitations

- **Multiple `play` targets** — a scene may have only one `play` statement; additional `play` statements emit a warning and are ignored.

---

## 19. Scene Persistence

> **Status:** Fully implemented. `persist` and `remove` are timeline callables carried across scene transitions via the CarryBag mechanism.

Actors can persist across scene transitions using the `persist` and `remove` callables.

### Syntax

```animatix
persist(targets: {actor1, actor2})
remove(targets: {actor1, actor2}, duration: 500ms)
persist(target: camera)
remove(target: camera)
```

### Semantics

- `persist` marks an actor to be carried into the next scene at its final state (position, size, color, opacity, etc.).
- `remove` fades out the actor over an optional duration and clears its persistence flag, preventing further carry.
- Persisted actors appear in the next scene at their final state; if the next scene re-declares the same label, it morphs from the carried state.
- Persistence is **sticky**: once an actor is persisted, it propagates through every subsequent scene automatically until an explicit `remove`.
- Persisting a container carries its entire subtree (all children) automatically.
- `persist(target: camera)` carries the scene camera instead of an actor — see [Camera Carry](#camera-carry).

### Examples

```animatix
config { theme: "studio", canvas: (1280, 720) }

# Intro
title: Text, text: "Welcome", font_size: 48, at: (640, 200)
badge: Ellipse, size: (60, 60), at: (100, 100), color: accent.primary

#1s
persist(targets: {title, badge})

#2s
play Main [fade, 500ms]

# Main
// title and badge are carried from Intro
#0s
title.text = "Main Scene" [800ms]

#3s
remove(target: badge, duration: 1s)

#4s
play Outro [fade, 500ms]

# Outro
// title still here (carried from Main), badge was removed
#0s
title.text = "The End" [800ms]

#2s
remove(target: title, duration: 1s)
```

### Auto-Color Carry

When an actor uses `color: auto`, its auto-color slot is preserved across the carry. The actor keeps the same auto-cycle color in the destination scene even if the themes differ.

### Camera Carry

`persist(target: camera)` carries the scene camera rather than an actor. It exists because a
scene that ends mid-push-in otherwise hands the next scene an identity camera, and
the transform snaps back at the boundary.

```animatix
# Intro
#1s
camera.zoom = 1.4 [1s, ease: ease_out]
persist(target: camera)

#2s
play Main [fade, 500ms]

# Main
// Starts at 1.4x: the push continues instead of resetting.
```

- The camera owns no track, so the carry is three numbers — `pan`, `zoom` and
  `spin` — sampled where the source scene ends, not a snapshot of keyframes.
- They are seeded at `t = 0` of the receiving scene, so that scene's own
  `camera.*` writes still take over from their own stamps.
- Axes already at identity are skipped, so a scene that inherits nothing never
  enters the per-frame camera path.
- The carry is sticky like any other persisted target: a scene that never
  mentions the camera keeps handing it on. `remove(target: camera)` ends the chain — it
  clears the flag without fading, since the camera has no opacity (an explicit
  `duration:` parameter is ignored, with a `PersistIgnoresDuration` warning).
- The camera is a reserved target, exactly like `camera.zoom` on the left of an
  assignment: it is never a declared actor, so `persist(target: camera)` needs no label
  and writes no track. Each scene carries its own camera flag.

### Layout-Managed Children

Actors managed by layout containers (e.g. children of `Row`, `Col`, `Stack`) have their world-space position resolved at the scene exit time. The carried actor is re-rooted to its absolute world position in the destination scene, decoupling it from the source layout.

To carry layout-managed children, persist their **container**, not the individual children:

```animatix
row: Row, at: (640, 360), gap: 20 {
    a: Rect, size: (80, 80)
    b: Rect, size: (80, 80)
}

#1s
persist(target: row)  // carries row + a + b together
```

### Warnings

| Code | Meaning |
|------|---------|
| `PersistIgnoresDuration` | `persist` or camera `remove` was given a duration (ignored for these targets) |
| `PersistLayoutManagedChild` | `persist(target: ...)` targets a layout-managed leaf child directly (persist the container instead) |
| `PersistTargetNotCarried` | `persist` used in the last scene or a single-scene file (no successor to receive the carry) |
| `CarryAmbiguousPredecessor` | Scene has multiple predecessors in the play graph (only walk-order predecessor is used) |
| `PersistAfterRemove` | `persist` follows `remove` for the same actor in the same scene |

---

## 20. Wave 1–4 Semantics (Implemented)

The Delightful Animation & Kinetic Design plan landed in four
waves. This section states the
author-facing semantics that are now part of the language.

| Wave | Semantics | Authoring surface |
|------|-----------|-------------------|
| 1 — Channels & high-ROI | Text gradient fills; feathered wipes and push transitions; spatial/radial stagger; camera parallax | `fill_gradient`, `gradient_extend`, `gradient_space` on text-like actors; `play ... [wipe_* \| push_*, duration]`; `stagger [each: 40ms, from: center \| top_left \| (x, y), metric: euclidean \| manhattan]`; `parallax: F32` |
| 2 — Topology & typography | Post-layout orthogonal connectors; split-text reveals; pre-baked rolling counters; standard card/boundary components | `Connector` (`routing: straight \| elbow \| curved`); `reveal_in(target: ..., by: char \| word \| line, stagger: ...)`; `Counter`; layout components |
| 3 — Materials & 2.5D | Native analytic Gaussian shadows; 2.5D perspective tilt; closed-loop idle micro-motion | `shadow` (`(offset_x, offset_y, blur, spread)`), `shadow_color`; `rotate`, `rotate`, `perspective`; `idle: float \| breath` |
| 4 — Camera & continuity | Camera framing; shared-element FLIP overlay; spring handoff with initial velocity; interactive step pauses | `camera.focus = actor [padding: N]`; `shared_id: "key"` selects elements for a FLIP overlay; `spring_v0(damping, frequency, v0)`; `#step N` |

Semantics that are easy to miss:

- **Everything is build-time synthetic where possible.** Spatial stagger order,
  idle tracks, and path-following moves are expanded into keyframes at build
  time. Split-text reveals use the shaped text for the sampled frame. Both paths
  support stateless scrubbing and parallel export.
- **`shared_id` is not a transition.** It matches actors with the same non-empty
  `shared_id` across the two scenes of any `play` transition and draws a
  floating FLIP overlay. Shared parts follow the outgoing paint order within
  the overlay. Matching vector paths or rounded surfaces with identical local
  geometry and paint draw once at the interpolated transform and opacity.
  Matched text draws once at the interpolated transform
  and opacity. Compatible glyph outlines and line breaks also interpolate
  font size and the local text anchor. At the midpoint, the title takes its
  content and styling from the incoming scene. A different incoming title
  can set `shared_text_transition: fade_through` for a short fade out and
  in around the handoff.
- **`#step N` adds a pause point, not a keyframe.** The timeline records it in
  `pause_points` so the player can stop there; it does not change timing.
- **Text gradients use the same gradient values as shapes.** `linear(...)`,
  `radial(...)`, and `sweep(...)` apply to text-like actors; `gradient_space`
  still defaults to `oklab`.

---

## 21. Interactive Poses & Dual-Clock `τ` Semantics (Track C)

Contextual interaction statements keep `pose` and `on` as contextual keywords
(usable as normal identifiers elsewhere):

```amx
pose mode = idle {
    idle { card.opacity = 0.6 }
    active { card.opacity = 1.0 }
}

on click(card) {
    if mode == idle {
        mode = active [200ms]
    } else {
        mode = idle [200ms]
    }
}
```

- **Supported `on` events:** `click`, `pointer_enter`, `pointer_leave`.
- **Dual-clock (`t` vs `τ`):** The timeline clock `t` drives scripted keyframes
  and playback; the independent interaction clock `τ` (`tau_ms`) drives smooth
  `pose` transitions even while `t` is paused. Rapid mid-transition retargeting
  (`A -> B -> C` or `A -> B -> A`) blends from normalized `from_weights` with
  zero visual snap.
- **Layer 6.5 evaluation:** Pose overrides apply after Layer 6 (`always`)
  modifiers. Scenes with `pose` declarations set `NEEDS_FRAME_ENV` even when no
  `always` block is present.
- **Pointer input (`pointer.{x,y,down}`):** Injected into the frame environment
  only when no user actor is named `pointer`.
- **Component hygiene:** `pose` names and `on` targets/bodies are rewritten
  during component expansion so multiple instances stay isolated.
- **0-`rAF` idle settling:** `FrameDeps` tracks `READS_POINTER`, `HAS_POSE`,
  `HAS_TIME_EXPR`, and `IS_IDLE_WHEN_PAUSED`; `<amx-player>` stops scheduling
  `requestAnimationFrame` when paused and idle.

---

## Appendix A: Source Formatting Specification

> Scope: serializer output (`animatix::to_source`), including retained semantic source-edit APIs. The workbench does not expose inspector write-back.
> Goal: deterministic, readable `.amx` source that matches hand-authored style.

### A.1 General Principles

1. **Consistency** — Re-serializing already-formatted code produces byte-identical output.
2. **Readability** — Vertical space separates logical units; horizontal space is conserved.
3. **Determinism** — Formatting is entirely structural; no width heuristics or line-length limits.

### A.2 Indentation

| Item | Value |
|---|---|
| Indent unit | 2 spaces (U+0020) |
| Tab characters | Never emitted |
| Increase | One level per nested block or child list |
| Decrease | One level when closing a block or child list |

### A.3 Top-Level Layout

- Each **top-level** statement is separated by **one blank line** (`\n\n`).
- Inside a block (e.g. `sequence { … }`) statements are separated by a **single newline** (`\n`) only.
- Keyframe blocks (`#2s`, `#+500ms`) are top-level statements, so they are separated by blank lines from neighbours.

### A.4 Actor Declarations

**Without children (flat):**
```animatix
label: Type, prop1: value1, prop2: value2 [mod1, mod2]
```
- Label and type are separated by `: ` (colon + space).
- Properties are comma-separated on the **same line**.
- Modifiers follow properties in `[…]` brackets.
- No trailing comma after the last property.

**With children (container):**
```animatix
label: Type, prop1: value1 {
  child1: Type, prop1: value1
  child2: Type, prop2: value2
}
```
- All properties and modifiers stay on the **header line**.
- Opening `{` is preceded by a single space and follows the last modifier.
- Each child gets its **own line**, indented +1 level.
- Closing `}` gets its **own line** at the parent's indentation level.
- No trailing comma after the last child.

### A.5 Block Statements

```animatix
sequence {
  fade_in(target: a, duration: 400ms)
  fade_in(target: b, duration: 400ms)
}

stagger [100ms] {
  fade_in(target: label, duration: 400ms)
  fade_in(target: a, duration: 400ms)
}

if condition {
  then_stmt1
} else {
  else_stmt1
}
```

- Header stays on one line.
- Body statements each get their own line, indented +1 level.
- Closing brace on its own line at the parent's indentation level.
- `else` is separated from the closing `}` of `if` by a single space (no newline).

### A.6 Keyframe and Scene Blocks

```animatix
#2s
stmt1
stmt2

# SceneName
#0s
stmt1
stmt2

play NextScene [fade, 300ms]
```

- Time marker / scene name on its own line.
- Body statements each on their own line, **not indented**.
- A blank line separates consecutive keyframe / scene blocks at the top level.
- `play` appears at the scene body level on its own line.

### A.7 Comments and Expressions

- **Trailing comments** (`// comment`) are preserved with exactly **2 spaces** before `//`.
- Expressions are always emitted **inline**; they never contain newlines.
- `config` keeps its settings inline.

### A.8 Write-Back Pipeline

The GUI edits source text directly and rebuilds the scene. Its unused semantic AST-edit API has been retired. Explicit formatting uses `animatix_syntax::formatter`; it is not carried as editor layout state. The syntax crate's AST serialization API remains available to other tooling.


### Anonymous Actor Labels

Use `_:` (`_: Circle(20)`, `_: "label"`, `_: $$ x^2 $$`) to declare an anonymous actor without emitting an `unused-label` hint; array indexing (`_[0]:`) and `pub _:` are disallowed.

---

### Selectable Subtitle and Multi-Language Audio Tracks

`Captions` and `Audio` actors accept an optional `language` property (BCP-47 or ISO 639 tag such as `"en"`, `"en-US"`, `"zh-CN"`, `"ja"`) to author selectable container tracks and HTML player caption tracks directly from scene timing:

```animatix
bgm: Audio, source: "bgm.mp3", volume: 0.25, loop: true
voice_en: Audio, source: "narration_en.wav", language: "en"
voice_zh: Audio, source: "narration_zh.wav", language: "zh-CN"

#0s
  subs_en: Captions, language: "en", opacity: 0 {
    c_en: Cue, start: 0s, end: 2.5s, text: "Selectable soft subtitle track"
  }
  subs_zh: Captions, language: "zh-CN", opacity: 0 {
    c_zh: Cue, start: 0s, end: 2.5s, text: "可切换软字幕轨道"
  }
```

- **Soft-only vs. burned-in captions:** Setting `opacity: 0` on a `Captions` actor suppresses on-canvas burned-in glyph rendering while preserving all logical cues for sidecar export, container soft-subtitle streams, and HTML embed track pickers.
- **Subtitle track grouping & sidecar selection:** `Captions` actors that share a `language` tag (matched case-insensitively across scenes in a multi-scene composition) merge into one global subtitle stream; untagged `Captions` actors remain distinct by label. `animatix render scene.amx --track <label|language> -o out.vtt` (or `.srt`) selects either an exact actor label or a `language` tag.
- **Multi-language audio stream mixing:** When no `Audio` segment declares `language`, all segments mix into a single output audio stream. When one or more `Audio` segments declare `language`, each distinct language produces its own output audio stream (first-seen language marked `default`, tagged with normalized ISO 639-2 metadata such as `eng`, `zho`, `jpn`), and untagged background music or SFX beds (`language` omitted) automatically mix into every language stream across `.mp4`, `.mov`, `.webm`, and `.m4a` exports.
- **Container & HTML embed delivery:**
  - `.mp4` and `.mov` (including `--transparent` ProRes 4444 `.mov` and `--incremental` multi-scene `.mp4` assembly) mux `mov_text` soft subtitle streams and multi-stream AAC audio alongside chapter metadata.
  - `.webm` (including `--transparent` VP9 alpha `.webm`) muxes `webvtt` soft subtitle streams and multi-stream Opus audio.
  - `.html` (`animatix render scene.amx -o article.html`) emits an accessible subtitle track selector (`#amx-subtitle-select`) and live caption overlay synchronized to `<amx-player>` playback time whenever subtitle tracks are present.
  - Pass `--no-subtitles` to `animatix render` to omit embedded soft subtitle streams and the HTML embed subtitle picker while keeping audio and video streams intact.
