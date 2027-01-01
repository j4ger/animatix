# 3D depth and clearance

## Z separation and flush faces

Never place wheels, plates, face artwork or other solids at identical coordinates. Coplanar faces, or a `Box3D`/`Cylinder` overlap thinner than its depth, can z-fight. Give attached parts a clear positive offset of at least 4-8 model units, or keep their occupied ranges disjoint. Offset a plate outward from a box face instead of drawing both on the same plane.

Inspect on the authoring side: model `+X` points right, `+Y` toward the observer, and `+Z` up, forming a **left-handed** coordinate system. For right-hand-rule geometry (cross products, torque, curl), lay out vector directions carefully and verify orientation visually on rendered frames. A thin hub, washer, wheel and cap need distinct Y or Z layers. Do not disguise a depth collision with draw order; camera turns can reverse which surface wins.

## Captions outside the 3D silhouette

Treat `Space3D` as a 2D actor whose projected bounds move with the camera. Reserve top or bottom horizontal caption bands, or side margins, completely outside the union of its projected silhouette for the entire orbit or move. Check keyframes and in-between poses, not only rest. Do not center the space behind a title or callout and assume transparency is enough; the model will eventually cover it.

## Swept volumes for linkages

For arms, booms, buckets and pistons, inspect the swept arc at four poses: retracted, mid-stroke, peak extension and settled. At each pose check child-to-base, child-to-parent and sibling-link intersections, plus bucket-to-ground or bucket-to-frame passes. A flat 2D bounds check can stay green while a link pierces a base plate or another link in depth.

## Canvas margins through motion

Check the outer canvas margins across the entire camera orbit and animation, not only the resting pose. Tilted baseplates, rotating arms, pins and swept linkages must never touch or clip a canvas edge; confirm no `actor.clipped` finding appears and inspect the widest projected poses at delivery size.

## Assembly datum table for multi-part 3D machines

Before authoring coordinates for any multi-part mechanism (e.g., gantries, printheads, conveyors, nozzles, robotic arms, stacked PCBs), write down a small **datum table** in your scratch notes or top-of-file comments so mating surfaces stay mathematically consistent across chapters:

| Interface | Reference plane (Z or Y) | Part A contact face | Part B contact face | Clearance / overlap |
| --- | --- | --- | --- | --- |
| Base / conveyor rail | `z = rail_top` | Board bottom `z_center - h/2` | Rail top `rail_top` | `0` (flush) or `+0.02` |
| Toolhead / gantry rail | `z = gantry_z` | Carriage top/center | Beam centerline | Explicit `±offset` |
| End-effector / target | `z = target_top` | Nozzle tip `z_head - nozzle_len` | Component top `board_top + pkg_h` | `>= 0` (no penetration) |

Check every animated stroke (`at_rest`, `mid_stroke`, `contact_peak`) against the datum table and render at least one mid-stroke frame—`@rest` frames alone will miss floating shafts, detached nozzles, or clipping travel paths.

## Fixed-time inspection

Pick the peak and closest-pass times from the motion, then render each exact pose:

```sh
animatix render boom.amx --at 2.4s -o peak.png
animatix audit boom.amx --candidates --format brief --run-dir review
animatix audit boom.amx --verify-frames clearance-plan.json --run-dir review --format brief
```

In low-memory environments, auditing a 1280×720 3D scene can OOM on deep passes; use `animatix audit boom.amx --max-frames 6 --format brief --run-dir review` or run `--no-gpu --format brief` first.

`spatial.clearance` (`overlay-silhouette`) is **Warning**-level by default whenever a 2D `Text` overlaps a projected `Space3D` silhouette, so default `audit --format brief` surfaces it automatically.

`spatial.clearance` (`solid-penetration`, `coplanar-depth`) is **Info**-level and requires passing `--candidates --format brief` on `Space3D` scenes. Check those candidate pairs so shafts, bolts, pins, and links meet flush rather than piercing through solids. Each finding names the checked solid pair, its sampled time, and the nearest separation or overlap measured. It is sampled evidence, not proof that every in-between pose is clear. Use it to locate risky frames, then inspect the rendered frame at delivery size.
## Camera azimuth & billboarded 3D labels

Choose initial and resting camera azimuths at least `45°` away from the plane of your primary 3D vectors or triangle so components stay broadside rather than foreshortening onto each other. When revealing billboarded 3D labels (`Plane` holding a child `Text`), put `opacity: 0` and `fade_in(...)` on the child `Text` rather than on an unfilled `Plane` container (which triggers `entrance.not-visible`).

## Lighting presets & directional shadows

- **Presets over manual wiring:** Prefer setting `lighting: studio_pbr | cyber_rim | matte_draft` (or `default`) on `Space3D` instead of manually specifying `light_dir` plus per-child `metallic`/`roughness`/`rim` boilerplate. Explicit `light_dir` or child material properties always override the preset.
- **Default-ON directional shadows:** Directional shadows are enabled by default (`shadows: true`). Set `shadows: false` on `Space3D` for flat, schematic, or orthographic diagrams where cast shadows add visual clutter.
- **Bias tuning:** Adjust `shadow_bias` within `[0.0, 0.05]` (default `0.0015`) — nudge up slightly to clear shadow acne on grazing surfaces, or down if shadows detach from resting bases (peter-panning).
- **Flat-shaded casters:** Solids with `shade: flat` preserve their unlit color while still casting shadows; they do not receive shadows.
- **NPR silhouette & crease outlines:** Set `silhouette_stroke`, `silhouette_width`, and `crease` (in radians, e.g., `35deg`) on `Space3D` for technical-illustration or cel-style ink outlines along depth edges and sharp creases.
- **Procedural & imported 3D geometry:** Use `Sweep` (2D closed profile along a 3D spine with rotation-minimizing frames) and `Loft` (transitioning across 3D-posed closed profiles) for pipes, cables, ducting, and sculpted housings. `Extrude` accepts `@top` and `@bottom` face slots (`Surface` coordinates) alongside default 2D profile children. Import `std/mech` for reusable mechanical parts (gears, bearings, pulleys, fasteners), and convert CAD meshes with `animatix convert <input.stl|step> -o <out.glb> [--emit-amx]`.
