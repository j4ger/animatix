//! Direct evaluation of `Expr::Construct` struct literals.
//!
//! Constant struct literals (`Colorscheme { ... }`, small records of literal
//! fields) can be built without hashing, compiling, or allocating an IR
//! program. Anything that needs a full expression falls back to `None`.

use std::collections::HashMap;
use std::sync::Arc;

use crate::ast::Expr;
use crate::timeline::env::{Environment, EvalError, Value};

/// Build an `Expr::Construct` directly when every field evaluates without IR.
///
/// Returns `None` for expressions (or individual fields) that need the full
/// evaluation pipeline, preserving every existing semantic.
pub(super) fn eval_construct_direct(
    expr: &Expr,
    env: &Environment,
) -> Option<Result<Value, EvalError>> {
    let Expr::Construct(name, properties) = expr else {
        return None;
    };
    let mut fields = HashMap::with_capacity(properties.len());
    for property in properties {
        let value = match &property.value {
            Expr::Construct(..) => eval_construct_direct(&property.value, env)?,
            Expr::Num(n) => Ok(Value::Num(*n)),
            Expr::Percent(n) => Ok(Value::Num(*n / 100.0)),
            Expr::Angle(n) => Ok(Value::Num(n.to_radians())),
            Expr::Str(s) => Ok(Value::Str(s.clone())),
            Expr::Color(rgba) => Ok(Value::Color(rgba.map(|channel| f64::from(channel) / 255.0))),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Null => Ok(Value::Null),
            Expr::Ident(ident) => crate::timeline::modifiers::load_env(ident, env),
            _ => return None,
        };
        match value {
            Ok(value) => {
                fields.insert(property.name.clone(), value);
            },
            Err(error) => return Some(Err(error)),
        }
    }
    Some(Ok(Value::Object(name.clone(), Arc::new(fields))))
}
