//! Gradient constructor registration (`linear`, `radial`, `sweep`) and
//! gradient geometry/stop parsing.

use std::sync::Arc;

use super::value_to_expr;
use crate::ast::Expr;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::renderer::types::{
    GradientExtend as GExtend, GradientShape, GradientSpace, GradientSpec, GradientStop,
};
use crate::timeline::env::{Environment, Value};
use crate::timeline::property_engine::PropertyValue;
use crate::timeline::{
    evaluate_expr_with_lookup_diagnostic, parse_color_in_env_with_lookup_diagnostic,
};

/// Register gradient constructors as ordinary values, sharing argument binding
/// with every other standard callable.
pub(crate) fn register_gradient_functions(env: &mut Environment) {
    for name in ["linear", "radial", "sweep"] {
        env.set(
            name,
            Value::NativeFn(Arc::new(move |args, _| {
                Ok(Value::Object(
                    "Gradient".into(),
                    std::collections::HashMap::from([
                        ("kind".into(), Value::Str(name.into())),
                        ("arguments".into(), Value::List(args.to_vec().into())),
                    ])
                    .into(),
                ))
            })),
        );
    }
}

/// Read a gradient value after ordinary expression evaluation. This supports
/// stored values and functions returning gradients as well as direct calls.
pub(super) fn parse_gradient_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let value = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
    let Value::Object(ref kind, ref fields) = value else {
        gradient_value_error(&value, diagnostics, subject);
        return None;
    };
    if kind != "Gradient" {
        gradient_value_error(&value, diagnostics, subject);
        return None;
    }
    let (Some(Value::Str(kind)), Some(Value::List(arguments))) =
        (fields.get("kind"), fields.get("arguments"))
    else {
        gradient_value_error(&value, diagnostics, subject);
        return None;
    };
    let mut args = arguments
        .iter()
        .filter(|value| !matches!(value, Value::Null))
        .map(value_to_expr)
        .collect::<Option<Vec<_>>>()?;
    // The sweep constructor names its optional center last; the geometry
    // parser consumes geometry before the stop list.
    if kind == "sweep" && args.len() == 3 {
        args.swap(1, 2);
    }
    parse_gradient(kind, &args, env, diagnostics, subject).map(PropertyValue::Gradient)
}

fn gradient_value_error(value: &Value, diagnostics: &mut Vec<Diagnostic>, subject: &str) {
    diagnostics.push(
        Diagnostic::warning(
            DiagnosticCode::InvalidPropertyValue,
            DiagnosticPhase::Build,
            format!("expected a gradient from linear(), radial() or sweep(), got {value:?}"),
        )
        .with_subject(subject),
    );
}

/// Parse one `linear(…)` / `radial(…)` / `sweep(…)` gradient call.
///
/// Geometry arguments are positional and optional; the last argument is the
/// stop list. A stop is either a color (ramps are spread evenly) or an
/// `(offset, color)` pair, where `offset` is a 0..1 number or a percentage.
fn parse_gradient(
    kind_name: &str,
    args: &[Expr],
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<GradientSpec> {
    let shape_kind = match kind_name {
        "linear" | "radial" | "sweep" => kind_name,
        other => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("unknown gradient '{other}' (expected linear, radial or sweep)"),
                )
                .with_subject(subject),
            );
            return None;
        },
    };
    let Some((stops_expr, geometry)) = args.split_last() else {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                "a gradient needs a stop list".to_string(),
            )
            .with_subject(subject),
        );
        return None;
    };

    // Geometry: a `(cx, cy)` pair is the center, a bare number is the angle
    // (linear/sweep) or the radius (radial, once a center is given).
    let mut center = [0.5_f32, 0.5_f32];
    let mut angle = 180.0_f32;
    let mut radius = 0.5_f32;
    let mut saw_center = false;
    for arg in geometry {
        match arg {
            Expr::Tuple(items) if items.len() == 2 => {
                let a = scalar_expr(&items[0], env, diagnostics, subject)?;
                let b = scalar_expr(&items[1], env, diagnostics, subject)?;
                center = [a as f32, b as f32];
                saw_center = true;
            },
            other => {
                let v = scalar_expr(other, env, diagnostics, subject)? as f32;
                if shape_kind == "radial" && saw_center {
                    radius = v;
                } else {
                    angle = v;
                }
            },
        }
    }

    let shape = match shape_kind {
        "linear" => GradientShape::Linear { angle },
        "radial" => GradientShape::Radial { center, radius },
        _ => GradientShape::Sweep { center, angle },
    };

    let Expr::List(items) = stops_expr else {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                "gradient stops must be a list, e.g. {hex_color(\"ff2d55\"), hex_color(\"5e5ce6\")}".to_string(),
            )
            .with_subject(subject),
        );
        return None;
    };

    let mut parsed: Vec<(Option<f32>, [f32; 4])> = Vec::with_capacity(items.len());
    for item in items {
        if let Expr::Tuple(pair) | Expr::List(pair) = item
            && pair.len() == 2
        {
            let offset = scalar_expr(&pair[0], env, diagnostics, subject)? as f32;
            let color = parse_color_in_env_with_lookup_diagnostic(
                "",
                "color",
                &pair[1],
                env,
                diagnostics,
                subject,
            )?;
            parsed.push((Some(offset.clamp(0.0, 1.0)), color));
            continue;
        }
        let color = parse_color_in_env_with_lookup_diagnostic(
            "",
            "color",
            item,
            env,
            diagnostics,
            subject,
        )?;
        parsed.push((None, color));
    }
    if parsed.len() < 2 {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                "a gradient needs at least two stops".to_string(),
            )
            .with_subject(subject),
        );
        return None;
    }
    // Even spread for the stops that did not name an offset.
    let last = parsed.len() - 1;
    let stops = parsed
        .into_iter()
        .enumerate()
        .map(|(i, (offset, color))| GradientStop {
            offset: offset.unwrap_or(i as f32 / last as f32),
            color,
        })
        .collect();

    Some(GradientSpec {
        shape,
        stops,
        extend: GExtend::Pad,
        space: GradientSpace::Oklab,
    })
}

/// Evaluate a scalar position in a gradient call, accepting `50%` as 0.5.
fn scalar_expr(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<f64> {
    if let Expr::Percent(p) = expr {
        return Some(*p / 100.0);
    }
    match evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject) {
        Some(Value::Num(n)) => Some(n),
        Some(other) => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("gradient geometry expects a number, got {other:?}"),
                )
                .with_subject(subject),
            );
            None
        },
        None => None,
    }
}
