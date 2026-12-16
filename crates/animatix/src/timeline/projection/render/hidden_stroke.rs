//! Dashed overlays for opt-in model strokes hidden by opaque geometry.
//!
//! The overlay follows opaque solids and precedes mounted Plane artwork. On
//! eligible GPU layers it runs the same depth queries at stroke samples only.
use super::{
    Camera, Contents, EntityId, SectionPlane, Solid,
    geometry::{Geometry, Vertex},
};
use crate::scene::Scene;
use kurbo::{Affine, BezPath, Cap, Join, Point, Rect, Stroke};
use peniko::Color;
use std::{collections::HashMap, sync::Arc};

const CELL: f64 = 24.0;
const MAX_CELLS_PER_SOLID: usize = 512;
const MAX_SAMPLES_PER_SEGMENT: usize = 100_000;
const SAMPLE_SPACING: f64 = 1.5;
pub(super) const DASH_ON: f64 = 6.0;
pub(super) const DASH_GAP: f64 = 4.0;

#[derive(Clone)]
pub(super) struct HiddenStroke {
    pub(super) actor: EntityId,
    pub(super) order: usize,
    pub(super) from: Vertex,
    pub(super) to: Vertex,
    pub(super) color: [f32; 4],
    pub(super) width: f64,
    /// Cumulative projected path length before this segment (dash phase).
    pub(super) phase: f64,
    /// Section chain applied to the source stroke by its containing model.
    pub(super) sections: Option<Arc<[SectionPlane]>>,
}

/// One scene-local spatial index reused by every hidden sample and raster chunk.
pub(super) struct SolidBins {
    cells: HashMap<(i32, i32), Vec<usize>>,
    global: Vec<usize>,
}

impl SolidBins {
    pub(super) fn build(solids: &[(usize, Solid)], scopes: &[super::blend::OpacityScope]) -> Self {
        let mut bins = Self {
            cells: HashMap::new(),
            global: Vec::new(),
        };
        for (index, (order, solid)) in solids.iter().enumerate() {
            if !is_opaque_occluder(&solid.geometry)
                || !solid.paint.is_opaque()
                || scopes.iter().any(|scope| scope.contains(*order))
            {
                continue;
            }
            let x0 = cell(solid.bounds.x0);
            let x1 = cell(solid.bounds.x1);
            let y0 = cell(solid.bounds.y0);
            let y1 = cell(solid.bounds.y1);
            let count = (i64::from(x1) - i64::from(x0) + 1)
                .saturating_mul(i64::from(y1) - i64::from(y0) + 1)
                .max(0) as usize;
            if count > MAX_CELLS_PER_SOLID {
                bins.global.push(index);
                continue;
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    bins.cells.entry((x, y)).or_default().push(index);
                }
            }
        }
        bins
    }

    fn cell_candidates(&self, point: Point) -> (&[usize], &[usize]) {
        let local = self.cells.get(&(cell(point.x), cell(point.y))).map_or(&[][..], Vec::as_slice);
        (&self.global, local)
    }
}

fn cell(value: f64) -> i32 {
    (value / CELL).floor().clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

fn is_opaque_occluder(geometry: &Geometry) -> bool {
    matches!(
        geometry,
        Geometry::Box(_)
            | Geometry::Sphere { .. }
            | Geometry::Cylinder { .. }
            | Geometry::Triangle { .. }
    )
}

/// Record a projected stroke span after the same model sampling as its visible stroke.
pub(super) fn record(
    items: &mut Contents,
    actor: EntityId,
    geometry: &Geometry,
    world: Affine,
    color: [f32; 4],
    phase: &mut f64,
) {
    let Geometry::Stroke {
        from,
        to,
        radius_sq,
        ..
    } = geometry
    else {
        return;
    };
    let width = radius_sq.sqrt() * 2.;
    if color[3] <= 0.0
        || !color.iter().all(|value| value.is_finite())
        || !width.is_finite()
        || width <= 0.0
    {
        return;
    }
    items.hidden_strokes.push(HiddenStroke {
        actor,
        order: items.serial,
        from: *from,
        to: *to,
        color,
        width,
        phase: *phase,
        sections: None,
    });
    *phase += (world * to.point - world * from.point).hypot();
}

/// Draw hidden dashes after opaque solids and before any Plane ink. This scene
/// vector layer has no hit-region path: picking stays on the reference depth pass.
pub(super) fn paint_chunk(
    items: &Contents,
    bins: Option<&SolidBins>,
    camera: Camera,
    world: Affine,
    bounds: Rect,
    scale: f64,
    image: &mut Scene,
) {
    if items.authored || items.hidden_strokes.is_empty() || items.solids.is_empty() {
        return;
    }
    let Some(bins) = bins else { return };
    let clip =
        Rect::new(bounds.x0 / scale, bounds.y0 / scale, bounds.x1 / scale, bounds.y1 / scale);
    let magnification = super::patches::magnification(world);
    let clip_for_lines = clip.inflate(1.0, 1.0);
    let mut paths = Vec::<OverlayPath>::new();
    let mut actor_path = HashMap::<EntityId, usize>::new();
    for stroke in &items.hidden_strokes {
        let mut path = BezPath::new();
        append_hidden_dashes(
            stroke,
            bins,
            &items.solids,
            camera,
            world,
            clip_for_lines,
            scale,
            magnification,
            &mut path,
        );
        if path.elements().is_empty() {
            continue;
        }
        let index = *actor_path.entry(stroke.actor).or_insert_with(|| {
            paths.push(OverlayPath {
                color: stroke.color,
                width: stroke.width,
                path: BezPath::new(),
            });
            paths.len() - 1
        });
        paths[index].path.extend(path.elements().iter().copied());
    }
    if paths.is_empty() {
        return;
    }
    image.push_clip(peniko::Fill::NonZero, Affine::IDENTITY, &clip);
    for overlay in paths {
        let style = Stroke {
            width: overlay.width,
            join: Join::Round,
            miter_limit: 10.0,
            start_cap: Cap::Round,
            end_cap: Cap::Round,
            dash_pattern: Vec::new().into(),
            dash_offset: 0.0,
        };
        image.stroke(&style, world, Color::new(overlay.color), None, &overlay.path);
    }
    image.pop_layer();
}

struct OverlayPath {
    color: [f32; 4],
    width: f64,
    path: BezPath,
}

fn append_hidden_dashes(
    stroke: &HiddenStroke,
    bins: &SolidBins,
    solids: &[(usize, Solid)],
    camera: Camera,
    world: Affine,
    clip: Rect,
    scale: f64,
    magnification: f64,
    path: &mut BezPath,
) {
    let local_delta = stroke.to.point - stroke.from.point;
    let canvas_from = world * stroke.from.point;
    let canvas_to = world * stroke.to.point;
    let canvas_delta = canvas_to - canvas_from;
    let canvas_length = canvas_delta.hypot();
    if !canvas_length.is_finite() || canvas_length <= 1e-8 {
        return;
    }
    let dash_on = DASH_ON.max(stroke.width * magnification * 1.5);
    let dash_gap = DASH_GAP.max(stroke.width * magnification * 1.25);
    let Some((clip_start, clip_end)) = clip_line(
        canvas_from,
        canvas_to,
        clip.inflate(stroke.width * magnification * 0.5, stroke.width * magnification * 0.5),
    ) else {
        return;
    };
    let samples = (canvas_length * scale / SAMPLE_SPACING)
        .ceil()
        .clamp(1.0, MAX_SAMPLES_PER_SEGMENT as f64) as usize;
    let first = ((clip_start * samples as f64).floor() as usize).min(samples - 1);
    let end = ((clip_end * samples as f64).ceil() as usize).min(samples);
    let mut run_start = None;
    for index in first..end {
        let t0 = index as f64 / samples as f64;
        let t1 = (index + 1) as f64 / samples as f64;
        let mid = (t0 + t1) * 0.5;
        let local = stroke.from.point + local_delta * mid;
        let canvas = world * local;
        let line_depth = stroke.from.depth_at(stroke.to, mid);
        let source_kept = stroke.sections.as_deref().is_none_or(|sections| {
            sections
                .iter()
                .all(|section| section.keeps(local, line_depth, camera.inverse_distance))
        });
        let hidden =
            source_kept && hidden_by_solid(stroke, bins, solids, camera, canvas, local, line_depth);
        if hidden {
            run_start.get_or_insert(t0);
        } else if let Some(start) = run_start.take() {
            emit_dash_run(stroke, canvas_length, start, t0, dash_on, dash_gap, path);
        }
        if index + 1 == end
            && let Some(start) = run_start.take()
        {
            emit_dash_run(stroke, canvas_length, start, t1, dash_on, dash_gap, path);
        }
    }
}

fn hidden_by_solid(
    stroke: &HiddenStroke,
    bins: &SolidBins,
    solids: &[(usize, Solid)],
    camera: Camera,
    canvas: Point,
    local: Point,
    line_depth: f64,
) -> bool {
    let (global, local_candidates) = bins.cell_candidates(canvas);
    let (mut gi, mut li) = (0, 0);
    while gi < global.len() || li < local_candidates.len() {
        // Both candidate arrays were appended in scene order. Merge without a
        // per-sample allocation or sort so equal-depth ties match the raster.
        let index = match (global.get(gi), local_candidates.get(li)) {
            (Some(&g), Some(&l)) if g <= l => {
                gi += 1;
                g
            },
            (Some(_), Some(&l)) => {
                li += 1;
                l
            },
            (Some(&g), None) => {
                gi += 1;
                g
            },
            (None, Some(&l)) => {
                li += 1;
                l
            },
            (None, None) => break,
        };
        let (order, solid) = &solids[index];
        if solid.id == stroke.actor || !solid.bounds.contains(canvas) {
            continue;
        }
        if let Some((depth, _)) = solid.geometry.intersect_sectioned(
            local,
            camera.inverse_distance,
            solid.sections.as_deref(),
        ) && (depth > line_depth + 1e-7 || (depth >= line_depth - 1e-7 && *order > stroke.order))
        {
            return true;
        }
    }
    false
}

fn emit_dash_run(
    stroke: &HiddenStroke,
    length: f64,
    start: f64,
    end: f64,
    dash_on: f64,
    dash_gap: f64,
    path: &mut BezPath,
) {
    if end <= start {
        return;
    }
    let dash_period = dash_on + dash_gap;
    let s0 = stroke.phase + start * length;
    let s1 = stroke.phase + end * length;
    let first_dash = (s0 / dash_period).floor() as i64;
    let last_dash = (s1 / dash_period).floor() as i64;
    let delta = stroke.to.point - stroke.from.point;
    for index in first_dash..=last_dash {
        let dash_start = (index as f64 * dash_period).max(s0);
        let dash_end = (index as f64 * dash_period + dash_on).min(s1);
        if dash_end <= dash_start {
            continue;
        }
        let t0 = (dash_start - stroke.phase) / length;
        let t1 = (dash_end - stroke.phase) / length;
        path.move_to(stroke.from.point + delta * t0);
        path.line_to(stroke.from.point + delta * t1);
    }
}

fn clip_line(a: Point, b: Point, rect: Rect) -> Option<(f64, f64)> {
    let delta = b - a;
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    for (p, q) in [
        (-delta.x, a.x - rect.x0),
        (delta.x, rect.x1 - a.x),
        (-delta.y, a.y - rect.y0),
        (delta.y, rect.y1 - a.y),
    ] {
        if p.abs() <= f64::EPSILON {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let r = q / p;
        if p < 0.0 {
            low = low.max(r);
        } else {
            high = high.min(r);
        }
        if low > high {
            return None;
        }
    }
    Some((low.clamp(0.0, 1.0), high.clamp(0.0, 1.0)))
}

#[cfg(test)]
mod tests {
    use super::super::SolidPaint;
    use crate::{
        scene::Draw,
        timeline::{DebugRenderOptions, SceneDimensions, Timeline, TrackAccessor},
    };

    fn build(source: &str) -> (Timeline, Vec<animatix_syntax::diagnostics::Diagnostic>) {
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
        (report.output, report.diagnostics)
    }

    const BASE: &str = r#"#0s
space: Space3D, at:(32,32), view:"front" {
  blocker: Sphere, radius:12, color:hex_color("467ba0"), shade:"flat"
  line: Line, from:(-20,5,0), to:(20,5,0), stroke:hex_color("eee1c2"), stroke_width:2, %HIDDEN%
}
"#;

    fn overlay_count(timeline: &Timeline) -> usize {
        timeline
            .evaluate_with_debug(
                0.0,
                SceneDimensions {
                    width: 64,
                    height: 64,
                },
                DebugRenderOptions {
                    compute_hit_regions: true,
                    ..Default::default()
                },
                &mut None,
            )
            .draws()
            .iter()
            .filter(|draw| matches!(draw, Draw::Stroke { .. }))
            .count()
    }

    #[test]
    fn hidden_stroke_overlay_is_opt_in_and_paints_during_pick_render() {
        let (without, no_errors) = build(&BASE.replace("%HIDDEN%", ""));
        assert!(!no_errors.iter().any(|diagnostic| diagnostic.is_error()), "{no_errors:?}");
        let (with, errors) =
            build(&BASE.replace("%HIDDEN%", "hidden_stroke:hex_color(\"eee1c2\")"));
        assert!(!errors.iter().any(|diagnostic| diagnostic.is_error()), "{errors:?}");
        let line = with.world.get_id("line").expect("declared Line");
        let style = with.world.style(line);
        assert_eq!(
            style
                .extras()
                .and_then(|e| e.hidden_stroke.as_ref())
                .map(|track| track.evaluate(0)),
            Some(style.stroke_color.get(0, [1.0; 4])),
            "declaration color must be stored in the style track"
        );
        assert_eq!(overlay_count(&without), 0);
        assert!(
            overlay_count(&with) > 0,
            "hidden overlay should be painted with hit regions enabled"
        );
    }

    #[test]
    fn a_depth_layer_and_hidden_overlay_share_opaque_mesh_occluders() {
        let source = r#"#0s
s: Space3D, at:(32,32), view:"top" {
    panel: SurfacePlot, func:(x,y)=>4, x_domain:(-15,15), y_domain:(-15,15), resolution:3
    wire: Line, from:(-25,0,0), to:(25,0,0), stroke_width:2, hidden_stroke:hex_color("fa3775")
}"#;
        let (timeline, errors) = build(source);
        assert!(!errors.iter().any(|d| d.is_error()), "{errors:?}");
        timeline.set_gpu_spatial(true);
        let scene = timeline.evaluate(
            0.,
            SceneDimensions {
                width: 64,
                height: 64,
            },
        );
        let layer = scene
            .draws()
            .iter()
            .find_map(|draw| match draw {
                Draw::Spatial { layer, .. } => Some(layer),
                _ => None,
            })
            .expect("GPU spatial layer");
        assert!(
            !scene.draws().iter().any(|draw| matches!(draw, Draw::Stroke { .. })),
            "GPU hidden_strokes pass should not emit CPU Draw::Stroke overlays"
        );
        let mesh_idx = layer
            .patches
            .iter()
            .position(|p| matches!(p.shape, crate::scene::SpatialShape::Mesh { .. }))
            .unwrap();
        let hidden_idx = layer
            .patches
            .iter()
            .position(|p| matches!(p.shape, crate::scene::SpatialShape::HiddenStroke { .. }))
            .expect("GPU HiddenStroke patch");
        assert!(mesh_idx < hidden_idx);

        // A mounted Plane stays in the same single GPU SpatialLayer ordered:
        // opaque solids -> GPU hidden dashes -> depth-tested foreground planes.
        let with_art = source.replace(
            "    wire: Line",
            "    art: Plane, xyz:(0,0,6) { ink: Rect, size:(5,5) }\n    wire: Line",
        );
        let (mounted, errors) = build(&with_art);
        assert!(!errors.iter().any(|d| d.is_error()), "{errors:?}");
        mounted.set_gpu_spatial(true);
        let mounted_scene = mounted.evaluate(
            0.,
            SceneDimensions {
                width: 64,
                height: 64,
            },
        );
        let spatial_layers: Vec<_> = mounted_scene
            .draws()
            .iter()
            .filter_map(|draw| match draw {
                Draw::Spatial { layer, .. } => Some(layer),
                _ => None,
            })
            .collect();
        assert_eq!(spatial_layers.len(), 1, "expected single unified GPU spatial layer");
        assert!(
            !mounted_scene.draws().iter().any(|draw| matches!(draw, Draw::Stroke { .. })),
            "no CPU Draw::Stroke fallback expected"
        );
        let hidden_pos = spatial_layers[0]
            .patches
            .iter()
            .position(|p| matches!(p.shape, crate::scene::SpatialShape::HiddenStroke { .. }))
            .unwrap();
        let plane_pos = spatial_layers[0]
            .patches
            .iter()
            .position(|p| matches!(p.shape, crate::scene::SpatialShape::Plane { .. }))
            .unwrap();
        assert!(hidden_pos < plane_pos, "hidden dashes must precede foreground planes");
    }

    #[test]
    fn authored_space_reports_hidden_stroke_during_build() {
        let source = BASE
            .replace("view:\"front\"", "view:\"front\", order:\"authored\"")
            .replace("%HIDDEN%", "hidden_stroke:hex_color(\"dfaa55\")");
        let (_, diagnostics) = build(&source);
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.is_error()
                    && diagnostic.message.contains("hidden_stroke requires Space3D order")
            }),
            "{diagnostics:?}"
        );

        let assignment = r#"#0s
space: Space3D, at:(32,32), order:"authored" {
  line: Line, from:(-20,0,0), to:(20,0,0)
}
line.hidden_stroke = hex_color("dfaa55")
"#;
        let (_, diagnostics) = build(assignment);
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.is_error()
                    && diagnostic.message.contains("hidden_stroke requires Space3D order")
            }),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn only_fully_opaque_solid_paints_hide_model_strokes() {
        assert!(SolidPaint::Constant([1, 2, 3, u8::MAX]).is_opaque());
        assert!(!SolidPaint::Constant([1, 2, 3, 254]).is_opaque());
        assert!(
            SolidPaint::Lit {
                color: [0.1, 0.2, 0.3, 1.0],
                light: [0.0, 0.0, 1.0],
            }
            .is_opaque()
        );
        assert!(
            !SolidPaint::Lit {
                color: [0.1, 0.2, 0.3, 0.999],
                light: [0.0, 0.0, 1.0],
            }
            .is_opaque()
        );
    }
}
