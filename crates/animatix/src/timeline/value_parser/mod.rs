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

mod gradient;
mod primitives;

pub(crate) use gradient::register_gradient_functions;
use gradient::parse_gradient_value;
use primitives::{
    parse_bool_value, parse_callout_place_value, parse_color_value, parse_f32_list_value,
    parse_f32_value, parse_point_list_value, parse_string_value, parse_transform_value,
    parse_u32_value, parse_vec2_value, parse_vec4_value,
};

// Re-use the canonical PropertyValue from property_engine
use super::evaluate_expr_with_lookup_diagnostic;
use super::property_engine::PropertyValue;
use crate::ast::Expr;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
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

/// Parse a `ValueType::Enum` choice from an identifier, a string literal, or an
/// expression that evaluates to one.
fn parse_enum_value(
    variants: &'static [&'static str],
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    let text = match expr {
        Expr::Ident(name) | Expr::Str(name) => name.clone(),
        _ => evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?.as_str(),
    };
    if variants.contains(&text.as_str()) {
        Some(PropertyValue::Enum(text))
    } else {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!("'{}' expects one of {}, got '{}'", subject, variants.join(" | "), text),
            )
            .with_subject(subject),
        );
        None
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
            Box::new(crate::timeline::modifier_runtime::ir::CompiledExpr::Const(
                crate::timeline::Value::Num(0.0),
            )),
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
