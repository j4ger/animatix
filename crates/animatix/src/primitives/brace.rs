//! Brace annotation primitive: symmetric 4-segment cubic Bézier curly brace
//! between `from` and `to` with an optional centered `label`.

use kurbo::BezPath;

use crate::ast::{Expr, Property};
use crate::primitives::Primitive;
use crate::timeline::SceneDimensions;

/// Shared `Brace` primitive instance.
pub struct BracePrimitive;

/// Shared `Brace` primitive instance.
pub const BRACE: BracePrimitive = BracePrimitive;

impl Primitive for BracePrimitive {
    fn type_name(&self) -> &str {
        "Brace"
    }

    fn evaluate(
        &self,
        ctx: &crate::primitives::EvaluateCtx,
        text_ctx: Option<&mut crate::primitives::TextCompileCtx>,
    ) -> Result<Option<Vec<crate::primitives::RenderCommand>>, crate::renderer::error::RenderError>
    {
        crate::timeline::behavior::builtin::annotation::evaluate_brace(ctx, text_ctx)
    }

    fn default_props(&self, _scene: &SceneDimensions) -> Vec<Property> {
        vec![
            Property::new("from", Expr::Tuple(vec![Expr::Num(0.0), Expr::Num(0.0)])),
            Property::new("to", Expr::Tuple(vec![Expr::Num(120.0), Expr::Num(0.0)])),
            Property::new("direction", Expr::Ident("auto".to_string())),
            Property::new("sharpness", Expr::Num(0.5)),
            Property::new("standoff", Expr::Num(18.0)),
            Property::new("font_size", Expr::Num(20.0)),
            Property::new("label", Expr::Str(String::new())),
        ]
    }
}

/// Choose the outward unit normal perpendicular to `tangent` according to `direction`.
pub(crate) fn brace_normal(tangent: [f64; 2], direction: &str) -> [f64; 2] {
    let n_a = [-tangent[1], tangent[0]];
    let n_b = [tangent[1], -tangent[0]];
    match direction.to_ascii_lowercase().as_str() {
        "up" | "top" | "above" => {
            if n_a[1] <= n_b[1] {
                n_a
            } else {
                n_b
            }
        },
        "down" | "bottom" | "below" => {
            if n_a[1] >= n_b[1] {
                n_a
            } else {
                n_b
            }
        },
        "left" => {
            if n_a[0] <= n_b[0] {
                n_a
            } else {
                n_b
            }
        },
        "right" => {
            if n_a[0] >= n_b[0] {
                n_a
            } else {
                n_b
            }
        },
        _ => {
            // Default: pick the normal that points upward (smaller Y) for horizontal
            // spans, or rightward for purely vertical spans.
            if n_a[1].abs() > 1e-4 || n_b[1].abs() > 1e-4 {
                if n_a[1] <= n_b[1] { n_a } else { n_b }
            } else if n_a[0] >= n_b[0] {
                n_a
            } else {
                n_b
            }
        },
    }
}

/// Build a symmetric 4-segment cubic Bézier curly brace between `from` and `to`.
///
/// Returns `(path, tip, normal)` where `tip` is the outer cusp midpoint and
/// `normal` is the unit vector pointing outward from the baseline toward the tip.
pub(crate) fn build_brace_path(
    from: [f32; 2],
    to: [f32; 2],
    direction: &str,
    sharpness: f32,
) -> (BezPath, [f32; 2], [f32; 2]) {
    let fx = f64::from(from[0]);
    let fy = f64::from(from[1]);
    let tx = f64::from(to[0]);
    let ty = f64::from(to[1]);
    let dx = tx - fx;
    let dy = ty - fy;
    let len = (dx * dx + dy * dy).sqrt();

    if !len.is_finite() || len < 1e-4 {
        let safe_tip = if from[0].is_finite() && from[1].is_finite() {
            from
        } else {
            [0.0, 0.0]
        };
        return (BezPath::new(), safe_tip, [0.0, -1.0]);
    }

    let t = [dx / len, dy / len];
    let n = brace_normal(t, direction);
    let s = if sharpness.is_finite() {
        f64::from(sharpness.clamp(0.0, 1.0))
    } else {
        0.5
    };
    let h = (len * 0.12 * (0.5 + s)).clamp(6.0, 48.0);

    let mid = [fx + t[0] * (len * 0.5), fy + t[1] * (len * 0.5)];
    let tip = [mid[0] + n[0] * h, mid[1] + n[1] * h];

    let q1 = [
        fx + t[0] * (len * 0.25) + n[0] * (h * 0.5),
        fy + t[1] * (len * 0.25) + n[1] * (h * 0.5),
    ];
    let q2 = [
        tx - t[0] * (len * 0.25) + n[0] * (h * 0.5),
        ty - t[1] * (len * 0.25) + n[1] * (h * 0.5),
    ];

    let end_pull = h * (0.35 + 0.25 * s);
    let shoulder_in = len * 0.12 * (1.0 - 0.3 * s);
    let shoulder_mid = len * (0.14 + 0.08 * s);
    let tip_pull = h * (0.35 + 0.25 * s);

    let c1a = [fx + n[0] * end_pull, fy + n[1] * end_pull];
    let c1b = [q1[0] - t[0] * shoulder_in, q1[1] - t[1] * shoulder_in];

    let c2a = [q1[0] + t[0] * shoulder_mid, q1[1] + t[1] * shoulder_mid];
    let c2b = [tip[0] - n[0] * tip_pull, tip[1] - n[1] * tip_pull];

    let c3a = [tip[0] - n[0] * tip_pull, tip[1] - n[1] * tip_pull];
    let c3b = [q2[0] - t[0] * shoulder_mid, q2[1] - t[1] * shoulder_mid];

    let c4a = [q2[0] + t[0] * shoulder_in, q2[1] + t[1] * shoulder_in];
    let c4b = [tx + n[0] * end_pull, ty + n[1] * end_pull];

    let mut path = BezPath::new();
    path.move_to((fx, fy));
    path.curve_to((c1a[0], c1a[1]), (c1b[0], c1b[1]), (q1[0], q1[1]));
    path.curve_to((c2a[0], c2a[1]), (c2b[0], c2b[1]), (tip[0], tip[1]));
    path.curve_to((c3a[0], c3a[1]), (c3b[0], c3b[1]), (q2[0], q2[1]));
    path.curve_to((c4a[0], c4a[1]), (c4b[0], c4b[1]), (tx, ty));

    (path, [tip[0] as f32, tip[1] as f32], [n[0] as f32, n[1] as f32])
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::PathEl;

    #[test]
    fn brace_path_has_four_cubic_segments() {
        let (path, tip, normal) = build_brace_path([0.0, 0.0], [120.0, 0.0], "up", 0.5);
        let cubics = path.elements().iter().filter(|el| matches!(el, PathEl::CurveTo(..))).count();
        assert_eq!(cubics, 4);
        assert!(normal[1] < 0.0, "up direction should point toward negative Y");
        assert!((tip[0] - 60.0).abs() < 1e-3);
        assert!(tip[1] < 0.0);
    }

    #[test]
    fn brace_direction_and_sharpness() {
        let (_, tip_down, n_down) = build_brace_path([0.0, 0.0], [100.0, 0.0], "down", 0.5);
        assert!(n_down[1] > 0.0);
        assert!(tip_down[1] > 0.0);

        let (_, tip_soft, _) = build_brace_path([0.0, 0.0], [100.0, 0.0], "up", 0.0);
        let (_, tip_sharp, _) = build_brace_path([0.0, 0.0], [100.0, 0.0], "up", 1.0);
        assert!(tip_sharp[1] < tip_soft[1], "higher sharpness should increase brace depth");

        let (empty, _, _) = build_brace_path([10.0, 10.0], [10.0, 10.0], "auto", 0.5);
        assert!(empty.elements().is_empty());
    }
}
