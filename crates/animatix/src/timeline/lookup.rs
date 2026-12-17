//! Lookup-path-aware evaluation and parsing helpers.
//!
//! These utilities evaluate or parse values that may reference dotted lookup
//! paths (for example `color: text.primary`), emitting [`DiagnosticCode::UnknownLookupPath`]
//! diagnostics with "did you mean" suggestions when resolution fails. They also
//! provide a few small helpers for actor-reference parsing, target keys,
//! iteration, and environment injection.

use super::{Environment, EvalError, Value, evaluate_expr, resolve_color_in_env};
use crate::ast::{Expr, TargetSegment, array_actor_label};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};

pub(crate) fn parse_numeric_vec2(expr: &Expr, env: &Environment) -> Option<[f32; 2]> {
    list_as_vec2(&evaluate_expr(expr, env).ok()?)
}

/// Accept a `Vec2` or an all-numeric 2-element `Value::List` (a brace list
/// like `{280, 220}`) as a Vec2. Heterogeneous or wrong-arity lists are
/// rejected so type errors surface upstream.
pub(crate) fn list_as_vec2(value: &Value) -> Option<[f32; 2]> {
    if let Some(v) = value.to_f32_vec2() {
        return Some(v);
    }
    match value {
        Value::List(items) if items.len() == 2 => {
            value.to_f64_vec().map(|xs| [xs[0] as f32, xs[1] as f32])
        },
        _ => None,
    }
}

/// Parse a source-level actor reference into its internal track label.
/// `box` -> `"box"`, `group.box` -> `"group.box"`, `bar[2]` -> `"bar__2"`,
/// `group.bar[2]` -> `"group.bar__2"`.
pub(crate) fn parse_actor_ref_literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Str(s) => Some(s.clone()),
        Expr::Ident(s) => Some(s.clone()),
        Expr::Path(parts) => Some(parts.join(".")),
        Expr::Field(base, field) => {
            parse_actor_ref_literal(base).map(|base| format!("{base}.{field}"))
        },
        Expr::Index(base, index) => {
            let base_name = parse_actor_ref_literal(base)?;
            let n = match index.as_ref() {
                Expr::Num(n) if n.trunc() == *n && *n >= 0.0 => Some(*n as usize),
                _ => None,
            };
            n.map(|n| array_actor_label(&base_name, n))
        },
        _ => None,
    }
}

/// Read authored anchor metadata from either a member chain or a generated
/// static path. The numeric evaluator alone cannot retain an anchor binding.
pub(crate) fn actor_anchor_reference(
    expr: &Expr,
) -> Option<(String, crate::timeline::SceneAnchor)> {
    let path = expr.callable_name()?;
    let (actor, anchor) = path.rsplit_once('.')?;
    crate::timeline::SceneAnchor::from_str(anchor).map(|anchor| (actor.to_string(), anchor))
}

/// Keep an authored point reference symbolic, including component aliases and
/// build-time array indices. The receiver can be declared later in the scene.
pub(crate) fn actor_point_reference(
    expr: &Expr,
    env: &Environment,
) -> Option<(String, super::actor_points::ActorPoint)> {
    use super::actor_points::ActorPoint;
    let (receiver, member) = match expr {
        Expr::Field(receiver, member) => (receiver.as_ref().clone(), member.as_str()),
        Expr::Path(parts) => {
            let (member, receiver) = parts.split_last()?;
            (Expr::Path(receiver.to_vec()), member.as_str())
        },
        _ => return None,
    };
    let point = ActorPoint::named(member)?;
    if let Ok(Value::ActorRef(actor)) = evaluate_expr(&receiver, env) {
        return Some((actor.label().to_owned(), point));
    }
    let label = parse_actor_ref_literal(&receiver)?;
    if label.is_empty() || label == "scene" || env.get_path(&label).is_some() {
        return None;
    }
    Some((label, point))
}

/// Keep an authored point reference symbolic even when shifted by a static
/// vector offset (e.g. `a.right + (6, 0)` or `b.left - (6, 0)`).
pub(crate) fn actor_point_reference_with_offset(
    expr: &Expr,
    env: &Environment,
) -> Option<(String, super::actor_points::ActorPoint, [f32; 2])> {
    if let Some((actor, point)) = actor_point_reference(expr, env) {
        return Some((actor, point, [0.0, 0.0]));
    }
    if let Expr::Binary(lhs, op, rhs) = expr {
        match op {
            crate::ast::BinaryOp::Add => {
                if let Some((actor, point, base)) = actor_point_reference_with_offset(lhs, env)
                    && let Ok(val) = evaluate_expr(rhs, env)
                    && let Some(delta) = list_as_vec2(&val)
                {
                    return Some((actor, point, [base[0] + delta[0], base[1] + delta[1]]));
                }
                if let Some((actor, point, base)) = actor_point_reference_with_offset(rhs, env)
                    && let Ok(val) = evaluate_expr(lhs, env)
                    && let Some(delta) = list_as_vec2(&val)
                {
                    return Some((actor, point, [base[0] + delta[0], base[1] + delta[1]]));
                }
            },
            crate::ast::BinaryOp::Sub => {
                if let Some((actor, point, base)) = actor_point_reference_with_offset(lhs, env)
                    && let Ok(val) = evaluate_expr(rhs, env)
                    && let Some(delta) = list_as_vec2(&val)
                {
                    return Some((actor, point, [base[0] - delta[0], base[1] - delta[1]]));
                }
            },
            _ => {},
        }
    }
    None
}

/// Build a joined dot-separated key from target segments, using the base label
/// for Indexed segments (e.g. `bars[i].color` → `"bars.color"`).
///
/// Frame-time indexed targets are handled by the modifier IR's
/// `AssignIndexed` statement instead of this build-time key helper.
pub(crate) fn assignment_target_key(target: &[TargetSegment]) -> String {
    target.iter().map(|s| s.label_str()).collect::<Vec<&str>>().join(".")
}

pub(crate) fn push_unknown_lookup_path_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
    lookup_key: &str,
    suggestion: Option<&str>,
) {
    let hint = suggestion
        .map(|candidate| format!(" Did you mean '{candidate}'?"))
        .unwrap_or_default();
    diagnostics.push(
        Diagnostic::error(
            DiagnosticCode::UnknownLookupPath,
            DiagnosticPhase::Build,
            format!(
                "Lookup path '{lookup_key}' does not resolve to a known property; using the default value instead.{hint}"
            ),
        )
        .with_subject(subject),
    );
}

pub(crate) fn path_similarity_score(query: &str, candidate: &str) -> isize {
    let query_segments: Vec<&str> = query.split('.').collect();
    let candidate_segments: Vec<&str> = candidate.split('.').collect();

    let shared_prefix = query_segments
        .iter()
        .zip(candidate_segments.iter())
        .take_while(|(left, right)| left == right)
        .count();

    let same_last_segment = query_segments
        .last()
        .zip(candidate_segments.last())
        .is_some_and(|(left, right)| left == right);

    let length_penalty = query.len().abs_diff(candidate.len()) as isize;
    let segment_penalty = (query_segments.len().abs_diff(candidate_segments.len()) * 3) as isize;
    let prefix_bonus = (shared_prefix * 10) as isize;
    let suffix_bonus = if same_last_segment { 12 } else { 0 };

    prefix_bonus + suffix_bonus - length_penalty.min(8) - segment_penalty.min(12)
}

pub(crate) fn best_path_suggestion<'a>(
    query: &str,
    candidates: impl Iterator<Item = &'a str>,
) -> Option<&'a str> {
    let mut best: Option<(&'a str, isize)> = None;

    for candidate in candidates {
        let score = path_similarity_score(query, candidate);
        if score < 4 {
            continue;
        }

        match best {
            Some((_, best_score)) if score <= best_score => {},
            _ => best = Some((candidate, score)),
        }
    }

    best.map(|(candidate, _)| candidate)
}

pub(crate) fn evaluate_expr_with_lookup_diagnostic(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<Value> {
    match evaluate_expr(expr, env) {
        Ok(value) => Some(value),
        Err(EvalError::UndefinedVariable(lookup_key))
            if lookup_key.contains('.')
                || matches!(expr, Expr::Field(..)) && expr.callable_name().is_some() =>
        {
            let lookup_key =
                expr.callable_name().filter(|key| key.contains('.')).unwrap_or(lookup_key);
            let candidate_keys = env.all_keys();
            let suggestion =
                best_path_suggestion(&lookup_key, candidate_keys.iter().map(String::as_str));
            push_unknown_lookup_path_diagnostic(diagnostics, subject, &lookup_key, suggestion);
            None
        },
        Err(error @ (EvalError::Message(_) | EvalError::ColorChannelOutOfRange { .. })) => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::TypeMismatch,
                    DiagnosticPhase::Build,
                    error.to_string(),
                )
                .with_subject(subject),
            );
            None
        },
        Err(_) => None,
    }
}

pub(crate) fn parse_color_in_env_with_lookup_diagnostic(
    label: &str,
    property_name: &str,
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<[f32; 4]> {
    let evaluated = crate::timeline::utils::evaluate_color_expr(expr, env);
    parse_color_value_with_lookup_diagnostic(
        label,
        property_name,
        expr,
        evaluated,
        env,
        diagnostics,
        subject,
    )
}

pub(crate) fn parse_color_value_with_lookup_diagnostic(
    label: &str,
    property_name: &str,
    expr: &Expr,
    evaluated: Result<Value, EvalError>,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<[f32; 4]> {
    let fallback = [0.8, 0.8, 0.8, 1.0];
    match evaluated {
        Ok(Value::Str(_)) => {
            let error = EvalError::StringInColor;
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::TypeMismatch,
                    DiagnosticPhase::Build,
                    error.to_string(),
                )
                .with_subject(subject),
            );
            None
        },
        Ok(value) => Some(crate::timeline::utils::color_from_value(&value).unwrap_or(fallback)),
        Err(error @ (EvalError::StringInColor | EvalError::ColorChannelOutOfRange { .. })) => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::TypeMismatch,
                    DiagnosticPhase::Build,
                    error.to_string(),
                )
                .with_subject(subject),
            );
            None
        },
        Err(EvalError::UndefinedVariable(lookup_key)) => {
            let candidate_keys = env.all_keys();
            let suggestion =
                best_path_suggestion(&lookup_key, candidate_keys.iter().map(String::as_str));
            if expr.callable_name().is_some_and(|path| path.split('.').count() > 2) {
                push_unknown_lookup_path_diagnostic(diagnostics, subject, &lookup_key, suggestion);
                return Some(fallback);
            }
            let hint = suggestion
                .map(|candidate| format!(" Did you mean '{candidate}'?"))
                .unwrap_or_default();
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::UnknownColorReference,
                    DiagnosticPhase::Build,
                    format!(
                        "Color value '{lookup_key}' on '{}.{}' does not resolve to a known color; using the default color instead.{hint}",
                        label, property_name
                    ),
                )
                .with_subject(subject),
            );
            Some(fallback)
        },
        Err(_) => Some(fallback),
    }
}

pub(crate) fn parse_numeric_vec2_with_lookup_diagnostic(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<[f32; 2]> {
    list_as_vec2(&evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject)?)
}

pub(crate) fn for_iter_values(iterable: &Expr, env: &Environment) -> Vec<Value> {
    // Try to evaluate an expression, falling back to named-color resolution
    // for identifiers that aren't in the environment (e.g. `red`, `blue`).
    let try_eval = |item: &Expr| -> Option<Value> {
        match evaluate_expr(item, env) {
            Ok(val) => Some(val),
            Err(e) => {
                // Fall back to named-color resolution for bare identifiers
                if let Expr::Ident(_) = item
                    && let Ok(Some(color)) = resolve_color_in_env(item, env)
                {
                    let [r, g, b, a] = color;
                    return Some(Value::Color([r as f64, g as f64, b as f64, a as f64]));
                }
                tracing::warn!("for_iter_values: failed to evaluate item {:?}: {}", item, e);
                None
            },
        }
    };

    match iterable {
        Expr::Tuple(items) => items.iter().filter_map(try_eval).collect(),
        Expr::List(items) => items.iter().filter_map(try_eval).collect(),
        _ => match evaluate_expr(iterable, env) {
            Ok(Value::List(items)) => items.to_vec(),
            Ok(Value::Vec2([start, end])) => {
                let start = start as i64;
                let end = end as i64;
                (start..end).map(|i| Value::Num(i as f64)).collect()
            },
            Ok(Value::Vec3(values)) => values.into_iter().map(Value::Num).collect(),
            Ok(Value::Vec4(values)) => values.into_iter().map(Value::Num).collect(),
            Ok(value) => vec![value],
            Err(e) => {
                tracing::warn!(
                    "for_iter_values: failed to evaluate iterable {:?}: {}",
                    iterable,
                    e
                );
                Vec::new()
            },
        },
    }
}

/// [`set_lookup_vec2`] over a reusable key buffer: appends `.x`/`.y` in place
/// instead of `format!`-building two keys per call. `key` is left holding the
/// base key on return.
pub(crate) fn set_lookup_vec2_into(env: &mut Environment, key: &mut String, value: [f64; 2]) {
    env.set(key, Value::Vec2(value));
    let base_len = key.len();
    key.push_str(".x");
    env.set(key, Value::Num(value[0]));
    key.truncate(base_len);
    key.push_str(".y");
    env.set(key, Value::Num(value[1]));
    key.truncate(base_len);
}

/// [`set_lookup_color`] over a reusable key buffer — same shape as
/// [`set_lookup_vec2_into`]. `key` is left holding the base key on return.
pub(crate) fn set_lookup_color_into(env: &mut Environment, key: &mut String, value: [f64; 4]) {
    env.set(key, Value::Color(value));
    let base_len = key.len();
    for (suffix, channel) in [
        (".r", value[0]),
        (".g", value[1]),
        (".b", value[2]),
        (".a", value[3]),
    ] {
        key.push_str(suffix);
        env.set(key, Value::Num(channel));
        key.truncate(base_len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{Expr, TargetSegment};

    #[test]
    fn test_assignment_target_key_static() {
        // All-static path must produce the same key as before
        let target = vec![
            TargetSegment::Static("bars__0".to_string()),
            TargetSegment::Static("color".to_string()),
        ];
        assert_eq!(assignment_target_key(&target), "bars__0.color");
    }

    #[test]
    fn test_assignment_target_key_indexed() {
        // Indexed segments must NOT panic; they return the base label
        let target = vec![
            TargetSegment::Indexed {
                base: "bars".to_string(),
                index: Box::new(Expr::Ident("selected".to_string())),
            },
            TargetSegment::Static("color".to_string()),
        ];
        assert_eq!(assignment_target_key(&target), "bars.color");
    }

    #[test]
    fn test_array_actor_label_shared() {
        // Verify that the shared function is used consistently
        assert_eq!(crate::ast::array_actor_label("bars", 0), "bars__0");
        assert_eq!(crate::ast::array_actor_label("dots", 42), "dots__42");
    }

    #[test]
    fn test_set_lookup_vec2_into_writes_dotted_xy_and_restores_key() {
        let mut env = Environment::new();
        let mut key = String::from("scene.top_left");
        set_lookup_vec2_into(&mut env, &mut key, [120.0, 240.0]);
        assert_eq!(key, "scene.top_left");
        assert_eq!(env.get("scene.top_left"), Some(Value::Vec2([120.0, 240.0])));
        assert_eq!(env.get("scene.top_left.x"), Some(Value::Num(120.0)));
        assert_eq!(env.get("scene.top_left.y"), Some(Value::Num(240.0)));
        assert_eq!(env.get("scene.top_leftx"), None);
        assert_eq!(env.get("scene.top_lefty"), None);
    }

    #[test]
    fn direct_eval_matches_ir_vm_and_leaves_caches_untouched() {
        use crate::ast::{BinaryOp, UnaryOp};
        use crate::timeline::utils::{clear_eval_cache, evaluate_expr};

        clear_eval_cache();
        let mut env = crate::timeline::builtins::standard_environment();
        env.set("x", Value::Num(12.0));
        env.set("y", Value::Num(30.0));
        env.set_host_global("accent.primary", Value::Color([0.2, 0.4, 0.8, 1.0]));
        env.set_host_global("roles::note", Value::Str("note".into()));
        env.set_canvas_defaults(1280, 720);

        let id = |s: &str| Expr::Ident(s.into());
        let exprs = [
            Expr::Num(42.5),
            Expr::Percent(50.0),
            Expr::Str("hi".into()),
            Expr::Color([255, 128, 0, 255]),
            Expr::Bool(true),
            Expr::Null,
            Expr::Duration(1.5),
            Expr::Unit,
            id("x"),
            id("missing"),
            Expr::QualifiedPath(vec!["roles".into(), "note".into()]),
            Expr::Path(vec!["accent".into(), "primary".into()]),
            Expr::Field(Box::new(id("scene")), "center".into()),
            Expr::Tuple(vec![id("x"), id("y")]),
            Expr::Tuple(vec![Expr::Num(1.0), Expr::Str("a".into())]),
            Expr::List(vec![Expr::Num(1.0), Expr::Num(2.0)]),
            Expr::Unary(UnaryOp::Neg, Box::new(Expr::Duration(2.0))),
            Expr::Unary(UnaryOp::Neg, Box::new(Expr::Bool(true))),
            Expr::Unary(UnaryOp::Not, Box::new(Expr::Num(0.0))),
            Expr::Binary(Box::new(Expr::Bool(false)), BinaryOp::And, Box::new(id("missing"))),
            Expr::Binary(Box::new(id("x")), BinaryOp::Add, Box::new(id("y"))),
        ];
        for expr in &exprs {
            let compiled = crate::timeline::modifier_runtime::ir::compile_expr(expr).unwrap();
            let ir = crate::timeline::modifier_runtime::ir::evaluate_with_geometry(
                &compiled, &env, None,
            );
            assert_eq!(
                evaluate_expr(expr, &env).map_err(|e| e.to_string()),
                ir.map_err(|e| e.to_string()),
                "parity mismatch for {expr:?}"
            );
        }
    }
}

/// Extract a bare canonical enum variant identifier (or string literal) for an
/// `AuthoredTypeHint::Enum` property before running expression evaluation.
///
/// Intercepts matching bare `Expr::Ident` values (such as `x_scale: log`)
/// before `evaluate_expr` so they are never evaluated as math builtins or
/// undefined variables, while still respecting user `Value::Str` bindings.
pub(crate) fn extract_enum_ident_or_str(
    prop_name: &str,
    expr: &Expr,
    env: &Environment,
) -> Option<String> {
    match expr {
        Expr::Str(s) => Some(s.clone()),
        Expr::Ident(ident) => {
            if let Some(desc) = animatix_core::property::descriptor(prop_name)
                && let animatix_core::property::AuthoredTypeHint::Enum(variants) =
                    desc.authored_type
                && variants.contains(&ident.as_str())
            {
                if let Some(Value::Str(bound)) = env.get_ref_excluding_canvas(ident) {
                    return Some(bound.clone());
                }
                return Some(ident.clone());
            }
            None
        },
        _ => None,
    }
}

/// Evaluate an enum property expression, accepting bare canonical `Expr::Ident`
/// variants, string literals, and arbitrary expressions that evaluate to a
/// string (reporting lookup diagnostics on failure).
pub(crate) fn eval_enum_prop(
    prop_name: &str,
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<String> {
    if let Some(s) = extract_enum_ident_or_str(prop_name, expr, env) {
        return Some(s);
    }
    evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject).map(|v| v.as_str())
}
