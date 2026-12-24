//! Shape family evaluation and render systems (Rect, Ellipse, Line, Arrow, Polygon, Path).

use crate::primitives::{
    EvaluateCtx, RenderCommand, RenderCtx, TextCompileCtx, build_arrow_parts,
    evaluate_shape_render, resolve_half_size,
};
use crate::renderer::error::RenderError;
use crate::timeline::actor_points::track::{PointValue, sample_point};
use crate::timeline::kurbo_shapes::KurboShape;
use crate::timeline::shapes::{
    ArrowState, EllipseState, LineState, PathState, PolygonState, RectState,
};
use crate::timeline::{
    DEFAULT_LAYOUT_HALF_SIZE, TrackAccessor, Value, VectorShapeState, VelloPath,
};

// ── Render functions ─────────────────────────────────────────────────────────

/// Render a `Rect` shape into Vello paths.
pub fn render_rect(ctx: &RenderCtx) -> Option<Vec<VelloPath>> {
    let VectorShapeState::Rect(state) = ctx.state else {
        return None;
    };
    let (x0, y0) = (-(state.size[0] as f64), -(state.size[1] as f64));
    let (x1, y1) = (state.size[0] as f64, state.size[1] as f64);
    let shape = if state.corner_radius > 0.0 {
        KurboShape::rounded_rect(x0, y0, x1, y1, state.corner_radius as f64)
    } else {
        KurboShape::Rect { x0, y0, x1, y1 }
    };
    let path = ctx.shape.expect("shape tier").shape_path_memoized(&shape);
    Some(vec![crate::timeline::shapes::build_vello_path(
        path,
        ctx.style.color,
        ctx.style.stroke_color,
        ctx.style.stroke_width,
        ctx.style.fill_opacity,
        false,
    )])
}

/// Append cubic Bézier arc segments along an ellipse centered at `(0, 0)`.
fn append_ellipse_arc_cubics(
    path: &mut kurbo::BezPath,
    rx: f64,
    ry: f64,
    start_angle: f64,
    end_angle: f64,
    move_first: bool,
) {
    let sweep = end_angle - start_angle;
    if sweep.abs() <= 1e-9 {
        if move_first {
            path.move_to((rx * start_angle.cos(), ry * start_angle.sin()));
        }
        return;
    }
    let steps = ((sweep.abs() / std::f64::consts::FRAC_PI_2).ceil() as usize).max(1);
    let step = sweep / (steps as f64);
    let k = (4.0 / 3.0) * (step / 4.0).tan();

    let p_start = (rx * start_angle.cos(), ry * start_angle.sin());
    if move_first {
        path.move_to(p_start);
    } else {
        path.line_to(p_start);
    }

    for i in 0..steps {
        let a0 = start_angle + step * (i as f64);
        let a1 = if i + 1 == steps {
            end_angle
        } else {
            start_angle + step * ((i + 1) as f64)
        };
        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();
        let p0x = rx * c0;
        let p0y = ry * s0;
        let p3x = rx * c1;
        let p3y = ry * s1;
        let p1 = (p0x - k * rx * s0, p0y + k * ry * c0);
        let p2 = (p3x + k * rx * s1, p3y - k * ry * c1);
        path.curve_to(p1, p2, (p3x, p3y));
    }
}

/// Build an ellipse arc, pie wedge, or annular ring sector using cubic Bézier segments.
pub fn build_ellipse_sector_path(
    rx: f64,
    ry: f64,
    start_angle: f64,
    end_angle: f64,
    inner_radius: f64,
    close_to_center: bool,
    rotation: f64,
) -> kurbo::BezPath {
    let mut path = kurbo::BezPath::new();
    let ir = inner_radius.max(0.0);
    if ir > 0.0 {
        let irx = ir.min(rx.max(0.0));
        let iry = ir.min(ry.max(0.0));
        append_ellipse_arc_cubics(&mut path, rx, ry, start_angle, end_angle, true);
        append_ellipse_arc_cubics(&mut path, irx, iry, end_angle, start_angle, false);
        path.close_path();
    } else if close_to_center {
        path.move_to((0.0, 0.0));
        append_ellipse_arc_cubics(&mut path, rx, ry, start_angle, end_angle, false);
        path.close_path();
    } else {
        append_ellipse_arc_cubics(&mut path, rx, ry, start_angle, end_angle, true);
    }
    if rotation != 0.0 {
        path.apply_affine(kurbo::Affine::rotate(rotation));
    }
    path
}

/// Render an `Ellipse` shape into Vello paths.
pub fn render_ellipse(ctx: &RenderCtx) -> Option<Vec<VelloPath>> {
    let VectorShapeState::Ellipse(state) = ctx.state else {
        return None;
    };
    let is_full = (state.end_angle - state.start_angle).abs() >= std::f32::consts::TAU - 1e-5
        && state.inner_radius <= 0.0;
    let path = if is_full {
        let shape = KurboShape::Ellipse {
            center: kurbo::Point::new(0.0, 0.0),
            radii: kurbo::Vec2::new(state.size[0] as f64, state.size[1] as f64),
            rotation: state.rotation as f64,
        };
        ctx.shape.expect("shape tier").shape_path_memoized(&shape)
    } else {
        let close_to_center = ctx.style.fill_opacity > 0.0 && state.inner_radius <= 0.0;
        std::sync::Arc::new(build_ellipse_sector_path(
            state.size[0] as f64,
            state.size[1] as f64,
            state.start_angle as f64,
            state.end_angle as f64,
            state.inner_radius as f64,
            close_to_center,
            state.rotation as f64,
        ))
    };
    Some(vec![crate::timeline::shapes::build_vello_path(
        path,
        ctx.style.color,
        ctx.style.stroke_color,
        ctx.style.stroke_width,
        ctx.style.fill_opacity,
        false,
    )])
}

/// Render a `Line` shape into Vello paths.
pub fn render_line(ctx: &RenderCtx) -> Option<Vec<VelloPath>> {
    let VectorShapeState::Line(state) = ctx.state else {
        return None;
    };
    let shape = KurboShape::Line {
        p0: kurbo::Point::new(state.line_from[0] as f64, state.line_from[1] as f64),
        p1: kurbo::Point::new(state.line_to[0] as f64, state.line_to[1] as f64),
    };
    let path = ctx.shape.expect("shape tier").shape_path_memoized(&shape);
    Some(vec![crate::timeline::shapes::build_vello_path(
        path,
        ctx.style.color,
        ctx.style.stroke_color,
        ctx.style.stroke_width,
        0.0,
        true,
    )])
}

/// Render an `Arrow` shape into Vello paths (stroked shaft + filled arrowhead).
pub fn render_arrow(ctx: &RenderCtx) -> Option<Vec<VelloPath>> {
    let VectorShapeState::Arrow(state) = ctx.state else {
        return None;
    };
    let (shaft, head) = build_arrow_parts(state.from, state.to, state.head_size);
    let head_color = peniko::Color::from_rgba8(
        (ctx.style.stroke_color[0] * 255.0) as u8,
        (ctx.style.stroke_color[1] * 255.0) as u8,
        (ctx.style.stroke_color[2] * 255.0) as u8,
        (ctx.style.stroke_color[3] * 255.0) as u8,
    );
    let shaft_stroke =
        crate::timeline::shapes::shape_stroke(ctx.style.stroke_color, ctx.style.stroke_width)
            .or(Some((head_color, 1.0)));

    let mut paths = Vec::with_capacity(if head.is_some() { 2 } else { 1 });
    paths.push(VelloPath {
        path: std::sync::Arc::new(shaft),
        fill: if head.is_none() {
            Some(head_color)
        } else {
            None
        },
        stroke: shaft_stroke,
        line_cap: 0,
        line_join: 0,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: None,
        stroke_gradient: None,
    });
    if let Some(head_path) = head {
        paths.push(VelloPath {
            path: std::sync::Arc::new(head_path),
            fill: Some(head_color),
            stroke: None,
            line_cap: 0,
            line_join: 0,
            dash_pattern: None,
            dash_offset: 0.0,
            fill_gradient: None,
            stroke_gradient: None,
        });
    }
    Some(paths)
}

/// Render a `Polygon` shape into Vello paths.
pub fn render_polygon(ctx: &RenderCtx) -> Option<Vec<VelloPath>> {
    let VectorShapeState::Polygon(state) = ctx.state else {
        return None;
    };
    let shape = if !state.points.is_empty() {
        let points = state
            .points
            .iter()
            .map(|p| kurbo::Point::new(p[0] as f64, p[1] as f64))
            .collect();
        KurboShape::Polygon { points }
    } else if let Some(custom_path) = &state.custom_path {
        KurboShape::Path {
            path: custom_path.clone(),
        }
    } else {
        KurboShape::Polygon { points: Vec::new() }
    };
    let path = ctx.shape.expect("shape tier").shape_path_memoized(&shape);
    Some(vec![crate::timeline::shapes::build_vello_path(
        path,
        ctx.style.color,
        ctx.style.stroke_color,
        ctx.style.stroke_width,
        ctx.style.fill_opacity,
        false,
    )])
}

/// Render a `Path` shape into Vello paths.
pub fn render_path(ctx: &RenderCtx) -> Option<Vec<VelloPath>> {
    let VectorShapeState::Path(state) = ctx.state else {
        return None;
    };
    let path = std::sync::Arc::new(state.custom_path.clone().unwrap_or_else(kurbo::BezPath::new));
    Some(vec![crate::timeline::shapes::build_vello_path(
        path,
        ctx.style.color,
        ctx.style.stroke_color,
        ctx.style.stroke_width,
        ctx.style.fill_opacity,
        false,
    )])
}

/// Fast direct-to-`Scene` evaluation for undecorated `Rect` / `RoundedRect` / `Ellipse`
/// actors when `collect_items == false`, skipping `Vec<VelloPath>` and `Vec<RenderCommand>`
/// allocations (and skipping `BezPath` + `Arc::new` completely for unrounded `Rect`s).
pub(crate) fn try_evaluate_rect_or_ellipse_direct(
    ctx: &EvaluateCtx,
    kind: animatix_core::caps::ShapeKind,
) -> Option<crate::timeline::caches::DirectShapeDraw> {
    use crate::primitives::styling::{
        analytic_shape_bounds, can_use_direct_shape_fast_path, sample_shape_style,
    };
    use crate::timeline::caches::{DirectShapeDraw, DirectShapeGeometry};
    use kurbo::Shape as _;

    if !matches!(
        kind,
        animatix_core::caps::ShapeKind::Rect | animatix_core::caps::ShapeKind::Ellipse
    ) || !can_use_direct_shape_fast_path(ctx)
    {
        return None;
    }
    let world = ctx.world?;
    let shape = ctx.shape?;
    let epoch = world.shape_epoch();
    let style = sample_shape_style(ctx.style, ctx.caps, ctx.time_ms, ctx.overrides);
    let fill = if style.fill_opacity > 0.0 {
        Some(peniko::Color::from_rgba8(
            (style.color[0] * 255.0) as u8,
            (style.color[1] * 255.0) as u8,
            (style.color[2] * 255.0) as u8,
            (style.color[3] * 255.0 * style.fill_opacity) as u8,
        ))
    } else {
        None
    };
    let stroke = crate::timeline::shapes::shape_stroke(style.stroke_color, style.stroke_width);

    match kind {
        animatix_core::caps::ShapeKind::Rect => {
            let half_size = resolve_half_size(
                ctx.geometry.size.get(ctx.time_ms, DEFAULT_LAYOUT_HALF_SIZE),
                ctx.overrides,
            );
            let mut corner_radius = shape.corner_radius.get(ctx.time_ms, 0.0);
            let corner_radius_id = crate::timeline::modifiers::hot_property_ids().corner_radius;
            if let Some(overrides) = ctx.overrides
                && let Some(Value::Num(radius)) =
                    overrides.get_by_id(corner_radius_id, "corner_radius")
            {
                corner_radius = *radius as f32;
            }
            let state = RectState {
                size: half_size,
                corner_radius,
            };
            let (x0, y0) = (-(state.size[0] as f64), -(state.size[1] as f64));
            let (x1, y1) = (state.size[0] as f64, state.size[1] as f64);
            let rect = kurbo::Rect::new(x0, y0, x1, y1);
            let local_bounds = world.memoize_direct_shape_bounds(
                ctx.id,
                epoch,
                &VectorShapeState::Rect(state),
                || rect,
            );
            let geometry = if corner_radius > 0.0 {
                let rounded = KurboShape::rounded_rect(x0, y0, x1, y1, corner_radius as f64);
                DirectShapeGeometry::Path(shape.shape_path_memoized(&rounded))
            } else {
                DirectShapeGeometry::Rect(rect)
            };
            Some(DirectShapeDraw {
                geometry,
                local_bounds,
                fill,
                stroke,
            })
        },
        animatix_core::caps::ShapeKind::Ellipse => {
            let half_size = resolve_half_size(
                ctx.geometry.size.get(ctx.time_ms, DEFAULT_LAYOUT_HALF_SIZE),
                ctx.overrides,
            );
            let arc_angles = shape.arc_angles.get(ctx.time_ms, [0.0, 0.0]);
            let rot = ctx.geometry.rotation.get(ctx.time_ms, 0.0);
            let hot = crate::timeline::modifiers::hot_property_ids();
            let sample_ellipse_f32 = |name: &'static str,
                                      id: Option<animatix_core::property::PropertyId>,
                                      default: f32|
             -> f32 {
                if let Some(Value::Num(v)) = ctx.overrides.and_then(|ov| ov.get_by_id(id, name))
                    && v.is_finite()
                {
                    return *v as f32;
                }
                match ctx
                    .read_property_value(crate::timeline::ActorField::Tagged(name), ctx.time_ms)
                {
                    Some(crate::timeline::property_engine::PropertyValue::F32(v))
                        if v.is_finite() =>
                    {
                        v
                    },
                    _ => default,
                }
            };
            let start_angle = sample_ellipse_f32("start_angle", hot.start_angle, 0.0);
            let end_angle = sample_ellipse_f32("end_angle", hot.end_angle, std::f32::consts::TAU);
            let inner_radius = sample_ellipse_f32("inner_radius", hot.inner_radius, 0.0);
            if (end_angle - start_angle).abs() < std::f32::consts::TAU - 1e-5 || inner_radius > 0.0
            {
                return None;
            }
            let mut state = EllipseState {
                size: half_size,
                arc_angles,
                rotation: if rot != 0.0 { rot } else { 0.0 },
                start_angle,
                end_angle,
                inner_radius,
            };
            if let Some(overrides) = ctx.overrides
                && let Some(Value::Num(r)) = overrides.get("rotation")
            {
                state.rotation = *r as f32;
            }
            let kurbo_shape = KurboShape::Ellipse {
                center: kurbo::Point::new(0.0, 0.0),
                radii: kurbo::Vec2::new(state.size[0] as f64, state.size[1] as f64),
                rotation: state.rotation as f64,
            };
            let path = shape.shape_path_memoized(&kurbo_shape);
            let wrapped = VectorShapeState::Ellipse(state);
            let local_bounds = world.memoize_direct_shape_bounds(ctx.id, epoch, &wrapped, || {
                analytic_shape_bounds(&wrapped).unwrap_or_else(|| path.bounding_box())
            });
            Some(DirectShapeDraw {
                geometry: DirectShapeGeometry::Path(path),
                local_bounds,
                fill,
                stroke,
            })
        },
        _ => None,
    }
}

// ── Evaluate functions ───────────────────────────────────────────────────────

/// Evaluate draw commands for a `Rect` actor.
pub fn evaluate_rect(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let half_size = resolve_half_size(
        ctx.geometry.size.get(ctx.time_ms, DEFAULT_LAYOUT_HALF_SIZE),
        ctx.overrides,
    );
    let mut state = RectState {
        size: half_size,
        corner_radius: ctx.shape.map(|s| s.corner_radius.get(ctx.time_ms, 0.0)).unwrap_or(0.0),
    };

    if let Some(overrides) = ctx.overrides
        && let Some(Value::Num(radius)) = overrides.get_by_id(
            crate::timeline::modifiers::hot_property_ids().corner_radius,
            "corner_radius",
        )
    {
        state.corner_radius = *radius as f32;
    }

    evaluate_shape_render(render_rect, "Rect", ctx, &VectorShapeState::Rect(state))
}

/// Evaluate draw commands for an `Ellipse` actor.
pub fn evaluate_ellipse(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let geometry = ctx.geometry;
    let half_size =
        resolve_half_size(geometry.size.get(ctx.time_ms, DEFAULT_LAYOUT_HALF_SIZE), ctx.overrides);
    let arc_angles = ctx
        .shape
        .expect("ellipse primitive requires shape component")
        .arc_angles
        .get(ctx.time_ms, [0.0, 0.0]);
    let rot = geometry.rotation.get(ctx.time_ms, 0.0);

    let hot = crate::timeline::modifiers::hot_property_ids();
    let sample_ellipse_f32 = |name: &'static str,
                              id: Option<animatix_core::property::PropertyId>,
                              default: f32|
     -> f32 {
        if let Some(Value::Num(v)) = ctx.overrides.and_then(|ov| ov.get_by_id(id, name))
            && v.is_finite()
        {
            return *v as f32;
        }
        match ctx.read_property_value(crate::timeline::ActorField::Tagged(name), ctx.time_ms) {
            Some(crate::timeline::property_engine::PropertyValue::F32(v)) if v.is_finite() => v,
            _ => default,
        }
    };
    let start_angle = sample_ellipse_f32("start_angle", hot.start_angle, 0.0);
    let end_angle = sample_ellipse_f32("end_angle", hot.end_angle, std::f32::consts::TAU);
    let inner_radius = sample_ellipse_f32("inner_radius", hot.inner_radius, 0.0);

    let mut state = EllipseState {
        size: half_size,
        arc_angles,
        rotation: if rot != 0.0 { rot } else { 0.0 },
        start_angle,
        end_angle,
        inner_radius,
    };

    if let Some(overrides) = ctx.overrides
        && let Some(Value::Num(r)) = overrides.get("rotation")
    {
        state.rotation = *r as f32;
    }

    evaluate_shape_render(render_ellipse, "Ellipse", ctx, &VectorShapeState::Ellipse(state))
}

fn line_endpoint(
    ctx: &EvaluateCtx<'_>,
    track: Option<&crate::timeline::PropertyTrack<PointValue>>,
    fallback: [f32; 2],
) -> [f32; 2] {
    let Some(track) = track else { return fallback };
    let determinant = ctx.local_transform.determinant();
    if determinant == 0.0 || !determinant.is_finite() {
        return fallback;
    }
    let sample =
        sample_point(track, ctx.time_ms, Some(ctx.scene_dimensions), fallback, &|id, point| {
            ctx.target_resolver?.actor_point(id, point)
        });
    sample.texture_uv(ctx.local_transform.inverse(), [1, 1])
}

/// Evaluate draw commands for a `Line` actor.
pub fn evaluate_line(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let shape = ctx.shape.expect("line primitive requires shape component");
    let mut line_from = shape.line_from.get(ctx.time_ms, [-50.0, 0.0]);
    let mut line_to = shape.line_to.get(ctx.time_ms, [50.0, 0.0]);

    line_from = line_endpoint(ctx, shape.from_anchor.as_deref(), line_from);
    line_to = line_endpoint(ctx, shape.to_anchor.as_deref(), line_to);

    if let Some(overrides) = ctx.overrides {
        if let Some(Value::Vec2(from)) = overrides.get("from") {
            line_from = [from[0] as f32, from[1] as f32];
        }
        if let Some(Value::Vec2(to)) = overrides.get("to") {
            line_to = [to[0] as f32, to[1] as f32];
        }
    }

    let state = LineState {
        line_from,
        line_to,
        size: [0.0, 0.0],
    };

    evaluate_shape_render(render_line, "Line", ctx, &VectorShapeState::Line(state))
}

/// Evaluate draw commands for an `Arrow` actor.
pub fn evaluate_arrow(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let shape = ctx.shape.expect("arrow primitive requires shape component");
    let mut line_from = shape.line_from.get(ctx.time_ms, [-50.0, 0.0]);
    let mut line_to = shape.line_to.get(ctx.time_ms, [50.0, 0.0]);
    let mut head_size = shape.head_size.get(ctx.time_ms, 10.0);

    line_from = line_endpoint(ctx, shape.from_anchor.as_deref(), line_from);
    line_to = line_endpoint(ctx, shape.to_anchor.as_deref(), line_to);

    if let Some(overrides) = ctx.overrides {
        if let Some(Value::Vec2(from)) = overrides.get("from") {
            line_from = [from[0] as f32, from[1] as f32];
        }
        if let Some(Value::Vec2(to)) = overrides.get("to") {
            line_to = [to[0] as f32, to[1] as f32];
        }
        if let Some(Value::Num(value)) = overrides.get("head_size") {
            head_size = *value as f32;
        }
    }

    let state = ArrowState {
        from: line_from,
        to: line_to,
        head_size,
    };

    evaluate_shape_render(render_arrow, "Arrow", ctx, &VectorShapeState::Arrow(state))
}

/// Evaluate draw commands for a `Polygon` actor.
pub fn evaluate_polygon(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let geometry = ctx.geometry;
    let half_size =
        resolve_half_size(geometry.size.get(ctx.time_ms, DEFAULT_LAYOUT_HALF_SIZE), ctx.overrides);
    let shape = ctx.shape.expect("polygon primitive requires shape component");
    let points = shape.points.get(ctx.time_ms, Vec::new());
    let rot = geometry.rotation.get(ctx.time_ms, 0.0);
    let vector_paths = shape.evaluate_vector_paths(
        ctx.style,
        ctx.time_ms,
        ctx.world.map_or(0, |world| world.shape_epoch()),
    );

    let mut state = PolygonState {
        size: half_size,
        regular_polygon_sides: 0,
        regular_polygon_radius: half_size[0],
        custom_path: vector_paths.first().map(|vp| vp.path.as_ref().clone()),
        rotation: if rot != 0.0 { rot } else { 0.0 },
        points,
    };

    if let Some(overrides) = ctx.overrides
        && let Some(Value::Num(r)) = overrides.get("rotation")
    {
        state.rotation = *r as f32;
    }

    evaluate_shape_render(render_polygon, "Polygon", ctx, &VectorShapeState::Polygon(state))
}

/// Evaluate draw commands for a `Path` actor.
pub fn evaluate_path(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let half_size = ctx.geometry.size.get(ctx.time_ms, DEFAULT_LAYOUT_HALF_SIZE);
    let custom_path = match ctx.overrides.and_then(|values| values.get("commands")) {
        Some(commands) => {
            Some(crate::timeline::path_commands::to_path(commands).map_err(|err| {
                RenderError::FrameRender(format!(
                    "{}.commands at {}ms: {err}",
                    ctx.label, ctx.time_ms
                ))
            })?)
        },
        None => ctx.vector_paths.first().map(|path| path.path.as_ref().clone()),
    };
    let state = PathState {
        size: resolve_half_size(half_size, ctx.overrides),
        custom_path,
    };

    evaluate_shape_render(render_path, "Path", ctx, &VectorShapeState::Path(state))
}
