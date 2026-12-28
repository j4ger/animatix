use std::collections::HashSet;

use crate::ast::Expr;
use crate::timeline::env::{CapturedEnv, Environment};

pub(crate) fn capture_closure_env(
    params: &[String],
    body: &Expr,
    env: &Environment,
) -> CapturedEnv {
    let mut bound: Vec<&str> = params.iter().map(String::as_str).collect();
    let mut vars = HashSet::new();
    if !collect_free_vars(body, &mut bound, &mut vars) {
        return CapturedEnv::snapshot(env);
    }
    CapturedEnv::snapshot_for_vars(env, &vars)
}

fn record_free_var(name: &str, bound: &[&str], vars: &mut HashSet<String>) {
    if bound.contains(&name) {
        return;
    }
    vars.insert(name.to_owned());
    if let Some((root, _)) = name.split_once('.')
        && !bound.contains(&root)
    {
        vars.insert(root.to_owned());
    }
}

fn collect_free_vars<'a>(
    expr: &'a Expr,
    bound: &mut Vec<&'a str>,
    vars: &mut HashSet<String>,
) -> bool {
    match expr {
        Expr::Num(_)
        | Expr::Percent(_)
        | Expr::Angle(_)
        | Expr::Str(_)
        | Expr::Color(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::Duration(_)
        | Expr::Unit => true,
        Expr::Ident(name) => {
            record_free_var(name, bound, vars);
            true
        },
        Expr::Path(parts) => {
            if let Some(root) = parts.first() {
                record_free_var(root, bound, vars);
            }
            if parts.len() > 1 {
                record_free_var(&parts.join("."), bound, vars);
            }
            true
        },
        Expr::QualifiedPath(parts) => {
            record_free_var(&parts.join("::"), bound, vars);
            true
        },
        Expr::Field(base, _) | Expr::Unary(_, base) => collect_free_vars(base, bound, vars),
        Expr::Binary(a, _, b) | Expr::Index(a, b) => {
            collect_free_vars(a, bound, vars) && collect_free_vars(b, bound, vars)
        },
        Expr::Conditional(c, t, f) => {
            collect_free_vars(c, bound, vars)
                && collect_free_vars(t, bound, vars)
                && collect_free_vars(f, bound, vars)
        },
        Expr::Tuple(items) | Expr::List(items) => {
            items.iter().all(|e| collect_free_vars(e, bound, vars))
        },
        Expr::Call(callee, args) => {
            collect_free_vars(callee, bound, vars)
                && args.iter().all(|arg| collect_free_vars(&arg.value, bound, vars))
        },
        Expr::Construct(_, props) => {
            props.iter().all(|prop| collect_free_vars(&prop.value, bound, vars))
        },
        Expr::Closure(params, body) => {
            let saved = bound.len();
            bound.extend(params.iter().map(String::as_str));
            let ok = collect_free_vars(body, bound, vars);
            bound.truncate(saved);
            ok
        },
        Expr::LetChain(bindings, tail) => {
            let saved = bound.len();
            for (name, value) in bindings {
                if !collect_free_vars(value, bound, vars) {
                    bound.truncate(saved);
                    return false;
                }
                bound.push(name.as_str());
            }
            let ok = collect_free_vars(tail, bound, vars);
            bound.truncate(saved);
            ok
        },
        Expr::Match(scrutinee, arms) => {
            collect_free_vars(scrutinee, bound, vars)
                && arms.iter().all(|(_, arm)| collect_free_vars(arm, bound, vars))
        },
        Expr::Timeline(_) | Expr::Sequence(_) | Expr::Stagger { .. } => false,
    }
}
