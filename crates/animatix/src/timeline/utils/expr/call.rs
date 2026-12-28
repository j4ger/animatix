//! Call, closure, and method dispatch used by the expression IR VM.

use std::sync::Arc;

use crate::timeline::env::{CapturedEnv, Environment, EvalError, Value, checked_list_index};
use crate::timeline::modifiers::GeometryLookup;
use crate::timeline::utils::value::format_value;

use super::registered::resolve_registered_callback;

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
    if let Some(state) = env.baked_signal(func) {
        return evaluate_baked_signal_call(func, state, arg_values);
    }
    if unqualified == "audio_band" {
        let args = reject_named_args(
            &arg_values,
            "audio_band expects positional arguments (audio_target, band)".to_string(),
        )?;
        if args.len() != 2 {
            return Err(EvalError::TypeMismatch(
                "audio_band(audio_target, band) expects exactly 2 arguments".to_string(),
            ));
        }
        let target = match &args[0] {
            Value::Str(s) => s.as_str(),
            Value::ActorRef(name) => name.label(),
            other => {
                return Err(EvalError::TypeMismatch(format!(
                    "audio_band target must be an Audio actor ref or string, got {other:?}"
                )));
            },
        };
        let band =
            crate::timeline::audio_analysis::parse_band_index(&args[1]).ok_or_else(|| {
                EvalError::TypeMismatch(format!(
                    "audio_band band must be 'bass'/'mid'/'high' or 0/1/2, got {:?}",
                    args[1]
                ))
            })?;
        return Ok(Value::Num(env.sample_audio_band(target, band)));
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
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PureClosureKey {
    body_ptr: usize,
    captures_ptr: usize,
    arg_count: u8,
    arg0_bits: u64,
    arg1_bits: u64,
}

type ClosureMemoEntry =
    (Arc<std::collections::HashMap<String, Value>>, Option<Arc<[Value]>>, Value);

struct FrameClosureMemo {
    frame_time_bits: u64,
    env_base_ptr: usize,
    host_globals_ptr: usize,
    retained_env_base: Option<Arc<dyn std::any::Any>>,
    retained_host_globals: Option<Arc<dyn std::any::Any>>,
    canvas_size: Option<(u32, u32)>,
    spatial_domain: animatix_core::spatial::Domain,
    purity: std::collections::HashMap<(usize, usize), bool>,
    has_lambda: std::collections::HashMap<usize, bool>,
    retained_bodies: Vec<Arc<crate::ast::Expr>>,
    retained_captures: Vec<Arc<std::collections::HashMap<String, Value>>>,
    // Retain `Arc`s for every pointer used in cache keys so neither `body_ptr`,
    // `env_base_ptr`, `host_globals_ptr`, `captures_ptr`, nor any `Value::List`
    // argument pointer can be freed and ABA-reused across frames or Timelines.
    values: std::collections::HashMap<PureClosureKey, ClosureMemoEntry>,
}

impl FrameClosureMemo {
    fn new() -> Self {
        Self {
            frame_time_bits: u64::MAX,
            env_base_ptr: 0,
            host_globals_ptr: 0,
            retained_env_base: None,
            retained_host_globals: None,
            canvas_size: None,
            spatial_domain: animatix_core::spatial::Domain::default(),
            purity: std::collections::HashMap::with_capacity(32),
            has_lambda: std::collections::HashMap::with_capacity(32),
            retained_bodies: Vec::with_capacity(32),
            retained_captures: Vec::with_capacity(32),
            values: std::collections::HashMap::with_capacity(64),
        }
    }

    fn sync_frame(
        &mut self,
        frame_time_bits: u64,
        env: &Environment,
        env_base_ptr: usize,
        host_globals_ptr: usize,
        canvas_size: Option<(u32, u32)>,
        spatial_domain: animatix_core::spatial::Domain,
    ) {
        let env_changed = self.env_base_ptr != env_base_ptr
            || self.host_globals_ptr != host_globals_ptr
            || self.canvas_size != canvas_size
            || self.spatial_domain != spatial_domain;
        if self.frame_time_bits != frame_time_bits || env_changed {
            self.frame_time_bits = frame_time_bits;
            self.env_base_ptr = env_base_ptr;
            self.host_globals_ptr = host_globals_ptr;
            self.canvas_size = canvas_size;
            self.spatial_domain = spatial_domain;
            self.values.clear();
            if env_changed {
                self.retained_env_base =
                    env.base.as_ref().map(|b| Arc::clone(b) as Arc<dyn std::any::Any>);
                self.retained_host_globals =
                    Some(Arc::clone(env.host_globals_arc()) as Arc<dyn std::any::Any>);
            }
            if env_changed || self.purity.len() > 256 {
                self.purity.clear();
                self.has_lambda.clear();
                self.retained_bodies.clear();
                self.retained_captures.clear();
            }
        }
    }
}

thread_local! {
    static FRAME_CLOSURE_MEMO: std::cell::RefCell<FrameClosureMemo> =
        std::cell::RefCell::new(FrameClosureMemo::new());
}

fn expr_contains_lambda(expr: &crate::ast::Expr) -> bool {
    use crate::ast::Expr;
    match expr {
        Expr::Closure(..) => true,
        Expr::Field(b, _) | Expr::Unary(_, b) => expr_contains_lambda(b),
        Expr::Index(a, b) | Expr::Binary(a, _, b) => {
            expr_contains_lambda(a) || expr_contains_lambda(b)
        },
        Expr::Conditional(a, b, c) => {
            expr_contains_lambda(a) || expr_contains_lambda(b) || expr_contains_lambda(c)
        },
        Expr::Tuple(xs) | Expr::List(xs) => xs.iter().any(expr_contains_lambda),
        Expr::LetChain(bindings, tail) => {
            bindings.iter().any(|(_, e)| expr_contains_lambda(e)) || expr_contains_lambda(tail)
        },
        Expr::Call(callee, args) => {
            expr_contains_lambda(callee) || args.iter().any(|a| expr_contains_lambda(&a.value))
        },
        _ => false,
    }
}

fn stmt_is_host_independent(
    stmt: &crate::ast::Stmt,
    captures: &CapturedEnv,
    env: &Environment,
    depth: u8,
) -> bool {
    use crate::ast::Stmt;
    match stmt {
        Stmt::Comment(..) | Stmt::TypeAlias { .. } => true,
        Stmt::LetDecl { value, .. } => expr_is_host_independent(value, captures, env, depth),
        Stmt::Return { value, .. } => {
            value.as_ref().is_none_or(|e| expr_is_host_independent(e, captures, env, depth))
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            expr_is_host_independent(condition, captures, env, depth)
                && then_branch.iter().all(|s| stmt_is_host_independent(s, captures, env, depth))
                && else_branch.as_ref().is_none_or(|b| {
                    b.iter().all(|s| stmt_is_host_independent(s, captures, env, depth))
                })
        },
        Stmt::ForLoop { iterable, body, .. } => {
            expr_is_host_independent(iterable, captures, env, depth)
                && body.iter().all(|s| stmt_is_host_independent(s, captures, env, depth))
        },
        Stmt::Block {
            body,
            instance_scope: None,
            ..
        } => body.iter().all(|s| stmt_is_host_independent(s, captures, env, depth)),
        _ => false,
    }
}

fn is_known_pure_builtin(name: &str) -> bool {
    let bare = name.strip_prefix("std::").unwrap_or(name);
    matches!(
        bare,
        "abs"
            | "acos"
            | "asin"
            | "atan"
            | "atan2"
            | "ceil"
            | "clamp"
            | "cos"
            | "cosh"
            | "exp"
            | "floor"
            | "format"
            | "fract"
            | "hsl"
            | "hsla"
            | "hypot"
            | "len"
            | "lerp"
            | "list_filter"
            | "list_len"
            | "list_map"
            | "list_max"
            | "list_min"
            | "list_sum"
            | "ln"
            | "log"
            | "log10"
            | "log2"
            | "max"
            | "min"
            | "mix"
            | "mod"
            | "num"
            | "oklch"
            | "pow"
            | "range"
            | "rem"
            | "rgb"
            | "rgba"
            | "round"
            | "sign"
            | "sin"
            | "sinh"
            | "smoothstep"
            | "sqrt"
            | "str"
            | "sum"
            | "tan"
            | "tanh"
            | "vec2"
            | "vec3"
            | "vec4"
    )
}

fn expr_is_host_independent(
    expr: &crate::ast::Expr,
    captures: &CapturedEnv,
    env: &Environment,
    depth: u8,
) -> bool {
    use crate::ast::Expr;
    if depth > 4 {
        return false;
    }
    match expr {
        Expr::Num(_)
        | Expr::Duration(_)
        | Expr::Percent(_)
        | Expr::Angle(_)
        | Expr::Bool(_)
        | Expr::Str(_)
        | Expr::Unit
        | Expr::Color(_) => true,
        Expr::Ident(name) => !matches!(
            name.as_str(),
            "t" | "time"
                | "progress"
                | "w"
                | "h"
                | "center"
                | "scene_width"
                | "scene_height"
                | "scene"
        ),
        Expr::Path(parts) => parts.len() <= 1,
        Expr::Tuple(xs) | Expr::List(xs) => {
            xs.iter().all(|e| expr_is_host_independent(e, captures, env, depth))
        },
        Expr::Index(a, b) | Expr::Binary(a, _, b) => {
            expr_is_host_independent(a, captures, env, depth)
                && expr_is_host_independent(b, captures, env, depth)
        },
        Expr::Unary(_, inner) => expr_is_host_independent(inner, captures, env, depth),
        Expr::Closure(_, body) => expr_is_host_independent(body, captures, env, depth + 1),
        Expr::Conditional(a, b, c) => {
            expr_is_host_independent(a, captures, env, depth)
                && expr_is_host_independent(b, captures, env, depth)
                && expr_is_host_independent(c, captures, env, depth)
        },
        Expr::LetChain(bindings, tail) => {
            bindings.iter().all(|(_, e)| expr_is_host_independent(e, captures, env, depth))
                && expr_is_host_independent(tail, captures, env, depth)
        },
        Expr::Call(callee, args) => {
            if !args.iter().all(|a| expr_is_host_independent(&a.value, captures, env, depth)) {
                return false;
            }
            let Some(name) = callee.callable_name() else {
                return false;
            };
            // Bail out if a host global shadows a non-captured callee.
            if !captures.0.contains_key(&name) && env.has_host_global(&name) {
                return false;
            }
            // Resolve in actual lookup order (`captures` -> `overrides` -> `base`) so
            // overridden closures/UserFns are checked instead of trusting a shadowed name.
            let callee_val = captures
                .0
                .get(&name)
                .or_else(|| env.overrides.get(&name))
                .or_else(|| env.base.as_ref().and_then(|b| b.get(&name)));
            match callee_val {
                Some(Value::Closure(_, body, sub_cap)) => {
                    expr_is_host_independent(body, sub_cap, env, depth + 1)
                },
                Some(Value::UserFn {
                    params,
                    body,
                    component_scope,
                    ..
                }) => {
                    component_scope.is_none()
                        && params.iter().all(|p| {
                            p.default.as_ref().is_none_or(|d| {
                                expr_is_host_independent(d, captures, env, depth + 1)
                            })
                        })
                        && body
                            .iter()
                            .all(|s| stmt_is_host_independent(s, captures, env, depth + 1))
                },
                Some(Value::NativeFn(_)) | None => is_known_pure_builtin(name.as_str()),
                _ => false,
            }
        },
        _ => false,
    }
}

/// Invoke a closure value with already-evaluated arguments.
///
/// Closures evaluate against the captured (lexical) environment, then bind
/// parameters on top. Free variables resolve to their values at creation
/// time, not call time. Shared by `evaluate_call_value` and by builtins
/// that take a closure argument (e.g. `sum_range`).
pub(crate) fn invoke_closure_value(
    params: &[String],
    body: &Arc<crate::ast::Expr>,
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

    // Frame-scoped memoization for host-independent pure closures called repeatedly
    // with identical scalar or `Arc`-backed list arguments within the same frame
    // (e.g. `all_vals(u)`, `max_of(vals)`).
    let body_ptr = Arc::as_ptr(body) as usize;
    let mut cached_has_lambda: Option<bool> = None;
    let memo_key = if env.is_frame_phase()
        && let Some(frame_time_s) = env.frame_time_seconds
        && env.bindings[0].is_none()
        && env.bindings[1].is_none()
        && env.runtime_inputs.is_none()
        // `closure_environment` starts with empty `let_scopes`, so caller
        // `let` bindings cannot leak into closure evaluation.
        && !env.has_baked_signals()
        && arg_values.len() <= 2
    {
        let key_parts = match arg_values.as_slice() {
            [] => Some((0u8, 0u64, 0u64, None)),
            [Value::Num(a)] if a.is_finite() => Some((1u8, a.to_bits(), 0u64, None)),
            [Value::Num(a), Value::Num(b)] if a.is_finite() && b.is_finite() => {
                Some((2u8, a.to_bits(), b.to_bits(), None))
            },
            [Value::List(list)] => Some((
                3u8,
                Arc::as_ptr(list) as *const () as usize as u64,
                list.len() as u64,
                Some(Arc::clone(list)),
            )),
            _ => None,
        };
        if let Some((arg_count, arg0_bits, arg1_bits, retained_list)) = key_parts {
            let captures_ptr = Arc::as_ptr(&captures.0) as usize;
            let env_base_ptr = env.base.as_ref().map_or(0, |b| Arc::as_ptr(b) as usize);
            let host_globals_ptr = Arc::as_ptr(env.host_globals_arc()) as usize;
            let canvas_size = env.canvas_defaults.as_ref().map(|c| (c.width, c.height));
            let spatial_domain = env.spatial_domain;
            let frame_time_bits = frame_time_s.to_bits();
            let key = PureClosureKey {
                body_ptr,
                captures_ptr,
                arg_count,
                arg0_bits,
                arg1_bits,
            };
            let (is_pure, has_lambda, cached) = FRAME_CLOSURE_MEMO.with(|cell| {
                let mut memo = cell.borrow_mut();
                memo.sync_frame(
                    frame_time_bits,
                    env,
                    env_base_ptr,
                    host_globals_ptr,
                    canvas_size,
                    spatial_domain,
                );
                let mut retain_purity = false;
                let is_pure = *memo.purity.entry((body_ptr, captures_ptr)).or_insert_with(|| {
                    retain_purity = true;
                    expr_is_host_independent(body, captures, env, 0)
                });
                if retain_purity {
                    memo.retained_bodies.push(Arc::clone(body));
                    memo.retained_captures.push(Arc::clone(&captures.0));
                }
                if is_pure && let Some((_, _, v)) = memo.values.get(&key) {
                    return (true, false, Some(v.clone()));
                }
                let mut retain_body = false;
                let has_lambda = *memo.has_lambda.entry(body_ptr).or_insert_with(|| {
                    retain_body = true;
                    expr_contains_lambda(body)
                });
                if retain_body {
                    memo.retained_bodies.push(Arc::clone(body));
                }
                (is_pure, has_lambda, None)
            });
            if let Some(hit) = cached {
                return Ok(hit);
            }
            cached_has_lambda = Some(has_lambda);
            if is_pure {
                Some((
                    key,
                    retained_list,
                    frame_time_bits,
                    env_base_ptr,
                    host_globals_ptr,
                    canvas_size,
                    spatial_domain,
                ))
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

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
    let use_stack_bindings = !cached_has_lambda.unwrap_or_else(|| expr_contains_lambda(body));
    for (param, val) in params.iter().zip(arg_values) {
        if use_stack_bindings
            && let Some(slot) = child_env.bindings.iter_mut().find(|s| s.is_none())
        {
            *slot = Some((param.clone(), val));
            child_env.mark_mutated();
        } else {
            child_env.set(param, val);
        }
    }

    let result = super::evaluate_expr_with_points(body, &child_env, points)?;
    if let Some((
        key,
        retained_list,
        frame_time_bits,
        env_base_ptr,
        host_globals_ptr,
        canvas_size,
        spatial_domain,
    )) = memo_key
    {
        FRAME_CLOSURE_MEMO.with(|cell| {
            let mut memo = cell.borrow_mut();
            if memo.frame_time_bits == frame_time_bits
                && memo.env_base_ptr == env_base_ptr
                && memo.host_globals_ptr == host_globals_ptr
                && memo.canvas_size == canvas_size
                && memo.spatial_domain == spatial_domain
                && memo.values.len() < 128
            {
                memo.values
                    .insert(key, (Arc::clone(&captures.0), retained_list, result.clone()));
            }
        });
    }
    Ok(result)
}

/// Create the lexical environment shared by invocation and dependency analysis.
pub(crate) fn closure_environment(env: &Environment, captures: &CapturedEnv) -> Environment {
    let mut child = env
        .base
        .as_ref()
        .map_or_else(Environment::new, |b| Environment::with_base(Arc::clone(b)));
    child.inherit_callables_from(env);
    if !captures.0.is_empty() {
        child.captured_base = Some(Arc::clone(&captures.0));
        child.mark_mutated();
    }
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
    use animatix_core::builtins::value_members::{ValueMethod, ValueReceiver};
    let receiver_kind = match &receiver {
        Value::Str(_) => Some(ValueReceiver::Str),
        Value::List(_) => Some(ValueReceiver::List),
        Value::Num(_) => Some(ValueReceiver::Num),
        Value::Vec2(_) => Some(ValueReceiver::Vec2),
        Value::Vec3(_) => Some(ValueReceiver::Vec3),
        _ => None,
    };
    if let Some(method) = receiver_kind.and_then(|k| ValueMethod::resolve(k, name)) {
        return match method {
            ValueMethod::StrSplit => {
                let Value::Str(s) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "String.split(delim)")?;
                let delim = args[0].as_str();
                Ok(Value::List(
                    s.split(&delim).map(|p| Value::Str(p.to_string())).collect::<Vec<_>>().into(),
                ))
            },
            ValueMethod::StrContains => {
                let Value::Str(s) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "String.contains(needle)")?;
                Ok(Value::Bool(s.contains(&args[0].as_str())))
            },
            ValueMethod::StrStartsWith => {
                let Value::Str(s) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "String.starts_with(needle)")?;
                Ok(Value::Bool(s.starts_with(&args[0].as_str())))
            },
            ValueMethod::StrEndsWith => {
                let Value::Str(s) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "String.ends_with(needle)")?;
                Ok(Value::Bool(s.ends_with(&args[0].as_str())))
            },
            ValueMethod::StrTrim => {
                let Value::Str(s) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "String.trim()")?;
                Ok(Value::Str(s.trim().to_string()))
            },
            ValueMethod::ListGet => {
                let Value::List(items) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "List.get(index)")?;
                let Value::Num(idx) = &args[0] else {
                    return Err(EvalError::TypeMismatch(format!(
                        "index must be Num, got {:?}",
                        args[0]
                    )));
                };
                Ok(items[checked_list_index(*idx, items.len())?].clone())
            },
            ValueMethod::ListContains => {
                let Value::List(items) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "List.contains(item)")?;
                Ok(Value::Bool(items.contains(&args[0])))
            },
            ValueMethod::NumAbs => {
                let Value::Num(n) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "Num.abs()")?;
                Ok(Value::Num(n.abs()))
            },
            ValueMethod::NumFloor => {
                let Value::Num(n) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "Num.floor()")?;
                Ok(Value::Num(n.floor()))
            },
            ValueMethod::NumCeil => {
                let Value::Num(n) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "Num.ceil()")?;
                Ok(Value::Num(n.ceil()))
            },
            ValueMethod::NumRound => {
                let Value::Num(n) = receiver else {
                    unreachable!()
                };
                expect_arity(args, method.arity(), "Num.round()")?;
                Ok(Value::Num(n.round()))
            },
        };
    }
    if receiver.read_field(name).is_some() {
        return Err(EvalError::TypeMismatch(format!(
            "'{name}' is a property; read it without parentheses"
        )));
    }
    Err(EvalError::UnsupportedMethod(format!("{}.{}()", format_value(&receiver), name)))
}

fn evaluate_baked_signal_call(
    func: &str,
    state: &crate::timeline::evolve::BakedTrackState,
    arg_values: Vec<(Option<String>, Value)>,
) -> Result<Value, EvalError> {
    if arg_values.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "state variable '{func}' expects 1 time argument, got {}",
            arg_values.len()
        )));
    }
    let (arg_name, arg_val) = &arg_values[0];
    if let Some(name) = arg_name
        && !matches!(name.as_str(), "t" | "time")
    {
        return Err(EvalError::TypeMismatch(format!(
            "state variable '{func}' does not accept named argument '{name}'"
        )));
    }
    let time_s = match arg_val {
        Value::Num(s) | Value::Duration(s) => *s,
        other => {
            return Err(EvalError::TypeMismatch(format!(
                "state variable '{func}' expects a numeric or duration time argument, got {other:?}"
            )));
        },
    };
    Ok(match state {
        crate::timeline::evolve::BakedTrackState::Baked(series) => series.evaluate(time_s),
        crate::timeline::evolve::BakedTrackState::Pending { initial, .. } => initial.clone(),
    })
}
