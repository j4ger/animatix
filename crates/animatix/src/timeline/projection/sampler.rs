//! Shared closure tracks for model-space plots.

use super::{Environment, Value};
use crate::timeline::env::{CapturedEnv, FRAME_TIME_IDENT};
use crate::timeline::modifier_runtime::ir::{CompiledExpr, builtin_name};
use crate::timeline::plot::{FuncSource, FuncTransition, PlotFuncRef, flatten_blend};

pub(super) fn function_at<'a>(
    initial: &'a FuncSource,
    transitions: &'a [FuncTransition],
    time: u64,
) -> (Option<usize>, PlotFuncRef<'a>) {
    let Some((index, transition)) =
        transitions.iter().enumerate().rev().find(|(_, item)| item.start_ms <= time)
    else {
        return (Some(0), PlotFuncRef::Single(initial));
    };
    if time >= transition.end_ms {
        return (Some(index + 1), PlotFuncRef::Single(&transition.to));
    }
    let progress = transition.active_at(time).map_or(0., |sample| sample.0);
    (
        None,
        PlotFuncRef::Blended {
            from: &transition.from,
            to: &transition.to,
            progress,
        },
    )
}

pub(super) fn leaves(function: PlotFuncRef<'_>) -> Vec<(f64, &FuncSource)> {
    let mut leaves = match function {
        PlotFuncRef::Single(source) => flatten_blend(source),
        PlotFuncRef::Blended { from, to, progress } => flatten_blend(from)
            .into_iter()
            .map(|(weight, source)| (weight * (1.0 - progress), source))
            .chain(
                flatten_blend(to)
                    .into_iter()
                    .map(|(weight, source)| (weight * progress, source)),
            )
            .collect(),
        PlotFuncRef::Declaration(..) => unreachable!("model functions are stored as FuncSource"),
    };
    leaves.retain(|(weight, _)| *weight != 0.);
    leaves
}

pub(super) fn local_source(source: &FuncSource, env: Option<&Environment>) -> bool {
    input_key(source, env).is_some()
}

pub(super) type SampleCacheKey = (usize, Dependencies);

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Dependencies {
    numbers: Vec<u64>,
    helpers: Vec<(Vec<String>, CompiledExpr)>,
}

pub(super) fn cache_key(
    index: Option<usize>,
    function: &PlotFuncRef<'_>,
    env: &Environment,
) -> Option<SampleCacheKey> {
    let PlotFuncRef::Single(source) = function else {
        return None;
    };
    Some((index?, input_key(source, Some(env))?))
}

/// Numeric plot inputs follow the sampler's live-over-captured precedence.
struct SampleScope<'a> {
    env: Option<&'a Environment>,
    capture: Option<&'a CapturedEnv>,
    params: &'a [String],
    plot_bindings: &'a [&'a str],
}

impl SampleScope<'_> {
    fn local(&self, name: &str) -> bool {
        self.params.iter().any(|param| param == name) || self.plot_bindings.contains(&name)
    }

    fn binding(&self, name: &str) -> Option<&Value> {
        self.env
            .and_then(|env| env.get_ref(name))
            .or_else(|| self.capture.and_then(|capture| capture.0.get(name)))
    }

    fn gather(&self, expr: &CompiledExpr, key: &mut Dependencies) -> bool {
        match expr {
            CompiledExpr::Const(Value::Num(value)) => {
                key.numbers.push(value.to_bits());
                true
            },
            CompiledExpr::Const(Value::Bool(_) | Value::Null) => true,
            CompiledExpr::LoadEnv(name) if name == FRAME_TIME_IDENT => {
                let Some(time) = self.env.and_then(|env| env.frame_time_seconds) else {
                    return false;
                };
                key.numbers.push(time.to_bits());
                true
            },
            CompiledExpr::LoadEnv(name) if self.local(name) => true,
            CompiledExpr::LoadEnv(name) if self.env.is_some() && !name.contains('.') => {
                let Some(Value::Num(value)) = self.binding(name) else {
                    return false;
                };
                key.numbers.push(value.to_bits());
                true
            },
            CompiledExpr::CallBuiltin(builtin, items) => {
                let name = builtin_name(builtin);
                !self.local(name)
                    && ((self.env.is_none() && self.binding(name).is_none())
                        || crate::timeline::builtins::is_standard_binding(name, self.binding(name)))
                    && items.iter().all(|item| self.gather(item, key))
            },
            CompiledExpr::CallNamed(name, arguments) => self.gather_helper(name, arguments, key),
            CompiledExpr::MakeVec(items) => items.iter().all(|item| self.gather(item, key)),
            CompiledExpr::Unary(_, inner) => self.gather(inner, key),
            CompiledExpr::Binary(left, _, right) => {
                self.gather(left, key) && self.gather(right, key)
            },
            CompiledExpr::Select(condition, yes, no) => {
                self.gather(condition, key) && self.gather(yes, key) && self.gather(no, key)
            },
            _ => false,
        }
    }

    fn gather_helper(
        &self,
        name: &str,
        arguments: &[(Option<String>, CompiledExpr)],
        key: &mut Dependencies,
    ) -> bool {
        let Some(env) = self.env else { return false };
        // The cap also bounds recursion through cyclic late-bound functions.
        if key.helpers.len() >= 32
            || self.local(name)
            || env.callable_descriptor(name).is_some()
            || name
                .strip_prefix("std::")
                .is_some_and(|name| env.callable_descriptor(name).is_some())
            || arguments.iter().any(|(name, _)| name.is_some())
        {
            return false;
        }
        let Some(Value::Closure(params, body, capture)) = self.binding(name) else {
            return false;
        };
        if params.len() != arguments.len() {
            return false;
        }
        key.helpers.push((params.clone(), (**body).clone()));
        if !arguments.iter().all(|(_, argument)| self.gather(argument, key)) {
            return false;
        }

        let child = if let Some(plot_capture) = self.capture {
            let mut caller = env.clone();
            plot_capture.merge_missing_into(&mut caller);
            crate::timeline::utils::closure_environment(&caller, capture)
        } else {
            crate::timeline::utils::closure_environment(env, capture)
        };
        let plot_bindings = self
            .plot_bindings
            .iter()
            .copied()
            .filter(|name| !params.iter().any(|param| param == name))
            .collect::<smallvec::SmallVec<[&str; 2]>>();
        SampleScope {
            env: Some(&child),
            capture: None,
            params,
            plot_bindings: &plot_bindings,
        }
        .gather(body, key)
    }
}

fn input_key(source: &FuncSource, env: Option<&Environment>) -> Option<Dependencies> {
    fn source_key(source: &FuncSource, env: Option<&Environment>, key: &mut Dependencies) -> bool {
        match source {
            FuncSource::Compiled(args, body, capture) => {
                let plot_bindings =
                    args.iter().map(String::as_str).collect::<smallvec::SmallVec<[&str; 2]>>();
                SampleScope {
                    env,
                    capture: Some(capture),
                    params: &[],
                    plot_bindings: &plot_bindings,
                }
                .gather(body, key)
            },
            FuncSource::Blend {
                from,
                to,
                frozen_progress,
            } => {
                (*frozen_progress == 1.0 || source_key(from, env, key))
                    && (*frozen_progress == 0.0 || source_key(to, env, key))
            },
        }
    }
    if env.is_some_and(|env| {
        !env.let_scopes.borrow().is_empty() || env.bindings.iter().any(Option::is_some)
    }) {
        return None;
    }
    let mut key = Dependencies::default();
    source_key(source, env, &mut key).then_some(key)
}
