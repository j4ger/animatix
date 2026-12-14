//! Path commands are ordinary evaluated values, so named arguments, variables,
//! and user functions work in `commands` and `along` exactly as elsewhere.

use std::sync::Arc;

use super::super::{Environment, EvalError, Value};
use kurbo::PathEl;

mod map;

pub(crate) fn register(env: &mut Environment) {
    super::super::value_parser::register_gradient_functions(env);
    env.set("path_map", Value::NativeFn(Arc::new(map::path_map)));
    for (name, arity) in [
        ("move_to", 2),
        ("line_to", 2),
        ("quad_to", 4),
        ("curve_to", 6),
        ("close", 0),
    ] {
        env.set(
            name,
            Value::NativeFn(Arc::new(move |args, _| {
                if args.len() != arity
                    || !args.iter().all(|value| matches!(value, Value::Num(n) if n.is_finite()))
                {
                    return Err(EvalError::TypeMismatch(format!(
                        "{name} expects {arity} finite numeric coordinates"
                    )));
                }
                Ok(command(name, args.to_vec()))
            })),
        );
    }
}

fn command(operation: &str, coordinates: Vec<Value>) -> Value {
    Value::Object(
        "PathCommand".into(),
        std::collections::HashMap::from([
            ("operation".into(), Value::Str(operation.into())),
            ("coordinates".into(), Value::List(coordinates.into())),
        ])
        .into(),
    )
}

fn element(value: &Value) -> Option<PathEl> {
    let Value::Object(kind, fields) = value else {
        return None;
    };
    if kind != "PathCommand" {
        return None;
    }
    let Value::Str(operation) = fields.get("operation")? else {
        return None;
    };
    let Value::List(coordinates) = fields.get("coordinates")? else {
        return None;
    };
    let numbers = coordinates
        .iter()
        .map(|value| match value {
            Value::Num(n) if n.is_finite() => Some(*n),
            _ => None, // Non-numeric command payloads cannot form valid geometry.
        })
        .collect::<Option<Vec<_>>>()?;
    Some(match (operation.as_str(), numbers.as_slice()) {
        ("move_to", [x, y]) => PathEl::MoveTo((*x, *y).into()),
        ("line_to", [x, y]) => PathEl::LineTo((*x, *y).into()),
        ("quad_to", [x1, y1, x, y]) => PathEl::QuadTo((*x1, *y1).into(), (*x, *y).into()),
        ("curve_to", [x1, y1, x2, y2, x, y]) => {
            PathEl::CurveTo((*x1, *y1).into(), (*x2, *y2).into(), (*x, *y).into())
        },
        ("close", []) => PathEl::ClosePath,
        _ => return None,
    })
}

pub(crate) fn evaluate(
    expr: &crate::ast::Expr,
    env: &Environment,
) -> Result<kurbo::BezPath, EvalError> {
    super::super::evaluate_expr(expr, env).and_then(|value| to_path(&value))
}

pub(crate) fn evaluate_for_property(
    expr: &crate::ast::Expr,
    env: &Environment,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
    subject: &str,
) -> Option<kurbo::BezPath> {
    use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
    evaluate(expr, env)
        .inspect_err(|error| {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Invalid path commands: {error}"),
                )
                .with_subject(subject),
            );
        })
        .ok()
}

/// Validate the entire command list before exposing any geometry.
pub(crate) fn to_path(value: &Value) -> Result<kurbo::BezPath, EvalError> {
    let Value::List(items) = value else {
        return Err(EvalError::TypeMismatch("expected a list of path commands".into()));
    };
    let mut path = kurbo::BezPath::new();
    for (index, item) in items.iter().enumerate() {
        let el = element(item).ok_or_else(|| {
            EvalError::TypeMismatch(format!(
                "invalid path command at index {index}; expected a command with finite coordinates"
            ))
        })?;
        if index == 0 && !matches!(el, PathEl::MoveTo(_)) {
            return Err(EvalError::TypeMismatch("a path must begin with move_to".into()));
        }
        path.push(el);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_accept_named_calls_and_lists_returned_by_functions() {
        let (ast, errors) = animatix_syntax::parser::parse_source(
            r#"
fn segment(x: Num) { return {move_to(y: 2, x: x), line_to(x: x + 10, y: 5)} }
let commands = segment(3)
#0s
p: Path, commands: commands
"#,
        );
        assert!(errors.is_empty(), "{errors:?}");
        let report =
            crate::timeline::Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
        assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
        let path = to_path(&report.output.env.get("commands").unwrap()).unwrap();
        assert_eq!(
            path.elements(),
            &[
                kurbo::PathEl::MoveTo((3.0, 2.0).into()),
                kurbo::PathEl::LineTo((13.0, 5.0).into())
            ]
        );
    }
}
