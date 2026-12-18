use super::{CompiledExpr, Environment};
use crate::timeline::env::CapturedEnv;
use std::collections::HashSet;

pub(super) fn capture_closure_env(
    params: &[String],
    body: &CompiledExpr,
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
    expr: &'a CompiledExpr,
    bound: &mut Vec<&'a str>,
    vars: &mut HashSet<String>,
) -> bool {
    match expr {
        CompiledExpr::Const(_) => true,
        CompiledExpr::LoadEnv(name) | CompiledExpr::ModifierLocal(_, name) => {
            record_free_var(name, bound, vars);
            true
        },
        CompiledExpr::AnchorLookup { actor, .. } | CompiledExpr::PropRef { label: actor, .. } => {
            record_free_var(actor, bound, vars);
            true
        },
        CompiledExpr::Field(base, _) | CompiledExpr::Unary(_, base) => {
            collect_free_vars(base, bound, vars)
        },
        CompiledExpr::Binary(a, _, b) | CompiledExpr::Index(a, b) => {
            collect_free_vars(a, bound, vars) && collect_free_vars(b, bound, vars)
        },
        CompiledExpr::Select(c, t, f) => {
            collect_free_vars(c, bound, vars)
                && collect_free_vars(t, bound, vars)
                && collect_free_vars(f, bound, vars)
        },
        CompiledExpr::MakeVec(items)
        | CompiledExpr::MakeList(items)
        | CompiledExpr::CallBuiltin(_, items) => {
            items.iter().all(|e| collect_free_vars(e, bound, vars))
        },
        CompiledExpr::CallNamed(name, args) => {
            record_free_var(name, bound, vars);
            args.iter().all(|(_, e)| collect_free_vars(e, bound, vars))
        },
        CompiledExpr::CallMember(recv, _, args) | CompiledExpr::CallValue(recv, args) => {
            collect_free_vars(recv, bound, vars)
                && args.iter().all(|(_, e)| collect_free_vars(e, bound, vars))
        },
        CompiledExpr::Construct(_, fields) => {
            fields.iter().all(|(_, e)| collect_free_vars(e, bound, vars))
        },
        CompiledExpr::Closure(params, body, _) => {
            let saved = bound.len();
            bound.extend(params.iter().map(String::as_str));
            let ok = collect_free_vars(body, bound, vars);
            bound.truncate(saved);
            ok
        },
        CompiledExpr::LetChain(bindings, tail) => {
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
        CompiledExpr::Timeline(_)
        | CompiledExpr::SequencePlan(_)
        | CompiledExpr::StaggerPlan(..) => false,
    }
}
