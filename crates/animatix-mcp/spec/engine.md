# Engine essentials

Match the installed engine spec and validate unfamiliar syntax with a small runnable sample first.

## Config keys

<!-- BEGIN GENERATED: config-keys -->
| Key | Scope | Value | Summary |
| --- | --- | --- | --- |
| `accent` | Scene | Color | Override the active theme's primary accent color (e.g. #ff5a36). |
| `accent_2` | Scene | Color | Override the active theme's secondary accent color. |
| `appearance` | Scene | Enum | Theme polarity (dark, light, or auto). |
| `bg` | Scene | Color | Scene background color (e.g. #202c39). |
| `bpm` | Scene | Number | Tempo that resolves beat stamps (`#2b`, `[4b]`) into time. |
| `canvas` | Composition | Size | Alias for `canvas_size`: logical canvas width and height; set once at the top level. |
| `canvas_size` | Composition | Size | Logical canvas width and height; set once at the top level. |
| `duration` | Scene | Number | Overrides the keyframe-inferred scene length; content past it never plays. |
| `ease` | Scene | Enum | Default easing curve for animations in this scene (e.g. in_out, out). |
| `export_preset` | Composition | Text | Export preset name the CLI video/GIF paths pick up (e.g. "1080p30"). |
| `font_files` | Program | Names | Ordered project font files |
| `font_files_only` | Program | Boolean | Use only the fonts declared by the project |
| `inputs` | Composition | Names | Typed work-level parameters (defaults, bounds, enums, and structured values) shared across scenes, CLI, GUI, and web. |
| `render_style` | Scene | Enum | Default vector render style (none, sketch, risograph, blueprint, ink, or chalk). |
| `runtime_inputs` | Scene | Names | Names of finite numeric values that may be overridden while evaluating a single-scene timeline. |
| `seamless_loop` | Scene | Boolean | Assert this scene is replayed as a loop; the build then checks the seam. |
| `style` | Scene | Enum | Scene style (default, editorial, compact, or math_explainer). |
| `tail` | Scene | Number | Extra hold time appended after the scene's last animation finishes. |
| `theme` | Scene | Text | Theme preset (built-in: studio, paper, chalk, blueprint, print-neutral; or a custom theme from animatix.toml / themes/*.toml). |
| `transition` | Composition | Enum | Default scene-to-scene transition for bare play statements (e.g. cut, dip, fade, wipe_left, push_left). |
| `transition_duration` | Composition | Number | Default duration for the composition's default scene-to-scene transition (e.g. 600ms). |
<!-- END GENERATED: config-keys -->

- **Vector `render_style` presets** (bare identifier, e.g. `render_style: sketch` — no quotes; applies to vector strokes/fills only, **not** `Text`/`Math`/`Code`; built-in themes default to `none`, custom TOML themes may set `default_render_style`):
  | Preset | Look | Default `boil_fps` |
  | --- | --- | --- |
  | `none` | Clean crisp vector (default) | `0` |
  | `sketch` | 2-pass rough hand-drawn + hachure + slight overshoot | `0` |
  | `risograph` | Soft roughness + dot fill + offset print register | `0` |
  | `blueprint` | Crisp `0` roughness + hachure + overshoot drafting ticks | `0` |
  | `ink` | Tapered brush + wash fill + subtle offset | `0` |
  | `chalk` | Chalk brush + rough hachure + live line boil | `6.0` |
- **Bare-ident enums & GIF hygiene:** `appearance`, `ease`, and `render_style` require bare identifiers (`appearance: dark`, `ease: spring_snappy`, `render_style: blueprint`). Named spring aliases are `spring_snappy`, `spring_smooth`, `spring_gentle`, and `spring_bouncy`. `chalk` enables `boil_fps: 6.0`, which disables static-frame caching and inflates GIF size—override `boil_fps: 0` on static shapes or export MP4.
- **Typed work-level `inputs` & CSV/JSON data-driven rendering:** declare parameterized inputs inside `config { inputs: { ... } }` using `name(type: ..., ...)` entries (`str`, `num`, `int`, `bool`, `color`, `enum`):
  ```animatix
  config {
    canvas: (1280, 720),
    inputs: {
      title(type: str, default: "Quarterly Revenue"),
      tier(type: enum, options: {"starter", "pro"}, default: "starter"),
      bars(type: int, min: 1, max: 4, default: 3)
    }
  }
  ```
  Run `animatix render scene.amx --data data.csv -o "out/{id}.png" --at 1.5s` (add `--dry-run` to validate CSV/JSON rows first).
- **Custom project fonts:** Bundle matching typefaces for stylized themes via `config { font_files: {"fonts/Brand.ttf"} }` (optionally `font_files_only: true`).
- **Export presets (`--preset`):** built-in presets are `720p30`, `1080p30`, `1080p60`, `4k30`, `shorts-1080p`, `square-1080p`, and `article-gif` (`960×540` @ 12 fps). When `--preset` has a different aspect orientation than the authored canvas and `--canvas` is not explicitly set, the CLI automatically syncs the logical canvas so responsive layouts reflow cleanly.
- **Dynamic & looping scenes:** layout containers (`Row`, `Col`, `Grid`, `Stack`) reflow automatically per container when children animate size, text, `Counter` values, or `swap`/`reorder` order; set `seamless_loop: true` so the build checks that start/end frames match cleanly.
- Total duration auto-derives from the latest animation + `tail`; explicit `duration: 5` overrides when holding a static or `always` scene.

## Keyframes, narration cues & timing
- Keyframes use `#0s`, `#+0.5s`, `#>` / `#>0.5s` / `#>-0.2s` relative to the previous block's end, beat stamps (`#2b` with `bpm`), or speech anchors (`#voice@marker`, `#voice["word"]`, `#voice@outro + 500ms:`).
- Block headers accept `[dur, ease]` defaults (`#>0.5s [0.8s, out]`), and timeline actions accept trailing `[dur, ease]` (`fade_in(card) [0.4s, out]`).
- A timed `.at` assignment names destination and duration at the **start** of travel.

## Two-section skeleton & visibility
- Declare delayed-entrance actors **before `#0s`** (hidden by default, no `opacity: 0` needed); declare first-frame-visible actors **inside `#0s`**.
- **Declaration order sets z-order (paint order):** delayed-entrance elements that must appear *above* an opaque `#0s` background card or plate must **not** be declared before `#0s` (they would paint behind the card and remain occluded after `fade_in`). Declare them **inside `#0s` after the card** with explicit `opacity: 0`, then reveal them later with `fade_in`.
- An entrance (`fade_in`, `wipe_in`, `draw_in`, `reveal_in`) or an explicit `opacity` reveals a hidden actor; an actor declared inside a keyframe is visible immediately.
- An explicit `opacity: 0` is a seed that an entrance lifts to `1.0`; any other authored opacity is where the actor settles.
- **Flat namespace in layout containers:** `Group`, `Row`, `Col`, `Grid`, `Stack`, and `Filter` share the scene-level flat namespace. Reusing the same child label (e.g. `bg` or `frame`) across two groups or filters triggers `build:duplicate-label` and re-parents the earlier child. Use unique labels (`card1_bg`, `card2_bg`) or encapsulate repeated blocks in a `component` (local scope).

## Tracks, shorthands, `evolve` & broadcasts
- **Variable tracks & compound assignments:** declare `let phase = 0`, then under `#0.5s` write `phase += pi [6s, in_out]` or `dot.at += (80, 0) [0.6s]`. Never use `+=`/`-=`/`*=` inside `always` — write a pure expression of `t`.
- **Stateful simulation (`evolve`):** for path-dependent physics, ODEs, or event-driven state machines that cannot be written as closed-form expressions of `t`, use a pre-baked fixed-timestep `evolve` block (omitting `duration`/`to` inherits `config { duration }`):
  ```animatix fragment
  evolve [dt: 1/240] {
    pub state theta = 1.4
    state omega = 0.0
    rk4 {
      d(theta) = omega
      d(omega) = -9.81 * sin(theta)
    }
  }
  ```
  `state`/`pub state` declarations must appear at the top; read-only `dt`, `t`, and `elapsed` are available inside. Use `rk4 { d(s) = expr }` for 4th-order ODEs (supports local `let`, piecewise `if/else`, and substep `t`), `verlet (q: v, ...) { d(v) = expr }` for symplectic kick-drift-kick integration, or imperative updates/collisions after the block. Actor properties cannot be written directly inside `evolve` — bind them via `always` or `:=`.
- **Round-trip (`yoyo`):** `[0.4s, out, yoyo]` or `[0.5s, out, hold: 0.1s, yoyo]` (`dur` is the full round trip; continuously interpolatable properties and variable tracks only).
- **Indexed actors & broadcasts:** declare indexed actors in a `for` loop (`for i in range(0, 3) { dot[i]: Rect, at: (40 + 40 * i, 90), size: (20, 20) }`), then target them with `dot[*].opacity = 1 [0.4s]` or `dot[0..=2].opacity = 0.25` (inclusive `..=`).
- **Multi-target calls:** pass an actor list (`fade_in({a, b}) [0.5s]`); user timeline functions whose first parameter is `Actor` auto-lift the same way.
- **Built-ins & constructors:** prefer `w`, `h`, `center`, `%` coordinates `(50%, 85%)`, `Circle(5%)` / `Rect((16%, 9%))`, positional constructors (`Text("...")`, `Rect((w, h))`, `Line(a, b)`, `Image("a.png")`), `with_alpha(color, 0)`, double-quoted interpolation `"{expr:.1}"`, and `above`/`below`/`left_of`/`right_of` + `gap`.

## Path tracking (`along:`), `Emitter` fields, `audio_band` & Space3D NPR outlines
- **Particle `Emitter` × `VectorField` coupling & seamless loops:** bind an `Emitter` to a prior `VectorField` via `field: graph.vf, field_mode: velocity | force, field_strength: 1.6` (declaration-time props). Always set explicit `motion: linear` when pure field trajectories are desired (omitting `motion` defaults to `particle_style: bubble` sinusoidal horizontal wobble), set `speed: 0` for exact `v(t) = s · F(p)` streamlines in `velocity` mode, note that `force` mode selects Velocity Verlet when `drag == 0` and unconditional exponential-drag midpoint when `drag > 0`, and set `prewarm: true` so looping scenes open in steady state at `#0s`.
- **Declarative path tracking:** bind any 2D actor to a `Path` actor or path-command list via `along: track, progress: 0.5, orient: true` (add `loop_path: true` to wrap progress modulo `1.0`). Animate `dot.progress = 1.0 [2s, in_out]`, or sample coordinates in expressions with `path_point(cmds, u)` and `path_angle(cmds, u)`.
- **Audio-reactive energy (`audio_band`):** sample deterministic 60 Hz 3-band energy in `[0, 1]` from an `Audio` actor using `audio_band(track, "bass" | "mid" | "high")` (or band indices `0` / `1` / `2`), e.g. `opacity: audio_band(track, "bass")` or inside `always`.
- **Space3D NPR silhouette & crease outlines:** set `silhouette_stroke: #112233`, `silhouette_width: 2.5`, and `crease: 42deg` on `Space3D` to draw crisp depth-discontinuity and normal-crease ink lines over 3D solids.

## Interactive `pose` state machines & `on` events
`pose` and `on` are contextual keywords (usable as normal identifiers elsewhere):
```animatix fragment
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
- **Dual-clock (`t` vs `τ`):** `pose` transitions run on the independent interaction clock `τ` even while timeline `t` is paused, blending smoothly across mid-transition retargets with zero snap and 0-`rAF` idle settlement in `<amx-player>`.
- **Pointer input:** `pointer.x`, `pointer.y`, and `pointer.down` are available in expressions when no user actor is named `pointer`.

## Readouts & external imagery
- Keep a value and unit in one text run when they can move together. If the unit must stay fixed as digits change, reserve room for the widest formatted value, anchor the unit at that boundary, and check both widest and narrowest poses on actual frames.
- For small delivery views, inspect the downsized render and simplify labels before shrinking font sizes.
- Use local, relative imagery only when it materially helps; keep occlusion, causal state, and live readouts editable and inspect actual contrast/compositing.
- **CAD conversion (`animatix convert`):** convert `.stl` (native binary/ASCII, zero external tools) or `.step`/`.stp` (via `freecadcmd` or `python3` + `cadquery-ocp`) to self-contained GLB 2.0: `animatix convert part.stl -o assets/part.glb --tolerance 0.1 --unit-scale 1.0 --emit-amx [scene.amx] --backend auto|freecad|ocp [--json]`. Core/WASM stay zero-B-Rep.

