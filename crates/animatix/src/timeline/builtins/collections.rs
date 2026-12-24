use super::{Arc, Environment, EvalError, Value, expect_arg_count, expect_num};
use crate::timeline::plan_value::{PlanDuration, PlanOp, TimelinePlan};
use crate::timeline::utils::{
    closure_environment, evaluate_callable_value, evaluate_expr_with_points, invoke_closure_value,
};

const MAX_LIST_ITEMS: usize = 100_000;

pub(super) fn register(env: &mut Environment) {
    let functions = [
        ("range", integer_range as fn(&[Value]) -> Result<Value, EvalError>),
        ("linspace", linspace),
        ("logspace", logspace),
        ("repeat", repeat),
        ("list_slice", list_slice),
        ("list_concat", list_concat),
        ("list_push", list_push),
        ("list_reverse", list_reverse),
        ("arc_lengths", arc_lengths),
    ];
    for (name, function) in functions {
        env.set(name, Value::NativeFn(Arc::new(move |args, _env| function(args))));
    }
    for (name, function) in [
        ("tabulate", tabulate as fn(&[Value], &Environment) -> Result<Value, EvalError>),
        ("list_map", list_map),
        ("zip", zip),
        ("scan", scan),
        ("list_filter", list_filter),
        ("list_reduce", list_reduce),
        ("stagger_each", stagger_each),
    ] {
        env.set(name, Value::NativeFn(Arc::new(function)));
    }
}

pub(in crate::timeline) fn require_callback(name: &str, function: &Value) -> Result<(), EvalError> {
    match function {
        Value::Closure(..)
        | Value::UserFn { .. }
        | Value::NativeFn(_)
        | Value::RegisteredFn { .. } => Ok(()),
        _ => Err(EvalError::TypeMismatch(format!("{name} expects a function"))),
    }
}

pub(in crate::timeline) fn invoke(
    function: &Value,
    args: impl IntoIterator<Item = Value>,
    name: &str,
    env: &Environment,
) -> Result<Value, EvalError> {
    if let Value::Closure(params, body, captures) = function {
        return invoke_closure_value(
            params,
            body,
            captures,
            args.into_iter().collect(),
            name,
            env,
            None,
        );
    }
    evaluate_callable_value(
        function.clone(),
        args.into_iter().map(|value| (None, value)).collect(),
        name,
        env,
    )
}

fn prepare_unary_closure_env(
    params: &[String],
    captures: &crate::timeline::CapturedEnv,
    env: &Environment,
    name: &str,
) -> Result<Environment, EvalError> {
    if params.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "Closure '{}' expects {} arguments, got 1",
            name,
            params.len()
        )));
    }
    let mut child_env = closure_environment(env, captures);
    for (dst, src) in child_env.bindings.iter_mut().zip(env.bindings.iter()) {
        if let Some((binding_name, _)) = src
            && params.contains(binding_name)
        {
            continue;
        }
        *dst = src.clone();
    }
    Ok(child_env)
}

fn tabulate(args: &[Value], env: &Environment) -> Result<Value, EvalError> {
    let [count, function] = args else {
        return Err(EvalError::TypeMismatch("tabulate expects a count and a function".into()));
    };
    require_callback("tabulate", function)?;
    let count = list_count("tabulate", count)?;
    if let Value::Closure(params, body, captures) = function {
        let mut child_env = prepare_unary_closure_env(params, captures, env, "tabulate callback")?;
        let param = &params[0];
        let mut out = Vec::with_capacity(count);
        let stack_slot = if !crate::timeline::utils::expr_contains_lambda(body) {
            child_env.bindings.iter().position(|s| s.is_none())
        } else {
            None
        };
        if let Some(slot_idx) = stack_slot {
            child_env.bindings[slot_idx] = Some((param.clone(), Value::Num(0.0)));
            for index in 0..count {
                if let Some((_, val)) = &mut child_env.bindings[slot_idx] {
                    *val = Value::Num(index as f64);
                }
                child_env.mark_mutated();
                out.push(evaluate_expr_with_points(body, &child_env, None)?);
            }
        } else {
            for index in 0..count {
                child_env.set(param, Value::Num(index as f64));
                out.push(evaluate_expr_with_points(body, &child_env, None)?);
            }
        }
        return Ok(Value::List(Arc::from(out)));
    }
    (0..count)
        .map(|index| invoke(function, [Value::Num(index as f64)], "tabulate callback", env))
        .collect::<Result<Arc<[_]>, _>>()
        .map(Value::List)
}

fn list_map(args: &[Value], env: &Environment) -> Result<Value, EvalError> {
    let [Value::List(items), function] = args else {
        return Err(EvalError::TypeMismatch("list_map expects a list and a function".into()));
    };
    require_callback("list_map", function)?;
    if let Value::Closure(params, body, captures) = function {
        let mut child_env = prepare_unary_closure_env(params, captures, env, "list_map callback")?;
        let param = &params[0];
        let mut out = Vec::with_capacity(items.len());
        let stack_slot = if !crate::timeline::utils::expr_contains_lambda(body) {
            child_env.bindings.iter().position(|s| s.is_none())
        } else {
            None
        };
        if let Some(slot_idx) = stack_slot {
            child_env.bindings[slot_idx] = Some((param.clone(), Value::Num(0.0)));
            for item in items.iter() {
                if let Some((_, val)) = &mut child_env.bindings[slot_idx] {
                    *val = item.clone();
                }
                child_env.mark_mutated();
                out.push(evaluate_expr_with_points(body, &child_env, None)?);
            }
        } else {
            for item in items.iter() {
                child_env.set(param, item.clone());
                out.push(evaluate_expr_with_points(body, &child_env, None)?);
            }
        }
        return Ok(Value::List(Arc::from(out)));
    }
    items
        .iter()
        .map(|item| invoke(function, [item.clone()], "list_map callback", env))
        .collect::<Result<Arc<[_]>, _>>()
        .map(Value::List)
}

fn zip(args: &[Value], _env: &Environment) -> Result<Value, EvalError> {
    let [Value::List(left), Value::List(right)] = args else {
        return Err(EvalError::TypeMismatch("zip expects two lists".into()));
    };
    if left.len() != right.len() {
        return Err(EvalError::TypeMismatch(format!(
            "zip requires lists of equal length, got {} and {}",
            left.len(),
            right.len()
        )));
    }
    left.iter()
        .zip(right.iter())
        .map(|(a, b)| crate::timeline::utils::make_vec_value(vec![a.clone(), b.clone()]))
        .collect::<Result<Arc<[_]>, _>>()
        .map(Value::List)
}

fn scan(args: &[Value], env: &Environment) -> Result<Value, EvalError> {
    let [initial, Value::List(items), function] = args else {
        return Err(EvalError::TypeMismatch(
            "scan expects an initial value, a list and a function".into(),
        ));
    };
    require_callback("scan", function)?;
    let mut state = initial.clone();
    let mut states = Vec::with_capacity(items.len());
    for item in items.iter() {
        state = invoke(function, [state, item.clone()], "scan callback", env)?;
        states.push(state.clone());
    }
    Ok(Value::List(states.into()))
}

fn list_filter(args: &[Value], env: &Environment) -> Result<Value, EvalError> {
    let [Value::List(items), predicate] = args else {
        return Err(EvalError::TypeMismatch("list_filter expects a list and a predicate".into()));
    };
    require_callback("list_filter", predicate)?;
    let mut kept = Vec::new();
    for item in items.iter() {
        match invoke(predicate, [item.clone()], "list_filter predicate", env)? {
            Value::Bool(true) => kept.push(item.clone()),
            Value::Bool(false) => {},
            other => {
                return Err(EvalError::TypeMismatch(format!(
                    "list_filter predicate must return a boolean, got {other:?}"
                )));
            },
        }
    }
    Ok(Value::List(kept.into()))
}

fn list_reduce(args: &[Value], env: &Environment) -> Result<Value, EvalError> {
    let [initial, Value::List(items), function] = args else {
        return Err(EvalError::TypeMismatch(
            "list_reduce expects an initial value, a list and a function".into(),
        ));
    };
    require_callback("list_reduce", function)?;
    let mut acc = initial.clone();
    for item in items.iter() {
        acc = invoke(function, [acc, item.clone()], "list_reduce callback", env)?;
    }
    Ok(acc)
}

fn stagger_each(args: &[Value], env: &Environment) -> Result<Value, EvalError> {
    let [Value::List(items), Value::Duration(seconds), function] = args else {
        return Err(EvalError::TypeMismatch(
            "stagger_each expects a list, a duration and a function".into(),
        ));
    };
    require_callback("stagger_each", function)?;
    let interval = PlanDuration::from_seconds(*seconds)
        .map_err(|error| EvalError::TypeMismatch(error.to_string()))?;
    let mut children = Vec::with_capacity(items.len());
    for item in items.iter() {
        let Value::TimelinePlan(plan) =
            invoke(function, [item.clone()], "stagger_each callback", env)?
        else {
            return Err(EvalError::TypeMismatch(
                "stagger_each callback must return a timeline".into(),
            ));
        };
        children.push(plan);
    }
    let plan = TimelinePlan::from_ops(vec![PlanOp::Stagger {
        interval,
        children: children.into(),
    }]);
    Ok(Value::TimelinePlan(Arc::new(plan)))
}

fn integer_range(args: &[Value]) -> Result<Value, EvalError> {
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

    expect_arg_count("range", args, 3)?;
    let start = expect_num("range", &args[0])?;
    let end = expect_num("range", &args[1])?;
    let step = expect_num("range", &args[2])?;
    for (name, value) in [("start", start), ("end", end), ("step", step)] {
        if !(-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value) || value.fract() != 0.0 {
            return Err(EvalError::TypeMismatch(format!(
                "range {name} must be an integer between -{MAX_SAFE_INTEGER} and {MAX_SAFE_INTEGER}, got {value}"
            )));
        }
    }
    let (start, end, step) = (start as i64, end as i64, step as i64);
    if step == 0 {
        return Err(EvalError::TypeMismatch("range step must not be zero".into()));
    }

    // Safe-integer bounds leave room in i64 for the full distance and offsets.
    let distance = if step > 0 { end - start } else { start - end };
    if distance <= 0 {
        return Ok(Value::List(Arc::from([])));
    }
    let count = 1 + (distance - 1) / step.abs();
    if count > MAX_LIST_ITEMS as i64 {
        return Err(list_limit("range"));
    }
    Ok(Value::List((0..count).map(|i| Value::Num((start + i * step) as f64)).collect()))
}

fn linspace(args: &[Value]) -> Result<Value, EvalError> {
    let [
        Value::Num(start),
        Value::Num(end),
        count,
        Value::Bool(endpoint),
    ] = args
    else {
        return Err(EvalError::TypeMismatch(
            "linspace expects numeric bounds and count, and a boolean endpoint".into(),
        ));
    };
    if !start.is_finite() || !end.is_finite() {
        return Err(EvalError::TypeMismatch("linspace requires finite bounds".into()));
    }
    let count = list_count("linspace", count)?;
    if count < 2 {
        return Ok(Value::List(vec![Value::Num(*start); count].into()));
    }
    let segments = count - usize::from(*endpoint);
    let span = end - start;
    let mut samples = Vec::with_capacity(count);
    samples.push(Value::Num(*start));
    for i in 1..segments {
        let fraction = i as f64 / segments as f64;
        let value = if span.is_finite() {
            start + span * fraction
        } else {
            // Interpolate opposite-sign extreme bounds without overflowing their difference.
            start * (1.0 - fraction) + end * fraction
        };
        samples.push(Value::Num(value));
    }
    if *endpoint {
        samples.push(Value::Num(*end));
    }
    Ok(Value::List(samples.into()))
}

fn logspace(args: &[Value]) -> Result<Value, EvalError> {
    let [
        Value::Num(start),
        Value::Num(end),
        count,
        Value::Num(base),
        Value::Bool(endpoint),
    ] = args
    else {
        return Err(EvalError::TypeMismatch(
            "logspace expects numeric start, end, count, base, and a boolean endpoint".into(),
        ));
    };
    if !start.is_finite() || !end.is_finite() || !base.is_finite() || *base <= 0.0 {
        return Err(EvalError::TypeMismatch(
            "logspace requires finite bounds and a finite positive base".into(),
        ));
    }
    let count = list_count("logspace", count)?;
    if count < 2 {
        return Ok(Value::List(vec![Value::Num(base.powf(*start)); count].into()));
    }
    let segments = count - usize::from(*endpoint);
    let span = end - start;
    let mut samples = Vec::with_capacity(count);
    samples.push(Value::Num(base.powf(*start)));
    for i in 1..segments {
        let fraction = i as f64 / segments as f64;
        let exp = if span.is_finite() {
            start + span * fraction
        } else {
            start * (1.0 - fraction) + end * fraction
        };
        samples.push(Value::Num(base.powf(exp)));
    }
    if *endpoint {
        samples.push(Value::Num(base.powf(*end)));
    }
    Ok(Value::List(samples.into()))
}

fn repeat(args: &[Value]) -> Result<Value, EvalError> {
    expect_arg_count("repeat", args, 2)?;
    let count = list_count("repeat", &args[1])?;
    Ok(Value::List(vec![args[0].clone(); count].into()))
}

fn list_slice(args: &[Value]) -> Result<Value, EvalError> {
    let [Value::List(items), Value::Num(start), end] = args else {
        return Err(EvalError::TypeMismatch("list_slice expects a list and numeric bounds".into()));
    };
    let end = match end {
        Value::Null => items.len() as f64,
        other => expect_num("list_slice", other)?,
    };
    if !((0.0..=items.len() as f64).contains(start) && (*start..=items.len() as f64).contains(&end))
        || start.fract() != 0.0
        || end.fract() != 0.0
    {
        return Err(EvalError::TypeMismatch(format!(
            "list_slice requires integer bounds with 0 <= start <= end <= {}, got {start} and {end}",
            items.len()
        )));
    }
    Ok(Value::List(Arc::from(&items[*start as usize..end as usize])))
}

fn list_concat(args: &[Value]) -> Result<Value, EvalError> {
    let [Value::List(left), Value::List(right)] = args else {
        return Err(EvalError::TypeMismatch("list_concat expects two lists".into()));
    };
    if left.len().saturating_add(right.len()) > MAX_LIST_ITEMS {
        return Err(list_limit("list_concat"));
    }
    Ok(Value::List(left.iter().chain(right.iter()).cloned().collect()))
}

fn list_push(args: &[Value]) -> Result<Value, EvalError> {
    let [Value::List(items), item] = args else {
        return Err(EvalError::TypeMismatch("list_push expects a list and a value".into()));
    };
    if items.len().saturating_add(1) > MAX_LIST_ITEMS {
        return Err(list_limit("list_push"));
    }
    let mut out = Vec::with_capacity(items.len() + 1);
    out.extend(items.iter().cloned());
    out.push(item.clone());
    Ok(Value::List(Arc::from(out)))
}

fn list_reverse(args: &[Value]) -> Result<Value, EvalError> {
    let [Value::List(items)] = args else {
        return Err(EvalError::TypeMismatch("list_reverse expects a list".into()));
    };
    Ok(Value::List(items.iter().rev().cloned().collect()))
}

fn arc_lengths(args: &[Value]) -> Result<Value, EvalError> {
    let [Value::List(items)] = args else {
        return Err(EvalError::TypeMismatch(
            "arc_lengths expects a list of Vec2 or Vec3 points".into(),
        ));
    };
    if items.is_empty() {
        return Ok(Value::List(Arc::from([])));
    }
    let mut cum = Vec::with_capacity(items.len());
    cum.push(0.0f64);
    let mut total = 0.0f64;
    for pair in items.windows(2) {
        let seg = match (&pair[0], &pair[1]) {
            (Value::Vec2(a), Value::Vec2(b)) => {
                ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
            },
            (Value::Vec3(a), Value::Vec3(b)) => {
                ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()
            },
            (a, b) => {
                return Err(EvalError::TypeMismatch(format!(
                    "arc_lengths expects matching Vec2 or Vec3 points, got {a:?} and {b:?}"
                )));
            },
        };
        total += seg;
        cum.push(total);
    }
    let normalized: Vec<Value> = if total > 0.0 {
        cum.into_iter().map(|d| Value::Num(d / total)).collect()
    } else {
        vec![Value::Num(0.0); items.len()]
    };
    Ok(Value::List(Arc::from(normalized)))
}

fn list_count(name: &str, count: &Value) -> Result<usize, EvalError> {
    let count = expect_num(name, count)?;
    if !count.is_finite() || count < 0.0 || count.fract() != 0.0 {
        return Err(EvalError::TypeMismatch(format!(
            "{name} count must be a non-negative integer, got {count}"
        )));
    }
    if count > MAX_LIST_ITEMS as f64 {
        return Err(list_limit(name));
    }
    Ok(count as usize)
}

fn list_limit(name: &str) -> EvalError {
    EvalError::TypeMismatch(format!("{name} cannot generate more than 100,000 items"))
}
