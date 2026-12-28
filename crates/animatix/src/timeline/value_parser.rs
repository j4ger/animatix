//! # Value Parser
//!
//! Generic `Expr → PropertyValue` dispatch driven by `ValueType`.
//!
//! This module is the single source of truth for converting an AST expression
//! to a typed `PropertyValue`: one dispatch on `ValueType`, not per-property
//! match blocks.
//!
//! ## Usage
//!
//! ```ignore
//! let pv = parse_value(schema.value_type, &expr, &env, &mut diagnostics, &subject);
//! ```
//!
//! ## Exceptions
//!
//! The following `ValueType` variants return `None` because they require
//! context-specific handling (group resolution, auto-color, etc.):
//!
//! - `ShapeType` — resolved from actor type + shape kind, not from expressions
//! - `PlacementMode` — set via layout engine, not keyframed directly
//! - `SceneAnchor` — consumed during position binding resolution
//! - `PositionBinding` — built from at + anchor + offset group resolution
//! - `MorphOptions` — parsed from timing modifiers, not property expressions
//! - `BuildTimeOnly` — side-effect properties (func, grid, ticks, etc.)

// Re-use the canonical PropertyValue from property_engine
use super::property_engine::PropertyValue;
use super::{evaluate_expr_with_lookup_diagnostic, parse_color_in_env_with_lookup_diagnostic};
use crate::ast::Expr;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::renderer::types::{GradientSpec, GradientStop};
use crate::timeline::env::{Environment, Value};
use crate::timeline::property_registry::ValueType;

/// Parse an `Expr` into a `PropertyValue` based on the expected `ValueType`.
///
/// Returns `None` when:
/// - Parsing fails (invalid expression for the expected type)
/// - The value type requires context-specific handling (group properties, build-time-only
///   properties, etc.)
pub(crate) fn parse_value(
    value_type: ValueType,
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    match value_type {
        ValueType::Enum(variants) => parse_enum_value(variants, expr, env, diagnostics, subject),
        ValueType::Sum(variants) => parse_sum_value(variants, expr, env, diagnostics, subject),
        ValueType::Union(variants) => parse_union_value(variants, expr, env, diagnostics, subject),
        ValueType::F32 => parse_f32_value(expr, env, diagnostics, subject),
        ValueType::U32 => parse_u32_value(expr, env, diagnostics, subject),
        ValueType::Vec3 => {
            match evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)? {
                Value::Vec3(v) if v.iter().all(|n| (*n as f32).is_finite()) => {
                    Some(PropertyValue::Vec3(v.map(|n| n as f32)))
                },
                _ => None,
            }
        },
        ValueType::Vec2 => parse_vec2_value(expr, env, diagnostics, subject),
        ValueType::Vec4 => parse_vec4_value(expr, env, diagnostics, subject),
        ValueType::Color => parse_color_value(expr, env, diagnostics, subject),
        ValueType::String => parse_string_value(expr, env, diagnostics, subject),
        ValueType::Bool => parse_bool_value(expr, env, diagnostics, subject),
        ValueType::F32List => parse_f32_list_value(expr, env, diagnostics, subject),
        ValueType::Gradient => parse_gradient_value(expr, env, diagnostics, subject),
        ValueType::PointList => parse_point_list_value(expr, env, diagnostics, subject),
        ValueType::CommandList => {
            super::path_commands::evaluate_for_property(expr, env, diagnostics, subject)
                .map(|path| PropertyValue::CommandList(path.to_svg()))
        },
        ValueType::Transform => parse_transform_value(expr, env, diagnostics, subject),
        // These types require context-specific handling (group resolution,
        // auto-color, etc.) and cannot be parsed generically.
        ValueType::ShapeType
        | ValueType::PlacementMode
        | ValueType::SceneAnchor
        | ValueType::PositionBinding
        | ValueType::MorphOptions
        | ValueType::BuildTimeOnly => None,
        ValueType::CalloutPlace => parse_callout_place_value(expr, env, diagnostics, subject),
    }
}

/// Parse a `ValueType::Enum` choice strictly from a bare identifier or an
/// expression (`if`/`match`/`let`-chain) that evaluates to a valid variant.
fn parse_enum_value(
    variants: &'static [&'static str],
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    match crate::timeline::utils::eval_enum_expr(expr, variants, env) {
        Ok(Value::Str(text)) if variants.contains(&text.as_str()) => {
            Some(PropertyValue::Enum(text))
        },
        Ok(Value::Str(text)) => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "'{}' expects one of {}, got '{}'",
                        subject,
                        variants.join(" | "),
                        text
                    ),
                )
                .with_subject(subject),
            );
            None
        },
        Ok(other) => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "'{}' expects one of {}, got {:?}",
                        subject,
                        variants.join(" | "),
                        other
                    ),
                )
                .with_subject(subject),
            );
            None
        },
        Err(err) => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("'{subject}': {err}"),
                )
                .with_subject(subject),
            );
            None
        },
    }
}

/// Parse a `ValueType::Sum`: literal-tagged variants first, then each variant's
/// payload type, warning when none of them accepts the value.
fn parse_sum_value(
    variants: &'static [super::property_registry::SumVariant],
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    for variant in variants {
        if let Some(literal) = variant.literal {
            let value = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject);
            let matches_literal = match (&literal, &value) {
                (
                    super::property_registry::SumLiteral::Bool(expected),
                    Some(Value::Bool(actual)),
                ) => expected == actual,
                (super::property_registry::SumLiteral::Str(expected), Some(Value::Str(actual))) => {
                    expected == actual
                },
                _ => false,
            };
            if matches_literal
                && let Some(payload) =
                    parse_value(variant.value_type, expr, env, diagnostics, subject)
            {
                return Some(PropertyValue::Variant {
                    name: variant.name.to_string(),
                    value: Box::new(payload),
                });
            }
        }
    }
    for variant in variants {
        let mut branch_diagnostics = Vec::new();
        if let Some(payload) =
            parse_value(variant.value_type, expr, env, &mut branch_diagnostics, subject)
        {
            return Some(PropertyValue::Variant {
                name: variant.name.to_string(),
                value: Box::new(payload),
            });
        }
    }
    diagnostics.push(
        Diagnostic::warning(
            DiagnosticCode::InvalidPropertyValue,
            DiagnosticPhase::Build,
            format!("'{}' expects a supported choice, got an unsupported value", subject),
        )
        .with_subject(subject),
    );
    None
}

/// Parse a `ValueType::Union` by trying each variant in order, warning when none
/// of them accepts the value.
fn parse_union_value(
    variants: &'static [ValueType],
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    for variant in variants {
        let mut branch_diagnostics = Vec::new();
        if let Some(value) = parse_value(*variant, expr, env, &mut branch_diagnostics, subject) {
            return Some(value);
        }
    }
    diagnostics.push(
        Diagnostic::warning(
            DiagnosticCode::InvalidPropertyValue,
            DiagnosticPhase::Build,
            format!(
                "'{}' expects {}, got an unsupported value",
                subject,
                union_type_name(variants)
            ),
        )
        .with_subject(subject),
    );
    None
}

/// Parse a `ValueType::F32` numeric value (also accepting `Duration` in seconds
/// and bare/string `font_weight` keywords when targeting `font_weight`).
fn parse_f32_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let is_font_weight = subject == "font_weight" || subject.ends_with(".font_weight");
    if is_font_weight
        && let Some(s) =
            crate::timeline::lookup::extract_enum_ident_or_str("font_weight", expr, env)
    {
        return Some(PropertyValue::F32(crate::renderer::text::parse_font_weight(&s)));
    }
    let v = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
    match v {
        Value::Str(ref s) if is_font_weight => {
            Some(PropertyValue::F32(crate::renderer::text::parse_font_weight(s)))
        },
        Value::Duration(seconds) => Some(PropertyValue::F32(seconds as f32)),
        _ => Some(PropertyValue::F32(v.as_num() as f32)),
    }
}

/// Parse a `ValueType::U32` integer value, clamping negatives to zero.
fn parse_u32_value(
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
fn parse_vec2_value(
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
fn parse_vec4_value(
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
fn parse_color_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    parse_color_in_env_with_lookup_diagnostic("", "color", expr, env, diagnostics, subject)
        .map(PropertyValue::Color)
}

/// Parse a `ValueType::String` from a string value.
fn parse_string_value(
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
fn parse_bool_value(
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
fn parse_f32_list_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let mut values = Vec::new();
    match expr {
        Expr::List(items) => {
            values.reserve(items.len());
            for item in items {
                match evaluate_expr_with_lookup_diagnostic(item, env, diagnostics, subject) {
                    Some(Value::Num(n) | Value::Duration(n)) if n.is_finite() => {
                        values.push(n as f32);
                    },
                    _ => {
                        diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::InvalidPropertyValue,
                                DiagnosticPhase::Build,
                                "Expected a list of finite numbers or durations".to_string(),
                            )
                            .with_subject(subject),
                        );
                    },
                }
            }
        },
        _ => match evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject) {
            Some(Value::List(items)) => {
                values.reserve(items.len());
                for item in items.iter() {
                    match item {
                        Value::Num(n) | Value::Duration(n) if n.is_finite() => {
                            values.push(*n as f32);
                        },
                        _ => {
                            diagnostics.push(
                                Diagnostic::warning(
                                    DiagnosticCode::InvalidPropertyValue,
                                    DiagnosticPhase::Build,
                                    "Expected a list of finite numbers or durations".to_string(),
                                )
                                .with_subject(subject),
                            );
                        },
                    }
                }
            },
            _ => return None,
        },
    }
    if values.is_empty() {
        None
    } else {
        Some(PropertyValue::F32List(values))
    }
}

/// Register gradient constructors as ordinary values, sharing argument binding
/// with every other standard callable.
pub(crate) fn register_gradient_functions(env: &mut Environment) {
    use std::sync::Arc;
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
fn parse_gradient_value(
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

/// Parse a `ValueType::PointList` from a list expression or an expression that
/// evaluates to a list of `Vec2` points, warning per bad element.
fn parse_point_list_value(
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
fn parse_transform_value(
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
fn parse_callout_place_value(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    use crate::timeline::animation_track::CalloutPlace;
    let s = match expr {
        Expr::Ident(s) | Expr::Str(s) => s.as_str(),
        _ => {
            let v = evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?;
            let owned = v.as_str();
            return if let Some(p) = CalloutPlace::from_str(&owned) {
                Some(PropertyValue::Enum(p.as_str().to_string()))
            } else {
                diagnostics.push(
                    crate::diagnostics::Diagnostic::warning(
                        crate::diagnostics::DiagnosticCode::InvalidPropertyValue,
                        crate::diagnostics::DiagnosticPhase::Build,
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
            crate::diagnostics::Diagnostic::warning(
                crate::diagnostics::DiagnosticCode::InvalidPropertyValue,
                crate::diagnostics::DiagnosticPhase::Build,
                format!("'place' expects right|left|top|bottom|auto, got '{s}'"),
            )
            .with_subject(subject),
        );
        None
    }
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
    use crate::renderer::types::{GradientExtend as GExtend, GradientShape, GradientSpace};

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
    if let Expr::Angle(deg) = expr {
        return Some(deg.to_radians());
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

fn union_type_name(types: &[ValueType]) -> String {
    types.iter().map(|ty| value_type_name(*ty)).collect::<Vec<_>>().join(" | ")
}

/// Convert a runtime `Value` back to a declarative AST expression.
///
/// This is the inverse of the general `Expr → PropertyValue` parsing and is
/// used to translate plugin-provided default property values into source
/// defaults. Returns `None` for values that cannot be authored as a scalar
/// property expression (functions, closures, actor references and plans).
pub fn value_to_expr(value: &crate::timeline::Value) -> Option<Expr> {
    use crate::timeline::Value;
    if let Value::Color(rgba) = value {
        let bytes = rgba.map(|channel| (channel * 255.0).round() as u8);
        if bytes.map(|byte| f64::from(byte) / 255.0) == *rgba {
            // Retain Color when a hexadecimal constant is captured into a plan.
            return Some(Expr::Color(bytes));
        }
    }
    match value {
        // References do not round-trip to source expressions.
        Value::PropRef { .. } => None,
        Value::Null => Some(Expr::Null),
        Value::Num(n) => Some(Expr::Num(*n)),
        Value::Str(s) => Some(Expr::Str(s.clone())),
        Value::Bool(b) => Some(Expr::Bool(*b)),
        Value::Vec2(v) => Some(Expr::Tuple(vec![Expr::Num(v[0]), Expr::Num(v[1])])),
        Value::Vec3(v) => {
            Some(Expr::Tuple(vec![Expr::Num(v[0]), Expr::Num(v[1]), Expr::Num(v[2])]))
        },
        Value::Vec4(v) | Value::Color(v) => Some(Expr::Tuple(vec![
            Expr::Num(v[0]),
            Expr::Num(v[1]),
            Expr::Num(v[2]),
            Expr::Num(v[3]),
        ])),
        Value::List(items) => {
            items.iter().map(value_to_expr).collect::<Option<Vec<_>>>().map(Expr::List)
        },
        // Executable values and entity/plan identities cannot become scalar defaults.
        Value::NativeFn(_)
        | Value::RegisteredFn { .. }
        | Value::Closure(..)
        | Value::FluentResources(_)
        | Value::UserFn { .. }
        | Value::ActorRef(_)
        | Value::TimelinePlan(_) => None,
        Value::Duration(seconds) => Some(Expr::Duration(*seconds)),
        Value::Unit => Some(Expr::Unit),
        Value::Easing(easing) => Some(crate::easing::easing_to_expr(*easing)),
        Value::Object(name, fields) => {
            let mut fields = fields.iter().collect::<Vec<_>>();
            fields.sort_by(|a, b| a.0.cmp(b.0));
            let props = fields
                .into_iter()
                .map(|(name, value)| {
                    value_to_expr(value).map(|value| crate::ast::Property::new(name.clone(), value))
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Expr::Construct(name.clone(), props))
        },
    }
}

fn value_type_name(value_type: ValueType) -> &'static str {
    match value_type {
        ValueType::F32 => "Num",
        ValueType::U32 => "Int",
        ValueType::Bool => "Bool",
        ValueType::Vec3 => "Vec3",
        ValueType::Vec2 => "Vec2",
        ValueType::Vec4 => "Vec4",
        ValueType::Color => "Color",
        ValueType::String => "Str",
        ValueType::ShapeType => "ShapeType",
        ValueType::PlacementMode => "PlacementMode",
        ValueType::SceneAnchor => "SceneAnchor",
        ValueType::PositionBinding => "PositionBinding",
        ValueType::MorphOptions => "MorphOptions",
        ValueType::CalloutPlace => "CalloutPlace",
        ValueType::PointList => "PointList",
        ValueType::F32List => "F32List",
        ValueType::Gradient => "Gradient",
        ValueType::CommandList => "CommandList",
        ValueType::Transform => "Transform",
        ValueType::BuildTimeOnly => "BuildTimeOnly",
        ValueType::Union(_) => "Union",
        ValueType::Sum(_) => "Choice",
        ValueType::Enum(_) => "Enum",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_to_expr_roundtrips_scalars_and_tuples() {
        use crate::timeline::Value;
        assert_eq!(value_to_expr(&Value::Num(7.0)), Some(Expr::Num(7.0)));
        assert_eq!(value_to_expr(&Value::Str("hi".to_string())), Some(Expr::Str("hi".to_string())));
        assert_eq!(value_to_expr(&Value::Bool(true)), Some(Expr::Bool(true)));
        assert_eq!(
            value_to_expr(&Value::Vec2([1.0, 2.0])),
            Some(Expr::Tuple(vec![Expr::Num(1.0), Expr::Num(2.0)]))
        );
        assert_eq!(
            value_to_expr(&Value::Color([0.2, 0.4, 0.6, 1.0])),
            Some(Expr::Color([51, 102, 153, 255]))
        );
        assert_eq!(
            value_to_expr(&Value::Color([0.1, 0.4, 0.6, 1.0])),
            Some(Expr::Tuple(vec![
                Expr::Num(0.1),
                Expr::Num(0.4),
                Expr::Num(0.6),
                Expr::Num(1.0)
            ]))
        );
    }

    #[test]
    fn value_to_expr_rejects_non_scalar_values() {
        use crate::timeline::Value;
        let env_closure = Value::Closure(
            Vec::new(),
            std::sync::Arc::new(Expr::Num(0.0)),
            crate::timeline::CapturedEnv::default(),
        );
        assert!(value_to_expr(&env_closure).is_none());
    }

    #[test]
    fn enum_parses_allowed_choice() {
        let env = Environment::new();
        let mut diagnostics = Vec::new();
        let value = parse_value(
            ValueType::Enum(&["visible", "hidden"]),
            &Expr::Ident("hidden".to_string()),
            &env,
            &mut diagnostics,
            "overflow",
        );
        assert_eq!(value, Some(PropertyValue::Enum("hidden".to_string())));
    }

    #[test]
    fn sum_parses_named_variants() {
        let env = Environment::new();
        let mut diagnostics = Vec::new();
        let sum = ValueType::Sum(crate::timeline::property_registry::LEGEND_SUM_VARIANTS);

        let parsed_hidden = parse_value(sum, &Expr::Bool(false), &env, &mut diagnostics, "legend");
        assert_eq!(
            parsed_hidden,
            Some(PropertyValue::Variant {
                name: "hidden".to_string(),
                value: Box::new(PropertyValue::Bool(false)),
            })
        );

        let parsed_label =
            parse_value(sum, &Expr::Str("Revenue".to_string()), &env, &mut diagnostics, "legend");
        assert_eq!(
            parsed_label,
            Some(PropertyValue::Variant {
                name: "label".to_string(),
                value: Box::new(PropertyValue::String("Revenue".to_string())),
            })
        );
    }

    #[test]
    fn union_parses_bool_and_string_variants() {
        let env = Environment::new();
        let mut diagnostics = Vec::new();
        let union = ValueType::Union(&[ValueType::Bool, ValueType::String]);

        let parsed_bool = parse_value(union, &Expr::Bool(false), &env, &mut diagnostics, "legend");
        assert_eq!(parsed_bool, Some(PropertyValue::Bool(false)));

        let parsed_string =
            parse_value(union, &Expr::Str("Revenue".to_string()), &env, &mut diagnostics, "legend");
        assert_eq!(parsed_string, Some(PropertyValue::String("Revenue".to_string())));

        let parsed_number = parse_value(union, &Expr::Num(42.0), &env, &mut diagnostics, "legend");
        assert_eq!(parsed_number, None);
        assert!(!diagnostics.is_empty(), "union should report an unsupported value");
    }
}
