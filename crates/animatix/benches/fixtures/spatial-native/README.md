# Native spatial CPU workload v1

These frozen fixtures cover current native spatial paths, with an animated
ordinary-2D control and explicit on/off pairs for section clipping and hidden
stroke rendering.

| Criterion row | Input | Workload |
| --- | --- | --- |
| `spatial_native_cpu/ordinary_2d_control_32` | `ordinary_2d.amx` | 32 Rects under an animated Group transform. |
| `spatial_native_cpu/space3d_solids_camera_orbit` | `space3d_solids.amx` | Box3D, Sphere and Cylinder under an orbiting orthographic camera. |
| `spatial_native_cpu/tube_parametric_uncut` | `tube_parametric_uncut.amx` | Full parametric helical Tube. |
| `spatial_native_cpu/tube_parametric_reveal` | `tube_parametric_reveal.amx` | Same Tube path with `stroke_progress:0.55`. |
| `spatial_native_cpu/surfaceplot_torus_parametric_17` | `surfaceplot_torus_parametric.amx` | A Vec3 parametric torus surface sampled at resolution 17. The `_17` records the fixture's fixed resolution. |
| `spatial_native_cpu/section_off_solids_camera_orbit` | `section_off.amx` | Sphere and Cylinder assembly without a section plane. |
| `spatial_native_cpu/section_on_solids_camera_orbit` | `section_on.amx` | Same opaque assembly with `section_normal:(1,0,0)`, `section_offset:0` on its Group. |
| `spatial_native_cpu/hidden_stroke_off_occluded_model_line` | `hidden_stroke_off.amx` | Model Line hidden behind an opaque Sphere, without hidden stroke. |
| `spatial_native_cpu/hidden_stroke_on_occluded_model_line` | `hidden_stroke_on.amx` | Same line and Sphere, with `hidden_stroke` color enabled. |
| `spatial_native_cpu/tube_gpu_encode` | `tube_parametric_uncut.amx` | CPU collection of one GPU depth mesh. |
| `spatial_native_cpu/tube_section_keep_gpu_encode` | `tube_section_keep.amx` | Same Tube with a section plane outside its geometry. |
| `spatial_native_cpu/tube_animated_gpu_encode` | `tube_parametric_animated.amx` | Camera orbit and a reveal from 5% to full length. |
| `spatial_native_cpu/hidden_stroke_gpu_hybrid` | `hidden_stroke_on.amx` | GPU depth draw with CPU occlusion tests along the stroke. |
| `spatial_native_cpu/tube_paint_and_pick` | `tube_parametric_uncut.amx` | Model paint and full hit coverage in one pass. |
| `spatial_native_cpu/tube_point_pick` | `tube_parametric_uncut.amx` | Hit coverage at pixel (240, 142). |
| `spatial_native_cpu/tube_marquee_coverage` | `tube_parametric_uncut.amx` | Full hit coverage without painting model pixels. |

All inputs use the same 480×270 canvas. Their source is embedded at compile
time by `benches/spatial_native.rs`; parsing and `Timeline::build` happen
outside Criterion timing. Each iteration evaluates a distinct binary-exact
time from `0` through `7.875s` in `0.125s` steps over a continuous camera orbit. The Space3D
scenarios therefore exercise projection/mesh collection instead of only
static-root reuse. Timing covers CPU scene encoding and projection, **not GPU
rasterization, readback, export throughput, or isolated Tube mesh
construction**. Parametric path, surface, and raster caches remain active as
they do in the normal API.

These rows are signal-only. They do not define a new regression threshold.
Compare only matched fixture bytes, benchmark IDs, source/toolchain/features,
and host configuration; use binaries from the exact baseline and candidate
revisions for CLI render checks. A changed workload belongs under a new
fixture version rather than silently changing these inputs.

The stock `76ee92a3` CLI predates native Tube and Vec3 SurfacePlot support and
cannot render those new inputs. It remains useful for the unchanged ordinary
2D and Space3D solid controls.
