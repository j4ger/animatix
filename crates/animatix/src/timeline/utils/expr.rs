//! Expression evaluation: the evaluation cache, expression hashing, and the
//! call/closure/method dispatch used by the IR VM.

mod call;
mod construct;
mod hash;
mod registered;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use crate::ast::Expr;
use crate::timeline::env::{Environment, EvalError, Value};
use crate::timeline::modifier_runtime::ir::GeometryLookup;

use construct::eval_construct_direct;

pub(crate) use call::{
    call_with_points, closure_environment, evaluate_call_arguments, evaluate_call_value,
    evaluate_callable_value, evaluate_method_arguments, invoke_closure_value,
};
pub(crate) use hash::expr_hash;

// Thread-local expression evaluation cache.
//
// Caches `(expr_hash, env_stamp) → Value` to avoid re-evaluating the same
// expression in the same environment during build. The stamp is O(1)
// (instance id + mutation counter, see `EnvStamp`), so cache lookups no
// longer hash the whole environment. The cache is cleared between builds via
// [`clear_eval_cache`] and capped so long-running GUI sessions cannot grow
// without bound.
thread_local! {
    static EVAL_CACHE: RefCell<HashMap<(u64, crate::timeline::env::EnvStamp, u64), Value>> =
        RefCell::new(HashMap::new());
    static COMPILED_EXPR_CACHE: RefCell<
        HashMap<(u64, usize), Arc<crate::timeline::modifier_runtime::ir::CompiledExpr>>,
    > = RefCell::new(HashMap::new());
    /// Reuse dotted/qualified lookup keys in direct evaluation without allocating.
    static DIRECT_PATH_KEY: RefCell<String> = RefCell::new(String::with_capacity(64));
    /// Flag to disable the eval cache for tight sampling loops.
    /// When false, evaluate_expr skips hashing and the cache entirely.
    static EVAL_CACHE_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

const EVAL_CACHE_LIMIT: usize = 4096;

/// Clear the thread-local expression evaluation cache.
/// Call this at the start of each build to avoid stale results.
pub fn clear_eval_cache() {
    EVAL_CACHE.with(|cache| cache.borrow_mut().clear());
    COMPILED_EXPR_CACHE.with(|cache| cache.borrow_mut().clear());
}

#[cfg(test)]
pub(crate) fn compiled_expr_cache_len() -> usize {
    COMPILED_EXPR_CACHE.with(|cache| cache.borrow().len())
}

#[cfg(test)]
pub(crate) fn eval_cache_len() -> usize {
    EVAL_CACHE.with(|cache| cache.borrow().len())
}

/// Disable the expression evaluation cache for the current thread.
/// Call before entering a tight sampling loop where x/y change every call
/// and the cache will never hit.
pub fn disable_eval_cache() {
    EVAL_CACHE_ENABLED.set(false);
}

/// Re-enable the expression evaluation cache after a sampling loop.
pub fn enable_eval_cache() {
    EVAL_CACHE_ENABLED.set(true);
}

/// Safe scalar division: returns 0.0 when divisor is zero.
#[inline]
pub fn safe_div(l: f64, r: f64) -> f64 {
    if r != 0.0 { l / r } else { 0.0 }
}

/// Safe scalar remainder: returns 0.0 when divisor is zero.
#[inline]
pub fn safe_rem(l: f64, r: f64) -> f64 {
    if r != 0.0 { l % r } else { 0.0 }
}

fn load_env_direct(name: &str, env: &Environment) -> Result<Option<Value>, EvalError> {
    let reg = |d: &animatix_core::callable::CallableDescriptor, native| Value::RegisteredFn {
        name: d.qualified_name(),
        descriptor: Arc::new(d.clone()),
        native,
    };
    if name == crate::timeline::env::FRAME_TIME_IDENT {
        return env
            .frame_time_seconds
            .map(|t| Some(Value::Num(t)))
            .ok_or_else(|| EvalError::UndefinedVariable(name.to_owned()));
    }
    if let Some(value) = env.get_path(name) {
        return Ok(Some(match value {
            Value::NativeFn(n) => match env.callable_descriptor(name) {
                Some(d) => reg(d, Some(n)),
                None => Value::NativeFn(n),
            },
            other => other,
        }));
    }
    if name.contains('.') {
        return Ok(None); // Dotted actor/Fluent lookups defer to `ir::eval::load_env`.
    }
    if !env.is_frame_phase() && env.has_component_methods(name) {
        return Ok(Some(Value::ActorRef(crate::timeline::plan_value::ActorRef::caller(name))));
    }
    if let Some(d) = env.callable_descriptor(name) {
        return Ok(Some(reg(d, None)));
    }
    if let Some(easing) = crate::easing::parse_easing_name(name) {
        return Ok(Some(Value::Easing(easing)));
    }
    Err(EvalError::UndefinedVariable(name.to_owned()))
}

fn eval_static_path_direct(expr: &Expr, env: &Environment) -> Result<Option<Value>, EvalError> {
    let mut parts = smallvec::SmallVec::<[&str; 4]>::new();
    let mut cur = expr;
    while let Expr::Field(base, field) = cur {
        parts.push(field);
        cur = base;
    }
    parts.reverse();
    let mut prefix = smallvec::SmallVec::<[&str; 4]>::new();
    match cur {
        Expr::Ident(n) => prefix.push(n),
        Expr::Path(ps) => prefix.extend(ps.iter().map(String::as_str)),
        _ => return Ok(None),
    }
    prefix.extend(parts);
    let is_pt = |s: &[&str]| {
        s.len() >= 2
            && s[0] != "scene"
            && crate::timeline::ActorPoint::named(s[s.len() - 1]).is_some()
    };
    if is_pt(&prefix)
        || (prefix.len() >= 3
            && matches!(prefix[prefix.len() - 1], "x" | "y")
            && is_pt(&prefix[..prefix.len() - 1]))
    {
        return Ok(None);
    }
    DIRECT_PATH_KEY.with_borrow_mut(|key| {
        key.clear();
        for (i, p) in prefix.iter().enumerate() {
            if i > 0 {
                key.push('.');
            }
            key.push_str(p);
        }
        load_env_direct(key, env)
    })
}

fn eval_direct(expr: &Expr, env: &Environment) -> Result<Option<Value>, EvalError> {
    use crate::ast::UnaryOp;

    match expr {
        Expr::Num(n) => Ok(Some(Value::Num(*n))),
        Expr::Percent(n) => Ok(Some(Value::Num(*n / 100.0))),
        Expr::Str(s) => Ok(Some(Value::Str(s.clone()))),
        Expr::Color(rgba) => Ok(Some(Value::Color(rgba.map(|c| f64::from(c) / 255.0)))),
        Expr::Bool(b) => Ok(Some(Value::Bool(*b))),
        Expr::Null => Ok(Some(Value::Null)),
        Expr::Duration(s) => Ok(Some(Value::Duration(*s))),
        Expr::Unit => Ok(Some(Value::Unit)),
        Expr::Ident(name) => load_env_direct(name, env),
        Expr::QualifiedPath(parts) if !parts.is_empty() => DIRECT_PATH_KEY.with_borrow_mut(|key| {
            key.clear();
            for (i, part) in parts.iter().enumerate() {
                if i > 0 {
                    key.push_str("::");
                }
                key.push_str(part);
            }
            load_env_direct(key, env)
        }),
        Expr::Path(_) | Expr::Field(..) => eval_static_path_direct(expr, env),
        Expr::Tuple(items) | Expr::List(items) => {
            let mut vals = smallvec::SmallVec::<[Value; 4]>::with_capacity(items.len());
            for item in items {
                let Some(v) = eval_direct(item, env)? else {
                    return Ok(None);
                };
                vals.push(v);
            }
            if matches!(expr, Expr::List(_)) {
                return Ok(Some(Value::List(vals.into_vec().into())));
            }
            Ok(Some(match vals.as_slice() {
                [Value::Num(a), Value::Num(b)] => Value::Vec2([*a, *b]),
                [Value::Num(a), Value::Num(b), Value::Num(c)] => Value::Vec3([*a, *b, *c]),
                [Value::Num(a), Value::Num(b), Value::Num(c), Value::Num(d)] => {
                    Value::Vec4([*a, *b, *c, *d])
                },
                _ => Value::List(vals.into_vec().into()),
            }))
        },
        Expr::Unary(UnaryOp::Ref, _) => Ok(None),
        Expr::Unary(op, inner) => {
            let Some(v) = eval_direct(inner, env)? else {
                return Ok(None);
            };
            match (op, v) {
                (UnaryOp::Neg, Value::Num(n)) => Ok(Some(Value::Num(-n))),
                (UnaryOp::Neg, Value::Duration(s)) => Ok(Some(Value::Duration(-s))),
                (UnaryOp::Neg, Value::Vec2([x, y])) => Ok(Some(Value::Vec2([-x, -y]))),
                (UnaryOp::Neg, Value::Vec3([x, y, z])) => Ok(Some(Value::Vec3([-x, -y, -z]))),
                (UnaryOp::Not, v) => Ok(Some(Value::Bool(!v.is_truthy()))),
                (UnaryOp::Neg, v) => Err(EvalError::TypeMismatch(format!(
                    "unary '-' expects Num, Duration, Vec2, or Vec3, got {v:?}"
                ))),
                (UnaryOp::Ref, _) => unreachable!(),
            }
        },
        _ => Ok(None),
    }
}

fn is_pure_const_expr(expr: &Expr, env: &Environment) -> bool {
    match expr {
        Expr::Num(_) | Expr::Percent(_) | Expr::Bool(_) | Expr::Str(_) | Expr::Unit => true,
        Expr::Ident(name) => match name.as_str() {
            "pi" => matches!(
                env.get("pi"),
                Some(Value::Num(v)) if v.to_bits() == std::f64::consts::PI.to_bits()
            ),
            "tau" => matches!(
                env.get("tau"),
                Some(Value::Num(v)) if v.to_bits() == std::f64::consts::TAU.to_bits()
            ),
            "e" => matches!(
                env.get("e"),
                Some(Value::Num(v)) if v.to_bits() == std::f64::consts::E.to_bits()
            ),
            _ => false,
        },
        Expr::Unary(op, inner) => {
            !matches!(op, crate::ast::UnaryOp::Ref) && is_pure_const_expr(inner, env)
        },
        Expr::Binary(lhs, _, rhs) => is_pure_const_expr(lhs, env) && is_pure_const_expr(rhs, env),
        Expr::Tuple(items) => {
            (items.is_empty() || matches!(items.len(), 2..=4))
                && items.iter().all(|item| is_pure_const_expr(item, env))
        },
        Expr::List(items) => items.iter().all(|item| is_pure_const_expr(item, env)),
        Expr::Conditional(cond, yes, no) => {
            is_pure_const_expr(cond, env)
                && is_pure_const_expr(yes, env)
                && is_pure_const_expr(no, env)
        },
        Expr::Field(base, _) => is_pure_const_expr(base, env),
        Expr::Index(base, idx) => is_pure_const_expr(base, env) && is_pure_const_expr(idx, env),
        Expr::Call(callee, args) => {
            let Expr::Ident(name) = callee.as_ref() else {
                return false;
            };
            let is_pure_math_builtin = matches!(
                name.as_str(),
                "sin"
                    | "cos"
                    | "tan"
                    | "asin"
                    | "acos"
                    | "atan"
                    | "sinh"
                    | "cosh"
                    | "tanh"
                    | "sqrt"
                    | "cbrt"
                    | "exp"
                    | "ln"
                    | "log"
                    | "log2"
                    | "log10"
                    | "abs"
                    | "floor"
                    | "ceil"
                    | "round"
                    | "signum"
                    | "sign"
                    | "fract"
                    | "deg"
                    | "rad"
                    | "min"
                    | "max"
                    | "pow"
                    | "hypot"
                    | "step"
                    | "atan2"
                    | "clamp"
                    | "lerp"
                    | "mix"
                    | "smoothstep"
                    | "length"
                    | "normalize"
                    | "dot"
                    | "cross"
                    | "distance"
            );
            if !is_pure_math_builtin {
                return false;
            }
            if env.get(name).is_some()
                && !crate::timeline::builtins::is_standard_callable(name, env)
            {
                return false;
            }
            args.iter().all(|arg| !arg.is_named() && is_pure_const_expr(&arg.value, env))
        },
        _ => false,
    }
}

fn hir_const_to_value(c: crate::timeline::compiler::HirConst) -> Option<Value> {
    use crate::timeline::compiler::{HirConst, TypedList};

    match c {
        HirConst::Unit => Some(Value::Unit),
        HirConst::Scalar(n) => Some(Value::Num(n)),
        HirConst::Bool(b) => Some(Value::Bool(b)),
        HirConst::Vec2(v) => Some(Value::Vec2(v)),
        HirConst::Vec3(v) => Some(Value::Vec3(v)),
        HirConst::Vec4(v) => Some(Value::Vec4(v)),
        HirConst::Str(s) => Some(Value::Str(s.to_string())),
        HirConst::List(list) => match list {
            TypedList::Scalar(v) => Some(Value::List(v.iter().map(|&n| Value::Num(n)).collect())),
            TypedList::Vec2(v) => Some(Value::List(v.iter().map(|&a| Value::Vec2(a)).collect())),
            TypedList::Vec3(v) => Some(Value::List(v.iter().map(|&a| Value::Vec3(a)).collect())),
            TypedList::Vec4(v) => Some(Value::List(v.iter().map(|&a| Value::Vec4(a)).collect())),
            TypedList::Str(v) => {
                Some(Value::List(v.iter().map(|s| Value::Str(s.to_string())).collect()))
            },
            TypedList::Handle(_) => None,
        },
        HirConst::Handle(_) => None,
    }
}

/// Represents a runtime value produced by evaluating an expression.
///
/// Uses a thread-local cache keyed on `(expr_content_hash, env.stamp())` to
/// avoid re-evaluating the same expression in the same environment during
/// build. The environment stamp is O(1) — instance id plus a mutation counter
/// (see `EnvStamp`) — so equal stamps guarantee equal contents without hashing
/// every override entry.
pub fn evaluate_expr(expr: &Expr, env: &Environment) -> Result<Value, EvalError> {
    evaluate_expr_with_points(expr, env, None)
}

pub(crate) fn evaluate_expr_with_points(
    expr: &Expr,
    env: &Environment,
    points: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    // Constant-like constructed values (`Colorscheme { ... }`, `Point { ... }`)
    // are cheap to build field by field. Skip hashing and the IR cache/VM when
    // every field is a literal, identifier, or nested construct.
    if points.is_none()
        && let Some(result) = eval_construct_direct(expr, env)
    {
        return result;
    }
    // Trivial expressions (literals, identifiers, static paths) evaluate
    // directly — a cache round-trip would cost more than the evaluation itself.
    if let Some(result) = eval_direct(expr, env).transpose() {
        return result;
    }
    // Pure constant build-time expressions (arithmetic, trig, vector literals
    // without env dependencies) fold directly via the strict compiler,
    // bypassing both `EVAL_CACHE` and `COMPILED_EXPR_CACHE`.
    if is_pure_const_expr(expr, env)
        && let Some(folded) = crate::timeline::compiler::eval_const_if_pure(
            expr,
            &crate::timeline::compiler::CompileContext::default(),
        )
        && let Some(value) = hir_const_to_value(folded)
    {
        return Ok(value);
    }

    // Fast path: disabled cache (e.g., tight plot sampling loops) or point lookups
    // skip `EVAL_CACHE` and go straight to the compiled IR VM.
    if points.is_some() || !EVAL_CACHE_ENABLED.get() {
        return evaluate_expr_inner(expr, env, points);
    }

    // The let-scope epoch is part of the identity: the same env instance can
    // produce different values for the same expression under different
    // active LetChain scopes.
    let Some(hash) = expr_hash(expr) else {
        return evaluate_expr_uncached(expr, env, points);
    };
    let cache_key = (hash, env.stamp(), env.let_epoch());

    // Check cache
    {
        let hit = EVAL_CACHE.with(|cache| cache.borrow().get(&cache_key).cloned());
        if let Some(value) = hit {
            return Ok(value);
        }
    }

    // Evaluate and cache
    let result = evaluate_expr_with_hash(expr, env, hash, points)?;
    EVAL_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= EVAL_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(cache_key, result.clone());
    });
    Ok(result)
}

/// Inner evaluation function delegating to compiled IR VM.
fn evaluate_expr_inner(
    expr: &Expr,
    env: &Environment,
    points: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let Some(hash) = expr_hash(expr) else {
        return evaluate_expr_uncached(expr, env, points);
    };
    evaluate_expr_with_hash(expr, env, hash, points)
}

fn evaluate_expr_with_hash(
    expr: &Expr,
    env: &Environment,
    hash: u64,
    points: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let key = (hash, expr as *const Expr as usize);
    let hit = COMPILED_EXPR_CACHE.with(|cache| cache.borrow().get(&key).cloned());
    let compiled = match hit {
        Some(compiled) => compiled,
        None => {
            let compiled = Arc::new(crate::timeline::modifier_runtime::ir::compile_expr(expr)?);
            COMPILED_EXPR_CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                if cache.len() >= EVAL_CACHE_LIMIT {
                    cache.clear();
                }
                cache.insert(key, Arc::clone(&compiled));
            });
            compiled
        },
    };
    crate::timeline::modifier_runtime::ir::evaluate_with_geometry(&compiled, env, points)
}

fn evaluate_expr_uncached(
    expr: &Expr,
    env: &Environment,
    points: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let compiled = crate::timeline::modifier_runtime::ir::compile_expr(expr)?;
    crate::timeline::modifier_runtime::ir::evaluate_with_geometry(&compiled, env, points)
}

#[cfg(all(test, feature = "serde"))]
mod registered_callable_serde_tests {
    use super::*;
    use animatix_core::callable::{CallableDescriptor, CallableParam, CallablePhase, CallableType};

    #[test]
    fn serialized_standard_callable_alias_relinks_and_keeps_named_parameters() {
        let mut env = crate::timeline::builtins::standard_environment();
        let descriptor = animatix_core::builtins::callable::callable("std::sin")
            .expect("standard sin descriptor")
            .clone();
        let Value::NativeFn(native) = env.get("std::sin").expect("qualified standard callback")
        else {
            panic!("expected a native standard callback");
        };
        let alias = Value::RegisteredFn {
            name: descriptor.qualified_name(),
            descriptor: Arc::new(descriptor),
            native: Some(native),
        };
        let json = serde_json::to_string(&alias).expect("serialize callable alias");
        let restored: Value = serde_json::from_str(&json).expect("deserialize callable alias");
        env.set("sine_alias", restored.clone());

        let result = evaluate_callable_value(
            restored,
            vec![(Some("value".to_string()), Value::Num(0.0))],
            "sine_alias",
            &env,
        )
        .expect("relinked alias should accept named arguments");
        assert_eq!(result, Value::Num(0.0));
    }

    #[test]
    fn serialized_callable_without_its_plugin_fails_loudly() {
        let descriptor = CallableDescriptor {
            name: "twice".into(),
            namespace: "missing_plugin".into(),
            params: vec![CallableParam::required("value", CallableType::Num)],
            return_type: CallableType::Num,
            phase: CallablePhase::BuildAndFrame,
            help: String::new(),
            category: String::new(),
        };
        let value = Value::RegisteredFn {
            name: descriptor.qualified_name(),
            descriptor: Arc::new(descriptor),
            native: None,
        };
        let json = serde_json::to_string(&value).expect("serialize plugin callable identity");
        let restored: Value = serde_json::from_str(&json).expect("deserialize callable identity");
        let env = crate::timeline::builtins::standard_environment();

        let error =
            evaluate_callable_value(restored, vec![(None, Value::Num(2.0))], "twice_alias", &env)
                .expect_err("missing plugin callback must not be silently discarded");
        assert!(error.to_string().contains("missing_plugin::twice"));
    }
}

#[cfg(test)]
mod direct_cache_tests {
    use super::*;

    #[test]
    fn direct_eval_bypasses_eval_and_compiled_caches() {
        clear_eval_cache();
        let mut env = Environment::new();
        env.set("x", Value::Num(5.0));
        let e = Expr::Tuple(vec![Expr::Ident("x".into()), Expr::Percent(50.0)]);
        assert_eq!(evaluate_expr(&e, &env).unwrap(), Value::Vec2([5.0, 0.5]));
        assert_eq!((eval_cache_len(), compiled_expr_cache_len()), (0, 0));
    }

    #[test]
    fn pure_const_fast_path_folds_and_bypasses_caches() {
        use crate::ast::BinaryOp;

        clear_eval_cache();
        let env = crate::timeline::builtins::standard_environment();
        let expr = Expr::Tuple(vec![
            Expr::Binary(
                Box::new(Expr::call("pow", vec![Expr::Num(3.0), Expr::Num(2.0)])),
                BinaryOp::Add,
                Box::new(Expr::call("sqrt", vec![Expr::Num(16.0)])),
            ),
            Expr::call(
                "sin",
                vec![Expr::Binary(
                    Box::new(Expr::Ident("pi".into())),
                    BinaryOp::Div,
                    Box::new(Expr::Num(2.0)),
                )],
            ),
        ]);
        let val = evaluate_expr(&expr, &env).expect("pure const expression");
        assert_eq!(val, Value::Vec2([13.0, 1.0]));
        assert_eq!((eval_cache_len(), compiled_expr_cache_len()), (0, 0));
    }

    #[test]
    fn pure_const_fast_path_respects_shadowed_constants_and_durations() {
        use crate::ast::BinaryOp;

        clear_eval_cache();
        let mut env = crate::timeline::builtins::standard_environment();
        env.set("pi", Value::Num(10.0));
        let shadowed = Expr::Binary(
            Box::new(Expr::Ident("pi".into())),
            BinaryOp::Add,
            Box::new(Expr::Num(1.0)),
        );
        assert_eq!(evaluate_expr(&shadowed, &env).unwrap(), Value::Num(11.0));

        let dur = Expr::Binary(
            Box::new(Expr::Duration(1.5)),
            BinaryOp::Add,
            Box::new(Expr::Duration(2.5)),
        );
        assert_eq!(evaluate_expr(&dur, &env).unwrap(), Value::Duration(4.0));
    }
}
