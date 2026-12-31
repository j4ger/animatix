use super::lookup::{
    evaluate_expr_with_lookup_diagnostic, parse_numeric_vec2_with_lookup_diagnostic,
};
use super::{
    Environment, Interpolate, PlacementMode, PositionBinding, SceneAnchor, SceneDimensions,
};
use crate::ast::{BinaryOp, Expr, UnaryOp};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::easing::Easing;
use crate::timeline::Value;
use crate::timeline::animation_track::GeometryTracks;
use crate::timeline::property_track::{PropertyTrack, TrackAccessor};

pub(crate) fn parse_scene_anchor(expr: &Expr) -> Option<SceneAnchor> {
    let (actor, anchor) = super::lookup::actor_anchor_reference(expr)?;
    (actor == "scene").then_some(anchor)
}

pub(crate) fn parse_bare_scene_anchor(expr: &Expr) -> Option<SceneAnchor> {
    match expr {
        Expr::Ident(name) => SceneAnchor::from_str(name),
        _ => None,
    }
}

fn is_bare_center_anchor(expr: &Expr, env: &Environment) -> bool {
    matches!(expr, Expr::Ident(name) if name == "center" && !env.is_canvas_builtin_shadowed("center"))
}

fn expr_contains_percent(expr: &Expr) -> bool {
    let mut found = false;
    animatix_syntax::walk::walk_expr(expr, &mut |node| {
        if matches!(node, Expr::Percent(_)) {
            found = true;
        }
    });
    found
}

fn eval_numeric_factor(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<f32> {
    match evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)? {
        Value::Num(n) => Some(n as f32),
        other => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("'{subject}' coordinate expects a number, got {other:?}"),
                )
                .with_subject(subject),
            );
            None
        },
    }
}

fn combine_opt_pct(lhs: Option<f32>, rhs: Option<f32>, sign: f32) -> Option<f32> {
    match (lhs, rhs) {
        (Some(a), Some(b)) => Some(a + sign * b),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(sign * b),
        (None, None) => None,
    }
}

fn parse_axis_coord(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<(Option<f32>, f32)> {
    if !expr_contains_percent(expr) {
        return eval_numeric_factor(expr, env, diagnostics, subject).map(|px| (None, px));
    }
    match expr {
        Expr::Percent(pct) => Some((Some(*pct as f32 / 100.0), 0.0)),
        Expr::Unary(UnaryOp::Neg, inner) => {
            let (pct, px) = parse_axis_coord(inner, env, diagnostics, subject)?;
            Some((pct.map(|p| -p), -px))
        },
        Expr::Binary(lhs, op @ (BinaryOp::Add | BinaryOp::Sub), rhs) => {
            let sign = if matches!(op, BinaryOp::Add) {
                1.0
            } else {
                -1.0
            };
            let (lp, lx) = parse_axis_coord(lhs, env, diagnostics, subject)?;
            let (rp, rx) = parse_axis_coord(rhs, env, diagnostics, subject)?;
            Some((combine_opt_pct(lp, rp, sign), lx + sign * rx))
        },
        Expr::Binary(lhs, BinaryOp::Mul, rhs) => {
            if !expr_contains_percent(lhs) {
                let k = eval_numeric_factor(lhs, env, diagnostics, subject)?;
                let (rp, rx) = parse_axis_coord(rhs, env, diagnostics, subject)?;
                Some((rp.map(|p| p * k), rx * k))
            } else if !expr_contains_percent(rhs) {
                let k = eval_numeric_factor(rhs, env, diagnostics, subject)?;
                let (lp, lx) = parse_axis_coord(lhs, env, diagnostics, subject)?;
                Some((lp.map(|p| p * k), lx * k))
            } else {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("'{subject}' cannot multiply two percentage expressions"),
                    )
                    .with_subject(subject),
                );
                None
            }
        },
        Expr::Binary(lhs, BinaryOp::Div, rhs) if !expr_contains_percent(rhs) => {
            let k = eval_numeric_factor(rhs, env, diagnostics, subject)?;
            if k == 0.0 {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("'{subject}' divides by zero in percentage expression"),
                    )
                    .with_subject(subject),
                );
                return None;
            }
            let (lp, lx) = parse_axis_coord(lhs, env, diagnostics, subject)?;
            Some((lp.map(|p| p / k), lx / k))
        },
        _ => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "'{subject}' only supports affine percentage expressions such as 50% + 20"
                    ),
                )
                .with_subject(subject),
            );
            None
        },
    }
}

fn parse_percent_or_mixed_binding(
    expr: &Expr,
    offset: [f32; 2],
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PositionBinding> {
    let Expr::Tuple(items) = expr else {
        return None;
    };
    if items.len() != 2 || (!expr_contains_percent(&items[0]) && !expr_contains_percent(&items[1]))
    {
        return None;
    }
    let (x_pct, x_px) = parse_axis_coord(&items[0], env, diagnostics, subject)?;
    let (y_pct, y_px) = parse_axis_coord(&items[1], env, diagnostics, subject)?;
    if let (Some(x), Some(y)) = (x_pct, y_pct)
        && x_px == 0.0
        && y_px == 0.0
    {
        return Some(PositionBinding::ScenePercent { x, y, offset });
    }
    Some(PositionBinding::AxisPercent {
        x_pct,
        x_px,
        y_pct,
        y_px,
        offset,
    })
}

pub(crate) fn resolve_position_binding_with_lookup_diagnostic(
    at_expr: Option<&Expr>,
    anchor_expr: Option<&Expr>,
    offset_expr: Option<&Expr>,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<(PositionBinding, Option<[f32; 2]>)> {
    let offset = offset_expr
        .and_then(|expr| parse_numeric_vec2_with_lookup_diagnostic(expr, env, diagnostics, subject))
        .unwrap_or([0.0, 0.0]);

    // ── Conflict detection ──
    // Warn when both `at` and `anchor` specify a position; `anchor` takes precedence.
    if let Some(anchor_expr) = anchor_expr {
        let scene_anchor =
            parse_scene_anchor(anchor_expr).or_else(|| parse_bare_scene_anchor(anchor_expr));
        let percent_binding = if scene_anchor.is_none() {
            parse_percent_or_mixed_binding(anchor_expr, offset, env, diagnostics, subject)
        } else {
            None
        };
        let is_position_binding = scene_anchor.is_some() || percent_binding.is_some();
        if is_position_binding {
            let mut probe_diagnostics = Vec::new();
            let at_resolves = at_expr
                .map(|expr| {
                    parse_scene_anchor(expr).is_some()
                        || is_bare_center_anchor(expr, env)
                        || parse_percent_or_mixed_binding(
                            expr,
                            offset,
                            env,
                            &mut probe_diagnostics,
                            subject,
                        )
                        .is_some()
                        || parse_numeric_vec2_with_lookup_diagnostic(
                            expr,
                            env,
                            &mut probe_diagnostics,
                            subject,
                        )
                        .is_some()
                })
                .unwrap_or(false);
            if at_resolves {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::ConflictingPositionBinding,
                        DiagnosticPhase::Build,
                        format!(
                            "`at` and `anchor` both specify position for '{subject}'; `anchor` takes precedence (remove `at` and use `offset: (dx, dy)` to nudge from `anchor`)."
                        ),
                    )
                    .with_subject(subject),
                );
            }
        }

        if let Some(anchor) = scene_anchor {
            return Some((PositionBinding::SceneAnchor { anchor, offset }, None));
        }
        if let Some(binding) = percent_binding {
            return Some((binding, None));
        }
    }

    if let Some(at_expr) = at_expr {
        if let Some(anchor) = parse_scene_anchor(at_expr) {
            return Some((PositionBinding::SceneAnchor { anchor, offset }, None));
        }
        if is_bare_center_anchor(at_expr, env) {
            return Some((
                PositionBinding::SceneAnchor {
                    anchor: SceneAnchor::Center,
                    offset,
                },
                None,
            ));
        }

        if let Some(binding) =
            parse_percent_or_mixed_binding(at_expr, offset, env, diagnostics, subject)
        {
            return Some((binding, None));
        }
        if let Expr::Tuple(items) = at_expr
            && items.len() == 2
            && (expr_contains_percent(&items[0]) || expr_contains_percent(&items[1]))
        {
            return None;
        }

        if let Some(position) =
            parse_numeric_vec2_with_lookup_diagnostic(at_expr, env, diagnostics, subject)
        {
            if offset != [0.0, 0.0] {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::IgnoredOffset,
                        DiagnosticPhase::Build,
                        format!(
                            "`offset` has no effect with absolute `at` on '{subject}'; the value is ignored."
                        ),
                    )
                    .with_subject(subject),
                );
            }
            return Some((PositionBinding::Absolute, Some(position)));
        }
    }

    // All parse attempts failed. The common typo is a brace list
    // (`at: {280, 220}`) with a non-numeric element or a wrong arity — say
    // so instead of silently keyframing the previous position.
    if let Some(at_expr) = at_expr {
        let value_repr =
            match evaluate_expr_with_lookup_diagnostic(at_expr, env, diagnostics, subject) {
                Some(v) => format!("{v:?}"),
                None => "<unevaluated>".to_string(),
            };
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!(
                    "'{subject}' expects a Vec2 like (280, 220); got {value_repr}. Use parentheses for fixed-size vectors."
                ),
            )
            .with_subject(subject),
        );
    }

    None
}

/// Compute the scene-space anchor point for the given anchor and scene dimensions.
pub fn scene_anchor_point(anchor: SceneAnchor, scene_dimensions: SceneDimensions) -> kurbo::Point {
    let width = scene_dimensions.width as f64;
    let height = scene_dimensions.height as f64;
    match anchor {
        SceneAnchor::TopLeft => kurbo::Point::new(0.0, 0.0),
        SceneAnchor::Top => kurbo::Point::new(width / 2.0, 0.0),
        SceneAnchor::TopRight => kurbo::Point::new(width, 0.0),
        SceneAnchor::Left => kurbo::Point::new(0.0, height / 2.0),
        SceneAnchor::Center => kurbo::Point::new(width / 2.0, height / 2.0),
        SceneAnchor::Right => kurbo::Point::new(width, height / 2.0),
        SceneAnchor::BottomLeft => kurbo::Point::new(0.0, height),
        SceneAnchor::Bottom => kurbo::Point::new(width / 2.0, height),
        SceneAnchor::BottomRight => kurbo::Point::new(width, height),
    }
}

pub(crate) fn resolve_bound_position(
    binding: PositionBinding,
    base_position: [f32; 2],
    parent_transform: kurbo::Affine,
    parent_size: [Option<f32>; 2],
    scene_dimensions: SceneDimensions,
) -> [f32; 2] {
    let resolve_percent_axes = |x_pct: Option<f32>,
                                x_px: f32,
                                y_pct: Option<f32>,
                                y_px: f32,
                                offset: [f32; 2]| {
        let has_parent_box = parent_size[0].is_some() || parent_size[1].is_some();
        let scene_pt = kurbo::Point::new(
            x_pct.map_or(0.0, |p| scene_dimensions.width as f64 * f64::from(p))
                + f64::from(x_px)
                + f64::from(offset[0]),
            y_pct.map_or(0.0, |p| scene_dimensions.height as f64 * f64::from(p))
                + f64::from(y_px)
                + f64::from(offset[1]),
        );
        let scene_local = parent_transform.inverse() * scene_pt;
        let resolve_axis =
            |pct: Option<f32>, px: f32, off: f32, parent_dim: Option<f32>, fallback: f64| -> f32 {
                match (pct, parent_dim) {
                    (Some(p), Some(dim)) => (p - 0.5) * dim + px + off,
                    (Some(_), None) => fallback as f32,
                    (None, _) => {
                        if has_parent_box {
                            px + off
                        } else {
                            fallback as f32
                        }
                    },
                }
            };
        [
            resolve_axis(x_pct, x_px, offset[0], parent_size[0], scene_local.x),
            resolve_axis(y_pct, y_px, offset[1], parent_size[1], scene_local.y),
        ]
    };

    let scene_point = match binding {
        PositionBinding::Absolute => return base_position,
        PositionBinding::SceneAnchor { anchor, offset } => {
            let point = scene_anchor_point(anchor, scene_dimensions);
            kurbo::Point::new(point.x + offset[0] as f64, point.y + offset[1] as f64)
        },
        PositionBinding::ScenePercent { x, y, offset } => {
            return resolve_percent_axes(Some(x), 0.0, Some(y), 0.0, offset);
        },
        PositionBinding::AxisPercent {
            x_pct,
            x_px,
            y_pct,
            y_px,
            offset,
        } => {
            return resolve_percent_axes(x_pct, x_px, y_pct, y_px, offset);
        },
        PositionBinding::ContainerDefault { anchor } => {
            scene_anchor_point(anchor, scene_dimensions)
        },
        PositionBinding::ContainerPercent { x, y } => {
            // Container-managed position is in base_position.
            // Apply percentage offset and return directly (already in local coords).
            return [
                base_position[0] + scene_dimensions.width as f32 * x,
                base_position[1] + scene_dimensions.height as f32 * y,
            ];
        },
        PositionBinding::RelativeTo { .. } => {
            // Bounds-relative bindings require Timeline context and are resolved
            // via `Timeline::resolve_entity_position` before reaching here.
            return base_position;
        },
    };

    let local_point = parent_transform.inverse() * scene_point;
    [local_point.x as f32, local_point.y as f32]
}

pub(crate) fn mark_track_manual_position(geometry: &mut GeometryTracks, time_ms: u64) {
    geometry.placement_mode.ensure(PlacementMode::LayoutManaged).add_keyframe(
        time_ms,
        PlacementMode::Manual,
        Easing::Linear,
    );
}

pub(crate) fn preserve_discrete_position_state_before(geometry: &mut GeometryTracks, time_ms: u64) {
    if time_ms == 0 {
        return;
    }

    let previous_time = time_ms - 1;

    if !geometry
        .placement_mode
        .as_ref()
        .map(|t| t.keyframes.contains_key(&previous_time))
        .unwrap_or(false)
    {
        let previous_mode =
            geometry.placement_mode.get(previous_time, PlacementMode::LayoutManaged);
        geometry.placement_mode.ensure(PlacementMode::LayoutManaged).add_keyframe(
            previous_time,
            previous_mode,
            Easing::Linear,
        );
    }

    if !geometry
        .position_binding
        .as_ref()
        .map(|t| t.keyframes.contains_key(&previous_time))
        .unwrap_or(false)
    {
        let previous_binding =
            geometry.position_binding.get(previous_time, PositionBinding::Absolute);
        geometry.position_binding.ensure(PositionBinding::Absolute).add_keyframe(
            previous_time,
            previous_binding,
            Easing::Linear,
        );
    }
}

pub(crate) fn preserve_instant_delayed_value<
    T: Interpolate + Default,
    A: TrackAccessor<T> + ?Sized,
>(
    track: &mut A,
    t_start_ms: u64,
) {
    // A step at the scene origin has no preceding interval to fence; returning
    // before `ensure` keeps untouched static tracks (notably `text_paths`) at
    // `None` so the static-glyph fast path stays valid.
    if t_start_ms == 0 {
        return;
    }
    let inner = track.ensure(T::default());
    preserve_instant_delayed_value_in(inner, t_start_ms);
}

/// Core of [`preserve_instant_delayed_value`] over a concrete track so the
/// body is emitted once per value type instead of once per slot accessor.
pub(crate) fn preserve_instant_delayed_value_in<T: Interpolate>(
    inner: &mut PropertyTrack<T>,
    t_start_ms: u64,
) {
    if t_start_ms == 0 {
        return;
    }

    let previous_time = t_start_ms.saturating_sub(1);

    if inner.keyframes.contains_key(&previous_time) {
        return;
    }

    let previous_value = inner.evaluate(previous_time);
    inner.add_keyframe(previous_time, previous_value, Easing::Linear);
}

pub(crate) fn set_track_position_binding(
    geometry: &mut GeometryTracks,
    time_ms: u64,
    binding: PositionBinding,
) {
    geometry.position_binding.ensure(PositionBinding::Absolute).add_keyframe(
        time_ms,
        binding,
        Easing::Linear,
    );
}

pub(crate) fn apply_explicit_position_binding(
    geometry: &mut GeometryTracks,
    time_ms: u64,
    binding: PositionBinding,
    position: Option<[f32; 2]>,
) {
    mark_track_manual_position(geometry, time_ms);
    set_track_position_binding(geometry, time_ms, binding);
    if let Some(position) = position {
        geometry
            .position
            .ensure([0.0, 0.0])
            .add_keyframe(time_ms, position, Easing::Linear);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Expr;
    use crate::diagnostics::{DiagnosticCode, DiagnosticPhase, DiagnosticSeverity};
    use crate::timeline::Environment;

    fn has_warning_with_code(diagnostics: &[Diagnostic], code: DiagnosticCode) -> bool {
        diagnostics.iter().any(|d| {
            d.code == code
                && matches!(d.severity, DiagnosticSeverity::Warning)
                && matches!(d.phase, DiagnosticPhase::Build)
        })
    }

    #[test]
    fn conflicting_at_and_anchor_emits_warning() {
        let at = Expr::Tuple(vec![Expr::Num(100.0), Expr::Num(200.0)]);
        let anchor = Expr::Path(vec!["scene".to_string(), "center".to_string()]);
        let mut diagnostics = Vec::new();
        let env = Environment::new();

        let result = resolve_position_binding_with_lookup_diagnostic(
            Some(&at),
            Some(&anchor),
            None,
            &env,
            &mut diagnostics,
            "test_actor",
        );

        assert!(result.is_some(), "Should resolve a binding");
        assert!(
            has_warning_with_code(&diagnostics, DiagnosticCode::ConflictingPositionBinding),
            "Should emit ConflictingPositionBinding warning"
        );
        // anchor takes precedence
        assert!(
            matches!(result.unwrap().0, PositionBinding::SceneAnchor { .. }),
            "Anchor should take precedence"
        );
    }

    #[test]
    fn ignored_offset_with_absolute_at_emits_warning() {
        let at = Expr::Tuple(vec![Expr::Num(100.0), Expr::Num(200.0)]);
        let offset = Expr::Tuple(vec![Expr::Num(10.0), Expr::Num(20.0)]);
        let mut diagnostics = Vec::new();
        let env = Environment::new();

        let result = resolve_position_binding_with_lookup_diagnostic(
            Some(&at),
            None,
            Some(&offset),
            &env,
            &mut diagnostics,
            "test_actor",
        );

        assert!(result.is_some());
        assert!(
            has_warning_with_code(&diagnostics, DiagnosticCode::IgnoredOffset),
            "Should emit IgnoredOffset warning when offset is used with absolute at"
        );
        // offset should be ignored, position should be (100, 200)
        assert_eq!(result.unwrap().1, Some([100.0, 200.0]));
    }

    #[test]
    fn absolute_at_without_offset_no_warning() {
        let at = Expr::Tuple(vec![Expr::Num(100.0), Expr::Num(200.0)]);
        let mut diagnostics = Vec::new();
        let env = Environment::new();

        let result = resolve_position_binding_with_lookup_diagnostic(
            Some(&at),
            None,
            None,
            &env,
            &mut diagnostics,
            "test_actor",
        );

        assert!(result.is_some());
        assert!(
            diagnostics.is_empty(),
            "Should not emit any warnings for absolute at without offset"
        );
    }

    #[test]
    fn anchor_with_percent_no_warning() {
        let anchor = Expr::Tuple(vec![Expr::Percent(50.0), Expr::Percent(60.0)]);
        let mut diagnostics = Vec::new();
        let env = Environment::new();

        let result = resolve_position_binding_with_lookup_diagnostic(
            None,
            Some(&anchor),
            None,
            &env,
            &mut diagnostics,
            "test_actor",
        );

        assert!(result.is_some());
        assert!(
            diagnostics.is_empty(),
            "Should not emit any warnings for anchor with percentages"
        );
        assert!(
            matches!(
                result.unwrap().0,
                PositionBinding::ScenePercent {
                    x: 0.5,
                    y: 0.6,
                    offset: [0.0, 0.0]
                }
            ),
            "Anchor should accept percentage tuples"
        );
    }

    #[test]
    fn anchor_with_offset_no_warning() {
        let anchor = Expr::Path(vec!["scene".to_string(), "center".to_string()]);
        let offset = Expr::Tuple(vec![Expr::Num(10.0), Expr::Num(20.0)]);
        let mut diagnostics = Vec::new();
        let env = Environment::new();

        let result = resolve_position_binding_with_lookup_diagnostic(
            None,
            Some(&anchor),
            Some(&offset),
            &env,
            &mut diagnostics,
            "test_actor",
        );

        assert!(result.is_some());
        assert!(diagnostics.is_empty(), "Should not emit any warnings for anchor with offset");
        assert!(
            matches!(
                result.unwrap().0,
                PositionBinding::SceneAnchor {
                    anchor: SceneAnchor::Center,
                    offset: [10.0, 20.0]
                }
            ),
            "Offset should be applied to anchor binding"
        );
    }
}
