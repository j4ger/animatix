use std::sync::Arc;

use super::{Environment, EvalError, Value, expect_arg_count, expect_num};

/// Register integer series summation.
pub(super) fn register_series_fn(env: &mut Environment) {
    // sum_range needs the caller environment to resolve the callback's captures.
    env.set(
        "sum_range",
        Value::NativeFn(Arc::new(|args, env| {
            expect_arg_count("sum_range", args, 3)?;
            let lo = expect_num("sum_range", &args[1])?;
            let hi = expect_num("sum_range", &args[2])?;
            if lo < 0.0 || lo.fract() != 0.0 || hi < 0.0 || hi.fract() != 0.0 {
                return Err(EvalError::TypeMismatch(format!(
                    "sum_range bounds must be non-negative integers, got [{}, {}]",
                    lo, hi
                )));
            }
            let (lo, hi) = (lo as u64, hi as u64);
            if hi >= lo + 100_000 {
                return Err(EvalError::TypeMismatch(
                    "sum_range exceeded 100,000 iterations".to_string(),
                ));
            }
            let Value::Closure(params, body, captures) = &args[0] else {
                return sum_range_callable(&args[0], lo, hi, env);
            };
            if params.len() != 1 {
                return Err(EvalError::TypeMismatch(format!(
                    "sum_range expects a single-parameter closure, got {} parameters",
                    params.len()
                )));
            }

            // Build the child env once: caller base + lexical captures, then
            // rebind only the loop parameter per iteration. Also propagate
            // the caller's plot-sampling bindings (e.g. the bound plot
            // argument `x`): they live in binding slots, never in
            // CapturedEnv, so a term closure referencing the outer argument
            // would otherwise not resolve. Slots colliding with the loop
            // parameter are skipped — the per-iteration `set` must win.
            let mut child_env = if let Some(base) = env.base.as_ref() {
                Environment::with_base(std::sync::Arc::clone(base))
            } else {
                Environment::new()
            };
            captures.merge_into(&mut child_env);
            let param = params[0].clone();
            for (dst, src) in child_env.bindings.iter_mut().zip(env.bindings.iter()) {
                if let Some((name, _)) = src
                    && *name == param
                {
                    continue;
                }
                *dst = src.clone();
            }

            let mut acc = 0.0_f64;
            for k in lo..=hi {
                child_env.set(&param, Value::Num(k as f64));
                acc += crate::timeline::modifier_runtime::ir::evaluate_compiled_expr(
                    body, &child_env,
                )?
                .as_num();
            }
            Ok(Value::Num(acc))
        })),
    );
}

fn sum_range_callable(
    function: &Value,
    lo: u64,
    hi: u64,
    env: &Environment,
) -> Result<Value, EvalError> {
    let parameter_count = match function {
        Value::UserFn { params, .. } => Some(params.len()),
        Value::RegisteredFn { descriptor, .. } => {
            Some(descriptor.params.iter().filter(|param| !param.variadic).count())
        },
        Value::NativeFn(_) => None,
        other => {
            return Err(EvalError::TypeMismatch(format!(
                "sum_range expects a function as its first argument, got {other:?}"
            )));
        },
    };
    if let Some(count) = parameter_count
        && count != 1
    {
        return Err(EvalError::TypeMismatch(format!(
            "sum_range expects a single-parameter function, got {count} parameters"
        )));
    }
    let mut total = 0.0;
    for value in lo..=hi {
        let result = crate::timeline::utils::evaluate_callable_value(
            function.clone(),
            vec![(None, Value::Num(value as f64))],
            "sum_range callback",
            env,
        )?;
        let Value::Num(result) = result else {
            return Err(EvalError::TypeMismatch(format!(
                "sum_range callback must return a number, got {result:?}"
            )));
        };
        total += result;
    }
    Ok(Value::Num(total))
}
