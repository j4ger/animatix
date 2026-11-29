//! Shared closure tracks for model-space plots.

use super::{Environment, Value};
use crate::timeline::env::{CapturedEnv, FRAME_TIME_IDENT};
use crate::timeline::modifier_runtime::ir::{CompiledExpr, fast_scalar_intrinsics_are_standard};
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

pub(super) type SampleCacheKey = (usize, Vec<u64>);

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

/// Track numeric values read outside the parameter list. A camera-only change
/// can reuse model samples, while an animated capture invalidates them.
fn input_key(source: &FuncSource, env: Option<&Environment>) -> Option<Vec<u64>> {
    fn gather(
        expr: &CompiledExpr,
        args: &[String],
        capture: &CapturedEnv,
        env: Option<&Environment>,
        key: &mut Vec<u64>,
    ) -> bool {
        match expr {
            CompiledExpr::Const(_) => true,
            CompiledExpr::LoadEnv(name) => {
                if name != FRAME_TIME_IDENT && args.contains(name) {
                    return true;
                }
                let Some(env) = env else { return false };
                let value = if name == FRAME_TIME_IDENT {
                    env.frame_time_seconds.map(Value::Num)
                } else if !name.contains('.') {
                    env.get(name).or_else(|| capture.0.get(name).cloned())
                } else {
                    None
                };
                let Some(Value::Num(value)) = value else {
                    return false;
                };
                key.push(value.to_bits());
                true
            },
            CompiledExpr::CallBuiltin(_, items) | CompiledExpr::MakeVec(items) => {
                items.iter().all(|expr| gather(expr, args, capture, env, key))
            },
            CompiledExpr::Unary(_, expr) => gather(expr, args, capture, env, key),
            CompiledExpr::Binary(left, _, right) => {
                gather(left, args, capture, env, key) && gather(right, args, capture, env, key)
            },
            CompiledExpr::Select(condition, yes, no) => {
                gather(condition, args, capture, env, key)
                    && gather(yes, args, capture, env, key)
                    && gather(no, args, capture, env, key)
            },
            _ => false,
        }
    }
    fn source_key(source: &FuncSource, env: Option<&Environment>, key: &mut Vec<u64>) -> bool {
        match source {
            FuncSource::Compiled(args, body, capture) => {
                gather(body, args, capture, env, key)
                    && env.is_none_or(|env| fast_scalar_intrinsics_are_standard(body, env))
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
    let mut key = Vec::new();
    source_key(source, env, &mut key).then_some(key)
}
