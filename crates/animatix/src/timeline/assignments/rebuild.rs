use super::*;
use crate::ast::Expr;
use crate::timeline::SceneDimensions;
use crate::timeline::animation_track::{GeometryTracks, ShapeTracks, StyleTracks};

// Write size assignments to render geometry and layout extent.

/// A bare percentage expression expressed in canvas pixels.
///
/// `16%` (and the quoted `"16%"` spelling) is a share of the canvas axis whose
/// unit the property uses. Composite expressions keep their ordinary fraction
/// semantics, so the documented `scene_width * 50%` spelling still means half
/// the canvas width instead of being scaled twice.
fn absolute_percent_literal(expr: &Expr, basis: f32) -> Option<Expr> {
    let pct = match expr {
        Expr::Percent(pct) => *pct,
        Expr::Str(text) => text.trim().strip_suffix('%')?.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    Some(Expr::Num(pct / 100.0 * f64::from(basis)))
}

/// Canvas dimensions available to a build-time assignment.
///
/// `scene_width`/`scene_height` are host globals in every build evaluation
/// environment. The scene default is only a fallback for bare timelines that
/// never seeded canvas globals.
fn assignment_canvas_dimensions(env: &Environment) -> SceneDimensions {
    let axis = |name: &str, fallback: u32| match env.get(name) {
        Some(Value::Num(value)) if value.is_finite() && value > 0.0 => value as u32,
        _ => fallback,
    };
    let fallback = SceneDimensions::default();
    SceneDimensions {
        width: axis("scene_width", fallback.width),
        height: axis("scene_height", fallback.height),
    }
}

/// Resolve percentage literals in a `size` assignment against canvas axes.
///
/// `size` is a bounding box, so its first axis uses the canvas width and its
/// second axis the canvas height; a bare scalar percentage sizes the width
/// only, matching `size: 50%` declarations.
fn resolve_size_assignment_expr<'a>(
    value: &'a Expr,
    env: &Environment,
) -> std::borrow::Cow<'a, Expr> {
    let canvas = assignment_canvas_dimensions(env);
    match value {
        Expr::Tuple(axes) | Expr::List(axes) if axes.len() == 2 => {
            let width = absolute_percent_literal(&axes[0], canvas.width as f32);
            let height = absolute_percent_literal(&axes[1], canvas.height as f32);
            if width.is_none() && height.is_none() {
                return std::borrow::Cow::Borrowed(value);
            }
            let axes = vec![
                width.unwrap_or_else(|| axes[0].clone()),
                height.unwrap_or_else(|| axes[1].clone()),
            ];
            std::borrow::Cow::Owned(match value {
                Expr::Tuple(_) => Expr::Tuple(axes),
                _ => Expr::List(axes),
            })
        },
        _ => absolute_percent_literal(value, canvas.width as f32)
            .map_or(std::borrow::Cow::Borrowed(value), std::borrow::Cow::Owned),
    }
}

/// Resolve percentage literals in one `radius` assignment.
///
/// A scalar radius is a half-extent, so `radius` uses the shorter canvas axis
/// while `radius_x`/`radius_y` use width/height.
fn resolve_radius_assignment_expr<'a>(
    property: &str,
    value: &'a Expr,
    env: &Environment,
) -> std::borrow::Cow<'a, Expr> {
    let canvas = assignment_canvas_dimensions(env);
    let basis = match property {
        "radius_x" | "width" => canvas.width as f32,
        "radius_y" | "height" => canvas.height as f32,
        _ => canvas.width.min(canvas.height) as f32,
    };
    absolute_percent_literal(value, basis)
        .map_or(std::borrow::Cow::Borrowed(value), std::borrow::Cow::Owned)
}

/// Warn that a percentage in a frame-time reactive `size` assignment is a
/// fraction, not a canvas share.
///
/// Keyframe assignments resolve a bare percentage literal against the canvas
/// before they are written (see [`handle_size_assignment`]), but reactive
/// `always` bodies are lowered to the frame-time expression VM, where `16%`
/// evaluates as `0.16`.
pub(crate) fn relative_size_assignment_diagnostic(
    property: &str,
    value: &crate::ast::Expr,
    span: Option<crate::ast::Span>,
) -> Option<Diagnostic> {
    use crate::ast::Expr;
    let percent_axis = match value {
        Expr::Percent(_) => true,
        Expr::Tuple(axes) | Expr::List(axes) => {
            axes.iter().any(|axis| matches!(axis, Expr::Percent(_)))
        },
        _ => false,
    };
    (matches!(property, "size" | "width" | "height") && percent_axis).then(|| {
        Diagnostic::warning(
            DiagnosticCode::InvalidPropertyValue,
            DiagnosticPhase::Build,
            "Percent literals in frame-time (`always`) size assignments are numeric fractions. Multiply by scene_width or scene_height, or set the size in a keyframe assignment, where percentages resolve against the canvas.",
        )
        .with_ast_span(span)
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_size_assignment(
    actor_type: &str,
    style: &StyleTracks,
    geometry: &mut GeometryTracks,
    shape: &mut ShapeTracks,
    property: &str,
    op: AssignOp,
    value: &Expr,
    env: &Environment,
    subject: &str,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    instant_delayed: bool,
    yoyo: bool,
    hold_ms: Option<u64>,
    diagnostics: &mut Vec<Diagnostic>,
    coordinate_frame: Option<&crate::timeline::CoordinateFrameComponent>,
) -> [f32; 2] {
    let default_size = DEFAULT_LAYOUT_HALF_SIZE;
    let has_duration = t_end_ms > t_start_ms;
    let base_size = track_value_at_or_before(geometry.size.as_ref(), t_start_ms, default_size);

    let target_size = match property {
        "size" => {
            // Accept Vec2 or a numeric brace pair (`size = {40, 80}`); otherwise keep the prior size.
            // Percentage literals resolve against the canvas before evaluation.
            let resolved = resolve_size_assignment_expr(value, env);
            let resolved_percent = matches!(resolved, std::borrow::Cow::Owned(_));
            let val =
                evaluate_expr_with_lookup_diagnostic(resolved.as_ref(), env, diagnostics, subject);
            let vec2 = val.as_ref().and_then(crate::timeline::lookup::list_as_vec2);
            let current = geometry.size.last(default_size);
            let parsed = match vec2 {
                Some([w, h]) => [w / 2.0, h / 2.0],
                // A bare percentage axis is width-only, like `size: 50%`.
                None if resolved_percent => match val {
                    Some(Value::Num(width)) => [width as f32 / 2.0, current[1]],
                    _ => current,
                },
                None => current,
            };
            if op.is_compound() {
                compound_size_target(op, base_size, val.as_ref(), subject, diagnostics)
                    .unwrap_or(base_size)
            } else {
                parsed
            }
        },
        "radius" => {
            let mut s = geometry.size.last(default_size);
            let resolved = resolve_radius_assignment_expr(property, value, env);
            if let Some(v) =
                evaluate_expr_with_lookup_diagnostic(resolved.as_ref(), env, diagnostics, subject)
            {
                let r = if op.is_compound() {
                    compound_scalar_target(op, base_size[0], &v, subject, diagnostics)
                        .unwrap_or(base_size[0])
                } else {
                    v.as_num() as f32
                };
                s = [r, r];
            }
            s
        },
        "radius_x" => {
            let mut s = geometry.size.last(default_size);
            let resolved = resolve_radius_assignment_expr(property, value, env);
            s[0] =
                evaluate_expr_with_lookup_diagnostic(resolved.as_ref(), env, diagnostics, subject)
                    .map(|v| {
                        if op.is_compound() {
                            compound_scalar_target(op, base_size[0], &v, subject, diagnostics)
                                .unwrap_or(base_size[0])
                        } else {
                            v.as_num() as f32
                        }
                    })
                    .unwrap_or(s[0]);
            s
        },
        "radius_y" => {
            let mut s = geometry.size.last(default_size);
            let resolved = resolve_radius_assignment_expr(property, value, env);
            s[1] =
                evaluate_expr_with_lookup_diagnostic(resolved.as_ref(), env, diagnostics, subject)
                    .map(|v| {
                        if op.is_compound() {
                            compound_scalar_target(op, base_size[1], &v, subject, diagnostics)
                                .unwrap_or(base_size[1])
                        } else {
                            v.as_num() as f32
                        }
                    })
                    .unwrap_or(s[1]);
            s
        },
        "width" => {
            let mut s = geometry.size.last(default_size);
            let resolved = resolve_radius_assignment_expr(property, value, env);
            s[0] =
                evaluate_expr_with_lookup_diagnostic(resolved.as_ref(), env, diagnostics, subject)
                    .map(|v| {
                        let full = if op.is_compound() {
                            compound_scalar_target(op, base_size[0] * 2.0, &v, subject, diagnostics)
                                .unwrap_or(base_size[0] * 2.0)
                        } else {
                            v.as_num() as f32
                        };
                        full / 2.0
                    })
                    .unwrap_or(s[0]);
            s
        },
        "height" => {
            let mut s = geometry.size.last(default_size);
            let resolved = resolve_radius_assignment_expr(property, value, env);
            s[1] =
                evaluate_expr_with_lookup_diagnostic(resolved.as_ref(), env, diagnostics, subject)
                    .map(|v| {
                        let full = if op.is_compound() {
                            compound_scalar_target(op, base_size[1] * 2.0, &v, subject, diagnostics)
                                .unwrap_or(base_size[1] * 2.0)
                        } else {
                            v.as_num() as f32
                        };
                        full / 2.0
                    })
                    .unwrap_or(s[1]);
            s
        },
        _ => geometry.size.last(default_size),
    };

    if yoyo {
        write_yoyo_track(
            &mut geometry.size,
            default_size,
            base_size,
            target_size,
            t_start_ms,
            t_end_ms,
            easing,
            hold_ms,
        );
        let layout_base = geometry.layout_size_get(t_start_ms).unwrap_or(default_size);
        write_yoyo_track(
            &mut geometry.layout_size,
            default_size,
            layout_base,
            target_size,
            t_start_ms,
            t_end_ms,
            easing,
            hold_ms,
        );
    } else if has_duration {
        let start_val = geometry.size.get(t_start_ms, default_size);
        geometry
            .size
            .ensure(default_size)
            .add_keyframe(t_start_ms, start_val, Easing::Linear);
        if let Some(layout_start) = geometry.layout_size_get(t_start_ms) {
            geometry.ensure_layout_size(default_size).add_keyframe(
                t_start_ms,
                layout_start,
                Easing::Linear,
            );
        }
    } else if instant_delayed {
        geometry.size.ensure(default_size);
        geometry.ensure_layout_size(default_size);
        preserve_instant_delayed_value(&mut geometry.size, t_start_ms);
        preserve_instant_delayed_value(&mut geometry.layout_size, t_start_ms);
    }
    if !yoyo {
        geometry.size.ensure(default_size).add_keyframe(t_end_ms, target_size, easing);
        geometry
            .ensure_layout_size(default_size)
            .add_keyframe(t_end_ms, target_size, easing);
    }

    rebuild_vector_paths(
        actor_type,
        style,
        geometry,
        shape,
        t_start_ms,
        t_end_ms,
        easing,
        diagnostics,
        coordinate_frame,
    );

    target_size
}

/// Compound `size` uses the authored full dimensions, while the stored track
/// keeps half extents. A scalar result sizes the width, matching `size: 50%`.
fn compound_size_target(
    op: AssignOp,
    base_half: [f32; 2],
    rhs: Option<&Value>,
    subject: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<[f32; 2]> {
    let base = Value::Vec2([f64::from(base_half[0]) * 2.0, f64::from(base_half[1]) * 2.0]);
    let rhs = rhs.cloned().unwrap_or(Value::Null);
    match crate::timeline::compound_assign::apply_compound_assign(op, &base, &rhs) {
        Ok(Value::Vec2(v)) => Some([(v[0] / 2.0) as f32, (v[1] / 2.0) as f32]),
        Ok(Value::Num(width)) => Some([(width / 2.0) as f32, base_half[1]]),
        Ok(other) => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidCompoundAssignment,
                    DiagnosticPhase::Build,
                    format!("`size {op}` expects a Vec2 or Num result, got {other:?}"),
                )
                .with_subject(subject),
            );
            None
        },
        Err(message) => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidCompoundAssignment,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_subject(subject),
            );
            None
        },
    }
}

/// Compound scalar `radius` / `radius_x` / `radius_y` update.
fn compound_scalar_target(
    op: AssignOp,
    base: f32,
    rhs: &Value,
    subject: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<f32> {
    match crate::timeline::compound_assign::apply_compound_assign(
        op,
        &Value::Num(f64::from(base)),
        rhs,
    ) {
        Ok(Value::Num(value)) => Some(value as f32),
        Ok(other) => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidCompoundAssignment,
                    DiagnosticPhase::Build,
                    format!("`radius {op}` expects a Num result, got {other:?}"),
                )
                .with_subject(subject),
            );
            None
        },
        Err(message) => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidCompoundAssignment,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_subject(subject),
            );
            None
        },
    }
}

pub(super) fn rebuild_vector_paths(
    actor_type: &str,
    style: &StyleTracks,
    geometry: &GeometryTracks,
    shape: &mut ShapeTracks,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    _diagnostics: &mut Vec<Diagnostic>,
    coordinate_frame: Option<&crate::timeline::CoordinateFrameComponent>,
) {
    let default_size = DEFAULT_LAYOUT_HALF_SIZE;
    let default_arc = [0.0, 0.0];
    let has_duration = t_end_ms > t_start_ms;
    let size = geometry.size.last(default_size);
    let shape_type = shape.shape_type.last(ShapeType::Rect);

    if shape_type == ShapeType::Graph {
        // Axes use the Graph’s coordinate frame or its defaults (linear, −10 to 10),
        // never environment fallbacks.
        let frame = coordinate_frame.cloned().unwrap_or_default();
        let stroke_color = style.stroke_color.last(DEFAULT_WHITE);
        let new_paths = build_graph_axis_paths(size, stroke_color, &frame);

        if has_duration {
            let start_paths = shape.evaluate_vector_paths_value(style, t_start_ms);
            shape.vector_paths.ensure(Vec::new()).add_keyframe(
                t_start_ms,
                start_paths,
                Easing::Linear,
            );
        } else if t_end_ms > 0 {
            preserve_instant_delayed_value(&mut shape.vector_paths, t_end_ms);
        }
        shape.vector_paths.ensure(Vec::new()).add_keyframe(t_end_ms, new_paths, easing);
        return;
    }

    let line_from = shape.line_from.last([-50.0, 0.0]);
    let line_to = shape.line_to.last([50.0, 0.0]);
    let arc_angles = shape.arc_angles.last(default_arc);
    let color = style.color.last(DEFAULT_WHITE);
    // Derive caps from the bare track’s type; World-aware callers apply overrides.
    let caps = animatix_core::builtins::caps_for_type(actor_type).unwrap_or_default();
    let stroke_width = style.stroke_width.last(caps.default_stroke_width());
    let stroke_color = style.stroke_color.last(DEFAULT_WHITE);
    let fill_opacity = style.fill_opacity.last(1.0);

    let mut vector_shape_state = VectorShapeState::new(shape_type, size);
    if let VectorShapeState::Rect(rect) = &mut vector_shape_state {
        rect.corner_radius = shape.corner_radius.last(0.0);
    }
    match &mut vector_shape_state {
        VectorShapeState::Line(line) => {
            line.line_from = shape.line_from.last([-50.0, 0.0]);
            line.line_to = shape.line_to.last([50.0, 0.0]);
        },
        VectorShapeState::Arrow(arrow) => {
            arrow.from = shape.line_from.last([-50.0, 0.0]);
            arrow.to = shape.line_to.last([50.0, 0.0]);
            arrow.head_size = shape.head_size.last(10.0);
        },
        VectorShapeState::Callout(callout) => {
            callout.from = shape.line_from.last([-100.0, 0.0]);
            callout.to = shape.line_to.last([100.0, 0.0]);
            callout.head_size = shape.head_size.last(10.0);
        },
        VectorShapeState::Polygon(poly) => {
            poly.points = shape.points.last(Vec::new());
            if !poly.points.is_empty() {
                use crate::timeline::KurboShape;
                let pts: Vec<kurbo::Point> = poly
                    .points
                    .iter()
                    .map(|&[x, y]| kurbo::Point::new(x as f64, y as f64))
                    .collect();
                poly.custom_path = Some(KurboShape::Polygon { points: pts }.to_path_default());
            }
        },
        VectorShapeState::Path(path_state) => {
            let commands_svg = shape.commands.last(String::new());
            if !commands_svg.is_empty()
                && let Ok(path) = kurbo::BezPath::from_svg(&commands_svg)
            {
                path_state.custom_path = Some(path);
            }
        },
        _ => {}, // Non-custom-path vector shapes (e.g. Rect, Ellipse) need no path points restore.
    }
    let target_vello_path = build_vector_shape_vello_path(
        shape_type,
        &vector_shape_state,
        VectorShapeStyle {
            color,
            stroke_width,
            stroke_color,
            fill_opacity,
            line_cap: 0,
            line_join: 0,
        },
    )
    .unwrap_or_else(|| {
        build_shape_vello_path(
            shape_type,
            size,
            line_from,
            line_to,
            arc_angles,
            color,
            stroke_width,
            stroke_color,
            fill_opacity,
        )
    });

    if has_duration {
        let start_paths = shape.evaluate_vector_paths_value(style, t_start_ms);
        shape
            .vector_paths
            .ensure(Vec::new())
            .add_keyframe(t_start_ms, start_paths, Easing::Linear);
    } else if t_end_ms > 0 {
        preserve_instant_delayed_value(&mut shape.vector_paths, t_end_ms);
    }
    shape
        .vector_paths
        .ensure(Vec::new())
        .add_keyframe(t_end_ms, vec![target_vello_path], easing);
}

pub(super) fn scale_plot_curve_paths(
    style: &StyleTracks,
    shape: &mut ShapeTracks,
    scale_x: f32,
    scale_y: f32,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
) {
    if (scale_x - 1.0).abs() < f32::EPSILON && (scale_y - 1.0).abs() < f32::EPSILON {
        return;
    }

    let has_duration = t_end_ms > t_start_ms;
    let current_paths = shape.evaluate_vector_paths_value(style, t_end_ms);
    if current_paths.is_empty() {
        return;
    }

    let scale_transform = kurbo::Affine::scale_non_uniform(scale_x as f64, scale_y as f64);
    let scaled_paths: Vec<VelloPath> = current_paths
        .into_iter()
        .map(|mut vp| {
            // Reuse uniquely owned geometry instead of allocating paths on resize.
            std::sync::Arc::make_mut(&mut vp.path).apply_affine(scale_transform);
            vp
        })
        .collect();

    if has_duration {
        let start_paths = shape.evaluate_vector_paths_value(style, t_start_ms);
        shape
            .vector_paths
            .ensure(Vec::new())
            .add_keyframe(t_start_ms, start_paths, Easing::Linear);
    } else if t_end_ms > 0 {
        preserve_instant_delayed_value(&mut shape.vector_paths, t_end_ms);
    }
    shape
        .vector_paths
        .ensure(Vec::new())
        .add_keyframe(t_end_ms, scaled_paths, easing);
}

pub(super) fn affects_shape_geometry(property: &str) -> bool {
    lookup_property(property).is_some_and(|schema| schema.affects_vector_paths())
}

pub(super) fn push_unsupported_assignment_property_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
    target_key: &str,
    property: &str,
) {
    diagnostics.push(
        Diagnostic::error(
            DiagnosticCode::UnsupportedAssignmentProperty,
            DiagnosticPhase::Build,
            format!(
                "Assignment property '{property}' on '{target_key}' is not part of the current runtime assignment surface; ignoring this assignment."
            ),
        )
        .with_subject(subject),
    );
}
