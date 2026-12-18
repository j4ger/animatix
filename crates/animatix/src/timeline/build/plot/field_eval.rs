//! Scalar and vector field evaluation helpers, compiled fast paths, and data
//! range samplers for `Heatmap`, `ContourSet`, and `VectorField`.

use std::sync::Arc;

use smallvec::SmallVec;

use super::*;
use crate::timeline::evolve::BakedSeries;
use crate::timeline::modifier_runtime::ir::numeric_closure::{
    FastScalarPlan, compile_fast_scalar_plan_2,
};
use crate::timeline::modifier_runtime::ir::{CompiledExpr, evaluate_compiled_expr};
use crate::timeline::plot::{FuncSource, flatten_blend};

pub(super) fn math_to_screen(
    x: f64,
    y: f64,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    full_size: [f64; 2],
) -> (f64, f64) {
    let sx =
        -(full_size[0] / 2.0) + full_size[0] * ((x - x_domain[0]) / (x_domain[1] - x_domain[0]));
    let sy =
        (full_size[1] / 2.0) - full_size[1] * ((y - y_domain[0]) / (y_domain[1] - y_domain[0]));
    (sx, sy)
}

/// Evaluate a scalar field `FuncSource` at `(x, y)`.
pub(super) fn eval_scalar_field_source(
    source: &FuncSource,
    env: &mut Environment,
    x: f64,
    y: f64,
) -> f64 {
    match source {
        FuncSource::Compiled(args, body, captures) => {
            let x_name = args.first().map(String::as_str).unwrap_or("x");
            let y_name = args.get(1).map(String::as_str).unwrap_or("y");
            let inserted = captures.merge_missing_into(env);
            env.set_binding(x_name, Value::Num(x));
            env.set_binding(y_name, Value::Num(y));
            let result = evaluate_compiled_expr(body, env).unwrap_or(Value::Num(f64::NAN)).as_num();
            env.clear_bindings();
            for key in inserted {
                env.overrides.remove(&key);
                env.mark_mutated();
            }
            result
        },
        FuncSource::Blend { .. } => {
            let flat = flatten_blend(source);
            let mut sum = 0.0;
            for (weight, src) in flat {
                sum += weight * eval_scalar_field_source(src, env, x, y);
            }
            sum
        },
    }
}

/// Evaluate a vector field `FuncSource` at `(x, y)`, returning `(dx, dy)`.
pub(super) fn eval_vec2_field_source(
    source: &FuncSource,
    env: &mut Environment,
    x: f64,
    y: f64,
) -> [f64; 2] {
    match source {
        FuncSource::Compiled(args, body, captures) => {
            let x_name = args.first().map(String::as_str).unwrap_or("x");
            let y_name = args.get(1).map(String::as_str).unwrap_or("y");
            let inserted = captures.merge_missing_into(env);
            env.set_binding(x_name, Value::Num(x));
            env.set_binding(y_name, Value::Num(y));
            let result = match evaluate_compiled_expr(body, env).unwrap_or(Value::Vec2([0.0, 0.0]))
            {
                Value::Vec2(v) => v,
                Value::Num(n) => [n, 0.0],
                _ => [0.0, 0.0],
            };
            env.clear_bindings();
            for key in inserted {
                env.overrides.remove(&key);
                env.mark_mutated();
            }
            result
        },
        FuncSource::Blend { .. } => {
            let flat = flatten_blend(source);
            let mut sum_x = 0.0;
            let mut sum_y = 0.0;
            for (weight, src) in flat {
                let [vx, vy] = eval_vec2_field_source(src, env, x, y);
                sum_x += weight * vx;
                sum_y += weight * vy;
            }
            [sum_x, sum_y]
        },
    }
}

/// A blend-flattened scalar field compiled to unboxed `FastScalarPlan` leaves.
pub(super) struct FastScalarField {
    leaves: Vec<(f64, FastScalarPlan)>,
    scratch: SmallVec<[f64; 16]>,
}

impl FastScalarField {
    pub(super) fn compile(source: &FuncSource, env: &Environment) -> Option<Self> {
        let flat = flatten_blend(source);
        let mut leaves = Vec::with_capacity(flat.len());
        for (weight, leaf) in flat {
            let FuncSource::Compiled(args, body, captures) = leaf else {
                return None;
            };
            let x_name = args.first().map(String::as_str).unwrap_or("x");
            let y_name = args.get(1).map(String::as_str).unwrap_or("y");
            let plan = compile_fast_scalar_plan_2(body, x_name, y_name, env, Some(captures))?;
            leaves.push((weight, plan));
        }
        Some(Self {
            leaves,
            scratch: SmallVec::new(),
        })
    }

    pub(super) fn append_fingerprint(
        &self,
        out: &mut Vec<u64>,
        pinned: &mut Vec<Arc<BakedSeries>>,
    ) {
        out.push(self.leaves.len() as u64);
        for (weight, plan) in &self.leaves {
            out.push(weight.to_bits());
            plan.append_fingerprint(out, pinned);
        }
    }

    #[inline]
    pub(super) fn eval(&mut self, x: f64, y: f64) -> f64 {
        let mut sum = 0.0;
        for (weight, plan) in &self.leaves {
            sum += *weight * plan.eval_2(x, y, &mut self.scratch);
        }
        sum
    }

    #[inline]
    pub(super) fn eval_batch4(
        &mut self,
        xs: [f64; 4],
        ys: [f64; 4],
        scratch: &mut SmallVec<[f64; 64]>,
    ) -> [f64; 4] {
        let mut sum = [0.0; 4];
        for (weight, plan) in &self.leaves {
            let vals = plan.eval_2_batch4(xs, ys, scratch);
            for i in 0..4 {
                sum[i] += *weight * vals[i];
            }
        }
        sum
    }
}

fn compile_vec2_plans(
    body: &CompiledExpr,
    x_name: &str,
    y_name: &str,
    env: &Environment,
    captures: &crate::timeline::env::CapturedEnv,
) -> Option<(FastScalarPlan, FastScalarPlan)> {
    if let CompiledExpr::MakeVec(items) = body {
        if items.len() != 2 {
            return None;
        }
        let x_plan = compile_fast_scalar_plan_2(&items[0], x_name, y_name, env, Some(captures))?;
        let y_plan = compile_fast_scalar_plan_2(&items[1], x_name, y_name, env, Some(captures))?;
        return Some((x_plan, y_plan));
    }

    // Reject Vec3-returning expressions so they stay on the slow path (`_ => [0.0, 0.0]`).
    let z_expr = CompiledExpr::Field(Box::new(body.clone()), "z".to_string());
    if compile_fast_scalar_plan_2(&z_expr, x_name, y_name, env, Some(captures)).is_some() {
        return None;
    }

    let x_expr = CompiledExpr::Field(Box::new(body.clone()), "x".to_string());
    let y_expr = CompiledExpr::Field(Box::new(body.clone()), "y".to_string());
    let x_plan = compile_fast_scalar_plan_2(&x_expr, x_name, y_name, env, Some(captures))?;
    let y_plan = compile_fast_scalar_plan_2(&y_expr, x_name, y_name, env, Some(captures))?;
    Some((x_plan, y_plan))
}

/// A blend-flattened vector field compiled to unboxed `FastScalarPlan` leaves.
pub(super) struct FastVectorField {
    leaves: Vec<FastVectorLeaf>,
    scratch: SmallVec<[f64; 16]>,
}

struct FastVectorLeaf {
    weight: f64,
    x_plan: FastScalarPlan,
    y_plan: FastScalarPlan,
}

impl FastVectorField {
    pub(super) fn compile(source: &FuncSource, env: &Environment) -> Option<Self> {
        let flat = flatten_blend(source);
        let mut leaves = Vec::with_capacity(flat.len());
        for (weight, leaf) in flat {
            let FuncSource::Compiled(args, body, captures) = leaf else {
                return None;
            };
            let x_name = args.first().map(String::as_str).unwrap_or("x");
            let y_name = args.get(1).map(String::as_str).unwrap_or("y");
            let (x_plan, y_plan) = compile_vec2_plans(body, x_name, y_name, env, captures)?;
            leaves.push(FastVectorLeaf {
                weight,
                x_plan,
                y_plan,
            });
        }
        Some(Self {
            leaves,
            scratch: SmallVec::new(),
        })
    }

    #[inline]
    pub(super) fn eval(&mut self, x: f64, y: f64) -> [f64; 2] {
        let mut sum_x = 0.0;
        let mut sum_y = 0.0;
        for leaf in &self.leaves {
            sum_x += leaf.weight * leaf.x_plan.eval_2(x, y, &mut self.scratch);
            sum_y += leaf.weight * leaf.y_plan.eval_2(x, y, &mut self.scratch);
        }
        [sum_x, sum_y]
    }
}

/// Sample the finite `[min, max]` scalar range of a `Heatmap` field.
pub(crate) fn sample_heatmap_data_range(
    env: &mut Environment,
    source: &FuncSource,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    resolution: usize,
) -> Option<[f64; 2]> {
    let res = resolution.max(2);
    let x_step = (x_domain[1] - x_domain[0]) / res as f64;
    let y_step = (y_domain[1] - y_domain[0]) / res as f64;
    let mut min_val = f64::INFINITY;
    let mut max_val = f64::NEG_INFINITY;
    let mut fast = FastScalarField::compile(source, env);

    crate::timeline::utils::disable_eval_cache();
    for yi in 0..res {
        for xi in 0..res {
            let math_x = x_domain[0] + (xi as f64 + 0.5) * x_step;
            let math_y = y_domain[0] + (yi as f64 + 0.5) * y_step;
            let val = match fast.as_mut() {
                Some(field) => field.eval(math_x, math_y),
                None => eval_scalar_field_source(source, env, math_x, math_y),
            };
            if val.is_finite() {
                min_val = min_val.min(val);
                max_val = max_val.max(val);
            }
        }
    }
    crate::timeline::utils::enable_eval_cache();

    (min_val.is_finite() && max_val.is_finite()).then_some([min_val, max_val])
}

/// Compute the finite `[min, max]` level range of a `ContourSet`.
pub(crate) fn sample_contour_data_range(levels: &[f64]) -> Option<[f64; 2]> {
    let mut min_val = f64::INFINITY;
    let mut max_val = f64::NEG_INFINITY;
    for &lvl in levels {
        if lvl.is_finite() {
            min_val = min_val.min(lvl);
            max_val = max_val.max(lvl);
        }
    }
    (min_val.is_finite() && max_val.is_finite()).then_some([min_val, max_val])
}

/// Sample the finite `[min, max]` magnitude range of a `VectorField`.
pub(crate) fn sample_vector_field_data_range(
    env: &mut Environment,
    source: &FuncSource,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    density: usize,
) -> Option<[f64; 2]> {
    let grid = density.max(2);
    let dx_domain = x_domain[1] - x_domain[0];
    let dy_domain = y_domain[1] - y_domain[0];
    let mut min_mag = f64::INFINITY;
    let mut max_mag = f64::NEG_INFINITY;
    let mut fast = FastVectorField::compile(source, env);

    for yi in 0..grid {
        for xi in 0..grid {
            let x_frac = (xi as f64 + 0.5) / grid as f64;
            let y_frac = (yi as f64 + 0.5) / grid as f64;
            let math_x = x_domain[0] + x_frac * dx_domain;
            let math_y = y_domain[0] + y_frac * dy_domain;
            let [dx, dy] = match fast.as_mut() {
                Some(field) => field.eval(math_x, math_y),
                None => eval_vec2_field_source(source, env, math_x, math_y),
            };
            let mag = (dx * dx + dy * dy).sqrt();
            if mag.is_finite() {
                min_mag = min_mag.min(mag);
                max_mag = max_mag.max(mag);
            }
        }
    }

    (min_mag.is_finite() && max_mag.is_finite()).then_some([min_mag, max_mag])
}
