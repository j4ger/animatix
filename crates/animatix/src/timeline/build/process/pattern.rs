//! Shared expression-pattern matching and time injection helpers.

use crate::ast::MatchPattern;
use crate::timeline::env::{Environment, Value};

/// Add time to an environment for array indexing outside a Timeline.
pub(super) fn build_eval_env_static(env: &Environment, time_ms: u64) -> Environment {
    let mut eval_env = env.clone();
    if !env.has_authored_t_binding() {
        eval_env.set("t", Value::Num(time_ms as f64 / 1000.0));
    }
    eval_env
}

/// Check whether a `MatchPattern` matches a `Value`.
/// Used by both build-time `Stmt::Match` dispatch and frame-time `Expr::Match` evaluation.
pub(crate) fn pattern_matches(pat: &MatchPattern, value: &Value) -> bool {
    match pat {
        MatchPattern::Wildcard => true,
        MatchPattern::Num(n) => {
            matches!(value, Value::Num(v) if (*v - *n).abs() < f64::EPSILON)
        },
        MatchPattern::Str(s) => {
            matches!(value, Value::Str(v) if v == s)
        },
        MatchPattern::Bool(b) => {
            matches!(value, Value::Bool(v) if v == b)
        },
        MatchPattern::Range(lo, hi) => {
            let lo_val = match lo.as_ref() {
                MatchPattern::Num(n) => *n,
                _ => return false,
            };
            let hi_val = match hi.as_ref() {
                MatchPattern::Num(n) => *n,
                _ => return false,
            };
            matches!(value, Value::Num(v) if *v >= lo_val && *v <= hi_val)
        },
        MatchPattern::Or(pats) => pats.iter().any(|p| pattern_matches(p, value)),
        MatchPattern::Tuple(pats) => match value {
            Value::List(items) => {
                if items.len() != pats.len() {
                    return false;
                }
                pats.iter().zip(items.iter()).all(|(p, v)| pattern_matches(p, v))
            },
            Value::Vec2(arr) if pats.len() == 2 => {
                pats.iter().zip(arr.iter()).all(|(p, v)| pattern_matches(p, &Value::Num(*v)))
            },
            Value::Vec3(arr) if pats.len() == 3 => {
                pats.iter().zip(arr.iter()).all(|(p, v)| pattern_matches(p, &Value::Num(*v)))
            },
            Value::Vec4(arr) if pats.len() == 4 => {
                pats.iter().zip(arr.iter()).all(|(p, v)| pattern_matches(p, &Value::Num(*v)))
            },
            _ => false,
        },
    }
}
