//! Scalar, vector, list, point-list, transform, and callout-placement value parsers.

use crate::ast::Expr;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::animation_track::CalloutPlace;
use crate::timeline::env::{Environment, Value};
use crate::timeline::property_engine::PropertyValue;
use crate::timeline::{
    evaluate_expr_with_lookup_diagnostic, parse_color_in_env_with_lookup_diagnostic,
};

/// Parse a `ValueType::F32` numeric value.
pub(super) fn parse_f32_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let v = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
    Some(PropertyValue::F32(v.as_num() as f32))
}

/// Parse a `ValueType::U32` integer value, clamping negatives to zero.
pub(super) fn parse_u32_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let v = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
    let n = v.as_num();
    Some(PropertyValue::U32(n.max(0.0) as u32))
}

/// Parse a `ValueType::Vec2` from a `Vec2` or an all-numeric 2-element list.
pub(super) fn parse_vec2_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let v = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
    if let Some(v2) = v.to_f32_vec2() {
        return Some(PropertyValue::Vec2(v2));
    }
    // All-numeric 2-element brace lists are accepted at the
    // property boundary, mirroring the paren form.
    match &v {
        Value::List(items) if items.len() == 2 => {
            v.to_f64_vec().map(|n| PropertyValue::Vec2([n[0] as f32, n[1] as f32]))
        },
        _ => None,
    }
}

/// Parse a `ValueType::Vec4` from a `Vec4`, a `Color`, or an all-numeric
/// 4-element list.
pub(super) fn parse_vec4_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let v = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
    if let Some(v4) = v.to_f32_vec4() {
        return Some(PropertyValue::Vec4(v4));
    }
    // All-numeric 4-element brace lists mirror the paren form.
    match &v {
        Value::List(items) if items.len() == 4 => v
            .to_f64_vec()
            .map(|n| PropertyValue::Vec4([n[0] as f32, n[1] as f32, n[2] as f32, n[3] as f32])),
        _ => None,
    }
}

/// Parse a `ValueType::Color` through the shared color parser.
pub(super) fn parse_color_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    parse_color_in_env_with_lookup_diagnostic("", "color", expr, env, diagnostics, subject)
        .map(PropertyValue::Color)
}

/// Parse a `ValueType::String` from a string value.
pub(super) fn parse_string_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let v = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
    match v {
        Value::Str(s) => Some(PropertyValue::String(s)),
        _ => None,
    }
}

/// Parse a `ValueType::Bool` from a boolean value.
pub(super) fn parse_bool_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let v = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
    match v {
        Value::Bool(b) => Some(PropertyValue::Bool(b)),
        _ => None,
    }
}

/// Parse a `ValueType::F32List` from a list expression, warning per non-numeric
/// element and dropping an empty result.
pub(super) fn parse_f32_list_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let items = match expr {
        Expr::List(items) => items,
        _ => return None,
    };
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        match evaluate_expr_with_lookup_diagnostic(item, env, diagnostics, subject) {
            Some(Value::Num(n)) => values.push(n as f32),
            _ => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        "dash_pattern expects a list of numbers".to_string(),
                    )
                    .with_subject(subject),
                );
            },
        }
    }
    if values.is_empty() {
        None
    } else {
        Some(PropertyValue::F32List(values))
    }
}

/// Parse a `ValueType::PointList` from a list expression or an expression that
/// evaluates to a list of `Vec2` points, warning per bad element.
pub(super) fn parse_point_list_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let items = match expr {
        Expr::List(items) => items,
        _ => {
            // Allow a variable/expression that evaluates to List(Vec2)
            match evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject) {
                Some(Value::List(items)) => {
                    let mut points = Vec::with_capacity(items.len());
                    for item in items.iter() {
                        if let Value::Vec2([x, y]) = item {
                            points.push([*x as f32, *y as f32]);
                        } else {
                            diagnostics.push(
                                Diagnostic::warning(
                                    DiagnosticCode::InvalidPropertyValue,
                                    DiagnosticPhase::Build,
                                    format!("PointList expected Vec2, got {:?}", item),
                                )
                                .with_subject(subject),
                            );
                        }
                    }
                    return if points.is_empty() {
                        None
                    } else {
                        Some(PropertyValue::PointList(points))
                    };
                },
                _ => return None,
            }
        },
    };
    let mut points = Vec::with_capacity(items.len());
    for item in items {
        let pair = match item {
            Expr::Tuple(t) if t.len() == 2 => {
                let x = evaluate_expr_with_lookup_diagnostic(&t[0], env, diagnostics, subject);
                let y = evaluate_expr_with_lookup_diagnostic(&t[1], env, diagnostics, subject);
                match (x, y) {
                    (Some(Value::Num(xv)), Some(Value::Num(yv))) => [xv as f32, yv as f32],
                    _ => {
                        diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::InvalidPropertyValue,
                                DiagnosticPhase::Build,
                                "PointList point coordinates must be numbers".to_string(),
                            )
                            .with_subject(subject),
                        );
                        continue;
                    },
                }
            },
            _ => match evaluate_expr_with_lookup_diagnostic(item, env, diagnostics, subject) {
                Some(Value::Vec2([x, y])) => [x as f32, y as f32],
                _ => {
                    diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::InvalidPropertyValue,
                            DiagnosticPhase::Build,
                            "PointList expected Vec2 point".to_string(),
                        )
                        .with_subject(subject),
                    );
                    continue;
                },
            },
        };
        points.push(pair);
    }
    if points.is_empty() {
        None
    } else {
        Some(PropertyValue::PointList(points))
    }
}

/// Parse a `ValueType::Transform` from a `Vec2`, a `Vec4`, or a 6-element list.
pub(super) fn parse_transform_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let v = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
    match v {
        Value::Vec2([a, b]) => {
            Some(PropertyValue::Transform([a as f32, 0.0, 0.0, b as f32, 0.0, 0.0]))
        },
        Value::Vec4([a, b, c, d]) => {
            Some(PropertyValue::Transform([a as f32, b as f32, c as f32, d as f32, 0.0, 0.0]))
        },
        Value::List(items) if items.len() == 6 => {
            let mut arr = [0.0f32; 6];
            for (i, item) in items.iter().enumerate() {
                arr[i] = item.as_num() as f32;
            }
            Some(PropertyValue::Transform(arr))
        },
        _ => None,
    }
}

/// Parse a `ValueType::CalloutPlace` from a placement name or an expression
/// that evaluates to one.
pub(super) fn parse_callout_place_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let s = match expr {
        Expr::Ident(s) | Expr::Str(s) => s.as_str(),
        _ => {
            let v = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
            let owned = v.as_str();
            return if let Some(p) = CalloutPlace::from_str(&owned) {
                Some(PropertyValue::Enum(p.as_str().to_string()))
            } else {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("'place' expects right|left|top|bottom|auto, got '{owned}'"),
                    )
                    .with_subject(subject),
                );
                None
            };
        },
    };
    if let Some(p) = CalloutPlace::from_str(s) {
        Some(PropertyValue::Enum(p.as_str().to_string()))
    } else {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!("'place' expects right|left|top|bottom|auto, got '{s}'"),
            )
            .with_subject(subject),
        );
        None
    }
}
