//! Conservative static text and numeric expression analysis for font closure.
//!
//! Avoids marking scenes with `FluentResources` lookups, deferred `let`
//! bindings, or numeric `format()` interpolations as needing dynamic font
//! fallback when all rendered glyphs are already covered before playback.

use std::collections::{HashMap, HashSet};

use animatix::timeline::{Environment, Value, evaluate_expr};
use animatix_core::builtins::callable::callable;
use animatix_core::callable::CallableType;
use animatix_syntax::ast::{BinaryOp, CallArgument, Expr, MatchPattern, TypeAnnotation, UnaryOp};
use animatix_syntax::visit::{AstVisitor, walk_expr};

const MAX_DEPTH: usize = 32;
use animatix_core::builtins::NUMERIC_GLYPH_CHARS as NUMERIC_CHARS;
const BOOL_CHARS: &str = "truefalse";

/// Returns true if `expr` references any binding currently deferred in `deferred_lets`.
pub(super) fn references_deferred(expr: &Expr, deferred_lets: &HashMap<String, Expr>) -> bool {
    if deferred_lets.is_empty() {
        return false;
    }

    struct DeferredFinder<'a> {
        deferred_lets: &'a HashMap<String, Expr>,
        found: bool,
    }

    impl AstVisitor<'_> for DeferredFinder<'_> {
        fn visit_expr(&mut self, expr: &Expr) {
            if self.found {
                return;
            }
            match expr {
                Expr::Ident(name) if self.deferred_lets.contains_key(name) => {
                    self.found = true;
                },
                Expr::Path(parts)
                    if parts.first().is_some_and(|root| self.deferred_lets.contains_key(root)) =>
                {
                    self.found = true;
                },
                _ => walk_expr(self, expr),
            }
        }
    }

    let mut finder = DeferredFinder {
        deferred_lets,
        found: false,
    };
    finder.visit_expr(expr);
    finder.found
}

/// Collect static character coverage for an unevaluable or deferred text expression.
///
/// Returns `true` when all possible outputs are covered by literals, `FluentResources`
/// catalogs, or numeric formatting, pushing any newly discovered literal characters
/// into `text_out`. Returns `false` when dynamic character fallback is required.
pub(super) fn collect_static_text(
    expr: &Expr,
    env: &Environment,
    fluent_bindings: &HashSet<String>,
    deferred_lets: &HashMap<String, Expr>,
    text_out: &mut String,
) -> bool {
    collect_static_text_inner(expr, env, fluent_bindings, deferred_lets, text_out, 0)
}

fn collect_static_text_inner(
    expr: &Expr,
    env: &Environment,
    fluent_bindings: &HashSet<String>,
    deferred_lets: &HashMap<String, Expr>,
    text_out: &mut String,
    depth: usize,
) -> bool {
    if depth >= MAX_DEPTH {
        return false;
    }
    if let Expr::Ident(name) = expr
        && let Some(deferred) = deferred_lets.get(name)
    {
        return collect_static_text_inner(
            deferred,
            env,
            fluent_bindings,
            deferred_lets,
            text_out,
            depth + 1,
        );
    }
    if !references_deferred(expr, deferred_lets)
        && let Ok(value) = evaluate_expr(expr, env)
    {
        return push_evaluated_value(value, text_out);
    }
    match expr {
        Expr::Str(text) => {
            text_out.push_str(text);
            text_out.push('\n');
            true
        },
        Expr::Num(_) | Expr::Percent(_) | Expr::Angle(_) => {
            text_out.push_str(NUMERIC_CHARS);
            true
        },
        Expr::Bool(_) => {
            text_out.push_str(BOOL_CHARS);
            true
        },
        Expr::Field(..) | Expr::Path(..) | Expr::Index(..) => {
            is_fluent_lookup(expr, env, fluent_bindings, deferred_lets, depth)
        },
        Expr::Conditional(cond, then_branch, else_branch) => collect_conditional(
            cond,
            then_branch,
            else_branch,
            env,
            fluent_bindings,
            deferred_lets,
            text_out,
            depth,
        ),
        Expr::Match(scrutinee, arms) => {
            collect_match(scrutinee, arms, env, fluent_bindings, deferred_lets, text_out, depth)
        },
        Expr::Call(callee, args) => {
            collect_call(callee, args, env, fluent_bindings, deferred_lets, text_out, depth)
        },
        Expr::LetChain(bindings, tail) => {
            let (local_env, local_deferred) = bind_let_chain(bindings, env, deferred_lets);
            collect_static_text_inner(
                tail,
                &local_env,
                fluent_bindings,
                &local_deferred,
                text_out,
                depth + 1,
            )
        },
        _ => false, // Binary concatenation, unknown identifiers, and complex expressions require dynamic fonts.
    }
}

fn push_evaluated_value(value: Value, text_out: &mut String) -> bool {
    match value {
        Value::Str(text) => {
            text_out.push_str(&text);
            text_out.push('\n');
            true
        },
        Value::Num(_) => {
            text_out.push_str(NUMERIC_CHARS);
            true
        },
        Value::Bool(_) => {
            text_out.push_str(BOOL_CHARS);
            true
        },
        _ => false,
    }
}

fn collect_conditional(
    cond: &Expr,
    then_branch: &Expr,
    else_branch: &Expr,
    env: &Environment,
    fluent_bindings: &HashSet<String>,
    deferred_lets: &HashMap<String, Expr>,
    text_out: &mut String,
    depth: usize,
) -> bool {
    if !references_deferred(cond, deferred_lets)
        && let Ok(value) = evaluate_expr(cond, env)
    {
        let branch = if value.is_truthy() {
            then_branch
        } else {
            else_branch
        };
        return collect_static_text_inner(
            branch,
            env,
            fluent_bindings,
            deferred_lets,
            text_out,
            depth + 1,
        );
    }
    collect_static_text_inner(then_branch, env, fluent_bindings, deferred_lets, text_out, depth + 1)
        && collect_static_text_inner(
            else_branch,
            env,
            fluent_bindings,
            deferred_lets,
            text_out,
            depth + 1,
        )
}

fn collect_match(
    scrutinee: &Expr,
    arms: &[(MatchPattern, Box<Expr>)],
    env: &Environment,
    fluent_bindings: &HashSet<String>,
    deferred_lets: &HashMap<String, Expr>,
    text_out: &mut String,
    depth: usize,
) -> bool {
    if !references_deferred(scrutinee, deferred_lets)
        && let Some(branch) = resolve_match_branch(scrutinee, arms, env)
    {
        return collect_static_text_inner(
            branch,
            env,
            fluent_bindings,
            deferred_lets,
            text_out,
            depth + 1,
        );
    }
    !arms.is_empty()
        && arms.iter().all(|(_, arm)| {
            collect_static_text_inner(arm, env, fluent_bindings, deferred_lets, text_out, depth + 1)
        })
}

fn collect_call(
    callee: &Expr,
    args: &[CallArgument],
    env: &Environment,
    fluent_bindings: &HashSet<String>,
    deferred_lets: &HashMap<String, Expr>,
    text_out: &mut String,
    depth: usize,
) -> bool {
    if is_fluent_lookup(callee, env, fluent_bindings, deferred_lets, depth) {
        return args.iter().all(|arg| {
            if is_numeric_expr(&arg.value, env, deferred_lets, depth + 1) {
                text_out.push_str(NUMERIC_CHARS);
                true
            } else {
                collect_static_text_inner(
                    &arg.value,
                    env,
                    fluent_bindings,
                    deferred_lets,
                    text_out,
                    depth + 1,
                )
            }
        });
    }
    if is_format_call(callee) {
        return collect_format_call(args, env, fluent_bindings, deferred_lets, text_out, depth);
    }
    false
}

fn is_format_call(callee: &Expr) -> bool {
    matches!(callee.callable_name().as_deref(), Some("format" | "std::format"))
}

fn collect_format_call(
    args: &[CallArgument],
    env: &Environment,
    fluent_bindings: &HashSet<String>,
    deferred_lets: &HashMap<String, Expr>,
    text_out: &mut String,
    depth: usize,
) -> bool {
    let Some(first) = args.first() else {
        return true;
    };
    if first.name.as_deref().is_some_and(|name| name != "template") {
        return false;
    }
    let template = match &first.value {
        Expr::Str(text) => text.clone(),
        other if !references_deferred(other, deferred_lets) => match evaluate_expr(other, env) {
            Ok(Value::Str(text)) => text,
            _ => return false,
        },
        _ => return false,
    };
    let rest = &args[1..];
    let (literal_text, consumed) = scan_format_template(&template, rest.len());
    for arg in &rest[..consumed] {
        if is_numeric_expr(&arg.value, env, deferred_lets, depth + 1) {
            text_out.push_str(NUMERIC_CHARS);
        } else if !collect_static_text_inner(
            &arg.value,
            env,
            fluent_bindings,
            deferred_lets,
            text_out,
            depth + 1,
        ) {
            return false;
        }
    }
    if !literal_text.is_empty() {
        text_out.push_str(&literal_text);
        text_out.push('\n');
    }
    true
}

fn scan_format_template(template: &str, arg_count: usize) -> (String, usize) {
    let bytes = template.as_bytes();
    let mut literal = String::with_capacity(template.len());
    let mut byte_pos = 0;
    let mut consumed = 0;
    while let Some(offset) = template[byte_pos..].find(['{', '}']) {
        let brace = byte_pos + offset;
        literal.push_str(&template[byte_pos..brace]);
        if bytes[brace] == b'{' {
            if bytes.get(brace + 1) == Some(&b'{') {
                literal.push('{');
                byte_pos = brace + 2;
                continue;
            }
            if let Some(close_rel) = template[brace..].find('}') {
                let close = brace + close_rel;
                if consumed < arg_count {
                    consumed += 1;
                } else {
                    literal.push_str(&template[brace..=close]);
                }
                byte_pos = close + 1;
            } else {
                literal.push_str(&template[brace..]);
                byte_pos = template.len();
                break;
            }
        } else {
            literal.push('}');
            byte_pos = if bytes.get(brace + 1) == Some(&b'}') {
                brace + 2
            } else {
                brace + 1
            };
        }
    }
    literal.push_str(&template[byte_pos..]);
    (literal, consumed)
}

fn is_fluent_lookup(
    expr: &Expr,
    env: &Environment,
    fluent_bindings: &HashSet<String>,
    deferred_lets: &HashMap<String, Expr>,
    depth: usize,
) -> bool {
    if depth >= MAX_DEPTH || fluent_bindings.is_empty() {
        return false;
    }
    match expr {
        Expr::Field(receiver, _) => {
            is_fluent_receiver(receiver, fluent_bindings, deferred_lets, depth + 1)
        },
        Expr::Path(parts) if parts.len() == 2 => {
            fluent_bindings.contains(&parts[0])
                || deferred_lets.get(&parts[0]).is_some_and(|inner| {
                    is_fluent_receiver(inner, fluent_bindings, deferred_lets, depth + 1)
                })
        },
        Expr::Index(receiver, key) => {
            if !is_fluent_receiver(receiver, fluent_bindings, deferred_lets, depth + 1) {
                return false;
            }
            let mut scratch = String::new();
            collect_static_text_inner(
                key,
                env,
                fluent_bindings,
                deferred_lets,
                &mut scratch,
                depth + 1,
            )
        },
        _ => false,
    }
}

fn is_fluent_receiver(
    expr: &Expr,
    fluent_bindings: &HashSet<String>,
    deferred_lets: &HashMap<String, Expr>,
    depth: usize,
) -> bool {
    if depth >= MAX_DEPTH {
        return false;
    }
    match expr {
        Expr::Ident(name) => {
            fluent_bindings.contains(name)
                || deferred_lets.get(name).is_some_and(|inner| {
                    is_fluent_receiver(inner, fluent_bindings, deferred_lets, depth + 1)
                })
        },
        Expr::Path(parts) if parts.len() == 1 => {
            fluent_bindings.contains(&parts[0])
                || deferred_lets.get(&parts[0]).is_some_and(|inner| {
                    is_fluent_receiver(inner, fluent_bindings, deferred_lets, depth + 1)
                })
        },
        _ => false,
    }
}

fn is_numeric_expr(
    expr: &Expr,
    env: &Environment,
    deferred_lets: &HashMap<String, Expr>,
    depth: usize,
) -> bool {
    if depth >= MAX_DEPTH {
        return false;
    }
    if let Expr::Ident(name) = expr {
        if let Some(deferred) = deferred_lets.get(name) {
            return is_numeric_expr(deferred, env, deferred_lets, depth + 1);
        }
        if let Some(value) = env.get(name) {
            return matches!(value, Value::Num(_));
        }
        return name == "t";
    }
    if !references_deferred(expr, deferred_lets)
        && let Ok(value) = evaluate_expr(expr, env)
    {
        return matches!(value, Value::Num(_));
    }
    match expr {
        Expr::Num(_) | Expr::Percent(_) | Expr::Angle(_) => true,
        Expr::Unary(UnaryOp::Neg, inner) => is_numeric_expr(inner, env, deferred_lets, depth + 1),
        Expr::Binary(left, op, right) => {
            matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::Mod
                    | BinaryOp::Pow
            ) && is_numeric_expr(left, env, deferred_lets, depth + 1)
                && is_numeric_expr(right, env, deferred_lets, depth + 1)
        },
        Expr::Conditional(cond, then_branch, else_branch) => {
            if !references_deferred(cond, deferred_lets)
                && let Ok(value) = evaluate_expr(cond, env)
            {
                let branch = if value.is_truthy() {
                    then_branch
                } else {
                    else_branch
                };
                is_numeric_expr(branch, env, deferred_lets, depth + 1)
            } else {
                is_numeric_expr(then_branch, env, deferred_lets, depth + 1)
                    && is_numeric_expr(else_branch, env, deferred_lets, depth + 1)
            }
        },
        Expr::Match(scrutinee, arms) => {
            if !references_deferred(scrutinee, deferred_lets)
                && let Some(branch) = resolve_match_branch(scrutinee, arms, env)
            {
                is_numeric_expr(branch, env, deferred_lets, depth + 1)
            } else {
                !arms.is_empty()
                    && arms
                        .iter()
                        .all(|(_, arm)| is_numeric_expr(arm, env, deferred_lets, depth + 1))
            }
        },
        Expr::Call(callee, _args) => is_numeric_call(callee, env),
        Expr::LetChain(bindings, tail) => {
            let (local_env, local_deferred) = bind_let_chain(bindings, env, deferred_lets);
            is_numeric_expr(tail, &local_env, &local_deferred, depth + 1)
        },
        _ => false,
    }
}

fn is_numeric_call(callee: &Expr, env: &Environment) -> bool {
    let Some(name) = callee.callable_name() else {
        return false;
    };
    callable(&name).is_some_and(|desc| desc.return_type == CallableType::Num)
        || matches!(
            env.get(&name),
            Some(Value::UserFn {
                return_type: Some(TypeAnnotation::Num),
                ..
            })
        )
}

fn resolve_match_branch<'a>(
    scrutinee: &Expr,
    arms: &'a [(MatchPattern, Box<Expr>)],
    env: &Environment,
) -> Option<&'a Expr> {
    let selector = Expr::Match(
        Box::new(scrutinee.clone()),
        arms.iter()
            .enumerate()
            .map(|(index, (pattern, _))| (pattern.clone(), Box::new(Expr::Num(index as f64))))
            .chain(std::iter::once((MatchPattern::Wildcard, Box::new(Expr::Num(-1.0)))))
            .collect(),
    );
    match evaluate_expr(&selector, env) {
        Ok(Value::Num(index)) if index >= 0.0 && index == index.floor() => {
            arms.get(index as usize).map(|(_, branch)| branch.as_ref())
        },
        _ => None,
    }
}

fn bind_let_chain(
    bindings: &[(String, Expr)],
    env: &Environment,
    deferred_lets: &HashMap<String, Expr>,
) -> (Environment, HashMap<String, Expr>) {
    let mut local_env = env.clone();
    let mut local_deferred = deferred_lets.clone();
    for (name, value_expr) in bindings {
        if !references_deferred(value_expr, &local_deferred)
            && let Ok(value) = evaluate_expr(value_expr, &local_env)
        {
            local_deferred.remove(name);
            local_env.set(name, value);
        } else {
            local_deferred.insert(name.clone(), value_expr.clone());
        }
    }
    (local_env, local_deferred)
}
