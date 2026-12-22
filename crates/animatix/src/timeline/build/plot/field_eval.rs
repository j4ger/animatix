//! Scalar and vector field evaluation helpers, compiled fast paths, and data
//! range samplers for `Heatmap`, `ContourSet`, and `VectorField`.

use std::sync::Arc;

use smallvec::SmallVec;

use super::*;
use crate::timeline::compiler::HirTy;
use crate::timeline::evolve::BakedSeries;
use crate::timeline::plot::vm_compile::{append_program_fingerprint, compile_plot_program_2};
use crate::timeline::plot::{FuncSource, flatten_blend};
use crate::timeline::utils::evaluate_expr;
use crate::timeline::vm::CompiledProgram;

pub(super) fn math_to_screen(
    x: f64,
    y: f64,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    full_size: [f64; 2],
) -> (f64, f64) {
    let x_span = x_domain[1] - x_domain[0];
    let y_span = y_domain[1] - y_domain[0];
    let norm_x = if x_span.abs() <= f64::EPSILON || !x_span.is_finite() {
        0.5
    } else {
        (x - x_domain[0]) / x_span
    };
    let norm_y = if y_span.abs() <= f64::EPSILON || !y_span.is_finite() {
        0.5
    } else {
        (y - y_domain[0]) / y_span
    };
    let sx = -(full_size[0] / 2.0) + full_size[0] * norm_x;
    let sy = (full_size[1] / 2.0) - full_size[1] * norm_y;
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
            let result = evaluate_expr(body, env).unwrap_or(Value::Num(f64::NAN)).as_num();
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
            let result = match evaluate_expr(body, env).unwrap_or(Value::Vec2([0.0, 0.0])) {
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

/// A blend-flattened scalar field compiled to dual-rail [`CompiledProgram`] leaves.
#[derive(Clone)]
pub(super) struct FastScalarField {
    leaves: Vec<(f64, Arc<CompiledProgram>)>,
    scratch: SmallVec<[f64; 32]>,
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
            let prog =
                compile_plot_program_2(body, x_name, y_name, HirTy::Scalar, env, Some(captures))?;
            leaves.push((weight, prog));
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
        for (weight, prog) in &self.leaves {
            out.push(weight.to_bits());
            append_program_fingerprint(prog, out, pinned);
        }
    }

    #[inline]
    pub(super) fn eval(&mut self, x: f64, y: f64) -> f64 {
        let mut sum = 0.0;
        for (weight, prog) in &self.leaves {
            sum += *weight * prog.eval_scalar_2(x, y, &mut self.scratch);
        }
        sum
    }

    #[inline]
    pub(super) fn eval_batch4(
        &mut self,
        xs: [f64; 4],
        ys: [f64; 4],
        scratch4: &mut SmallVec<[[f64; 4]; 32]>,
    ) -> [f64; 4] {
        let mut sum = [0.0; 4];
        for (weight, prog) in &self.leaves {
            let vals = if prog.supports_batch4 {
                prog.eval_2_batch4(xs, ys, scratch4)
            } else {
                [
                    prog.eval_scalar_2(xs[0], ys[0], &mut self.scratch),
                    prog.eval_scalar_2(xs[1], ys[1], &mut self.scratch),
                    prog.eval_scalar_2(xs[2], ys[2], &mut self.scratch),
                    prog.eval_scalar_2(xs[3], ys[3], &mut self.scratch),
                ]
            };
            for i in 0..4 {
                sum[i] += *weight * vals[i];
            }
        }
        sum
    }
}

/// A blend-flattened vector field compiled to dual-rail `Vec2` [`CompiledProgram`] leaves.
pub(super) struct FastVectorField {
    leaves: Vec<(f64, Arc<CompiledProgram>)>,
    scratch: SmallVec<[f64; 32]>,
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
            let prog =
                compile_plot_program_2(body, x_name, y_name, HirTy::Vec2, env, Some(captures))?;
            leaves.push((weight, prog));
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
        for (weight, prog) in &self.leaves {
            let [vx, vy] = prog.eval_vec2_2(x, y, &mut self.scratch);
            sum_x += *weight * vx;
            sum_y += *weight * vy;
        }
        [sum_x, sum_y]
    }

    #[inline]
    pub(super) fn eval_batch4(
        &mut self,
        xs: [f64; 4],
        ys: [f64; 4],
        scratch4: &mut SmallVec<[[f64; 4]; 32]>,
    ) -> [[f64; 2]; 4] {
        let mut sum = [[0.0; 2]; 4];
        for (weight, prog) in &self.leaves {
            let vals = if prog.supports_batch4 {
                prog.eval_vec2_2_batch4(xs, ys, scratch4)
            } else {
                [
                    prog.eval_vec2_2(xs[0], ys[0], &mut self.scratch),
                    prog.eval_vec2_2(xs[1], ys[1], &mut self.scratch),
                    prog.eval_vec2_2(xs[2], ys[2], &mut self.scratch),
                    prog.eval_vec2_2(xs[3], ys[3], &mut self.scratch),
                ]
            };
            for i in 0..4 {
                sum[i][0] += *weight * vals[i][0];
                sum[i][1] += *weight * vals[i][1];
            }
        }
        sum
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
    if let Some(field) = fast.as_mut() {
        let mut scratch4 = SmallVec::<[[f64; 4]; 32]>::new();
        for yi in 0..res {
            let math_y = y_domain[0] + (yi as f64 + 0.5) * y_step;
            let ys = [math_y; 4];
            let mut xi = 0;
            while xi < res {
                let count = (res - xi).min(4);
                let xs = std::array::from_fn(|lane| {
                    x_domain[0] + ((xi + lane.min(count - 1)) as f64 + 0.5) * x_step
                });
                let vals = field.eval_batch4(xs, ys, &mut scratch4);
                for &val in &vals[..count] {
                    if val.is_finite() {
                        min_val = min_val.min(val);
                        max_val = max_val.max(val);
                    }
                }
                xi += 4;
            }
        }
    } else {
        for yi in 0..res {
            let math_y = y_domain[0] + (yi as f64 + 0.5) * y_step;
            for xi in 0..res {
                let math_x = x_domain[0] + (xi as f64 + 0.5) * x_step;
                let val = eval_scalar_field_source(source, env, math_x, math_y);
                if val.is_finite() {
                    min_val = min_val.min(val);
                    max_val = max_val.max(val);
                }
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

    if let Some(field) = fast.as_mut() {
        let mut scratch4 = SmallVec::<[[f64; 4]; 32]>::new();
        for yi in 0..grid {
            let y_frac = (yi as f64 + 0.5) / grid as f64;
            let math_y = y_domain[0] + y_frac * dy_domain;
            let ys = [math_y; 4];
            let mut xi = 0;
            while xi < grid {
                let count = (grid - xi).min(4);
                let xs = std::array::from_fn(|lane| {
                    let x_frac = ((xi + lane.min(count - 1)) as f64 + 0.5) / grid as f64;
                    x_domain[0] + x_frac * dx_domain
                });
                let vals = field.eval_batch4(xs, ys, &mut scratch4);
                for &[dx, dy] in &vals[..count] {
                    let mag = (dx * dx + dy * dy).sqrt();
                    if mag.is_finite() {
                        min_mag = min_mag.min(mag);
                        max_mag = max_mag.max(mag);
                    }
                }
                xi += 4;
            }
        }
    } else {
        for yi in 0..grid {
            let y_frac = (yi as f64 + 0.5) / grid as f64;
            let math_y = y_domain[0] + y_frac * dy_domain;
            for xi in 0..grid {
                let x_frac = (xi as f64 + 0.5) / grid as f64;
                let math_x = x_domain[0] + x_frac * dx_domain;
                let [dx, dy] = eval_vec2_field_source(source, env, math_x, math_y);
                let mag = (dx * dx + dy * dy).sqrt();
                if mag.is_finite() {
                    min_mag = min_mag.min(mag);
                    max_mag = max_mag.max(mag);
                }
            }
        }
    }

    (min_mag.is_finite() && max_mag.is_finite()).then_some([min_mag, max_mag])
}

fn eval_fast_scalar_grid_chunk(
    fast_plan: &mut FastScalarField,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    x_step: f64,
    y_step: f64,
    res: usize,
    y_start: usize,
    out: &mut [f64],
) -> (f64, f64) {
    let mut min_val = f64::MAX;
    let mut max_val = f64::MIN;
    let mut scratch4: SmallVec<[[f64; 4]; 32]> = SmallVec::new();
    let row_count = out.len() / res;
    for local_y in 0..row_count {
        let yi = y_start + local_y;
        let math_y = y_domain[0] + (yi as f64 + 0.5) * y_step;
        let ys = [math_y; 4];
        let row_base = local_y * res;
        let mut xi = 0;
        while xi + 4 <= res {
            let xs = [
                x_domain[0] + (xi as f64 + 0.5) * x_step,
                x_domain[0] + ((xi + 1) as f64 + 0.5) * x_step,
                x_domain[0] + ((xi + 2) as f64 + 0.5) * x_step,
                x_domain[0] + ((xi + 3) as f64 + 0.5) * x_step,
            ];
            let batch = fast_plan.eval_batch4(xs, ys, &mut scratch4);
            for k in 0..4 {
                let val = batch[k];
                out[row_base + xi + k] = val;
                if val.is_finite() {
                    min_val = min_val.min(val);
                    max_val = max_val.max(val);
                }
            }
            xi += 4;
        }
        while xi < res {
            let math_x = x_domain[0] + (xi as f64 + 0.5) * x_step;
            let val = fast_plan.eval(math_x, math_y);
            out[row_base + xi] = val;
            if val.is_finite() {
                min_val = min_val.min(val);
                max_val = max_val.max(val);
            }
            xi += 1;
        }
    }
    (min_val, max_val)
}

pub(super) fn eval_fast_scalar_grid_rows(
    fast_plan: &mut FastScalarField,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    x_step: f64,
    y_step: f64,
    res: usize,
    values: &mut [f64],
) -> (f64, f64) {
    const PARALLEL_RES_THRESHOLD: usize = 32;
    let threads = if res >= PARALLEL_RES_THRESHOLD {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(res / 8)
            .max(1)
    } else {
        1
    };
    let (min_val, max_val) = if threads <= 1 {
        eval_fast_scalar_grid_chunk(fast_plan, x_domain, y_domain, x_step, y_step, res, 0, values)
    } else {
        let rows_per_chunk = res.div_ceil(threads);
        let chunk_len = rows_per_chunk * res;
        let plan_template = fast_plan.clone();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(threads);
            for (chunk_idx, chunk) in values.chunks_mut(chunk_len).enumerate() {
                let y_start = chunk_idx * rows_per_chunk;
                let mut worker_plan = plan_template.clone();
                handles.push(scope.spawn(move || {
                    eval_fast_scalar_grid_chunk(
                        &mut worker_plan,
                        x_domain,
                        y_domain,
                        x_step,
                        y_step,
                        res,
                        y_start,
                        chunk,
                    )
                }));
            }
            let mut min_val = f64::MAX;
            let mut max_val = f64::MIN;
            for handle in handles {
                let (c_min, c_max) = handle.join().expect("heatmap worker thread panicked");
                min_val = min_val.min(c_min);
                max_val = max_val.max(c_max);
            }
            (min_val, max_val)
        })
    };
    if min_val > max_val {
        (0.0, 0.0)
    } else {
        (min_val, max_val)
    }
}

#[cfg(test)]
mod parallel_tests {
    use super::*;

    #[test]
    fn heatmap_parallel_rows_match_single_threaded_bit_for_bit() {
        let (stmts, errs) = animatix_syntax::parser::parse_source(
            "let _e = sin(sqrt((x - 1)^2 + y^2) * 3 - t * 2) + sin(sqrt((x + 1)^2 + y^2) * 3 - t * 2)",
        );
        assert!(errs.is_empty(), "parse errors: {errs:?}");
        let stmts = stmts.expect("parsed stmts");
        let animatix_syntax::ast::Stmt::LetDecl { value: expr, .. } = &stmts[0] else {
            panic!("expected let decl");
        };
        let expr = expr.clone();
        let mut env = crate::timeline::builtins::standard_environment();
        env.set("t", Value::Num(1.25));
        let source = FuncSource::Compiled(
            vec!["x".into(), "y".into()],
            Arc::new(expr),
            crate::timeline::env::CapturedEnv::default(),
        );
        let mut plan = FastScalarField::compile(&source, &env)
            .expect("2-source wave interference must compile to FastScalarField");
        let res = 64usize;
        let x_domain = [-4.0, 4.0];
        let y_domain = [-4.0, 4.0];
        let x_step = (x_domain[1] - x_domain[0]) / res as f64;
        let y_step = (y_domain[1] - y_domain[0]) / res as f64;

        let mut seq_vals = vec![0.0_f64; res * res];
        let (seq_min, seq_max) = eval_fast_scalar_grid_chunk(
            &mut plan.clone(),
            x_domain,
            y_domain,
            x_step,
            y_step,
            res,
            0,
            &mut seq_vals,
        );

        let mut par_vals = vec![0.0_f64; res * res];
        let (par_min, par_max) = eval_fast_scalar_grid_rows(
            &mut plan,
            x_domain,
            y_domain,
            x_step,
            y_step,
            res,
            &mut par_vals,
        );

        assert_eq!(seq_min.to_bits(), par_min.to_bits());
        assert_eq!(seq_max.to_bits(), par_max.to_bits());
        assert_eq!(seq_vals.len(), par_vals.len());
        for (a, b) in seq_vals.iter().zip(par_vals.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    #[test]
    fn heatmap_all_non_finite_grid_normalizes_bounds_to_zero() {
        let (stmts, errs) = animatix_syntax::parser::parse_source("let _e = (x - x) / 0.0");
        assert!(errs.is_empty(), "parse errors: {errs:?}");
        let stmts = stmts.expect("parsed stmts");
        let animatix_syntax::ast::Stmt::LetDecl { value: expr, .. } = &stmts[0] else {
            panic!("expected let decl");
        };
        let env = crate::timeline::builtins::standard_environment();
        let source = FuncSource::Compiled(
            vec!["x".into(), "y".into()],
            Arc::new(expr.clone()),
            crate::timeline::env::CapturedEnv::default(),
        );
        let mut plan =
            FastScalarField::compile(&source, &env).expect("0/0 compiles to FastScalarField");
        let res = 32usize;
        let mut vals = vec![0.0_f64; res * res];
        let (min_v, max_v) = eval_fast_scalar_grid_rows(
            &mut plan,
            [-1.0, 1.0],
            [-1.0, 1.0],
            2.0 / res as f64,
            2.0 / res as f64,
            res,
            &mut vals,
        );
        assert_eq!((min_v, max_v), (0.0, 0.0));
    }
}
