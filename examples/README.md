# Animatix examples

[Browse the public AMX sources](../web/content/scenes/) or open them in the
[online Playground](https://amx.j4ger.dev/playground/).

The same files work with the native CLI and workbench.

```sh
animatix-gui web/content/scenes/first-move.amx
animatix image web/content/scenes/insertion-sort.amx --time 7.6 --output frame.png
```

See [the content catalog](../docs/content-catalog.md) for publication and test
fixture ownership.

[One leaf, two clocks](../web/content/scenes/particle-lifecycle.amx) shows
the same component method playing on an actor and on particles of different
ages. Open the single AMX file to edit both the leaf and the emitter.
[Watch the four-second comparison](../docs/assets/particle-lifecycle.mp4).

## Optics

[Wagon wheel](optics/wagon-wheel.amx) follows a cyclist, lowers the camera frame rate,
and compares successive exposures. Edit the captions and shot timing in the entry file.
The [shot positions and caption layouts](optics/wagon-wheel/layout.amx),
[wheel geometry](optics/wagon-wheel/wheel.amx), [bicycle and rider](optics/wagon-wheel/ride.amx),
and [camera and prints](optics/wagon-wheel/camera.amx) live beside it.

The film uses Fluent catalogs for English and Simplified Chinese. English is the
default. Use `--locale zh-Hans` to check or render the Chinese version.

```sh
animatix check examples/optics/wagon-wheel.amx --locale zh-Hans
animatix image examples/optics/wagon-wheel.amx --locale zh-Hans --time 27 -o wheel-zh.png
```

Edit the copy in [the Fluent catalogs](optics/locales/).

## 3D plotting

- **A circle, rising.** A shared parameter drives a 3D helix and its top view. A solid column hides parts of the helix during the orbit, and the Z label faces the camera. [AMX source](../web/content/scenes/spatial-plot.amx) · [Video](../docs/assets/spatial-plot.mp4)
- **A saddle surface.** Two curves cut through the center of a height field and show how it bends along each axis. [AMX source](../web/content/scenes/spatial-surface.amx) · [Video](../docs/assets/spatial-surface.mp4)

- Sweep a tube along a helix and animate its growth. [Tube](spatial/tube.amx)
- Sample a torus using a two-parameter model-space function. [Parametric surface](spatial/parametric-surface.amx)
- Move a section plane through an assembly. [Section](spatial/section.amx)
- Trace occluded portions of a model stroke. [Hidden line](spatial/hidden-line.amx)

Run these scenes with `animatix-gui` or open the public helix and saddle examples in the Playground. [Model-space syntax](../docs/spec.md#orthographic-model-spaces)

## Cylinders

- [Cable reel](spatial/cylinder-reel.amx): the camera passes the curved winding and both printed end caps; the axle occludes each cap.
- [Rotary dial](spatial/cylinder-dial.amx): the cap mark turns past a fixed pointer while a model-space curve passes around the housing.
- [Service hatch](spatial/cylinder-hatch.amx): two instances use the same assembly. Its cylinder shaft, loop-generated rails, and tray shadow stay local to each one.
- [Shaft tip](spatial/cylinder-tip.amx): canvas markers follow each component’s named tip during extension and a camera move.
- [Nested piston](spatial/nested-piston.amx): a single-part piston inside a single-part press, with independent placement and live cap selection.

Open the scenes with the native CLI or workbench. Each uses `Cylinder` inside a `Space3D`. The cable reel also shows how the same `Text` actor uses `at` on the canvas and inside a cap. [Editor walkthrough](../docs/space3d-design.md#在编辑器里检查坐标域)

## Expressions

- [Read a property, call a method](expressions/read-and-call.amx): trim and split a label, read the resulting list’s count, and use it to draw a row of dots.

## Home films

Each entry schedules the shots. Its imported component owns the geometry and
keeps the reference drawing or readout attached to the subject.

| Film | What to look for | Component |
|---|---|---|
| [Three shadows](../web/content/scenes/three-shadows.amx) | A cylinder with a ridge projects to a circle, triangle and square. The camera moves around one surface. | [Model and prints](../web/content/templates/films/projections.amx) |
| [Torn ticket](../web/content/scenes/torn-ticket.amx) | The same version 1-H QR code survives the first tear and fails on the second. Six missing modules travel from the first tear to the codewords they belong to. | [Ticket and reader](../web/content/templates/films/ticket.amx) |
| [Quiet carriage](../web/content/scenes/quiet-carriage.amx) | Watch one low-frequency tone at the ear as the moving carriage remains noisy. Try `--set speaker_level=0.5` for a residual tone. | [Window and pressure plots](../web/content/templates/films/carriage.amx) |
| [Piston stroke](../web/content/scenes/piston-stroke.amx) | A section opens the housing. The entry’s `move_to_depth` applies one stroke to the 3D rod and its side elevation. | [Housing, piston and elevation](../web/content/templates/films/cylinder.amx) |
