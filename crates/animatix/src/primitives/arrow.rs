//! Arrow shape primitive with a dedicated arrowhead.

use crate::ast::{Expr, Property};
use crate::diagnostics::Diagnostic;
use crate::primitives::{Primitive, RenderCtx};
use crate::timeline::{
    ActorCaps, Environment, SceneDimensions, VectorShapeState, VelloPath, evaluate_expr,
    lookup_parse_numeric_vec2_with_lookup_diagnostic as parse_numeric_vec2_with_lookup_diagnostic,
};

/// Build a BezPath for an arrow from `from` to `to` with given `head_size`.
///
/// The shaft runs from `from` to the base of the arrowhead;
/// the arrowhead is a filled triangle at `to`.
/// Build separate `(shaft, head)` paths for an arrow from `from` to `to`.
///
/// Keeping the shaft (stroked open line) separate from the filled arrowhead
/// triangle prevents stroke-stylization passes such as blueprint overshoot ticks
/// from fragmenting the arrowhead.
pub(crate) fn build_arrow_parts(
    from: [f32; 2],
    to: [f32; 2],
    head_size: f32,
) -> (kurbo::BezPath, Option<kurbo::BezPath>) {
    let from_x = from[0] as f64;
    let from_y = from[1] as f64;
    let to_x = to[0] as f64;
    let to_y = to[1] as f64;
    let head_size = head_size.max(1.0) as f64;

    let dx = to_x - from_x;
    let dy = to_y - from_y;
    let length = (dx * dx + dy * dy).sqrt();

    let mut shaft = kurbo::BezPath::new();

    if !length.is_finite() || length <= f64::EPSILON {
        shaft.move_to(kurbo::Point::new(to_x, to_y));
        shaft.close_path();
        return (shaft, None);
    }

    let dir_x = dx / length;
    let dir_y = dy / length;
    let perp_x = -dir_y;
    let perp_y = dir_x;

    let tip_length = head_size;
    let half_tip_width = head_size * 0.4;

    let base_x = to_x - dir_x * tip_length;
    let base_y = to_y - dir_y * tip_length;

    let left_x = base_x + perp_x * half_tip_width;
    let left_y = base_y + perp_y * half_tip_width;
    let right_x = base_x - perp_x * half_tip_width;
    let right_y = base_y - perp_y * half_tip_width;

    shaft.move_to(kurbo::Point::new(from_x, from_y));
    shaft.line_to(kurbo::Point::new(base_x, base_y));

    let mut head = kurbo::BezPath::new();
    head.move_to(kurbo::Point::new(to_x, to_y));
    head.line_to(kurbo::Point::new(left_x, left_y));
    head.line_to(kurbo::Point::new(right_x, right_y));
    head.close_path();

    (shaft, Some(head))
}

pub(crate) fn build_arrow_path(from: [f32; 2], to: [f32; 2], head_size: f32) -> kurbo::BezPath {
    let (mut shaft, head) = build_arrow_parts(from, to, head_size);
    if let Some(head) = head {
        shaft.extend(head.elements().iter().copied());
    }
    shaft
}

/// The `Arrow` primitive.
pub struct ArrowPrimitive;

/// Singleton instance of `ArrowPrimitive`.
pub const ARROW: ArrowPrimitive = ArrowPrimitive;

impl Primitive for ArrowPrimitive {
    fn type_name(&self) -> &str {
        "Arrow"
    }

    fn render(&self, ctx: &RenderCtx) -> Option<Vec<VelloPath>> {
        crate::timeline::behavior::builtin::shape::render_arrow(ctx)
    }

    fn default_props(&self, _scene: &SceneDimensions) -> Vec<Property> {
        vec![
            Property::new("from", Expr::Tuple(vec![Expr::Num(-100.0), Expr::Num(0.0)])),
            Property::new("to", Expr::Tuple(vec![Expr::Num(100.0), Expr::Num(0.0)])),
            Property::new("head_size", Expr::Num(10.0)),
            Property::new("color", Expr::Ident("theme.color.accent".into())),
        ]
    }

    fn apply_defaults(&self, state: &mut VectorShapeState) {
        let VectorShapeState::Arrow(arrow) = state else {
            return;
        };
        if arrow.head_size <= 0.0 {
            arrow.head_size = 10.0;
        }
    }

    fn finalize_state(&self, _state: &mut VectorShapeState) {}

    fn default_color_key(&self, property: &str, _caps: &ActorCaps) -> Option<&'static str> {
        match property {
            "stroke" => Some("theme.color.ink"),
            "color" => None,
            _ => None,
        }
    }

    fn evaluate(
        &self,
        ctx: &crate::primitives::EvaluateCtx,
        text_ctx: Option<&mut crate::primitives::TextCompileCtx>,
    ) -> Result<Option<Vec<crate::primitives::RenderCommand>>, crate::renderer::error::RenderError>
    {
        crate::timeline::behavior::builtin::shape::evaluate_arrow(ctx, text_ctx)
    }

    fn apply_property(
        &self,
        name: &str,
        value: &Expr,
        env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
        subject: &str,
        state: &mut VectorShapeState,
    ) -> bool {
        let VectorShapeState::Arrow(arrow) = state else {
            return false;
        };
        match name {
            "from" => {
                if crate::timeline::actor_points::track::PointValue::reference(value, env).is_some()
                {
                    return true;
                }
                if let Some(parsed) =
                    parse_numeric_vec2_with_lookup_diagnostic(value, env, diagnostics, subject)
                {
                    arrow.from = parsed;
                }
                true
            },
            "to" => {
                if crate::timeline::actor_points::track::PointValue::reference(value, env).is_some()
                {
                    return true;
                }
                if let Some(parsed) =
                    parse_numeric_vec2_with_lookup_diagnostic(value, env, diagnostics, subject)
                {
                    arrow.to = parsed;
                }
                true
            },
            "head_size" => {
                if let crate::timeline::Value::Num(val) =
                    evaluate_expr(value, env).unwrap_or(crate::timeline::Value::Num(10.0))
                {
                    arrow.head_size = val.max(1.0) as f32;
                }
                true
            },
            _ => false,
        }
    }
}
