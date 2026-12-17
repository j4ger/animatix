//! Pre-sampled parametric `PlotCurve` cache and O(log N) domain slicing.
//!
//! When a parametric curve's `func` depends only on its parameter `s` and
//! time-invariant values (constants or baked `evolve` `pub state` signals),
//! we adaptively sample `(s_i, pt_i)` once over `[domain_start, domain_end]`
//! and slice `[d_start, d_end]` on each frame in O(log N) with linear endpoint
//! interpolation so the trail tip aligns with `t` even under non-uniform speed.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::renderer::types::VelloPath;
use crate::timeline::Value;
use crate::timeline::env::Environment;
use crate::timeline::evolve::BakedTrackState;
use crate::timeline::modifier_runtime::ir::CompiledExpr;

use super::adaptive::{CurvePathBuilder, PlotScreenTransform, PointSink, base_subdivision_depth};
use super::procedural::{ProceduralPlot, make_curve_vello_path};
use super::{PlotFuncRef, eval_vec2};

/// Pre-sampled screen-space points paired with strictly non-decreasing parameter values `s_i`.
#[derive(Clone, Debug)]
pub struct PreSampledParametricCurve {
    /// Start of the pre-sampled parameter domain.
    pub domain_start: f64,
    /// End of the pre-sampled parameter domain.
    pub domain_end: f64,
    /// Ordered `(s_i, screen_point)` samples. NaN coordinates mark curve breaks.
    pub samples: Vec<(f64, kurbo::Point)>,
}

impl PreSampledParametricCurve {
    /// Whether this pre-sampled curve covers the requested slice `[d_start, d_end]`.
    pub fn covers(&self, d_start: f64, d_end: f64) -> bool {
        d_start >= self.domain_start - 1e-12 && d_end <= self.domain_end + 1e-12
    }

    /// Interpolate the screen-space point at parameter `target_s` in O(log N).
    pub fn interpolate_at(&self, target_s: f64) -> kurbo::Point {
        let len = self.samples.len();
        if len == 0 {
            return kurbo::Point::new(f64::NAN, f64::NAN);
        }
        let idx = self.samples.partition_point(|(s, _)| *s < target_s);
        if idx == 0 {
            return self.samples[0].1;
        }
        if idx >= len {
            return self.samples[len - 1].1;
        }
        let (s1, p1) = self.samples[idx];
        if (s1 - target_s).abs() <= 1e-12 {
            return p1;
        }
        let (s0, p0) = self.samples[idx - 1];
        if p0.x.is_nan() || p0.y.is_nan() || p1.x.is_nan() || p1.y.is_nan() {
            return kurbo::Point::new(f64::NAN, f64::NAN);
        }
        let denom = s1 - s0;
        if denom <= 1e-15 {
            return p1;
        }
        let alpha = ((target_s - s0) / denom).clamp(0.0, 1.0);
        kurbo::Point::new(p0.x + (p1.x - p0.x) * alpha, p0.y + (p1.y - p0.y) * alpha)
    }

    /// Slice `[d_start, d_end]` into a stroked `VelloPath` in O(log N + K).
    pub fn slice_to_paths(
        &self,
        d_start: f64,
        d_end: f64,
        stroke_width: f32,
        stroke_color: [f32; 4],
    ) -> Vec<VelloPath> {
        if !d_start.is_finite() || !d_end.is_finite() || d_end <= d_start || self.samples.is_empty()
        {
            return Vec::new();
        }
        let lo = d_start.max(self.domain_start);
        let hi = d_end.min(self.domain_end);
        if hi <= lo {
            return Vec::new();
        }

        let mut builder = CurvePathBuilder::new();
        builder.push(self.interpolate_at(lo));

        let first_inside = self.samples.partition_point(|(s, _)| *s <= lo);
        let last_inside = self.samples.partition_point(|(s, _)| *s < hi);
        for &(_, pt) in &self.samples[first_inside..last_inside] {
            builder.push(pt);
        }

        builder.push(self.interpolate_at(hi));

        let path = builder.path;
        if path.elements().is_empty() {
            return Vec::new();
        }
        vec![make_curve_vello_path(Arc::new(path), stroke_width, stroke_color)]
    }
}

/// Adaptively pre-sample a frame-invariant parametric curve across `[domain_start, domain_end]`.
pub fn build_presampled_parametric_curve(
    plot: &ProceduralPlot,
    env: &Environment,
    domain_start: f64,
    domain_end: f64,
) -> PreSampledParametricCurve {
    if !domain_start.is_finite() || !domain_end.is_finite() || domain_end <= domain_start {
        return PreSampledParametricCurve {
            domain_start,
            domain_end,
            samples: Vec::new(),
        };
    }

    let arg_name = plot.func_args.first().map(String::as_str).unwrap_or("s");
    let func_ref =
        PlotFuncRef::Declaration(&plot.func_args, &plot.func_body, &plot.extra_captures);
    let transform =
        PlotScreenTransform::new(&plot.p_x_domain, &plot.p_y_domain, &plot.p_size, &plot.padding);
    let min_depth = base_subdivision_depth(plot.resolution, plot.max_depth);

    let mut local_env = env.clone();
    for (name, val) in &plot.params {
        if local_env.get(name).is_none() {
            local_env.set(name, Value::Num(*val));
        }
    }

    let mut from_cache = HashMap::<u64, Value>::new();
    let mut to_cache = HashMap::<u64, Value>::new();

    let mut eval = |s: f64| {
        eval_vec2(
            &func_ref,
            &mut local_env,
            arg_name,
            s,
            &mut from_cache,
            &mut to_cache,
        )
    };

    let [x0, y0] = eval(domain_start);
    let [x1, y1] = eval(domain_end);
    let p0 = transform.map_point(x0, y0);
    let p1 = transform.map_point(x1, y1);

    let mut samples = Vec::with_capacity(plot.resolution.max(16) + 2);
    samples.push((domain_start, p0));

    sample_recursive_parametric_with_param(
        domain_start,
        domain_end,
        p0,
        p1,
        0,
        plot.max_depth,
        min_depth,
        plot.tolerance,
        &transform,
        &mut samples,
        &mut eval,
    );

    PreSampledParametricCurve {
        domain_start,
        domain_end,
        samples,
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_recursive_parametric_with_param<F: FnMut(f64) -> [f64; 2]>(
    min_t: f64,
    max_t: f64,
    p0: kurbo::Point,
    p1: kurbo::Point,
    depth: usize,
    max_depth: usize,
    min_depth: usize,
    tolerance: f64,
    transform: &PlotScreenTransform,
    samples: &mut Vec<(f64, kurbo::Point)>,
    eval: &mut F,
) {
    let dist_sq_jump = (p1.x - p0.x).powi(2) + (p1.y - p0.y).powi(2);
    if dist_sq_jump > transform.jump_dist_sq {
        let mid_t = (min_t + max_t) * 0.5;
        samples.push((mid_t, kurbo::Point::new(f64::NAN, f64::NAN)));
        samples.push((max_t, p1));
        return;
    }

    if depth >= max_depth {
        samples.push((max_t, p1));
        return;
    }

    let mid_t = (min_t + max_t) * 0.5;
    let [math_x, math_y] = eval(mid_t);
    if math_x.is_nan() || math_y.is_nan() {
        samples.push((mid_t, kurbo::Point::new(f64::NAN, f64::NAN)));
        samples.push((max_t, p1));
        return;
    }

    let p_mid = transform.map_point(math_x, math_y);
    let expected_mid_x = (p0.x + p1.x) * 0.5;
    let expected_mid_y = (p0.y + p1.y) * 0.5;
    let dist_sq = (p_mid.x - expected_mid_x).powi(2) + (p_mid.y - expected_mid_y).powi(2);

    if dist_sq > tolerance || depth < min_depth || p_mid.x.is_nan() || p_mid.y.is_nan() {
        sample_recursive_parametric_with_param(
            min_t,
            mid_t,
            p0,
            p_mid,
            depth + 1,
            max_depth,
            min_depth,
            tolerance,
            transform,
            samples,
            eval,
        );
        sample_recursive_parametric_with_param(
            mid_t,
            max_t,
            p_mid,
            p1,
            depth + 1,
            max_depth,
            min_depth,
            tolerance,
            transform,
            samples,
            eval,
        );
    } else {
        samples.push((max_t, p1));
    }
}

/// Returns `true` if `expr` reads a frame-varying variable (such as `t` or a
/// `frame_written_vars` binding). Calling an `evolve` `pub state` signal as
/// `state_var(s)` is time-invariant (depends only on its argument `s`), so only
/// its argument expressions are inspected.
pub fn expr_reads_frame_var(
    expr: &CompiledExpr,
    func_args: &[String],
    frame_written_vars: &HashSet<String>,
    baked_signals: Option<&HashMap<String, BakedTrackState>>,
) -> bool {
    let is_frame_name = |name: &str| {
        !func_args.iter().any(|arg| arg == name)
            && (name == "t" || frame_written_vars.contains(name))
    };
    let recur = |child: &CompiledExpr| {
        expr_reads_frame_var(child, func_args, frame_written_vars, baked_signals)
    };

    match expr {
        CompiledExpr::LoadEnv(id) | CompiledExpr::ModifierLocal(_, id) => is_frame_name(id),
        CompiledExpr::AnchorLookup { .. } => true,
        CompiledExpr::Field(base, _) => recur(base),
        CompiledExpr::MakeVec(items) | CompiledExpr::MakeList(items) => items.iter().any(recur),
        CompiledExpr::Unary(_, inner) => recur(inner),
        CompiledExpr::Binary(left, _, right) => recur(left) || recur(right),
        CompiledExpr::Select(cond, then_expr, else_expr) => {
            recur(cond) || recur(then_expr) || recur(else_expr)
        },
        CompiledExpr::CallBuiltin(_, args) => args.iter().any(recur),
        CompiledExpr::CallNamed(callee, args) => {
            let callee_is_baked = baked_signals.is_some_and(|m| m.contains_key(callee));
            (!callee_is_baked && is_frame_name(callee))
                || args.iter().any(|(_, arg)| recur(arg))
        },
        CompiledExpr::CallMember(receiver, _, args) => {
            recur(receiver) || args.iter().any(|(_, arg)| recur(arg))
        },
        CompiledExpr::CallValue(callee, args) => {
            recur(callee) || args.iter().any(|(_, arg)| recur(arg))
        },
        CompiledExpr::Index(container, index) => recur(container) || recur(index),
        CompiledExpr::Closure(params, body) => {
            let mut shadowed = func_args.to_vec();
            shadowed.extend(params.iter().cloned());
            expr_reads_frame_var(body, &shadowed, frame_written_vars, baked_signals)
        },
        CompiledExpr::PropRef { .. } => true,
        CompiledExpr::LetChain(bindings, tail) => {
            let mut shadowed = func_args.to_vec();
            for (name, val) in bindings {
                if expr_reads_frame_var(val, &shadowed, frame_written_vars, baked_signals) {
                    return true;
                }
                shadowed.push(name.clone());
            }
            expr_reads_frame_var(tail, &shadowed, frame_written_vars, baked_signals)
        },
        CompiledExpr::Construct(_, fields) => fields.iter().any(|(_, val)| recur(val)),
        CompiledExpr::Const(_)
        | CompiledExpr::Timeline(_)
        | CompiledExpr::SequencePlan(_)
        | CompiledExpr::StaggerPlan { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_interpolates_endpoints_accurately_under_non_uniform_speed() {
        // Quadratic speed curve: x(s) = s^2, y(s) = 0 on [0, 4] with fine samples.
        let n = 400;
        let samples: Vec<(f64, kurbo::Point)> = (0..=n)
            .map(|i| {
                let s = 4.0 * (i as f64) / (n as f64);
                (s, kurbo::Point::new(s * s * 10.0, 50.0))
            })
            .collect();
        let curve = PreSampledParametricCurve {
            domain_start: 0.0,
            domain_end: 4.0,
            samples,
        };

        let paths = curve.slice_to_paths(0.75, 2.345, 2.0, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(paths.len(), 1);
        let elems = paths[0].path.elements();
        assert!(elems.len() >= 2);
        let kurbo::PathEl::MoveTo(start_pt) = elems[0] else {
            panic!("expected MoveTo");
        };
        let kurbo::PathEl::LineTo(end_pt) = elems[elems.len() - 1] else {
            panic!("expected LineTo");
        };
        assert!((start_pt.x - 0.75 * 0.75 * 10.0).abs() < 1e-2);
        assert!((end_pt.x - 2.345 * 2.345 * 10.0).abs() < 1e-2);
    }

    #[test]
    fn slice_returns_empty_for_zero_width_or_inverted_domain() {
        let curve = PreSampledParametricCurve {
            domain_start: 0.0,
            domain_end: 2.0,
            samples: vec![
                (0.0, kurbo::Point::new(0.0, 0.0)),
                (2.0, kurbo::Point::new(100.0, 0.0)),
            ],
        };
        assert!(curve.slice_to_paths(0.0, 0.0, 2.0, [1.0; 4]).is_empty());
        assert!(curve.slice_to_paths(1.5, 1.0, 2.0, [1.0; 4]).is_empty());
    }
}
