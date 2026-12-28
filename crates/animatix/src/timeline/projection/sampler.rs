//! Shared closure tracks for model-space plots.

use super::{Easing, Environment, Value};
use crate::ast::{CallArgument, Expr, UnaryOp};
use crate::timeline::env::{CapturedEnv, FRAME_TIME_IDENT};
use crate::timeline::plot::{
    FuncBlendMode, FuncSource, FuncTransition, PlotFuncRef, flatten_blend,
};

/// Shared animated closure track for model-space curves and surfaces.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct FuncTrack {
    pub(super) initial: FuncSource,
    transitions: Vec<FuncTransition>,
}

impl FuncTrack {
    pub(super) fn new(initial: FuncSource) -> Self {
        Self {
            initial,
            transitions: Vec::new(),
        }
    }

    pub(super) fn assign(&mut self, to: FuncSource, start: u64, end: u64, easing: Easing) {
        let from = self.at(start).1.to_func_source();
        self.transitions.retain(|tr| tr.start_ms < start);
        self.transitions.push(FuncTransition::new(
            start,
            end,
            easing,
            from,
            to,
            FuncBlendMode::Output,
        ));
    }

    pub(super) fn at(&self, time: u64) -> (Option<usize>, PlotFuncRef<'_>) {
        function_at(&self.initial, &self.transitions, time)
    }

    pub(super) fn animated(&self) -> bool {
        !self.transitions.is_empty() || !local_source(&self.initial, None)
    }

    pub(super) fn freeze(&mut self, time: u64) {
        self.initial = self.at(time).1.to_func_source();
        self.transitions.clear();
    }

    pub(super) fn latest(&self) -> Option<u64> {
        self.transitions.iter().map(|tr| tr.end_ms).max()
    }
}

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
    helpers: Vec<(Vec<String>, Expr)>,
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

    fn gather(&self, expr: &Expr, key: &mut Dependencies) -> bool {
        match expr {
            Expr::Num(value) | Expr::Duration(value) => {
                key.numbers.push(value.to_bits());
                true
            },
            Expr::Percent(value) => {
                key.numbers.push((value / 100.0).to_bits());
                true
            },
            Expr::Angle(value) => {
                key.numbers.push(value.to_radians().to_bits());
                true
            },
            Expr::Bool(_) | Expr::Null => true,
            Expr::Ident(name) if name == FRAME_TIME_IDENT => {
                let Some(time) = self.env.and_then(|env| env.frame_time_seconds) else {
                    return false;
                };
                key.numbers.push(time.to_bits());
                true
            },
            Expr::Ident(name) if self.local(name) => true,
            Expr::Ident(name) if self.env.is_some() => {
                let Some(Value::Num(value)) = self.binding(name) else {
                    return false;
                };
                key.numbers.push(value.to_bits());
                true
            },
            Expr::Call(callee, arguments) => {
                let Some(name) = static_callee_name(callee) else {
                    return false;
                };
                let unqualified = name.strip_prefix("std::").unwrap_or(&name);
                if arguments.iter().all(|a| !a.is_named()) && is_pure_sampler_builtin(unqualified) {
                    let canonical = if unqualified == "log" {
                        "ln"
                    } else {
                        unqualified
                    };
                    return !self.local(canonical)
                        && ((self.env.is_none() && self.binding(canonical).is_none())
                            || crate::timeline::builtins::is_standard_binding(
                                canonical,
                                self.binding(canonical),
                            ))
                        && arguments.iter().all(|arg| self.gather(&arg.value, key));
                }
                self.gather_helper(&name, arguments, key)
            },
            Expr::Tuple(items) => items.iter().all(|item| self.gather(item, key)),
            Expr::Unary(op, inner) => *op != UnaryOp::Ref && self.gather(inner, key),
            Expr::Binary(left, _, right) => self.gather(left, key) && self.gather(right, key),
            Expr::Conditional(condition, yes, no) => {
                self.gather(condition, key) && self.gather(yes, key) && self.gather(no, key)
            },
            _ => false,
        }
    }

    fn gather_helper(
        &self,
        name: &str,
        arguments: &[CallArgument],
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
            || arguments.iter().any(CallArgument::is_named)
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
        if !arguments.iter().all(|arg| self.gather(&arg.value, key)) {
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

fn static_callee_name(callee: &Expr) -> Option<String> {
    match callee {
        Expr::Ident(name) => Some(name.clone()),
        Expr::QualifiedPath(parts) => Some(parts.join("::")),
        _ => None,
    }
}

fn is_pure_sampler_builtin(name: &str) -> bool {
    animatix_core::builtins::scalar::builtin_caps(name)
        .contains(animatix_core::builtins::scalar::BuiltinCaps::SAMPLER_SAFE)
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
