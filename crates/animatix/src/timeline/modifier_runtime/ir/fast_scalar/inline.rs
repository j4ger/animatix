use super::super::types::CompiledExpr;
use super::FastScalarExpr;
use super::compile::{
    boolean_result, build_binary_expr, build_unary_expr, compile_builtin_call,
    fast_scalar_intrinsics_are_standard,
};
use crate::ast::UnaryOp;
use crate::timeline::env::CapturedEnv;
use crate::timeline::{Environment, Value};

/// Compile a 1-argument Vec3 closure body directly into three constant-folded
/// `FastScalarExpr` trees against the current immutable frame `env` and
/// `captures`, inlining pure numeric helper closures up to `max_depth` levels.
pub(crate) fn compile_fast_vec3_inlined(
    expr: &CompiledExpr,
    arg_name: &str,
    env: &Environment,
    captures: &CapturedEnv,
    max_depth: usize,
) -> Option<[FastScalarExpr; 3]> {
    if !env.bindings.iter().all(Option::is_none) {
        return None;
    }
    let params = [(arg_name, FastScalarExpr::Arg)];
    compile_vec3_inlined_inner(expr, &params, env, captures, max_depth)
}

fn compile_vec3_inlined_inner(
    expr: &CompiledExpr,
    params: &[(&str, FastScalarExpr)],
    env: &Environment,
    captures: &CapturedEnv,
    depth: usize,
) -> Option<[FastScalarExpr; 3]> {
    if !fast_scalar_intrinsics_are_standard(expr, env) {
        return None;
    }
    match expr {
        CompiledExpr::MakeVec(items) if items.len() == 3 && !items.iter().any(boolean_result) => {
            let x =
                compile_scalar_inlined(&items[0], params, env, captures, depth)?.fold_slots(&[]);
            let y =
                compile_scalar_inlined(&items[1], params, env, captures, depth)?.fold_slots(&[]);
            let z =
                compile_scalar_inlined(&items[2], params, env, captures, depth)?.fold_slots(&[]);
            Some([x, y, z])
        },
        CompiledExpr::CallNamed(name, call_args) if depth > 0 => {
            if call_args.iter().any(|(arg_label, _)| arg_label.is_some()) {
                return None;
            }
            let Value::Closure(c_params, c_body, c_captures) =
                lookup_value_for_inline(name, env, captures)?
            else {
                return None;
            };
            if c_params.len() != call_args.len() {
                return None;
            }
            let mut bound: Vec<(&str, FastScalarExpr)> = Vec::with_capacity(c_params.len());
            for (p_name, (_, arg_expr)) in c_params.iter().zip(call_args.iter()) {
                let compiled_arg =
                    compile_scalar_inlined(arg_expr, params, env, captures, depth - 1)?;
                bound.push((p_name.as_str(), compiled_arg));
            }
            compile_vec3_inlined_inner(&c_body, &bound, env, &c_captures, depth - 1)
        },
        _ => None,
    }
}

fn lookup_value_for_inline(name: &str, env: &Environment, captures: &CapturedEnv) -> Option<Value> {
    if let Some(v) = env.get_path(name) {
        Some(v)
    } else {
        captures.0.get(name).cloned()
    }
}

fn compile_scalar_inlined(
    expr: &CompiledExpr,
    params: &[(&str, FastScalarExpr)],
    env: &Environment,
    captures: &CapturedEnv,
    depth: usize,
) -> Option<FastScalarExpr> {
    match expr {
        CompiledExpr::Const(Value::Num(n)) => Some(FastScalarExpr::Const(*n)),
        CompiledExpr::Const(Value::Bool(b)) => {
            Some(FastScalarExpr::Const(if *b { 1.0 } else { 0.0 }))
        },
        CompiledExpr::LoadEnv(name) => {
            for (p_name, p_expr) in params.iter().rev() {
                if *p_name == name {
                    return Some(p_expr.clone());
                }
            }
            match lookup_value_for_inline(name, env, captures)? {
                Value::Num(n) => Some(FastScalarExpr::Const(n)),
                Value::Bool(b) => Some(FastScalarExpr::Const(if b { 1.0 } else { 0.0 })),
                _ => None,
            }
        },
        CompiledExpr::Unary(op, inner) => {
            if matches!(op, UnaryOp::Ref) {
                return None;
            }
            let inner_fast = compile_scalar_inlined(inner, params, env, captures, depth)?;
            build_unary_expr(op, inner_fast)
        },
        CompiledExpr::Binary(l, op, r) => {
            let l = compile_scalar_inlined(l, params, env, captures, depth)?;
            let r = compile_scalar_inlined(r, params, env, captures, depth)?;
            Some(build_binary_expr(op, l, r, false))
        },
        CompiledExpr::Select(cond, then_e, else_e) => Some(FastScalarExpr::Select(
            Box::new(compile_scalar_inlined(cond, params, env, captures, depth)?),
            Box::new(compile_scalar_inlined(then_e, params, env, captures, depth)?),
            Box::new(compile_scalar_inlined(else_e, params, env, captures, depth)?),
        )),
        CompiledExpr::CallBuiltin(builtin, args) => {
            compile_builtin_call(builtin, args, &mut |arg| {
                compile_scalar_inlined(arg, params, env, captures, depth)
            })
        },
        CompiledExpr::CallNamed(name, call_args) if depth > 0 => {
            if call_args.iter().any(|(arg_label, _)| arg_label.is_some()) {
                return None;
            }
            let Value::Closure(c_params, c_body, c_captures) =
                lookup_value_for_inline(name, env, captures)?
            else {
                return None;
            };
            if c_params.len() != call_args.len()
                || !fast_scalar_intrinsics_are_standard(&c_body, env)
            {
                return None;
            }
            let mut bound: Vec<(&str, FastScalarExpr)> = Vec::with_capacity(c_params.len());
            for (p_name, (_, arg_expr)) in c_params.iter().zip(call_args.iter()) {
                let compiled_arg =
                    compile_scalar_inlined(arg_expr, params, env, captures, depth - 1)?;
                bound.push((p_name.as_str(), compiled_arg));
            }
            compile_scalar_inlined(&c_body, &bound, env, &c_captures, depth - 1)
        },
        _ => None,
    }
}
