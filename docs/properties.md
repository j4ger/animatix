# Animatix Property Reference

> [!NOTE]
> Generated property tables are derived from `animatix-core` property descriptors and the engine registry; syntax property specs are derived from those descriptors.
> The docs-only group map controls presentation order; it does not define property semantics.
> Run `cargo xtask sync-docs --write` to update them; the docs gate checks the generated output. For value examples and usage, see [`spec.md`](spec.md).

## Contents

[Legend](#legend) · [Legend Participation](#legend-participation) · [Legend Primitive](#legend-primitive) · [Geometry](#geometry) · [Style](#style) · [Filter](#filter) · [Shape-Specific](#shape-specific) · [Text / Math / Code](#text--math--code) · [Media](#media) · [Particle emitters](#particle-emitters) · [Plotting](#plotting) · [Containers](#containers) · [3D Material & Section](#3d-material--section) · [3D Lighting & Atmosphere](#3d-lighting--atmosphere) · [Scene](#scene) · [Value Types](#value-types) · [Animatable vs assignable](#animatable-vs-assignable) · [Environment Injection](#environment-injection) · [Spatial, Presence, and Vector Path Semantics](#spatial-presence-and-vector-path-semantics)

---

## Legend

| Column | Meaning |
|--------|---------|
| **Property** | Canonical name as used in source text |
| **Type** | Authored expression type from the language type system. `Any` remains unconstrained. |
| **Runtime kind** | Engine value representation; `BuildTimeOnly` has no animated track. |
| **Animated** | Supports keyframe animation (`✓`) or not (`—`) |
| **Assignable** | Supports the generic property assignment path (`✓`) or not (`—`); dedicated transition paths are explained in prose |
| **Applies to** | Exact built-in actor types from the catalog; scene/internal-only entries are explained in prose |

For `Filter`, `bounds` applies to content input and `corner_radius` applies to
[backdrop input](spec.md#backdrop-filters).

`Any` means the type checker does not constrain the expression; runtime property
handling can still reject an unsupported value. Runtime kinds describe that
representation separately and do not narrow the type-checker contract.

---

## Legend Participation

<!-- generated-property-table:legend-participation:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `legend` | `Bool \| Str` | `Sum<auto: Bool, hidden: Bool, label: String>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
<!-- generated-property-table:legend-participation:end -->

## Legend Primitive

<!-- generated-property-table:legend-primitive:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `label_color` | `Color` | `Color` | ✓ | ✓ | `Legend`, `Colorbar` |
| `swatch_size` | `Num` | `F32` | ✓ | ✓ | `Legend` |
| `title` | `Str` | `String` | ✓ | ✓ | `Legend`, `Colorbar` |
<!-- generated-property-table:legend-primitive:end -->

`label_color: auto` chooses a color with contrast against the scene background;
an explicit color overrides that choice.

`Legend` also reads the shared rows `font_size` and `text_max_width` (under
Text) and `gap` (under Containers).

## Geometry

Placement depends on the receiving container. A Group on the canvas or a face uses
`at` and `rotation`. A Group within a model uses `xyz` and `rotate_deg`.
Box3D dimensions follow the model's X, Y and Z axes. Line and Arrow endpoints
are Vec3 in model space and Vec2 on a canvas or drawing surface. A SurfacePlot's
`x_domain` and `y_domain` set its footprint. [Coordinate rules](spec.md#orthographic-model-spaces)

<!-- generated-property-table:geometry:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `anchor` | `Any` | `SceneAnchor` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `at` | `Vec2` | `Vec2` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Anchor`, `Boolean`, `Colorbar` |
| `height` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Image`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Filter`, `Cylinder` |
| `max_height` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Image`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Filter` |
| `min_height` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Image`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Filter` |
| `min_width` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Image`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Filter` |
| `offset` | `Vec2` | `Vec2` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `position` | `Vec2` | `Vec2` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `rotation` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `scale` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `size` | `Vec2` | `Vec2` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `size` | `Vec3` | `Vec3` | ✓ | ✓ | `Box3D` |
| `transform` | `Vec2 \| Vec4 \| (Num, Num, Num, Num, Num, Num)` | `Transform` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `width` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Image`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Filter` |
| `corner_radius` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Image`, `Group`, `Mask`, `Filter`, `Connector` |
| `rotate_x` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `rotate_y` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `perspective` | `Num` | `F32` | — | — | — |
| `max_item_width` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Image`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Filter` |
| `elevation` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `xyz` | `Vec3` | `Vec3` | ✓ | ✓ | `Line`, `Arrow`, `PlotCurve`, `Group`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Anchor`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean` |
| `rotate_deg` | `Vec3` | `Vec3` | ✓ | ✓ | `Line`, `Arrow`, `PlotCurve`, `Group`, `Group3D`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean` |
| `view` | `Enum(iso, front, back, left, right, top, bottom) \| Vec2 \| Vec3` | `Union<Enum<iso, front, back, left, right, top, bottom> \| String \| Vec2 \| Vec3>` | ✓ | ✓ | `Space3D` |
| `mount` | `Enum(front, back, left, right, top, bottom, camera)` | `Enum<front, back, left, right, top, bottom, camera>` | — | — | `Plane` |
| `radius` | `Num` | `F32` | ✓ | ✓ | `Ellipse`, `Light`, `Sphere`, `Cylinder`, `Tube`, `Torus` |
| `top_radius` | `Num` | `F32` | ✓ | ✓ | `Cylinder` |
| `tube_radius` | `Num` | `F32` | ✓ | ✓ | `Torus` |
| `segments` | `Num` | `F32` | ✓ | ✓ | `Torus`, `Lathe` |
| `depth` | `Num` | `F32` | ✓ | ✓ | `Extrude` |
| `bevel` | `Num` | `F32` | ✓ | ✓ | `Box3D`, `Extrude` |
| `sweep_deg` | `Num` | `F32` | ✓ | ✓ | `Lathe` |
| `taper` | `Num` | `F32` | ✓ | ✓ | `Tube` |
| `double_sided` | `Bool` | `Bool` | — | — | `Plane` |
| `section_normal` | `Vec3` | `Vec3` | ✓ | ✓ | `Group`, `Space3D`, `Group3D` |
| `section_offset` | `Num` | `F32` | ✓ | ✓ | `Group`, `Space3D`, `Group3D` |
| `unit_scale` | `Num` | `BuildTimeOnly` | — | — | `Mesh3D` |
| `above` | `Actor(Actor)` | `PositionBinding` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Anchor`, `Boolean`, `Colorbar` |
| `below` | `Actor(Actor)` | `PositionBinding` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Anchor`, `Boolean`, `Colorbar` |
| `left_of` | `Actor(Actor)` | `PositionBinding` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Anchor`, `Boolean`, `Colorbar` |
| `right_of` | `Actor(Actor)` | `PositionBinding` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Anchor`, `Boolean`, `Colorbar` |
| `look_at` | `Vec3` | `Vec3` | ✓ | ✓ | `Space3D` |
| `clip_viewport` | `Bool` | `Bool` | — | — | `Space3D` |
| `op` | `Enum(union, subtract, intersect)` | `Enum<union, subtract, intersect>` | ✓ | ✓ | `Boolean` |
| `pivot` | `Vec2` | `Vec2` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `scale_x` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `scale_y` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `coord` | `Enum(local, data)` | `Enum<local, data>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `anchor_z` | `Enum(center, bottom, top)` | `Enum<center, bottom, top>` | — | — | `Box3D`, `Sphere`, `Cylinder`, `Mesh3D`, `Torus`, `Extrude` |
| `dof_blur` | `Num` | `F32` | ✓ | ✓ | `Space3D` |
| `dof_focus` | `Num` | `F32` | ✓ | ✓ | `Space3D` |
| `dof_range` | `Num` | `F32` | ✓ | ✓ | `Space3D` |
| `hide` | `List<Actor(Actor)>` | `BuildTimeOnly` | — | — | `Space3D` |
| `visible` | `Bool` | `Bool` | — | ✓ | `Space3D` |
| `along` | `Any` | `BuildTimeOnly` | — | — | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `progress` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `orient` | `Bool` | `Bool` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `loop_path` | `Bool` | `Bool` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
<!-- generated-property-table:geometry:end -->

## Style

<!-- generated-property-table:style:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `color` | `Color` | `Color` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Light`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `fill_opacity` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Arrow`, `Polygon`, `Path`, `PlotCurve`, `ScatterPlot`, `Boolean` |
| `opacity` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `solo` | `Bool` | `Bool` | — | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `stroke` | `Color` | `Color` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `SurfacePlot`, `Boolean` |
| `stroke_progress` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Svg`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Tube`, `Boolean` |
| `stroke_width` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `SurfacePlot`, `Boolean` |
| `dash_offset` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `dash_pattern` | `List<Num>` | `F32List` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `blend` | `Enum(normal, multiply, screen, overlay, darken, lighten, color_dodge, color_burn, hard_light, soft_light, difference, exclusion, hue, saturation, color, luminosity)` | `Enum<normal, multiply, screen, overlay, darken, lighten, color_dodge, color_burn, hard_light, soft_light, difference, exclusion, hue, saturation, color, luminosity>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `fill_gradient` | `Any` | `Gradient` | ✓ | ✓ | `Rect`, `Ellipse`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter` |
| `stroke_gradient` | `Any` | `Gradient` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `gradient_extend` | `Enum(pad, repeat, reflect)` | `Enum<pad, repeat, reflect>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `gradient_space` | `Enum(oklab, srgb)` | `Enum<oklab, srgb>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `idle` | `Enum(none, float, breath)` | `Enum<none, float, breath>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `shadow` | `Vec4` | `Vec4` | ✓ | ✓ | `Rect`, `Ellipse`, `Arrow`, `Polygon`, `Path`, `Row`, `Col`, `Grid`, `Stack` |
| `shadow_color` | `Color` | `Color` | ✓ | ✓ | `Rect`, `Ellipse`, `Arrow`, `Polygon`, `Path`, `Row`, `Col`, `Grid`, `Stack` |
| `z_index` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `backdrop` | `Bool` | `Bool` | ✓ | ✓ | `Text`, `Row`, `Col`, `Grid`, `Stack`, `Captions` |
| `backdrop_color` | `Color` | `Color` | ✓ | ✓ | `Text`, `Row`, `Col`, `Grid`, `Stack`, `Captions` |
| `backdrop_radius` | `Num` | `F32` | ✓ | ✓ | `Text`, `Row`, `Col`, `Grid`, `Stack`, `Captions` |
| `backdrop_padding` | `Vec2` | `Vec2` | ✓ | ✓ | `Text`, `Captions` |
| `role` | `Enum(title, body, note, formula, metric, eyebrow, reference, focus)` | `String` | — | — | `Text`, `Math`, `Counter`, `PlotCurve` |
| `backdrop_stroke` | `Color` | `Color` | ✓ | ✓ | `Text`, `Row`, `Col`, `Grid`, `Stack` |
| `backdrop_stroke_width` | `Num` | `F32` | ✓ | ✓ | `Text`, `Row`, `Col`, `Grid`, `Stack` |
| `contact_shadow` | `Any` | `BuildTimeOnly` | — | — | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `hidden_stroke` | `Color` | `Color` | ✓ | ✓ | `Line`, `Arrow`, `PlotCurve` |
| `stroke_start` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Svg`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Tube`, `Boolean` |
| `stroke_end` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Svg`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Tube`, `Boolean` |
| `sketch_roughness` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `sketch_seed` | `Num` | `U32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `sketch_passes` | `Num` | `U32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `boil_fps` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `fill_style` | `Enum(solid, hachure, cross_hatch, zigzag, dots, wash)` | `Enum<solid, hachure, cross_hatch, zigzag, dots, wash>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `render_style` | `Enum(none, sketch, risograph, blueprint, ink, chalk)` | `Enum<none, sketch, risograph, blueprint, ink, chalk>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `stroke_brush` | `Enum(uniform, tapered, calligraphy, chalk)` | `Enum<uniform, tapered, calligraphy, chalk>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `stroke_overshoot` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `fill_offset` | `Vec2` | `Vec2` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
| `fill_density` | `Num` | `F32` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `Callout`, `Connector`, `Brace`, `Boolean` |
<!-- generated-property-table:style:end -->

`dash_pattern` takes a brace list of alternating segment and gap lengths in scene
pixels (`dash_pattern: {8, 6}`); animating `dash_offset` gives marching ants.
`blend` names a CSS mix-blend mode (`screen`, `multiply`, …) and composites
the actor's whole subtree against what is behind it. "All stroke paths" includes
the plot actors — a `PlotCurve` accepts `dash_pattern` and the gradients just
like a `Path` does, and the ramp survives a `stroke_progress` trace.
Blend layers are supported in 2D canvas space, including on the outer
`Space3D` actor and on planar artwork hosted inside `Plane`. Blend on model-space
geometry such as `Box3D`, `Sphere`, or a `Plane` itself produces a build
error on a declaration or keyframe assignment. An `always` write produces a warning.

`perspective` is reserved for a future perspective projection. It is accepted
for source compatibility but has no effect, is not animated or assignable, and
produces a build warning when declared. `rotate_x` and `rotate_y` currently use
orthographic tilt.

Inside a frame-time override, use a color value such as
`always { r.stroke = hex_color("ff2d55") }`. A `size` override uses the full
width and height, just like a declaration.

### Gradients

`fill_gradient` / `stroke_gradient` replace the solid paint with a ramp. The
value is a call naming the ramp shape, its geometry, and its stops:

```animatix
bar: Rect, size: (400, 70),
  fill_gradient: linear(90, {hex_color("ff2d55"), hex_color("ff9f0a")})
heading: Text, text: "Delightful", font_size: 48, font_weight: bold,
  fill_gradient: linear(135, {hex_color("ffd60a"), hex_color("f5b942")})
spot: Ellipse, size: (300, 300),
  fill_gradient: radial((0.5, 0.5), 0.5, {(0%, hex_color("5e5ce6")), (100%, hex_color("5e5ce600"))})
arc: Path, commands: {…}, stroke_width: 10, fill_opacity: 0.0,
  stroke_gradient: sweep(0, {hex_color("30d158"), hex_color("ffd60a"), hex_color("ff2d55"), hex_color("30d158")})
```

- `linear(angle, stops)` — `angle` in degrees, CSS convention (`0` points up,
  `90` to the right). The ramp spans the actor's bounding box along that axis
  (for text, the combined bounding box of all glyphs).
- `radial(center, radius, stops)` — `center` in normalized bounding-box
  coordinates, `radius` relative to the box's larger side. Both are optional:
  `radial(stops)` is centered with radius `0.5`.
- `sweep(angle, stops)` — rotates around an optional `center`, starting at
  `angle`.
- A stop is either a color (`hex_color("ff2d55")`, `(1.0, 0.18, 0.33)`, `accent.primary`,
  `rgb(0.9, 0.2, 0.4)`) or an `(offset, color)` pair, where `offset` is `0..1` or a
  percentage. Stops without an offset are spread evenly.

The two shared settings apply to whichever ramps an actor carries:
`gradient_extend: pad | repeat | reflect` (default `pad`) and
`gradient_space: oklab | srgb` (default `oklab`, which avoids the dark band
a saturated hue ramp gets when interpolated channel-wise).

Ramps are keyframable: two `linear()` values of the same kind and stop count
interpolate their geometry and colors, so a gradient can turn, stretch, or shift
hue over time.

## Filter

Only applicable to `Filter` actors. See [`architecture.md`](architecture.md) §6 "Post-Processing (Filter)".

<!-- generated-property-table:filter:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `bounds` | `Vec4` | `Vec4` | ✓ | ✓ | `Filter` |
<!-- generated-property-table:filter:end -->

`bounds` is the registry-backed clip rectangle for the processed region.
Effect parameters (`Blur.radius`, `Bloom.intensity`, and the rest) are **not**
actor properties: they are declared per-stage children of the scope and
animate as `scope.stage.param`. See [`effects.md`](effects.md) for the full
parameter and identity tables.

## Shape-Specific

<!-- generated-property-table:shape-specific:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `commands` | `Any` | `CommandList` | ✓ | ✓ | `Path` |
| `from` | `Vec2` | `Vec2` | ✓ | ✓ | `Line`, `Arrow`, `Callout`, `Connector`, `Brace` |
| `head_size` | `Num` | `F32` | ✓ | ✓ | `Arrow`, `Callout` |
| `label` | `Str` | `String` | ✓ | ✓ | `Callout`, `Brace` |
| `label_at` | `Vec2` | `Vec2` | ✓ | ✓ | `Callout` |
| `line_cap` | `Enum(butt, round, square)` | `Enum<butt, round, square>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path` |
| `line_join` | `Enum(miter, round, bevel)` | `Enum<miter, round, bevel>` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path` |
| `place` | `Enum(auto, top, bottom, left, right, above, below)` | `Enum<auto, top, bottom, left, right, above, below>` | — | ✓ | `Callout` |
| `points` | `List<Vec2>` | `PointList` | ✓ | ✓ | `Polygon`, `PlotCurve`, `ScatterPlot` |
| `points` | `List<Vec3>` | `PointList` | ✓ | ✓ | `Tube` |
| `radius_x` | `Num` | `F32` | ✓ | ✓ | `Ellipse` |
| `radius_y` | `Num` | `F32` | ✓ | ✓ | `Ellipse` |
| `shift` | `Vec2` | `Vec2` | ✓ | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Boolean`, `Colorbar` |
| `standoff` | `Num` | `F32` | ✓ | ✓ | `Callout`, `Brace` |
| `target` | `Any` | `BuildTimeOnly` | — | — | `Callout`, `Colorbar` |
| `to` | `Vec2` | `Vec2` | ✓ | ✓ | `Line`, `Arrow`, `Callout`, `Connector`, `Brace` |
| `to_offset` | `Vec2` | `Vec2` | ✓ | ✓ | `Callout` |
| `icon` | `Str` | `String` | — | — | `Path` |
| `routing` | `Enum(elbow, l_bend, straight, curved, bezier)` | `Enum<elbow, l_bend, straight, curved, bezier>` | ✓ | ✓ | `Connector` |
| `arrow` | `Bool` | `Bool` | ✓ | ✓ | `Connector` |
| `start_angle` | `Num` | `F32` | ✓ | ✓ | `Ellipse` |
| `end_angle` | `Num` | `F32` | ✓ | ✓ | `Ellipse` |
| `inner_radius` | `Num` | `F32` | ✓ | ✓ | `Ellipse` |
| `sharpness` | `Num` | `F32` | ✓ | ✓ | `Brace` |
<!-- generated-property-table:shape-specific:end -->

## Text / Math / Code

<!-- generated-property-table:text-math-code:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `char_progress` | `Num` | `F32` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter` |
| `code` | `Str` | `String` | ✓ | — | `Code` |
| `font_family` | `Str` | `String` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter`, `Captions` |
| `font_size` | `Num` | `F32` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter`, `Captions`, `Cue`, `Legend`, `Brace`, `Colorbar` |
| `font_style` | `Enum(normal, italic, oblique)` | `Enum<normal, italic, oblique>` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter`, `Captions` |
| `font_weight` | `Num \| Enum(thin, extralight, light, normal, regular, medium, semibold, bold, extrabold, black)` | `F32` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter`, `Captions` |
| `letter_spacing` | `Num` | `F32` | ✓ | ✓ | `Text`, `Code`, `Math`, `Captions` |
| `line_height` | `Num` | `F32` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter`, `Captions` |
| `overflow` | `Enum(visible, clip, ellipsis)` | `Enum<visible, clip, ellipsis>` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter`, `Graph`, `Row`, `Col`, `Grid`, `Stack`, `Group` |
| `text` | `Str` | `String` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter`, `Cue` |
| `text_align` | `Enum(left, center, right, justify)` | `Enum<left, center, right, justify>` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter` |
| `text_max_width` | `Num` | `F32` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter`, `Captions`, `Legend` |
| `word_spacing` | `Num` | `F32` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter`, `Captions` |
| `language` | `Str` | `String` | ✓ | ✓ | `Code`, `Audio`, `Captions` |
| `text_anchor` | `Enum(left, center, right, start, end)` | `Enum<left, center, right, start, end>` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter` |
| `fit_min_size` | `Num` | `F32` | — | — | `Text` |
| `fit_max_height` | `Num` | `F32` | — | — | `Text` |
| `fit_max_lines` | `Num` | `U32` | — | — | `Text` |
| `text_file` | `Str` | `String` | — | — | `Code` |
| `tab_width` | `Num` | `U32` | — | — | `Code` |
| `line_numbers` | `Bool` | `Bool` | — | — | `Code` |
| `first_line` | `Num` | `U32` | — | — | `Code` |
| `focus_lines` | `Vec2` | `Vec2` | ✓ | ✓ | `Code` |
| `unfocused_opacity` | `Num` | `F32` | ✓ | ✓ | `Code` |
| `text_spans` | `Any` | `BuildTimeOnly` | — | — | `Text` |
| `selected_span` | `Str` | `String` | ✓ | ✓ | `Text` |
| `span_opacity` | `Num` | `F32` | ✓ | ✓ | `Text` |
| `span_progress` | `Num` | `F32` | ✓ | ✓ | `Text` |
| `span_color` | `Color` | `Color` | ✓ | ✓ | `Text` |
| `text_cursor` | `Bool` | `Bool` | ✓ | ✓ | `Text` |
| `diff_from` | `Str` | `String` | — | — | `Code` |
| `diff_file` | `Str` | `String` | — | — | `Code` |
| `text_path` | `Actor(Actor)` | `String` | — | ✓ | `Text` |
| `path_offset` | `Num` | `F32` | ✓ | ✓ | `Text` |
| `path_align` | `Enum(start, center, end)` | `Enum<start, center, end>` | ✓ | ✓ | `Text` |
| `path_upright` | `Bool` | `Bool` | ✓ | ✓ | `Text` |
<!-- generated-property-table:text-math-code:end -->

`language` selects the tokenizer in the built-in lightweight zero-regex lexer
for `Code` (for example `"rust"`, `"python"`, `"cpp"`, `"js"`, `"ts"`,
`"go"`, `"wgsl"`, `"glsl"`, `"amx"`, `"toml"`, `"yaml"`, `"json"`, `"html"`,
`"css"`, `"sql"`, `"diff"`; matched case-insensitively). Empty or
unrecognized values render plain — an unrecognized tag warns and falls back
without dropping the actor. Highlighting only recolors tokens; un-highlighted
tokens keep the actor's `color`, and glyph metrics (and layout) are unchanged.
Token roles map to active colorscheme colors resolved at build time like any
other `color`.

### Split text

<!-- generated-property-table:split-text:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `split_by` | `Enum(char, word, line, words, lines)` | `Enum<char, word, line, words, lines>` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter` |
| `split_stagger` | `Duration` | `F32` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter` |
| `split_offset_y` | `Num` | `F32` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter` |
| `split_mask` | `Bool` | `Bool` | ✓ | ✓ | `Text`, `Code`, `Math`, `Counter` |
<!-- generated-property-table:split-text:end -->

### Captions and cues

<!-- generated-property-table:captions-and-cues:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `caption_mode` | `Enum(word, line, pop, karaoke, karaoke_sweep, block)` | `Enum<word, line, pop, karaoke, karaoke_sweep, block>` | ✓ | ✓ | `Captions` |
| `active_color` | `Color` | `Color` | ✓ | ✓ | `Captions`, `Cue` |
| `inactive_color` | `Color` | `Color` | ✓ | ✓ | `Captions` |
| `pop_scale` | `Num` | `F32` | ✓ | ✓ | `Captions` |
| `max_lines` | `Num` | `U32` | ✓ | ✓ | `Captions` |
| `transition_time` | `Duration` | `F32` | ✓ | ✓ | `Captions` |
| `start` | `Duration` | `F32` | ✓ | ✓ | `Cue` |
| `end` | `Duration` | `F32` | ✓ | ✓ | `Cue` |
| `word_timings` | `List<Duration \| Num>` | `F32List` | — | — | `Cue` |
| `caption_pause` | `Duration` | `F32` | ✓ | ✓ | `Captions` |
| `caption_outline` | `Color` | `Color` | ✓ | ✓ | `Captions` |
| `caption_outline_width` | `Num` | `F32` | ✓ | ✓ | `Captions` |
| `caption_shadow` | `Vec2` | `Vec2` | ✓ | ✓ | `Captions` |
| `caption_shadow_color` | `Color` | `Color` | ✓ | ✓ | `Captions` |
| `word_backdrop_color` | `Color` | `Color` | ✓ | ✓ | `Captions` |
| `word_backdrop_padding` | `Vec2` | `Vec2` | ✓ | ✓ | `Captions` |
| `word_backdrop_radius` | `Num` | `F32` | ✓ | ✓ | `Captions` |
| `caption_enter` | `Duration` | `F32` | ✓ | ✓ | `Captions` |
| `caption_exit` | `Duration` | `F32` | ✓ | ✓ | `Captions` |
| `caption_page_transition` | `Duration` | `F32` | ✓ | ✓ | `Captions` |
| `word_backdrop_transition` | `Duration` | `F32` | ✓ | ✓ | `Captions` |
<!-- generated-property-table:captions-and-cues:end -->

### Counter

<!-- generated-property-table:counter:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `value` | `Num` | `F32` | ✓ | ✓ | `Counter` |
| `prefix` | `Str` | `String` | ✓ | ✓ | `Counter` |
| `suffix` | `Str` | `String` | ✓ | ✓ | `Counter` |
| `decimals` | `Num` | `U32` | ✓ | ✓ | `Counter` |
| `comma` | `Bool` | `Bool` | ✓ | ✓ | `Counter` |
| `roll` | `Bool` | `Bool` | ✓ | ✓ | `Counter` |
<!-- generated-property-table:counter:end -->

### Math highlights

<!-- generated-property-table:math-highlights:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `highlight_color` | `Color` | `Color` | ✓ | — | `Math` |
| `highlight_opacity` | `Num` | `F32` | ✓ | — | `Math` |
| `highlight_padding` | `Num` | `F32` | ✓ | — | `Math` |
| `highlight_radius` | `Num` | `F32` | ✓ | — | `Math` |
<!-- generated-property-table:math-highlights:end -->

Whole-actor `highlight` / `unhighlight` cues drive these backing tracks on `Math`
actors; term-targeted `highlight(..., term: "name")` cues track per-term boxes
independently over `@name{expr}` spans.

### Text metrics (internal)

<!-- generated-property-table:text-metrics-internal:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `ascent` | `Num` | `F32` | ✓ | — | — |
| `baseline` | `Num` | `F32` | ✓ | — | — |
| `descent` | `Num` | `F32` | ✓ | — | — |
<!-- generated-property-table:text-metrics-internal:end -->

`ascent`, `descent`, and `baseline` are written by the text build path and are
not author-facing; they are listed here because they are descriptor rows.

### Retired descriptors (`Applicable::Never`)

<!-- generated-property-table:retired-descriptors:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `max_width` | `Num` | `BuildTimeOnly` | — | — | — |
| `typst_modules` | `Any` | `BuildTimeOnly` | — | — | — |
| `equation_transition` | `Num` | `BuildTimeOnly` | — | — | — |
| `fragment_order` | `Num` | `BuildTimeOnly` | — | — | — |
| `fragment_color` | `Color` | `BuildTimeOnly` | — | — | — |
| `equation_source` | `Str` | `BuildTimeOnly` | — | — | — |
| `point_light_1_pos` | `Vec3` | `BuildTimeOnly` | — | — | — |
| `point_light_1_color` | `Color` | `BuildTimeOnly` | — | — | — |
| `point_light_1_radius` | `Num` | `BuildTimeOnly` | — | — | — |
| `point_light_1_intensity` | `Num` | `BuildTimeOnly` | — | — | — |
| `point_light_2_pos` | `Vec3` | `BuildTimeOnly` | — | — | — |
| `point_light_2_color` | `Color` | `BuildTimeOnly` | — | — | — |
| `point_light_2_radius` | `Num` | `BuildTimeOnly` | — | — | — |
| `point_light_2_intensity` | `Num` | `BuildTimeOnly` | — | — | — |
<!-- generated-property-table:retired-descriptors:end -->

These descriptor rows belonged to the retired Typst/Equation/Fragment primitives and legacy `Space3D.point_light_{1,2}_*` slots (replaced by declarative `Light` actors).
They are marked `Applicable::Never` (rejected in authored scenes) and remain in
`PROPERTY_DESCRIPTORS` solely to preserve stable serialized `PropertyId` indices.

## Media

<!-- generated-property-table:media:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `source` | `Actor(Actor)` | `BuildTimeOnly` | — | — | `Snapshot`, `Space3D` |
| `source` | `Str` | `String` | — | ✓ | `Image`, `Svg`, `Audio`, `Captions`, `Video`, `Mesh3D` |
| `url` | `Str` | `String` | — | ✓ | `Image`, `Svg` |
| `volume` | `Num` | `F32` | ✓ | ✓ | `Audio`, `Video` |
| `transcript` | `Str` | `String` | — | ✓ | `Audio`, `Captions` |
| `in_point` | `Duration` | `F32` | — | — | `Audio`, `Video` |
| `out_point` | `Duration` | `F32` | — | — | `Video` |
| `fit` | `Enum(contain, cover, fill)` | `Enum<contain, cover, fill>` | — | — | `Image`, `Video` |
| `crop` | `Vec4` | `Vec4` | — | — | `Image`, `Video` |
| `end_behavior` | `Enum(hide, hold)` | `Enum<hide, hold>` | — | — | `Video` |
| `texture` | `Str` | `BuildTimeOnly` | — | — | `Mesh3D` |
| `node` | `Str` | `BuildTimeOnly` | — | — | `Svg`, `Mesh3D` |
| `relative_to` | `Actor(Actor)` | `BuildTimeOnly` | — | — | `Snapshot` |
| `loop` | `Bool` | `Bool` | — | — | `Audio` |
| `fade_in` | `Duration` | `F32` | — | — | `Audio` |
| `fade_out` | `Duration` | `F32` | — | — | `Audio` |
| `playback_rate` | `Num` | `F32` | — | — | `Audio`, `Video` |
| `duck_under` | `Actor(Actor) \| Str` | `String` | — | — | `Audio` |
| `duck_gain` | `Num` | `F32` | — | — | `Audio` |
<!-- generated-property-table:media:end -->

For [`Mesh3D`](primitives.md#mesh3d), `source`, `texture`, `node`, and `unit_scale`
are fixed at declaration. The shared `source` row also covers media actors
that support assignment.

`source` is a file path on `Audio` and `Video`, and an audio actor label on
`Captions`. Set `Video.source` at declaration time. `volume` is the gain
applied to the clip's audio in preview and export. See [Video clips](video.md).
Audio actors support timing modifiers (`duration`, delay) for clip placement on the global timeline. See [`spec.md`](spec.md) §9 "Audio".

> **Note on `url` assignment:** `Image.url` and `Svg.url` assignments support
> timed keyframe animation. Image sources and SVG path sets snap at the midpoint
> of a timed assignment rather than crossfading. SVG assignments also update the
> measured actor size at the assignment keyframe.

## Particle emitters

<!-- generated-property-table:particles:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `rate` | `Num` | `F32` | ✓ | ✓ | `Emitter` |
| `origin` | `Any` | `BuildTimeOnly` | — | — | `Emitter` |
| `seed` | `Num` | `F32` | — | — | `Emitter` |
| `lifetime` | `Duration` | `F32` | — | — | `Emitter` |
| `speed` | `Num` | `F32` | — | — | `Emitter` |
| `jitter` | `Num` | `F32` | — | — | `Emitter` |
| `particle_style` | `Enum(bubble, dust, spark)` | `Enum<bubble, dust, spark>` | — | — | `Emitter` |
| `particle_size` | `Num` | `F32` | — | — | `Emitter` |
| `spread` | `Num` | `F32` | — | — | `Emitter` |
| `heading` | `Num` | `F32` | — | — | `Emitter` |
| `particle_shape` | `Any` | `BuildTimeOnly` | — | — | `Emitter` |
| `motion` | `Enum(linear, drift, ballistic)` | `Enum<linear, drift, ballistic>` | — | — | `Emitter` |
| `particle_scale` | `Vec2` | `Vec2` | — | — | `Emitter` |
| `particle_angle` | `Vec2` | `Vec2` | — | — | `Emitter` |
| `particle_spin` | `Vec2` | `Vec2` | — | — | `Emitter` |
| `particle_animation` | `Any` | `BuildTimeOnly` | — | — | `Emitter` |
| `particle_exit` | `Enum(shrink, none)` | `Enum<shrink, none>` | — | — | `Emitter` |
| `acceleration` | `Vec2` | `Vec2` | — | — | `Emitter` |
| `drag` | `Num` | `F32` | — | — | `Emitter` |
| `align_to_velocity` | `Bool` | `Bool` | — | — | `Emitter` |
| `spread_box` | `Vec2` | `Vec2` | — | — | `Emitter` |
| `prewarm` | `Bool` | `Bool` | — | — | `Emitter` |
| `field` | `Actor(Actor)` | `BuildTimeOnly` | — | — | `Emitter` |
| `field_mode` | `Enum(velocity, force)` | `Enum<velocity, force>` | — | — | `Emitter` |
| `field_strength` | `Num` | `F32` | — | — | `Emitter` |
<!-- generated-property-table:particles:end -->

Set the particle properties when declaring the emitter. Keyframes can also change `rate` in a step or a linear ramp. A rate of zero stops continuous births and lets the particles already in flight finish. Each particle samples `origin` at its birth time.

`emitter.rate` can be read in declaration expressions and in frame-time `always` expressions. Reads sample the schedule at the current time, including linear ramps. Inside a stretched component plan, the read stays in authored births per second while the scheduler adjusts the internal rate to preserve the planned particle count.

For custom art, set `particle_shape` to a component with defaults for every parameter. The component supplies its own paints and nominal dimensions. Place its rotation pivot at local `(0, 0)`. Use `particle_scale` for relative size, `particle_angle` for initial rotation in degrees and `particle_spin` for degrees per second. Each takes an ordered pair. Equal endpoints give a fixed value.

The language reference covers burst and pulse calls, motion choices, seeded variation and a runnable example. [Particle emitters](spec.md#particle-emitters)

## Plotting

<!-- generated-property-table:plotting:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `bar_colors` | `List<Color> \| Enum(auto)` | `BuildTimeOnly` | — | — | `BarChart` |
| `bar_width` | `Num \| Enum(auto)` | `F32` | — | — | `BarChart` |
| `data` | `Any` | `BuildTimeOnly` | — | — | `BarChart`, `ScatterPlot` |
| `density` | `Num` | `F32` | — | — | `VectorField` |
| `direction` | `Enum(vertical, horizontal, up, down, left, right, auto)` | `Enum<vertical, horizontal, up, down, left, right, auto>` | — | — | `BarChart`, `Brace` |
| `func` | `Any` | `BuildTimeOnly` | — | — | `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `SurfacePlot`, `Tube` |
| `grid` | `Bool` | `Bool` | — | — | `Graph` |
| `kind` | `Enum(cartesian, polar, parametric, implicit)` | `Enum<cartesian, polar, parametric, implicit>` | — | — | `PlotCurve` |
| `levels` | `Num \| List<Num>` | `Union<F32 \| F32List>` | — | — | `ContourSet` |
| `max_depth` | `Num` | `F32` | — | — | `PlotCurve`, `ContourSet` |
| `max_value` | `Num \| Enum(auto)` | `F32` | — | — | `BarChart` |
| `resolution` | `Num` | `F32` | — | — | `PlotCurve`, `Heatmap`, `ContourSet`, `SurfacePlot` |
| `show_axis` | `Bool` | `Bool` | — | — | `BarChart` |
| `show_labels` | `Bool` | `Bool` | — | — | `BarChart` |
| `t_domain` | `Vec2` | `Vec2` | ✓ | ✓ | `PlotCurve`, `Tube` |
| `tick_labels` | `Enum(auto, both, x, y, none)` | `Enum<auto, both, x, y, none>` | — | — | `Graph` |
| `ticks` | `Bool` | `Bool` | — | — | `Graph` |
| `tolerance` | `Num` | `F32` | — | — | `PlotCurve` |
| `x_domain` | `Vec2` | `Vec2` | — | — | `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `SurfacePlot` |
| `x_range` | `Vec3` | `Vec3` | — | — | `Graph`, `PlotCurve`, `NumberPlane` |
| `x_scale` | `Enum(linear, log)` | `Enum<linear, log>` | — | — | `Graph` |
| `y_domain` | `Vec2` | `Vec2` | — | — | `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `SurfacePlot` |
| `y_range` | `Vec3` | `Vec3` | — | — | `Graph`, `PlotCurve`, `NumberPlane` |
| `y_scale` | `Enum(linear, log)` | `Enum<linear, log>` | — | — | `Graph` |
| `domain` | `Vec2` | `Vec2` | ✓ | ✓ | `PlotCurve`, `Tube` |
| `x_ticks` | `Num \| List<Num>` | `BuildTimeOnly` | — | — | `Graph` |
| `y_ticks` | `Num \| List<Num>` | `BuildTimeOnly` | — | — | `Graph` |
| `x_tick_labels` | `List<Str>` | `BuildTimeOnly` | — | — | `Graph` |
| `y_tick_labels` | `List<Str>` | `BuildTimeOnly` | — | — | `Graph` |
| `palette` | `Enum(viridis, plasma, magma, inferno, cividis, turbo, grayscale, coolwarm, rdbu, piyg, spectral, viridis_r, plasma_r, magma_r, inferno_r, cividis_r, turbo_r, grayscale_r, coolwarm_r, rdbu_r, piyg_r, spectral_r) \| List<Any>` | `BuildTimeOnly` | — | — | `Graph`, `VectorField`, `Heatmap`, `ContourSet`, `ScatterPlot`, `Colorbar` |
| `color_domain` | `Vec2 \| Enum(auto, symmetric)` | `BuildTimeOnly` | — | — | `Graph`, `VectorField`, `Heatmap`, `ContourSet`, `ScatterPlot`, `Colorbar` |
| `out_of_range` | `Enum(clamp, mask, omit)` | `Enum<clamp, mask, omit>` | — | ✓ | `Graph`, `VectorField`, `Heatmap`, `ContourSet`, `ScatterPlot` |
| `orientation` | `Enum(vertical, horizontal, v, h)` | `Enum<vertical, horizontal, v, h>` | ✓ | ✓ | `Colorbar` |
| `unit` | `Str` | `String` | ✓ | ✓ | `Colorbar` |
| `tick_count` | `Num` | `U32` | ✓ | ✓ | `Colorbar` |
| `fill_to` | `Num \| Enum(none, axis, bottom, top)` | `BuildTimeOnly` | — | — | `PlotCurve` |
| `point_radius` | `Num` | `F32` | ✓ | ✓ | `ScatterPlot` |
| `point_shape` | `Enum(circle, square, diamond, cross, ring)` | `Enum<circle, square, diamond, cross, ring>` | ✓ | ✓ | `ScatterPlot` |
| `child_coord` | `Enum(local, data)` | `Enum<local, data>` | ✓ | ✓ | `Graph` |
<!-- generated-property-table:plotting:end -->

`func` transitions use assignment modifiers, e.g. `[1s]` for output blending or
`[1s, blend: opacity]` for cross-fading the two generated plot outputs.
`func` and `data` use dedicated transition handlers rather than generic
property tracks; the timed assignment behavior is described below.

For `BarChart`, `bar_width` also accepts `auto` and derives its width from the
available chart space. In a linear `Graph`, `max_value: auto` uses the
parent's full y-domain span. In a standalone chart it scales to the largest
positive data value in each frame, which can hide relative height changes.
Use a positive `max_value` to explicitly set the value for one full plot height.

See the [BarChart section of the spec](spec.md) for how timed assignments
match bars and captions by key.

## Containers

<!-- generated-property-table:containers:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `align` | `Enum(start, center, end)` | `Enum<start, center, end>` | — | — | `Row`, `Col`, `Grid`, `Stack` |
| `cols` | `Num` | `U32` | — | — | `Grid` |
| `gap` | `Num \| Enum(auto)` | `F32` | — | — | `BarChart`, `Row`, `Col`, `Grid`, `Group`, `Mask`, `Legend` |
| `padding` | `Num \| Vec2 \| Vec4` | `F32` | — | — | `Graph`, `Row`, `Col`, `Grid`, `Stack` |
| `vertical_align` | `Enum(center, baseline, top, bottom)` | `Enum<center, baseline, top, bottom>` | — | — | `Row`, `Col` |
| `clip` | `Actor(Actor)` | `BuildTimeOnly` | — | — | `Mask` |
| `isolate_opacity` | `Bool` | `Bool` | — | — | `Group` |
| `invert` | `Bool` | `Bool` | ✓ | ✓ | `Mask` |
| `keep_clip` | `Bool` | `Bool` | ✓ | ✓ | `Mask` |
| `feather` | `Num` | `F32` | ✓ | ✓ | `Mask` |
| `mask_mode` | `Enum(clip, alpha, luminance)` | `Enum<clip, alpha, luminance>` | ✓ | ✓ | `Mask` |
<!-- generated-property-table:containers:end -->

`BarChart.gap` also accepts `auto` to derive spacing from the available chart
width.

## 3D Material & Section

<!-- generated-property-table:3d-material:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `shade` | `Enum(matte, flat)` | `Enum<matte, flat>` | — | — | `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean` |
| `metallic` | `Num` | `F32` | ✓ | ✓ | `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean` |
| `roughness` | `Num` | `F32` | ✓ | ✓ | `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean` |
| `rim` | `Num` | `F32` | ✓ | ✓ | `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean` |
| `emissive` | `Num` | `F32` | ✓ | ✓ | `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean` |
| `surface_pattern` | `Enum(none, brushed, grain, grid, marble, trail, dashed, pulse, star, magma, wet_asphalt, tile, ripple)` | `Enum<none, brushed, grain, grid, marble, trail, dashed, pulse, star, magma, wet_asphalt, tile, ripple>` | ✓ | ✓ | `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean` |
| `pattern_phase` | `Num` | `F32` | ✓ | ✓ | `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean` |
| `pattern_speed` | `Num` | `F32` | ✓ | ✓ | `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean` |
| `section_cap_color` | `Color` | `Color` | ✓ | ✓ | `Group`, `Space3D`, `Group3D` |
| `section_hatch` | `Bool` | `Bool` | ✓ | ✓ | `Group`, `Space3D`, `Group3D` |
<!-- generated-property-table:3d-material:end -->

## 3D Lighting & Atmosphere

<!-- generated-property-table:3d-lighting:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `light_dir` | `Vec3` | `Vec3` | ✓ | ✓ | `Space3D` |
| `shadows` | `Bool` | `Bool` | ✓ | ✓ | `Space3D` |
| `shadow_bias` | `Num` | `F32` | ✓ | ✓ | `Space3D` |
| `lighting` | `Enum(default, studio_pbr, cyber_rim, matte_draft, none)` | `Enum<default, studio_pbr, cyber_rim, matte_draft, none>` | — | — | `Space3D` |
| `intensity` | `Num` | `F32` | ✓ | ✓ | `Light` |
| `spot_dir` | `Vec3` | `Vec3` | ✓ | ✓ | `Light` |
| `cone_deg` | `Num` | `F32` | ✓ | ✓ | `Light` |
| `penumbra` | `Num` | `F32` | ✓ | ✓ | `Light` |
| `fog_color` | `Color` | `Color` | ✓ | ✓ | `Space3D` |
| `fog_density` | `Num` | `F32` | ✓ | ✓ | `Space3D` |
| `fog_near` | `Num` | `F32` | ✓ | ✓ | `Space3D` |
| `fog_far` | `Num` | `F32` | ✓ | ✓ | `Space3D` |
| `silhouette_stroke` | `Color` | `Color` | ✓ | ✓ | `Space3D` |
| `silhouette_width` | `Num` | `F32` | ✓ | ✓ | `Space3D` |
| `crease_deg` | `Num` | `F32` | ✓ | ✓ | `Space3D` |
<!-- generated-property-table:3d-lighting:end -->

## Scene

<!-- generated-property-table:scene:start -->
| Property | Type | Runtime kind | Animated | Assignable | Applies to |
|----------|------|--------------|----------|------------|------------|
| `background_color` | `Color` | `Color` | ✓ | ✓ | — |
| `camera_follow` | `Bool` | `Bool` | — | — | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `parallax` | `Num` | `F32` | — | — | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `shared_id` | `Str` | `String` | — | ✓ | `Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`, `Text`, `Code`, `Math`, `Counter`, `Image`, `Svg`, `Audio`, `Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`, `ScatterPlot`, `Row`, `Col`, `Grid`, `Stack`, `Group`, `Mask`, `Filter`, `Captions`, `Cue`, `Callout`, `Legend`, `Connector`, `Brace`, `Video`, `Emitter`, `Snapshot`, `Space3D`, `Group3D`, `Light`, `Plane`, `Box3D`, `Sphere`, `SurfacePlot`, `Cylinder`, `Tube`, `Mesh3D`, `Torus`, `Extrude`, `Lathe`, `Boolean`, `Colorbar` |
| `shared_text_transition` | `Enum(none, fade_through)` | `Enum<none, fade_through>` | ✓ | ✓ | `Text` |
<!-- generated-property-table:scene:end -->

`background_color` is scene-level and is assigned as `scene.background_color`;
it does not apply to actor declarations. `parallax` is read on root actors when
the scene camera transform is applied.

> **Note on `camera_follow`:** the scene camera wraps every root subtree, and
> `camera_follow: false` takes one of them back out — the HUD, watermark or
> corner label that must stay pinned to the viewport while the plate pushes in.
> It is a build-time declaration like `icon` (never keyframed, never assignable),
> it is read where the camera is applied — at the root — so declaring it on a
> nested actor is reported rather than ignored, and an opted-out `Filter` scope
> keeps its authored `bounds:` as screen coordinates. See
> [`spec.md`](spec.md)'s Scene Camera section.

---

## Value Types

| Type | Example | Notes |
|------|---------|-------|
| `F32` | `1.0`, `0.5` | 32-bit float |
| `Vec2` | `(100, 200)` | 2D vector / point |
| `Vec4` (Color) | `(1.0, 0.0, 0.0, 1.0)` | RGBA, each component 0–1 |
| `String` | `"hello"` | UTF-8 string |
| `U32` | `2` | Unsigned integer |
| `Transform` | `(1, 0, 0, 1, 0, 0)` | 6-element affine matrix |
| `PointList` | `{(0,0), (100,0)}` | List of Vec2 points |
| `CommandList` | `{move_to(0,0), line_to(100,0)}` | Path drawing commands |
| `SceneAnchor` | `scene.center` | Predefined anchor point |
| `PlacementMode` | `auto` | Layout placement strategy |
| `PositionBinding` | `at: (100, 100), anchor: scene.top_left` | Compound position spec |
| `BuildTimeOnly` | — | Evaluated at build time, not animated |

---

*Source of truth: `animatix_core::property::PROPERTY_DESCRIPTORS` declares names,
applicability, value kinds and authored-type hints. Syntax derives its input
types from those descriptors; the engine's `BINDINGS` in
`crates/animatix/src/timeline/property_registry/` supplies storage types, flags,
fields and defaults. Add the descriptor and engine binding, then regenerate
the marked tables with
`cargo xtask sync-docs --write`.
Each descriptor's `doc_group` assigns its presentation group;
the docs gate checks complete coverage and generated contents.*

---

## Animatable vs assignable

`PropertyFlags::ANIMATED` decides more than keyframes: a property without it
cannot be written per frame at all. An `always` block that assigns a
non-animatable property (today: `solo`) is reported as
`always-write-not-animatable` and ignored, because the modifier runtime has no
track to write into. Set such properties in a declaration or a keyframe
assignment instead.

This is deliberate for `solo`: it selects what renders this frame, so animating
it would have to be threaded into the frame-cache key and the static-subtree key
rather than just sampled. If a property should be drivable from `always`, mark it
`ANIMATED` and make sure the caches that depend on it key on time.

## Environment Injection

Every `INJECTABLE` property is injected into the `always` evaluation environment
as `{actor}.{property}` (e.g. `ring.size`, `title.color`). The injection is driven
entirely by the property registry — adding a new `INJECTABLE` entry to
`PROPERTY_REGISTRY` is sufficient to make it available in `always` blocks.

Most properties are injected from the same storage field they write to at build
time. For properties that differ (`at`, `width`, `height`, `radius_x`, `radius_y`),
the schema's `ReadSource` declares the frame-time read strategy:

| Strategy | Schema entry | Read source |
|----------|-------------|-------------|
| Alias | `at` writes to `PositionBindingGroup` | Reads from `Position` field |
| Component | `width` writes to `Size` field | Reads `Size.x × 2` |
| Component | `height` writes to `Size` field | Reads `Size.y × 2` |
| Component | `radius_x` writes to `Size` field | Reads `Size.x × 1` |
| Component | `radius_y` writes to `Size` field | Reads `Size.y × 1` |

Each injectable property also gets an internal animation-state flag in the
environment (key shape `label.__anim__name`, see `env_keys::animating_flag`),
consumed by the `is_animating(&label.name)` query (see `spec.md` §10 Reactive
System — Property References & State Queries).

## Spatial, Presence, and Vector Path Semantics

`Space3D.view` uses a named view, `ortho(azimuth_deg:…, pitch_deg:…)`, or
`perspective(azimuth_deg:…, pitch_deg:…, distance:…)`. Reading an
orthographic view returns `(azimuth_deg, pitch_deg)`. Reading a perspective
view returns `(azimuth_deg, pitch_deg, distance)` at the requested frame.

Model paint alpha in depth order applies to the surface color. `opacity`
controls the combined visibility of the actor or group. See
[model spaces](spec.md#orthographic-model-spaces) for the compositing rules.

Beyond animation and injection capabilities, `PropertyFlags` defines semantic metadata
directly on each property binding:

- `PropertyFlags::SPATIAL`: Marks properties that alter 2D/3D spatial placement, dimensions,
  coordinate transformations, or 3D model geometry/shading (`at`, `position`, `size`, `width`,
  `height`, `radius`, `radius_x`, `radius_y`, `top_radius`, `tube_radius`, `segments`, `depth`,
  `bevel`, `sweep_deg`, `taper`, `from`, `to`, `rotation`, `scale`, `shift`, `offset`, `pivot`,
  `transform`, `rotate_x`, `rotate_y`, `elevation`, `xyz`, `rotate_deg`, `view`, `look_at`,
  `light_dir`, `section_normal`, `section_offset`, `above`, `below`, `left_of`, `right_of`,
  `points`, `commands`, `min_width`, `min_height`, `max_height`, `max_item_width`, `metallic`,
  `roughness`, `rim`, `emissive`, `surface_pattern`, `pattern_phase`).
- `PropertyFlags::PRESENCE`: Marks properties controlling visibility or presence (`opacity`).
- `PropertyFlags::PATH_AFFECTING`: Marks properties that require regenerating cached vector
  paths when animated or reassigned (`points`, `commands`, `from`, `to`, `radius_x`,
  `radius_y`, `size`, `width`, `height`, `corner_radius`, `head_size`).

This design makes the property definition in `BINDINGS` the single source of truth:
1. **Scene Statistics Exclusion (`scene.stats.*`)**: Querying `PropertySchema::affects_scene_statistics()`
   checks `is_spatial() || is_presence()`. Any actor whose spatial geometry or presence
   is dynamically modified in an `always` block is automatically excluded from build-time
   scene statistics.
2. **Element-Specific Path Properties**: Properties like `corner_radius` or `head_size` are
   flagged `PATH_AFFECTING` to trigger path rebuilds without being flagged `SPATIAL`, ensuring
   they do not accidentally disqualify actors from scene statistics.
3. **Decoupled Storage**: Storage fields (`ActorField`) remain pure storage tiers without
   semantic pattern matching or side-effect classification.


### Snapshot references

`source` takes an actor reference on `Snapshot`. The optional `relative_to` takes an ancestor of that actor. Both are bound at declaration. The shutter follows the declaration and subsequent `capture()` calls. [Snapshot example](primitives.md#snapshot)
