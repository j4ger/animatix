//! Ellipse shape primitive.

use crate::ast::{Expr, Property};
use crate::diagnostics::Diagnostic;
use crate::primitives::{Primitive, RenderCtx};
use crate::timeline::{
    Environment, SceneDimensions, Value, VectorShapeState, VelloPath,
    lookup_evaluate_expr_with_lookup_diagnostic as evaluate_expr_with_lookup_diagnostic,
};

/// The `Ellipse` primitive.
pub struct EllipsePrimitive;

/// Singleton instance of `EllipsePrimitive`.
pub const ELLIPSE: EllipsePrimitive = EllipsePrimitive;

/// A percentage radius is a fraction of a canvas axis in pixels.
///
/// `radius` is a scalar half-extent, so it uses the shorter canvas axis;
/// `radius_x`/`radius_y` use the canvas width/height they map to.
fn radius_percent_basis(name: &str, env: &Environment) -> f64 {
    let canvas = SceneDimensions::default();
    let axis = |key: &str, fallback: u32| match env.get(key) {
        Some(Value::Num(value)) if value.is_finite() && value > 0.0 => value,
        _ => f64::from(fallback),
    };
    let width = axis("scene_width", canvas.width);
    let height = axis("scene_height", canvas.height);
    match name {
        "radius_x" => width,
        "radius_y" => height,
        _ => width.min(height),
    }
}

/// A bare percentage radius expressed in canvas pixels.
///
/// The expression VM evaluates `5%` as `0.05`, which would make a circle
/// sub-pixel sized. Only a bare literal (`5%` or the quoted `"5%"` spelling) is
/// a canvas share; composite expressions such as `0.05 * w` keep their ordinary
/// numeric meaning.
fn resolve_percent_radius(value: &Expr, basis: f64) -> Option<Expr> {
    let pct = match value {
        Expr::Percent(pct) => *pct,
        Expr::Str(text) => text.trim().strip_suffix('%')?.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    Some(Expr::Num(pct / 100.0 * basis))
}

impl Primitive for EllipsePrimitive {
    fn type_name(&self) -> &str {
        "Ellipse"
    }

    fn render(&self, ctx: &RenderCtx) -> Option<Vec<VelloPath>> {
        crate::timeline::behavior::builtin::shape::render_ellipse(ctx)
    }

    fn default_props(&self, _scene: &SceneDimensions) -> Vec<Property> {
        crate::primitives::shape_default_props()
    }

    fn apply_defaults(&self, _state: &mut VectorShapeState) {
        // Ellipse has no actor-type-specific defaults
    }

    fn finalize_state(&self, _state: &mut VectorShapeState) {}

    fn evaluate(
        &self,
        ctx: &crate::primitives::EvaluateCtx,
        text_ctx: Option<&mut crate::primitives::TextCompileCtx>,
    ) -> Result<Option<Vec<crate::primitives::RenderCommand>>, crate::renderer::error::RenderError>
    {
        crate::timeline::behavior::builtin::shape::evaluate_ellipse(ctx, text_ctx)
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
        let VectorShapeState::Ellipse(ellipse) = state else {
            return false;
        };
        if !matches!(name, "radius" | "radius_x" | "radius_y") {
            return false;
        }
        let resolved = resolve_percent_radius(value, radius_percent_basis(name, env));
        let value = resolved.as_ref().unwrap_or(value);
        match name {
            "radius" => {
                let v = evaluate_expr_with_lookup_diagnostic(value, env, diagnostics, subject)
                    .unwrap_or(Value::Num(ellipse.size[0] as f64));
                let r = v.as_num() as f32;
                ellipse.size = [r, r];
                true
            },
            "radius_x" => {
                let v = evaluate_expr_with_lookup_diagnostic(value, env, diagnostics, subject)
                    .unwrap_or(Value::Num(ellipse.size[0] as f64));
                ellipse.size[0] = v.as_num() as f32;
                true
            },
            "radius_y" => {
                let v = evaluate_expr_with_lookup_diagnostic(value, env, diagnostics, subject)
                    .unwrap_or(Value::Num(ellipse.size[1] as f64));
                ellipse.size[1] = v.as_num() as f32;
                true
            },
            _ => false, // Only the three radius properties reach this block.
        }
    }
}
