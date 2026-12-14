# Engine essentials

Match the installed engine spec and validate unfamiliar syntax with a small runnable sample first.

## Config & timing
- `config` accepts `canvas: (w, h)`, `bg: #hex`, `ease: in_out | out | in | linear`, and `tail: 1s`. Total duration auto-derives from the latest animation + `tail`; explicit `duration: 5` overrides when holding a static or `always` scene.
- Keyframes use `#0s`, `#+0.5s`, or `#>` / `#>0.5s` / `#>-0.2s` relative to the previous block's end.
- Block headers accept `[dur, ease]` defaults (`#>0.5s [0.8s, out]`), and timeline actions accept trailing `[dur, ease]` (`fade_in(card) [0.4s, out]`).
- A timed `.at` assignment names destination and duration at the **start** of travel.

## Two-section skeleton & visibility
- Declare delayed-entrance actors **before `#0s`** (hidden by default, no `opacity: 0` needed); declare first-frame-visible actors **inside `#0s`**.
- **Declaration order sets z-order (paint order):** delayed-entrance elements that must appear *above* an opaque `#0s` background card or plate must **not** be declared before `#0s` (they would paint behind the card and remain occluded after `fade_in`). Declare them **inside `#0s` after the card** with explicit `opacity: 0`, then reveal them later with `fade_in`.
- An entrance (`fade_in`, `wipe_in`, `draw_in`, `reveal_in`) or an explicit `opacity` reveals a hidden actor; an actor declared inside a keyframe is visible immediately.
- An explicit `opacity: 0` is a seed that an entrance lifts to `1.0`; any other authored opacity is where the actor settles.
- **Flat namespace in layout containers:** `Group`, `Row`, and `Col` share the scene-level flat namespace. Reusing the same child label (e.g. `bg` or `frame`) across two groups triggers `build:duplicate-label` and re-parents/empties the earlier group's child. Use unique labels (e.g. `card1_bg`, `card2_bg`) or encapsulate repeated blocks in a `component` (which has local scope).

## Tracks, shorthands & broadcasts
- **Variable tracks & compound assignments:** declare `let phase = 0`, then under `#0.5s` write `phase += pi [6s, in_out]` or `dot.at += (80, 0) [0.6s]`. Never use `+=`/`-=`/`*=` inside `always` — write a pure expression of `t`.
- **Round-trip (`yoyo`):** `[0.4s, out, yoyo]` or `[0.5s, out, hold: 0.1s, yoyo]` (`dur` is the full round trip; continuously interpolatable properties and variable tracks only).
- **Indexed actors & broadcasts:** declare indexed actors in a `for` loop (`for i in range(0, 3) { dot[i]: Rect, at: (40 + 40 * i, 90), size: (20, 20) }` or `for v, i in {"a", "b"} { ... }`), then target them with `dot[*].opacity = 1 [0.4s]` or `dot[0..=2].opacity = 0.25` (inclusive `..=`).
- **Multi-target calls:** pass an actor list (`fade_in({a, b}) [0.5s]`); user timeline functions whose first parameter is `Actor` auto-lift the same way (`soft_entrance({a, b}) [delay: 60ms]`).
- **Built-ins & constructors:** prefer `w`, `h`, `center`, `%` coordinates `(50%, 85%)`, `Circle(5%)` / `Rect((16%, 9%))` (root percentages use the canvas), positional constructors (`Text("...")`, `Rect((w, h))`, `Line(a, b)`, `Image("a.png")`), `with_alpha(color, 0)`, double-quoted interpolation `"{expr:.1}"`, and `above`/`below`/`left_of`/`right_of` + `gap`.
- Top-level `Rect`/`Ellipse`/`Circle` default to centered placement. For anchors, transformed positions, moving paint, or links, see [geometry and clearance](geometry-and-clearance.md).

## Readouts & external imagery
- Keep a value and unit in one text run when they can move together. If the unit must stay fixed as digits change, reserve room for the widest formatted value, anchor the unit at that boundary, and check both widest and narrowest poses on actual frames.
- For small delivery views, inspect the downsized render and simplify labels before shrinking font sizes.
- Use local, relative imagery only when it materially helps; keep occlusion, causal state, and live readouts editable and inspect actual contrast/compositing. If an image, tool, or format is unavailable, retain the same inference with native DSL and no broken reference.
