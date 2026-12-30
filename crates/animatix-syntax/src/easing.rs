//! Easing curves: re-exported from `animatix-core` with AST expression bridge helpers.

pub use animatix_core::builtins::easing::*;

/// Resolve an easing from the written value: a bare name (`ease: expo_out`) or a
/// call (`ease: cubic_bezier(...)`). Shared by parser and build layer so neither
/// invents its own argument rules.
pub fn parse_easing_expr(value: &crate::ast::Expr) -> Option<Easing> {
    use crate::ast::Expr;
    match value {
        Expr::Ident(raw) => parse_easing_name(raw),
        Expr::Call(callee, args) => {
            let name = match callee.as_ref() {
                Expr::Ident(name) => name.as_str(),
                _ => return None,
            };
            numeric_args(args).and_then(|a| parse_easing_call(name, &a))
        },
        _ => None,
    }
}

/// Literal number arguments of an easing call. `-0.5` is accepted because the
/// tokenizer produces a negation of a literal, not a negative literal.
fn numeric_args(args: &[crate::ast::CallArgument]) -> Option<Vec<f64>> {
    use crate::ast::{Expr, UnaryOp};
    args.iter()
        .map(|arg| match (&arg.name, &arg.value) {
            (Some(_), _) => None,
            (None, Expr::Num(v)) => Some(*v),
            (None, Expr::Unary(UnaryOp::Neg, inner)) => match inner.as_ref() {
                Expr::Num(v) => Some(-v),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Canonical DSL function name for cubic-bezier easing calls.
pub const EASING_CUBIC_BEZIER: &str = "cubic_bezier";
/// Canonical DSL name/function for spring easing.
pub const EASING_SPRING: &str = "spring";
/// Canonical DSL function name for spring easing with initial velocity.
pub const EASING_SPRING_V0: &str = "spring_v0";

/// The modifier value that parses back to this easing: an identifier for named
/// curves, a call for parameterized ones. Lives here so editors cannot invent
/// their own name table (the GUI's did, and dropped custom curves onto `linear`).
pub fn easing_to_expr(easing: Easing) -> crate::ast::Expr {
    use crate::ast::Expr;
    match easing {
        Easing::CubicBezier(cp) => Expr::Call(
            Box::new(Expr::Ident(EASING_CUBIC_BEZIER.to_string())),
            cp.iter()
                .map(|v| crate::ast::CallArgument::positional(Expr::Num(f64::from(*v))))
                .collect(),
        ),
        Easing::Spring { damping, frequency } | Easing::SpringOut { damping, frequency } => {
            Expr::Call(
                Box::new(Expr::Ident(EASING_SPRING.to_string())),
                vec![
                    crate::ast::CallArgument::positional(Expr::Num(f64::from(damping))),
                    crate::ast::CallArgument::positional(Expr::Num(f64::from(frequency))),
                ],
            )
        },
        Easing::SpringV0 {
            damping,
            frequency,
            v0,
        }
        | Easing::SpringV0Out {
            damping,
            frequency,
            v0,
        } => Expr::Call(
            Box::new(Expr::Ident(EASING_SPRING_V0.to_string())),
            vec![
                crate::ast::CallArgument::positional(Expr::Num(f64::from(damping))),
                crate::ast::CallArgument::positional(Expr::Num(f64::from(frequency))),
                crate::ast::CallArgument::positional(Expr::Num(f64::from(v0))),
            ],
        ),
        other => Expr::Ident(easing_source_form(other)),
    }
}
