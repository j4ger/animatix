use super::super::types::CompiledExpr;
use super::FastScalarExpr;
use super::compile::{
    boolean_result, build_binary_expr, build_unary_expr, compile_builtin_call,
    fast_scalar_intrinsics_are_standard,
};
use super::plan::{MAX_INLINE_DEPTH, extract_straight_line_user_fn_body};
use crate::ast::{TypeAnnotation, UnaryOp};
use crate::timeline::env::CapturedEnv;
use crate::timeline::{Environment, Value};

/// Compile a 1-argument Vec3 closure body directly into three constant-folded
/// `FastScalarExpr` trees against the current immutable frame `env` and
/// `captures`, inlining pure numeric helper closures and straight-line `UserFn`s
/// up to `max_depth` levels (capped at [`MAX_INLINE_DEPTH`]).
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
    let depth = max_depth.min(MAX_INLINE_DEPTH);
    let params = [(arg_name.to_string(), FastScalarExpr::Arg)];
    compile_vec3_inlined_inner(expr, &params, env, captures, depth)
}

fn compile_vec3_inlined_inner(
    expr: &CompiledExpr,
    params: &[(String, FastScalarExpr)],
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
        CompiledExpr::LetChain(bindings, tail) => {
            let mut extended = params.to_vec();
            for (name, rhs) in bindings {
                let val = compile_scalar_inlined(rhs, &extended, env, captures, depth)?;
                extended.push((name.clone(), val));
            }
            compile_vec3_inlined_inner(tail, &extended, env, captures, depth)
        },
        CompiledExpr::CallNamed(name, call_args) if depth > 0 => {
            if call_args.iter().any(|(arg_label, _)| arg_label.is_some()) {
                return None;
            }
            let (c_params, c_body, c_captures) =
                resolve_inline_target(name, call_args.len(), env, captures)?;
            let mut bound: Vec<(String, FastScalarExpr)> = Vec::with_capacity(c_params.len());
            for (p_name, (_, arg_expr)) in c_params.into_iter().zip(call_args.iter()) {
                let compiled_arg =
                    compile_scalar_inlined(arg_expr, params, env, captures, depth - 1)?;
                bound.push((p_name, compiled_arg));
            }
            let next_caps = c_captures.unwrap_or_else(|| CapturedEnv(Default::default()));
            compile_vec3_inlined_inner(&c_body, &bound, env, &next_caps, depth - 1)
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

fn resolve_inline_target(
    name: &str,
    arity: usize,
    env: &Environment,
    captures: &CapturedEnv,
) -> Option<(Vec<String>, CompiledExpr, Option<CapturedEnv>)> {
    match lookup_value_for_inline(name, env, captures)? {
        Value::Closure(c_params, c_body, c_captures) if c_params.len() == arity => {
            Some((c_params.to_vec(), (*c_body).clone(), Some(c_captures)))
        },
        Value::UserFn {
            params,
            return_type,
            body,
            component_scope: None,
            ..
        } if params.len() == arity
            && params.iter().all(|p| {
                matches!(p.param_type, None | Some(TypeAnnotation::Num | TypeAnnotation::Any))
            })
            && matches!(
                return_type,
                None | Some(TypeAnnotation::Num | TypeAnnotation::Vec3 | TypeAnnotation::Any)
            ) =>
        {
            let lowered = extract_straight_line_user_fn_body(&body)?;
            let names = params.iter().map(|p| p.name.clone()).collect();
            Some((names, lowered, None))
        },
        _ => None,
    }
}

fn compile_scalar_inlined(
    expr: &CompiledExpr,
    params: &[(String, FastScalarExpr)],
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
                if p_name == name {
                    return Some(p_expr.clone());
                }
            }
            match lookup_value_for_inline(name, env, captures)? {
                Value::Num(n) => Some(FastScalarExpr::Const(n)),
                Value::Bool(b) => Some(FastScalarExpr::Const(if b { 1.0 } else { 0.0 })),
                _ => None,
            }
        },
        CompiledExpr::LetChain(bindings, tail) => {
            let mut extended = params.to_vec();
            for (name, rhs) in bindings {
                let val = compile_scalar_inlined(rhs, &extended, env, captures, depth)?;
                extended.push((name.clone(), val));
            }
            compile_scalar_inlined(tail, &extended, env, captures, depth)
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
            let (c_params, c_body, c_captures) =
                resolve_inline_target(name, call_args.len(), env, captures)?;
            if !fast_scalar_intrinsics_are_standard(&c_body, env) {
                return None;
            }
            let mut bound: Vec<(String, FastScalarExpr)> = Vec::with_capacity(c_params.len());
            for (p_name, (_, arg_expr)) in c_params.into_iter().zip(call_args.iter()) {
                let compiled_arg =
                    compile_scalar_inlined(arg_expr, params, env, captures, depth - 1)?;
                bound.push((p_name, compiled_arg));
            }
            let next_caps = c_captures.unwrap_or_else(|| CapturedEnv(Default::default()));
            compile_scalar_inlined(&c_body, &bound, env, &next_caps, depth - 1)
        },
        _ => None,
    }
}
