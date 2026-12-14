//! Expression evaluation: the evaluation cache, expression hashing, and the
//! call/closure/method dispatch used by the IR VM.

mod construct;
use construct::eval_construct_direct;
mod registered;
use registered::resolve_registered_callback;

use crate::timeline::modifier_runtime::ir::GeometryLookup;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::ast::{Expr, MatchPattern};
use crate::timeline::env::checked_list_index;
use crate::timeline::env::{CapturedEnv, Environment, EvalError, Value};

use super::value::format_value;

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

/// Hash an expression tree for cache keying. Plan-bearing expressions are
/// intentionally uncached because evaluation captures a fresh plan value.
pub(crate) fn expr_hash(expr: &Expr) -> Option<u64> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hash_expr_recursive(expr, &mut hasher)?;
    Some(hasher.finish())
}

fn hash_match_pattern<V: Hasher>(pat: &MatchPattern, hasher: &mut V) {
    match pat {
        MatchPattern::Wildcard => 0u8.hash(hasher),
        MatchPattern::Num(n) => (1u8, n.to_bits()).hash(hasher),
        MatchPattern::Str(s) => (2u8, s).hash(hasher),
        MatchPattern::Bool(b) => (3u8, b).hash(hasher),
        MatchPattern::Range(lo, hi) => {
            4u8.hash(hasher);
            hash_match_pattern(lo, hasher);
            hash_match_pattern(hi, hasher);
        },
        MatchPattern::Or(pats) | MatchPattern::Tuple(pats) => {
            let tag: u8 = if matches!(pat, MatchPattern::Or(_)) {
                5
            } else {
                6
            };
            (tag, pats.len()).hash(hasher);
            for p in pats {
                hash_match_pattern(p, hasher);
            }
        },
    }
}

fn hash_expr_recursive<V: Hasher>(expr: &Expr, hasher: &mut V) -> Option<()> {
    match expr {
        Expr::Num(n) => (0u8, n.to_bits()).hash(hasher),
        Expr::Percent(n) => (1u8, n.to_bits()).hash(hasher),
        Expr::Str(s) => (2u8, s).hash(hasher),
        Expr::Bool(b) => (3u8, b).hash(hasher),
        Expr::Null => 4u8.hash(hasher),
        Expr::Ident(s) => (5u8, s).hash(hasher),
        Expr::Path(p) => (6u8, p).hash(hasher),
        Expr::Index(a, b) => {
            7u8.hash(hasher);
            hash_expr_recursive(a, hasher)?;
            hash_expr_recursive(b, hasher)?;
        },
        Expr::Tuple(xs) | Expr::List(xs) => {
            let tag: u8 = if matches!(expr, Expr::Tuple(_)) { 8 } else { 9 };
            (tag, xs.len()).hash(hasher);
            for e in xs {
                hash_expr_recursive(e, hasher)?;
            }
        },
        Expr::Binary(a, op, b) => {
            10u8.hash(hasher);
            hash_expr_recursive(a, hasher)?;
            op.hash(hasher);
            hash_expr_recursive(b, hasher)?;
        },
        Expr::Unary(op, e) => {
            11u8.hash(hasher);
            op.hash(hasher);
            hash_expr_recursive(e, hasher)?;
        },
        Expr::Call(callee, args) => {
            12u8.hash(hasher);
            hash_expr_recursive(callee, hasher)?;
            args.len().hash(hasher);
            for a in args {
                a.name.hash(hasher);
                hash_expr_recursive(&a.value, hasher)?;
            }
        },
        Expr::Field(r, name) => {
            13u8.hash(hasher);
            hash_expr_recursive(r, hasher)?;
            name.hash(hasher);
        },
        Expr::QualifiedPath(p) => (14u8, p).hash(hasher),
        Expr::Closure(p, b) => {
            15u8.hash(hasher);
            p.hash(hasher);
            hash_expr_recursive(b, hasher)?;
        },
        Expr::Timeline(_) | Expr::Sequence(_) | Expr::Stagger { .. } => return None,
        Expr::Duration(s) => (20u8, s.to_bits()).hash(hasher),
        Expr::Unit => 21u8.hash(hasher),
        Expr::Color(c) => (22u8, c).hash(hasher),
        Expr::LetChain(bs, t) => {
            (16u8, bs.len()).hash(hasher);
            for (n, v) in bs {
                n.hash(hasher);
                hash_expr_recursive(v, hasher)?;
            }
            hash_expr_recursive(t, hasher)?;
        },
        Expr::Conditional(c, t, e) => {
            17u8.hash(hasher);
            hash_expr_recursive(c, hasher)?;
            hash_expr_recursive(t, hasher)?;
            hash_expr_recursive(e, hasher)?;
        },
        Expr::Match(s, arms) => {
            18u8.hash(hasher);
            hash_expr_recursive(s, hasher)?;
            arms.len().hash(hasher);
            for (p, e) in arms {
                hash_match_pattern(p, hasher);
                hash_expr_recursive(e, hasher)?;
            }
        },
        Expr::Construct(name, props) => {
            (19u8, name, props.len()).hash(hasher);
            for prop in props {
                prop.name.hash(hasher);
                hash_expr_recursive(&prop.value, hasher)?;
            }
        },
    }
    Some(())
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

/// Invoke a named function with already-evaluated arguments.
///
/// Shared function invocation logic so that calls to `NativeFn`
/// values, user functions, and closures follow one unified semantic path.
pub(crate) fn evaluate_call_value(
    func: &str,
    arg_values: Vec<Value>,
    env: &Environment,
) -> Result<Value, EvalError> {
    evaluate_call_arguments(
        func,
        arg_values.into_iter().map(|value| (None, value)).collect(),
        env,
        None,
    )
}

fn reject_named_args(
    arguments: &[(Option<String>, Value)],
    msg: String,
) -> Result<Vec<Value>, EvalError> {
    if arguments.iter().any(|(name, _)| name.is_some()) {
        return Err(EvalError::TypeMismatch(msg));
    }
    Ok(arguments.iter().map(|(_, v)| v.clone()).collect())
}

fn timeline_builtin_plan(
    kind: animatix_core::builtins::callable::TimelineBuiltin,
    descriptor: &animatix_core::callable::CallableDescriptor,
    values: Vec<Value>,
    authored: &[bool],
) -> Value {
    let was_authored = |name: &str| {
        descriptor.params.iter().zip(authored).any(|(p, flag)| p.name == name && *flag)
    };
    let call = crate::timeline::plan_value::BoundBuiltinCall {
        name: kind.descriptor().name.clone(),
        args: descriptor.params.iter().zip(values).map(|(p, v)| (p.name.clone(), v)).collect(),
        duration_authored: was_authored("duration"),
        delay_authored: was_authored("delay"),
        byte_span: None,
    };
    Value::TimelinePlan(Arc::new(crate::timeline::plan_value::TimelinePlan::from_ops(vec![
        crate::timeline::plan_value::PlanOp::Builtin(call),
    ])))
}

fn ensure_build_phase_allowed(
    env: &Environment,
    descriptor: &animatix_core::callable::CallableDescriptor,
) -> Result<(), EvalError> {
    if env.is_frame_phase() && descriptor.phase == animatix_core::callable::CallablePhase::Build {
        return Err(EvalError::UnsupportedConstruct(format!(
            "'{}' is available only while building a timeline",
            descriptor.qualified_name()
        )));
    }
    Ok(())
}

/// Invoke a named callable with values that retain positional/named identity.
pub(crate) fn evaluate_call_arguments(
    func: &str,
    arg_values: Vec<(Option<String>, Value)>,
    env: &Environment,
    points: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    if let Some(result) = crate::resource_paths::evaluate(func, &arg_values) {
        return result;
    }
    let unqualified = func.strip_prefix("std::").unwrap_or(func);
    let function = if func.starts_with("std::") {
        env.get(func)
    } else {
        env.get(func).or_else(|| env.get(unqualified))
    };

    if let Some(
        function @ (Value::RegisteredFn { .. } | Value::Closure(..) | Value::UserFn { .. }),
    ) = function.as_ref()
    {
        return call_with_points(function.clone(), arg_values, func, env, points);
    }
    if let Some(value) = &function
        && !matches!(value, Value::NativeFn(_))
    {
        return Err(EvalError::NotCallable(format!("'{func}' resolves to {value:?}")));
    }

    let descriptor = env.callable_descriptor(func).or_else(|| env.callable_descriptor(unqualified));
    if let Some(descriptor) = descriptor {
        ensure_build_phase_allowed(env, descriptor)?;
        let (args, authored) = crate::timeline::callable::bind_descriptor_arguments_with_authored(
            unqualified,
            &descriptor.params,
            arg_values,
        )?;

        if let Some(kind) =
            animatix_core::builtins::callable::TimelineBuiltin::from_name(unqualified)
        {
            if env.is_frame_phase() {
                return Err(EvalError::UnsupportedConstruct(format!(
                    "timeline callable '{}' cannot run while sampling a frame",
                    descriptor.qualified_name()
                )));
            }
            return Ok(timeline_builtin_plan(kind, descriptor, args, &authored));
        }

        match (unqualified, args.as_slice()) {
            ("stretch", [Value::TimelinePlan(plan), Value::Num(factor)]) => {
                return plan
                    .stretched(*factor)
                    .map(Arc::new)
                    .map(Value::TimelinePlan)
                    .map_err(|error| EvalError::TypeMismatch(error.to_string()));
            },
            ("fit_duration", [Value::TimelinePlan(plan), Value::Duration(seconds)]) => {
                let duration = crate::timeline::plan_value::PlanDuration::from_seconds(*seconds)
                    .map_err(|error| EvalError::TypeMismatch(error.to_string()))?;
                let fitted = plan
                    .fit_duration(duration)
                    .map_err(|error| EvalError::TypeMismatch(error.to_string()))?;
                return Ok(Value::TimelinePlan(Arc::new(fitted)));
            },
            ("seconds", [Value::Num(seconds)]) => return Ok(Value::Duration(*seconds)),
            ("milliseconds", [Value::Num(ms)]) => return Ok(Value::Duration(ms / 1000.0)),
            ("as_seconds", [Value::Duration(seconds)]) => return Ok(Value::Num(*seconds)),
            ("format", [Value::Str(template), Value::List(items)]) => {
                let mut flat = Vec::with_capacity(items.len() + 1);
                flat.push(Value::Str(template.clone()));
                flat.extend(items.iter().cloned());
                let value = crate::timeline::eval_shared::eval_builtin_fn("format", &flat)?;
                crate::timeline::callable::validate_return_value(descriptor, &value)?;
                return Ok(value);
            },
            ("spring", [Value::Num(d), Value::Num(f)]) => {
                return Ok(Value::Easing(crate::easing::Easing::Spring {
                    damping: *d as f32,
                    frequency: *f as f32,
                }));
            },
            (
                "cubic_bezier",
                [
                    Value::Num(x1),
                    Value::Num(y1),
                    Value::Num(x2),
                    Value::Num(y2),
                ],
            ) => {
                return Ok(Value::Easing(crate::easing::Easing::CubicBezier([
                    *x1 as f32, *y1 as f32, *x2 as f32, *y2 as f32,
                ])));
            },
            _ => {},
        }

        let native = function.clone().or_else(|| env.get_path(unqualified));
        if let Some(Value::NativeFn(native)) = native {
            let value = native(&args, env)?;
            crate::timeline::callable::validate_return_value(descriptor, &value)?;
            return Ok(value);
        }

        if let Ok(value) = crate::timeline::eval_shared::eval_builtin_fn(unqualified, &args) {
            crate::timeline::callable::validate_return_value(descriptor, &value)?;
            return Ok(value);
        }
        return Err(EvalError::UndefinedVariable(func.to_string()));
    }

    let args = reject_named_args(
        &arg_values,
        format!(
            "named arguments cannot be bound for callable '{func}' because it has no descriptor"
        ),
    )?;
    if let Some(value) = function {
        return call_with_points(
            value,
            args.into_iter().map(|v| (None, v)).collect(),
            func,
            env,
            points,
        );
    }

    // The pure math VM remains the fallback for internal built-ins without a native env binding.
    crate::timeline::eval_shared::eval_builtin_fn(unqualified, &args)
}

/// Invoke a function value that is not addressed by a static source name.
pub(crate) fn evaluate_callable_value(
    function: Value,
    arguments: Vec<(Option<String>, Value)>,
    name: &str,
    env: &Environment,
) -> Result<Value, EvalError> {
    call_with_points(function, arguments, name, env, None)
}

pub(crate) fn call_with_points(
    function: Value,
    arguments: Vec<(Option<String>, Value)>,
    name: &str,
    env: &Environment,
    points: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    match function {
        Value::RegisteredFn {
            name,
            descriptor,
            native,
        } => {
            ensure_build_phase_allowed(env, &descriptor)?;
            if native.is_none()
                && let Some(kind) =
                    animatix_core::builtins::callable::TimelineBuiltin::from_name(&descriptor.name)
            {
                let (values, authored) =
                    crate::timeline::callable::bind_descriptor_arguments_with_authored(
                        &descriptor.qualified_name(),
                        &descriptor.params,
                        arguments,
                    )?;
                return Ok(timeline_builtin_plan(kind, &descriptor, values, &authored));
            }
            let native = match native {
                Some(native) => native,
                None => resolve_registered_callback(&name, &descriptor, env)?,
            };
            let values = crate::timeline::callable::bind_descriptor_arguments(
                &descriptor.qualified_name(),
                &descriptor.params,
                arguments,
            )?;
            let value = native(&values, env)?;
            crate::timeline::callable::validate_return_value(&descriptor, &value)?;
            Ok(value)
        },
        Value::NativeFn(native) => {
            let values = reject_named_args(
                &arguments,
                format!(
                    "named arguments to dynamic callable '{name}' need a registered descriptor"
                ),
            )?;
            native(&values, env)
        },
        Value::UserFn {
            name: fn_name,
            params,
            return_type,
            body,
            function_context,
            definition_path,
            component_scope,
        } => crate::timeline::fn_eval::evaluate_user_fn_named(
            &fn_name,
            &params,
            return_type.as_ref(),
            &body,
            arguments,
            env,
            function_context.as_ref(),
            definition_path.as_deref(),
            component_scope.as_ref(),
            points,
        ),
        Value::Closure(params, body, captures) => {
            let values = reject_named_args(
                &arguments,
                format!("named arguments to closure '{name}' are not supported"),
            )?;
            invoke_closure_value(&params, &body, &captures, values, name, env, points)
        },
        _ => Err(EvalError::NotCallable(name.to_string())),
    }
}

/// Invoke a member call whose receiver was evaluated from a non-static value.
pub(crate) fn evaluate_method_arguments(
    receiver: Value,
    name: &str,
    arguments: Vec<(Option<String>, Value)>,
    env: &Environment,
) -> Result<Value, EvalError> {
    // Primitive helpers such as Graph.map are installed under the concrete
    // actor's member key. Resolve that callable after evaluating its receiver,
    // so aliases and component-qualified actor references use the same helper.
    if let Value::ActorRef(actor) = &receiver
        && let Some(callable) =
            env.get_path(&crate::timeline::env_keys::native_fn(actor.label(), name))
    {
        return evaluate_callable_value(callable, arguments, name, env);
    }
    if let Value::NativeFn(native) = receiver {
        let values = reject_named_args(
            &arguments,
            format!("named arguments to method '{name}' need a registered descriptor"),
        )?;
        return native(&values, env);
    }
    let values = reject_named_args(
        &arguments,
        format!("named arguments to dynamic method '{name}' are not supported"),
    )?;
    eval_method_dispatch(receiver, name, &values, env)
}

/// Invoke a closure value with already-evaluated arguments.
///
/// Closures evaluate against the captured (lexical) environment, then bind
/// parameters on top. Free variables resolve to their values at creation
/// time, not call time. Shared by `evaluate_call_value` and by builtins
/// that take a closure argument (e.g. `sum_range`).
pub(crate) fn invoke_closure_value(
    params: &[String],
    body: &crate::timeline::modifier_runtime::ir::CompiledExpr,
    captures: &CapturedEnv,
    arg_values: Vec<Value>,
    func_name: &str,
    env: &Environment,
    points: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    if arg_values.len() != params.len() {
        return Err(EvalError::TypeMismatch(format!(
            "Closure '{}' expects {} arguments, got {}",
            func_name,
            params.len(),
            arg_values.len()
        )));
    }

    let mut child_env = closure_environment(env, captures);
    // Propagate plot-sampling bindings (`x`) skipped by `CapturedEnv`; explicit params win.
    for (dst, src) in child_env.bindings.iter_mut().zip(env.bindings.iter()) {
        if let Some((name, _)) = src
            && params.contains(name)
        {
            continue;
        }
        *dst = src.clone();
    }
    for (param, val) in params.iter().zip(arg_values) {
        child_env.set(param, val);
    }

    crate::timeline::modifier_runtime::ir::evaluate_with_geometry(body, &child_env, points)
}

/// Create the lexical environment shared by invocation and dependency analysis.
pub(crate) fn closure_environment(env: &Environment, captures: &CapturedEnv) -> Environment {
    let mut child = env
        .base
        .as_ref()
        .map_or_else(Environment::new, |b| Environment::with_base(Arc::clone(b)));
    child.inherit_callables_from(env);
    captures.merge_into(&mut child);
    child
}

fn expect_arity(args: &[Value], expected: usize, sig: &str) -> Result<(), EvalError> {
    if args.len() == expected {
        return Ok(());
    }
    let suffix = match expected {
        0 => "takes no arguments",
        1 => "takes exactly 1 argument",
        _ => "takes the exact argument count",
    };
    Err(EvalError::TypeMismatch(format!("{sig} {suffix}")))
}

pub(crate) fn eval_method_dispatch(
    receiver: Value,
    name: &str,
    args: &[Value],
    _env: &Environment,
) -> Result<Value, EvalError> {
    if let Value::NativeFn(f) = &receiver {
        return f(args, _env);
    }
    match (receiver, name) {
        (Value::Str(s), "split") => {
            expect_arity(args, 1, "String.split(delim)")?;
            let delim = args[0].as_str();
            Ok(Value::List(
                s.split(&delim).map(|p| Value::Str(p.to_string())).collect::<Vec<_>>().into(),
            ))
        },
        (Value::Str(s), "contains" | "starts_with" | "ends_with") => {
            expect_arity(args, 1, &format!("String.{name}(needle)"))?;
            let needle = args[0].as_str();
            Ok(Value::Bool(match name {
                "contains" => s.contains(&needle),
                "starts_with" => s.starts_with(&needle),
                _ => s.ends_with(&needle),
            }))
        },
        (Value::Str(s), "trim") => {
            expect_arity(args, 0, "String.trim()")?;
            Ok(Value::Str(s.trim().to_string()))
        },
        (Value::List(items), "get") => {
            expect_arity(args, 1, "List.get(index)")?;
            let Value::Num(idx) = &args[0] else {
                return Err(EvalError::TypeMismatch(format!(
                    "index must be Num, got {:?}",
                    args[0]
                )));
            };
            Ok(items[checked_list_index(*idx, items.len())?].clone())
        },
        (Value::List(items), "contains") => {
            expect_arity(args, 1, "List.contains(item)")?;
            Ok(Value::Bool(items.contains(&args[0])))
        },
        (Value::Num(n), "abs" | "floor" | "ceil" | "round") => {
            expect_arity(args, 0, &format!("Num.{name}()"))?;
            Ok(Value::Num(match name {
                "abs" => n.abs(),
                "floor" => n.floor(),
                "ceil" => n.ceil(),
                _ => n.round(),
            }))
        },
        (receiver, name) if receiver.read_field(name).is_some() => Err(EvalError::TypeMismatch(
            format!("'{name}' is a property; read it without parentheses"),
        )),
        (receiver, name) => {
            Err(EvalError::UnsupportedMethod(format!("{}.{}()", format_value(&receiver), name)))
        },
    }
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
}
