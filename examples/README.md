# Animatix examples

All public AMX scenes, tutorials, interactive labs, reference specimens, and
Manim comparisons live in this directory and are indexed by
[`manifest.json`](manifest.json). Open them in the
[online Playground](https://amx.j4ger.dev/playground/) or run them directly with
the native CLI and workbench:

```sh
animatix-gui examples/learn/first-move.amx
animatix render examples/learn/insertion-sort.amx --at 7.6s -o frame.png
animatix check examples/showcase/wagon-wheel.amx --locale zh-Hans
```

See [the content architecture guide](../docs/content-catalog.md) for layout rules,
manifest ownership, and CI guardrails.

## Directory overview

- [`showcase/`](showcase/) — Complete multi-feature films and curated studies (`camera-lens.amx`, `double-pendulum.amx`, `fourier-sketchbook.amx`, `wagon-wheel.amx`, `three-shadows.amx`, `rain-umbrella.amx`, `torn-ticket.amx`, `quiet-carriage.amx`, `piston-stroke.amx`, `valve-cutaway.amx`, `responsive-story.amx`, `sci-color-field.amx`, `move-the-basis.amx`, `make-room.amx`, `when-waves-meet.amx`, `sideways-circle.amx`) plus Fluent [`locales/`](showcase/locales/).
- [`labs/`](labs/) — Interactive parameter micro-scenes (`micro-physics.amx`, `micro-formula.amx`, `micro-section.amx`, `micro-optics.amx`, `micro-sketch.amx`).
- [`learn/`](learn/) — Linear tutorials (`first-move.amx` through `finish.amx`), technique recipes (`technique-*.amx`), quickstart (`insertion-sort.amx`), rhythm/choreography studies (`ripple-and-cascade.amx`, `words-keep-time.amx`, `particle-lifecycle.amx`), one-line edit starters, and the custom-theme project example ([`learn/custom-theme/`](learn/custom-theme/)).
- [`reference/`](reference/) — Single-feature syntax/motion catalog specimens and native 3D/CSG/mesh/physics references (`space3d.amx`, `spatial-plot.amx`, `spatial-surface.amx`, `spatial-darkroom.amx`, `spatial-paper-light.amx`, `boolean-roof-cut.amx`, `mesh-import.amx`, `mesh-parts.amx`, `parametric-surface.amx`, `cylinder-reel.amx`, `hinged-hatch.amx`, `camera-reframe.amx`, `give-it-a-beat.amx`, `stateless-physics.amx`, `stateful-physics.amx`, `read-and-call.amx`, `stdlib-scientific.amx`, `vector-field-particles.amx`).
- [`comparisons/manim/`](comparisons/manim/README.md) — Five Manim Community and ManimGL adaptations in AMX.
- [`lib/`](lib/) — Shared importable scene components (`layout.amx` and `films/`).
- [`assets/`](assets/mesh-assets/README.md) — Shared 3D mesh and texture assets (`avocado.glb`, `avocado.stl`, `valve-assembly.glb`, `contours.png`).

## Themes, `std/*`, and starter templates

```amx
import "std/layout"

config { theme: "studio", appearance: dark, canvas: (1280, 720) }
```

- **Themes & appearance**: built-in `studio`, `paper`, `chalk`, `blueprint`, `print-neutral` (or custom themes in `animatix.toml` / `themes/*.toml`, see [`learn/custom-theme/`](learn/custom-theme/)) with `dark`, `light`, or `auto` appearance and semantic tokens (`theme.color.*`, `theme.shape.*`, `theme.motion.*`).
- **Built-in standard library (`std/*`)**: `std/layout`, `std/diagram`, `std/media`, and `std/fx`.
- **Scaffolding**:

```sh
animatix init my-scene --template <minimal|article|explainer|code|narrated> \
  --theme <studio|paper|chalk|blueprint|print-neutral|custom> --appearance <dark|light|auto>
animatix eject std/<module>
```
