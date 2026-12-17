# Animatix examples

[Browse the public AMX sources](../web/content/scenes/) or open them in the
[online Playground](https://amx.j4ger.dev/playground/).

The same files work with the native CLI and workbench.

```sh
animatix-gui web/content/scenes/first-move.amx
animatix render image web/content/scenes/insertion-sort.amx --time 7.6 --output frame.png
```

See [the content catalog](../docs/content-catalog.md) for publication and test
fixture ownership.

## Themes, `std/*`, and starter templates

Standalone examples under `examples/` use the unified theme configuration and
semantic color tokens:

```amx
import "std/layout"

config { theme: "studio", appearance: "dark", canvas: (1280, 720) }
```

- **Themes & appearance**: set `config { theme: "studio"|"paper"|"chalk"|"blueprint", appearance: "dark"|"light"|"auto" }`. Each theme supplies calibrated palettes, spacing/shape tokens (`theme.shape.{margin,gap,inset,radius,stroke}`), and motion timing (`theme.motion.{beat,stagger}`).
- **Semantic color tokens**: reference `theme.color.{bg,surface,surface_raised,scrim,ink,ink_muted,line,accent,accent_2,ok,warn,danger}` so scenes adapt cleanly across themes and appearances.
- **Built-in standard library (`std/*`)**: import virtual modules directly without copying files—`std/layout` (`Frame`, `Split`, `Focus`, `GridStage`, `Overlay`), `std/diagram` (`Node`, `Edge`, `Badge`, `Callout`), `std/media` (`CodeFrame`, `FormulaCard`, `SubtitleBar`), and `std/fx` (`Atmosphere`, `GlassPanel`).
- **Project scaffolding & ejection**: start a new scene with a built-in template and theme, or copy a `std/*` module into your project for local customization:

```sh
animatix init my-scene --template <minimal|article|explainer|code|narrated> \
  --theme <studio|paper|chalk|blueprint> --appearance <dark|light|auto>
animatix eject std/<module>
```

[One leaf, two clocks](../web/content/scenes/particle-lifecycle.amx) shows
the same component method playing on an actor and on particles of different
ages. Open the single AMX file to edit both the leaf and the emitter.
[Watch the four-second comparison](../docs/assets/particle-lifecycle.mp4).

## Manim adaptations

[Five Manim examples in AMX](manim/README.md) pair scenes from Manim Community
and 3Blue1Brown's ManimGL with frames from both renderers:

- [Sine curve and unit circle](manim/community/sine-curve-unit-circle.amx): synchronized phase between a unit circle, moving dot, and growing sine trace.
- [Warp a square](manim/community/warp-square.amx): pointwise complex-exponential deformation of a closed `Path` with transported Bézier handles.
- [Follow a sine curve](manim/community/moving-camera-on-graph.amx): pan and 2× zoom along a `PlotCurve` inside a `Graph`.
- [Rotate about three axes](manim/community/rotating-different-axis.amx): perspective `Space3D` with nested world-axis rotations, semi-transparent `Box3D`, and inlined `PlanarArrow3D`.
- [Live numbers in an equation](manim/original/tex-and-numbers.amx): dynamic `Math` readouts and named term highlights synced with an implicit curve.

## Home films

Each entry schedules the shots. Its imported component owns the geometry and
keeps the reference drawing or readout attached to the subject.

| Film | What to look for | Component |
|---|---|---|
| [Wagon wheel](../web/content/scenes/wagon-wheel.amx) | The bicycle keeps moving forward as the camera slows. Compare two exposures to see why the spokes appear to reverse. | [Wheel, rider, camera and layouts](../web/content/scenes/wagon-wheel/) |
| [Three views](../web/content/scenes/three-shadows.amx) | A cylinder with a ridge projects to a circle, triangle and square. The camera moves around one surface. | [Model and prints](../web/content/templates/films/projections.amx) |
| [Torn ticket](../web/content/scenes/torn-ticket.amx) | The same version 1-H QR code survives the first tear and fails on the second. Six missing modules travel from the first tear to the codewords they belong to. | [Ticket and reader](../web/content/templates/films/ticket.amx) |
| [Quiet carriage](../web/content/scenes/quiet-carriage.amx) | Watch one low-frequency tone at the ear as the moving carriage remains noisy. Try `--set speaker_level=0.5` for a residual tone. | [Window and pressure plots](../web/content/templates/films/carriage.amx) |
| [Piston stroke](../web/content/scenes/piston-stroke.amx) | A section opens the housing. The entry’s `move_to_depth` applies one stroke to the 3D rod and its side elevation. | [Housing, piston and elevation](../web/content/templates/films/cylinder.amx) |

The wheel defaults to English. Its [Fluent catalogs](../web/content/scenes/locales/)
supply the captions and units for both recordings. Run these commands from the
repository root to check the Chinese edition and capture the two exposures.

```sh
animatix check web/content/scenes/wagon-wheel.amx --locale zh-Hans
animatix render image web/content/scenes/wagon-wheel.amx --locale zh-Hans --time 27 -o wheel-zh.png
```

## Change one line

Open a sketch on the homepage, edit the selected value, and choose **Replay edit**.
These same files also run in the native workbench.

| Try changing | AMX source |
|---|---|
| Where the ripple starts | [First beat](../web/content/scenes/first-beat.amx) |
| The target on a rolling frame-rate display | [Rolling counter](../web/content/scenes/rolling-counter.amx) |
| The destination of a point and its attached label | [Anchoring a label](../web/content/scenes/technique-labels.amx) |
| Earth’s orbital distance and the time sunlight takes to reach it | [Sunlight travel](../web/content/scenes/sunlight-travel.amx) |
| The angle from which a coil is viewed | [Orbit a coil](../web/content/scenes/orbit-a-coil.amx) |
| How long it takes to draw a route | [Trace a route](../web/content/scenes/trace-a-route.amx) |

## 3D plotting, meshes & CSG

- **A circle, rising.** A shared parameter drives a 3D helix and its top view. A solid column hides parts of the helix during the orbit, and the Z label faces the camera. [AMX source](../web/content/scenes/spatial-plot.amx) · [Video](../docs/assets/spatial-plot.mp4)
- **A saddle surface.** Two curves cut through the center of a height field and show how it bends along each axis. [AMX source](../web/content/scenes/spatial-surface.amx) · [Video](../docs/assets/spatial-surface.mp4)

- Sample a torus using a two-parameter model-space function. [Parametric surface](spatial/parametric-surface.amx)
- Trace occluded portions of a model stroke. [Hidden line](spatial/hidden-line.amx)
- Import external STL and GLB meshes with solid color, embedded textures, or replacement PNG textures under depth testing. [Mesh import](spatial/mesh-import.amx)
- Animate named GLB nodes (`Housing`, `Inlet`, `Outlet`, `Handle`) on the model timeline and drive 2D markers from a 3D `Anchor`. [Mesh parts](spatial/mesh-parts.amx)
- Subtract a tilted roof plane and drill a cylindrical bore with 3D manifold `Boolean` CSG and per-operand color batches. [Roof-cut CSG](spatial/boolean-roof-cut.amx)
- Mount a flat arrowhead on a rotating face. `PlanarArrow3D` keeps the shaft width in screen pixels while its head turns edge-on. Set the length, head width and head length in model units. Place the component with `xyz` and `rotate_deg`, or supply `on_plane(along, across)` for custom coordinates. [Importable component](../web/content/templates/spatial-arrow.amx) · [Axis and cube-face uses](manim/community/rotating-different-axis.amx)

Run these scenes with `animatix-gui` or open the public helix and saddle examples in the Playground. [Model-space syntax](../docs/spec.md#orthographic-model-spaces)

## Cylinders & mechanisms

- [Cable reel](spatial/cylinder-reel.amx): the camera passes the curved winding and both printed end caps; the axle occludes each cap.
- [Hinged hatch](spatial/hinged-hatch.amx): two instances use the same assembly. Its cylinder shaft, loop-generated rails, and tray contact shadow stay local to each one.
- [Shaft tip](spatial/cylinder-tip.amx): canvas markers follow each component’s named tip during extension and a camera move.

Open the scenes with the native CLI or workbench. Each uses `Cylinder` inside a `Space3D`. The cable reel also shows how the same `Text` actor uses `at` on the canvas and inside a cap. [Editor walkthrough](../docs/space3d-design.md#在编辑器里检查坐标域)

## Camera & expressions

- [Camera reframe](camera-reframe.amx): follow a moving actor with `camera.follow`, then smoothly reframe a pair with `camera.frame` using percentage coordinates that adapt between portrait and landscape canvases.
- [Read a property, call a method](expressions/read-and-call.amx): trim and split a label, read the resulting list’s count, and use it to draw a row of dots.
- [Stateless physics](expressions/stateless-physics.amx): combine `path_subdivide` + `path_map`, `damped_spring`/`damped_osc`, and `Emitter` (`acceleration`, `drag`, `align_to_velocity`) in a fully seekable wave-and-spray scene.
- [Stateful physics](expressions/stateful-physics.amx): run side-by-side pure-state `evolve` simulations (chaotic double pendulum and bouncing ball with restitution and impact flash) at fixed `dt: 1/240` and project `pub state` tracks onto actors via `always`.
