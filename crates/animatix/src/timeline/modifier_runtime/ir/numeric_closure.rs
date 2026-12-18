//! Numeric specialization of closures and pure straight-line user functions
//! stored in the frozen scene environment.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use smallvec::SmallVec;

use super::CompiledExpr;
use super::fast_scalar::{
    FastCallablePlan, FrozenPlanDeps, compile_frozen_closure_plan, compile_frozen_user_fn_plan,
};
pub(crate) use super::fast_scalar::{
    FastScalarPlan, FastVec2Plan, compile_fast_scalar_plan_1, compile_fast_scalar_plan_2,
    compile_fast_vec2_plan_1,
};
use crate::timeline::env::EnvMap;
use crate::timeline::{Environment, Value};

pub(crate) type NumericClosures = Option<Arc<HashMap<String, NumericClosure>>>;

thread_local! {
    static PLAN_SCRATCH: RefCell<SmallVec<[f64; 16]>> = RefCell::new(SmallVec::new());
}

pub(crate) struct NumericClosure {
    arity: usize,
    plan: FastCallablePlan,
    deps: FrozenPlanDeps,
}

pub(crate) fn compile_frozen(
    env: &Environment,
    base: &mut EnvMap,
    tracks: &std::collections::BTreeMap<String, crate::timeline::VariableTrack>,
) -> NumericClosures {
    let mut clean_env = crate::timeline::builtins::standard_environment();
    clean_env.baked_signals = env.baked_signals.clone();
    clean_env.callable_descriptors = Arc::clone(&env.callable_descriptors);
    clean_env.function_context = env.function_context.clone();

    let mut static_tracks = Vec::new();
    let plans: HashMap<_, _> =
        base.iter()
            .filter_map(|(name, value)| {
                // A registered contract can affect argument evaluation even when shadowed.
                if env.callable_descriptor(name).is_some()
                    || name
                        .strip_prefix("std::")
                        .is_some_and(|stripped| env.callable_descriptor(stripped).is_some())
                {
                    return None;
                }
                let track_value = match tracks.get(name) {
                    Some(track) if track.keyframes.len() == 1 && track.baked.is_none() => {
                        Some(track.keyframes.get(&0)?)
                    },
                    Some(_) => return None,
                    None => None,
                };
                let effective = track_value.unwrap_or(value);
                let compiled = match effective {
                    Value::Closure(params, body, captures) => {
                        let (plan, deps) =
                            compile_frozen_closure_plan(params, body, captures, &clean_env)?;
                        if !deps.caller_builtins.iter().all(|b| {
                            crate::timeline::builtins::is_standard_binding(b, base.get(*b))
                        }) || deps.caller_names.iter().any(|k| base.contains_key(k.as_str()))
                        {
                            return None;
                        }
                        NumericClosure {
                            arity: params.len(),
                            plan,
                            deps,
                        }
                    },
                    Value::UserFn { .. } if track_value.is_none() => {
                        let (arity, plan, deps) =
                            compile_frozen_user_fn_plan(effective, &clean_env)?;
                        NumericClosure { arity, plan, deps }
                    },
                    _ => return None,
                };
                if let Some(value) = track_value {
                    static_tracks.push((name.clone(), value.clone()));
                }
                Some((name.clone(), compiled))
            })
            .collect();
    // These immutable tracks would otherwise clone the closure on every frame.
    // Freeze precisely the value taken from the frame track.
    base.extend(static_tracks);
    (!plans.is_empty()).then(|| Arc::new(plans))
}

impl NumericClosure {
    pub(crate) fn is_applicable(&self, env: &Environment) -> bool {
        self.deps.caller_builtins.iter().all(|name| !env.overrides.contains_key(*name))
            && self
                .deps
                .caller_names
                .iter()
                .all(|name| !env.overrides.contains_key(name.as_str()))
            && (self.deps.module_lets.is_empty()
                || (env.runtime_inputs.as_ref().is_none_or(|inputs| {
                    self.deps.module_lets.iter().all(|name| !inputs.contains_key(name.as_str()))
                }) && self.deps.module_lets.iter().all(|name| !env.has_host_global(name))))
    }

    pub(crate) fn sample(&self, args: &[Value]) -> Option<Value> {
        // Keep type-sensitive or otherwise unsupported calls on the generic path.
        if args.len() != self.arity || args.iter().any(|arg| !matches!(arg, Value::Num(_))) {
            return None;
        }
        let mut nums = SmallVec::<[f64; 8]>::with_capacity(args.len());
        for arg in args {
            nums.push(arg.as_num());
        }
        let eval_with = |scratch: &mut SmallVec<[f64; 16]>| match &self.plan {
            FastCallablePlan::Scalar(plan) => Value::Num(plan.eval_args(&nums, scratch)),
            FastCallablePlan::Vec2(plan) => Value::Vec2(plan.eval_args(&nums, scratch)),
        };
        let out = PLAN_SCRATCH.with(|cell| {
            if let Ok(mut scratch) = cell.try_borrow_mut() {
                eval_with(&mut scratch)
            } else {
                let mut fallback = SmallVec::<[f64; 16]>::new();
                eval_with(&mut fallback)
            }
        });
        Some(out)
    }
}

pub(crate) fn try_named_call(
    env: &Environment,
    name: &str,
    args: &[(Option<String>, CompiledExpr)],
    points: Option<super::GeometryLookup<'_>>,
) -> Option<Result<Value, crate::timeline::EvalError>> {
    if args.iter().any(|(kw, _)| kw.is_some()) {
        return None;
    }
    let (plan, frozen) = named_plan(env, name, args.len())?;
    Some((|| {
        let values: SmallVec<[Value; 4]> = args
            .iter()
            .map(|(_, value)| super::evaluate_with_geometry(value, env, points))
            .collect::<Result<_, _>>()?;
        if let Some(value) = plan.sample(&values) {
            return Ok(value);
        }
        match frozen {
            Value::Closure(params, body, captures) => crate::timeline::utils::invoke_closure_value(
                params,
                body,
                captures,
                values.into_vec(),
                name,
                env,
                points,
            ),
            Value::UserFn { .. } => crate::timeline::utils::call_with_points(
                frozen.clone(),
                values.into_iter().map(|v| (None, v)).collect(),
                name,
                env,
                points,
            ),
            _ => unreachable!("named_plan only admits Closure or UserFn"),
        }
    })())
}

pub(super) fn named_plan<'a>(
    env: &'a Environment,
    name: &str,
    arity: usize,
) -> Option<(&'a NumericClosure, &'a Value)> {
    let plan = env.numeric_closures.as_ref()?.get(name)?;
    if plan.arity != arity
        || !env.let_scopes.borrow().is_empty()
        || env.bindings.iter().any(Option::is_some)
        || !plan.is_applicable(env)
    {
        return None;
    }
    let frozen = env.base.as_ref()?.get(name)?;
    if !std::ptr::eq(frozen, env.get_ref(name)?) {
        return None;
    }
    if !matches!(frozen, Value::Closure(..) | Value::UserFn { .. }) {
        return None;
    }
    Some((plan, frozen))
}
