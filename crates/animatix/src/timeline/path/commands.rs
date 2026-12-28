//! Path commands are ordinary evaluated values, so named arguments, variables,
//! and user functions work in `commands` and `along` exactly as elsewhere.

use std::sync::Arc;

use super::super::{Environment, EvalError, Value};
use kurbo::PathEl;

mod map;

pub(crate) fn register(env: &mut Environment) {
    super::super::value_parser::register_gradient_functions(env);
    env.set("path_map", Value::NativeFn(Arc::new(map::path_map)));
    env.set("path_subdivide", Value::NativeFn(Arc::new(path_subdivide)));
    env.set("path_point", Value::NativeFn(Arc::new(path_point)));
    env.set("path_angle", Value::NativeFn(Arc::new(path_angle)));
    env.set("polyline", Value::NativeFn(Arc::new(polyline)));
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

fn resolve_path_and_affine(
    value: &Value,
    env: &Environment,
) -> Result<(kurbo::BezPath, kurbo::Affine), EvalError> {
    match value {
        Value::ActorRef(actor) => {
            if let Some((path, affine)) = env.actor_path(actor.label()) {
                Ok((path.clone(), *affine))
            } else {
                Err(EvalError::TypeMismatch(format!(
                    "actor `{}` does not have a resolvable path geometry",
                    actor.label()
                )))
            }
        },
        other => Ok((to_path(other)?, kurbo::Affine::IDENTITY)),
    }
}

fn path_point(args: &[Value], env: &Environment) -> Result<Value, EvalError> {
    let [path_val, u_val] = args else {
        return Err(EvalError::TypeMismatch("path_point expects (path, u)".into()));
    };
    let Value::Num(u) = u_val else {
        return Err(EvalError::TypeMismatch("path_point u must be a number".into()));
    };
    let (path, affine) = resolve_path_and_affine(path_val, env)?;
    let (pt, _) = super::along::AlongPath::sample_transformed(&path, affine, *u, false);
    Ok(Value::Vec2(pt))
}

fn path_angle(args: &[Value], env: &Environment) -> Result<Value, EvalError> {
    let [path_val, u_val] = args else {
        return Err(EvalError::TypeMismatch("path_angle expects (path, u)".into()));
    };
    let Value::Num(u) = u_val else {
        return Err(EvalError::TypeMismatch("path_angle u must be a number".into()));
    };
    let (path, affine) = resolve_path_and_affine(path_val, env)?;
    let (_, angle_deg) = super::along::AlongPath::sample_transformed(&path, affine, *u, false);
    Ok(Value::Num(angle_deg))
}

fn path_subdivide(args: &[Value], _env: &Environment) -> Result<Value, EvalError> {
    use kurbo::{CubicBez, Line, ParamCurve, QuadBez};
    let [commands, segments_val] = args else {
        return Err(EvalError::TypeMismatch(
            "path_subdivide expects commands and a positive segment count".into(),
        ));
    };
    let Value::Num(seg_f) = segments_val else {
        return Err(EvalError::TypeMismatch(
            "path_subdivide segments must be an integer between 1 and 256".into(),
        ));
    };
    if !seg_f.is_finite() || seg_f.fract() != 0.0 || *seg_f < 1.0 || *seg_f > 256.0 {
        return Err(EvalError::TypeMismatch(
            "path_subdivide segments must be an integer between 1 and 256".into(),
        ));
    }
    let n = *seg_f as usize;
    let path = to_path(commands)?;
    let mut out = Vec::new();
    let mut current = kurbo::Point::ZERO;
    let mut start = kurbo::Point::ZERO;
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                current = p;
                start = p;
                out.push(command("move_to", vec![Value::Num(p.x), Value::Num(p.y)]));
            },
            PathEl::LineTo(p) => {
                let seg = Line::new(current, p);
                for i in 1..=n {
                    let q = seg.eval(i as f64 / n as f64);
                    out.push(command("line_to", vec![Value::Num(q.x), Value::Num(q.y)]));
                }
                current = p;
            },
            PathEl::QuadTo(c, p) => {
                let seg = QuadBez::new(current, c, p);
                for i in 0..n {
                    let sub = seg.subsegment((i as f64 / n as f64)..((i + 1) as f64 / n as f64));
                    out.push(command(
                        "quad_to",
                        vec![
                            Value::Num(sub.p1.x),
                            Value::Num(sub.p1.y),
                            Value::Num(sub.p2.x),
                            Value::Num(sub.p2.y),
                        ],
                    ));
                }
                current = p;
            },
            PathEl::CurveTo(c1, c2, p) => {
                let seg = CubicBez::new(current, c1, c2, p);
                for i in 0..n {
                    let sub = seg.subsegment((i as f64 / n as f64)..((i + 1) as f64 / n as f64));
                    out.push(command(
                        "curve_to",
                        vec![
                            Value::Num(sub.p1.x),
                            Value::Num(sub.p1.y),
                            Value::Num(sub.p2.x),
                            Value::Num(sub.p2.y),
                            Value::Num(sub.p3.x),
                            Value::Num(sub.p3.y),
                        ],
                    ));
                }
                current = p;
            },
            PathEl::ClosePath => {
                out.push(command("close", vec![]));
                current = start;
            },
        }
    }
    Ok(Value::List(out.into()))
}

fn polyline(args: &[Value], _env: &Environment) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "polyline requires 1 argument (points), got {}",
            args.len()
        )));
    }
    let Value::List(points) = &args[0] else {
        return Err(EvalError::TypeMismatch(format!(
            "polyline expects a list of Vec2 points, got {:?}",
            args[0]
        )));
    };
    let mut coords: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for point in points.iter() {
        match point {
            Value::Vec2([x, y]) if x.is_finite() && y.is_finite() => coords.push([*x, *y]),
            other => {
                return Err(EvalError::TypeMismatch(format!(
                    "polyline expects a list of finite Vec2 points, got element {other:?}"
                )));
            },
        }
    }
    if coords.len() < 2 {
        return Ok(Value::List(Vec::new().into()));
    }
    let mut out = Vec::with_capacity(coords.len());
    let [x0, y0] = coords[0];
    out.push(command("move_to", vec![Value::Num(x0), Value::Num(y0)]));
    for &[x, y] in &coords[1..] {
        out.push(command("line_to", vec![Value::Num(x), Value::Num(y)]));
    }
    Ok(Value::List(out.into()))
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
