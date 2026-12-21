//! Implicit plot marching squares contour generation.

use smallvec::SmallVec;

use std::sync::Arc;

use super::adaptive::math_to_screen_padded;
use super::procedural::{FastExprKind, FastPlotProgram};
use super::vm_compile::{
    compile_plot_program_2, compile_slotted_program, eval_slotted_scalar, resolve_plot_slots,
};
use super::{Environment, FuncSource, Value, flatten_blend};
use crate::ast::Expr;
use crate::timeline::compiler::HirTy;
use crate::timeline::utils::evaluate_expr;
use crate::timeline::vm::CompiledProgram;

pub fn implicit_intersection(
    p0: (f64, f64, f64),
    p1: (f64, f64, f64),
    p_x_domain: &[f64; 2],
    p_y_domain: &[f64; 2],
    p_size: &[f64; 2],
    padding: &[f64; 4],
) -> kurbo::Point {
    let (x0, y0, v0) = p0;
    let (x1, y1, v1) = p1;
    let t = if (v1 - v0).abs() <= f64::EPSILON {
        0.5
    } else {
        (-v0 / (v1 - v0)).clamp(0.0, 1.0)
    };
    let x = x0 + (x1 - x0) * t;
    let y = y0 + (y1 - y0) * t;
    let (screen_x, screen_y) = math_to_screen_padded(x, y, p_x_domain, p_y_domain, p_size, padding);
    kurbo::Point::new(screen_x, screen_y)
}

enum FastImplicitLeafKind {
    Slotted {
        program: Arc<CompiledProgram>,
        slots: Vec<f64>,
    },
    Program(Arc<CompiledProgram>),
}

struct FastImplicitLeaf {
    weight: f64,
    kind: FastImplicitLeafKind,
}

fn try_compile_cached_leaf(
    body: &Expr,
    arg_x: &str,
    arg_y: &str,
    captures: &crate::timeline::CapturedEnv,
    env: &Environment,
    cache: Option<&crate::timeline::EvalCaches>,
) -> Option<FastImplicitLeafKind> {
    let body_ptr = body as *const Expr as usize;
    let key = (body_ptr, 2);

    let cached = if let Some(cache) = cache {
        cache.get_or_compile_fast_plot(key, || {
            let (program, slot_names) =
                compile_slotted_program(body, &[arg_x, arg_y], HirTy::Scalar, env)?;
            Some(FastPlotProgram {
                kind: FastExprKind::Scalar,
                program,
                slot_names,
            })
        })?
    } else {
        let (program, slot_names) =
            compile_slotted_program(body, &[arg_x, arg_y], HirTy::Scalar, env)?;
        Arc::new(FastPlotProgram {
            kind: FastExprKind::Scalar,
            program,
            slot_names,
        })
    };

    if cached.slot_names.is_empty() {
        return Some(FastImplicitLeafKind::Program(Arc::clone(&cached.program)));
    }
    let mut slots = Vec::with_capacity(cached.slot_names.len());
    if !resolve_plot_slots(&cached.slot_names, env, captures, &mut slots) {
        return None;
    }
    Some(FastImplicitLeafKind::Slotted {
        program: Arc::clone(&cached.program),
        slots,
    })
}

/// High-throughput unboxed implicit scalar field evaluator backed by [`CompiledProgram`].
pub struct FastImplicitEvaluator {
    leaves: Vec<FastImplicitLeaf>,
    scratch: SmallVec<[f64; 32]>,
}

impl FastImplicitEvaluator {
    #[cfg(test)]
    pub fn try_compile(source: &FuncSource, env: &Environment) -> Option<Self> {
        Self::try_compile_with_cache(source, env, None)
    }

    pub fn try_compile_with_cache(
        source: &FuncSource,
        env: &Environment,
        cache: Option<&crate::timeline::EvalCaches>,
    ) -> Option<Self> {
        let flat = flatten_blend(source);
        let mut leaves = Vec::with_capacity(flat.len());
        for (weight, src) in flat {
            match src {
                FuncSource::Compiled(args, body, captures) => {
                    let arg_x = args.first().map(String::as_str).unwrap_or("x");
                    let arg_y = args.get(1).map(String::as_str).unwrap_or("y");
                    let kind = if let Some(cached) =
                        try_compile_cached_leaf(body, arg_x, arg_y, captures, env, cache)
                    {
                        cached
                    } else {
                        let program = compile_plot_program_2(
                            body,
                            arg_x,
                            arg_y,
                            HirTy::Scalar,
                            env,
                            Some(captures),
                        )?;
                        FastImplicitLeafKind::Program(program)
                    };
                    leaves.push(FastImplicitLeaf { weight, kind });
                },
                FuncSource::Blend { .. } => return None,
            }
        }
        Some(FastImplicitEvaluator {
            leaves,
            scratch: SmallVec::new(),
        })
    }

    #[inline(always)]
    pub fn eval(&mut self, x: f64, y: f64) -> f64 {
        let mut sum = 0.0;
        for leaf in &self.leaves {
            let val = match &leaf.kind {
                FastImplicitLeafKind::Slotted { program, slots } => {
                    eval_slotted_scalar(program, &[x, y], slots, &mut self.scratch)
                },
                FastImplicitLeafKind::Program(program) => {
                    program.eval_scalar_2(x, y, &mut self.scratch)
                },
            };
            sum += leaf.weight * val;
        }
        sum
    }

    #[inline]
    pub fn eval_batch4(
        &mut self,
        xs: [f64; 4],
        ys: [f64; 4],
        scratch4: &mut SmallVec<[[f64; 4]; 32]>,
    ) -> [f64; 4] {
        let mut sum = [0.0; 4];
        for leaf in &self.leaves {
            let vals = match &leaf.kind {
                FastImplicitLeafKind::Program(program) if program.supports_batch4 => {
                    program.eval_2_batch4(xs, ys, scratch4)
                },
                FastImplicitLeafKind::Program(program) => [
                    program.eval_scalar_2(xs[0], ys[0], &mut self.scratch),
                    program.eval_scalar_2(xs[1], ys[1], &mut self.scratch),
                    program.eval_scalar_2(xs[2], ys[2], &mut self.scratch),
                    program.eval_scalar_2(xs[3], ys[3], &mut self.scratch),
                ],
                FastImplicitLeafKind::Slotted { program, slots } if program.supports_batch4 => {
                    let regs = program.prepare_slots_batch4(2, slots, scratch4);
                    if let Some(p0) = program.param_slots.first() {
                        regs[p0.reg as usize] = xs;
                    }
                    if let Some(p1) = program.param_slots.get(1) {
                        regs[p1.reg as usize] = ys;
                    }
                    program.eval_slots_preinit_batch4(regs);
                    program.output_slot.map_or([0.0; 4], |r| regs[r as usize])
                },
                FastImplicitLeafKind::Slotted { program, slots } => [
                    eval_slotted_scalar(program, &[xs[0], ys[0]], slots, &mut self.scratch),
                    eval_slotted_scalar(program, &[xs[1], ys[1]], slots, &mut self.scratch),
                    eval_slotted_scalar(program, &[xs[2], ys[2]], slots, &mut self.scratch),
                    eval_slotted_scalar(program, &[xs[3], ys[3]], slots, &mut self.scratch),
                ],
            };
            for i in 0..4 {
                sum[i] += leaf.weight * vals[i];
            }
        }
        sum
    }
}

/// Evaluate a `FuncSource` at (x, y) coordinates, returning a scalar value
/// for implicit contour detection. Supports blended transitions via recursive
/// evaluation of `Blend` nodes.
#[cfg(test)]
pub fn eval_implicit_source(source: &FuncSource, env: &mut Environment, x: f64, y: f64) -> f64 {
    if let Some(mut fast) = FastImplicitEvaluator::try_compile(source, env) {
        return fast.eval(x, y);
    }
    eval_implicit_source_slow(source, env, x, y)
}

fn eval_implicit_source_slow(source: &FuncSource, env: &mut Environment, x: f64, y: f64) -> f64 {
    match source {
        FuncSource::Compiled(args, body, captures) => {
            let inserted = captures.merge_missing_into(env);
            if args.len() >= 2 {
                env.set(&args[0], Value::Num(x));
                env.set(&args[1], Value::Num(y));
            }
            let result = match evaluate_expr(body, env) {
                Ok(Value::Num(n)) => n,
                _ => f64::NAN,
            };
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
                sum += weight * eval_implicit_source_slow(src, env, x, y);
            }
            sum
        },
    }
}

/// Build an implicit plot contour path from a `FuncSource`, evaluating
/// the scalar field on a grid and extracting zero-contours via marching
/// squares. Supports function transitions via blend sources.
pub fn build_implicit_plot_path_from_source(
    env: &mut Environment,
    source: &FuncSource,
    p_x_domain: &[f64; 2],
    p_y_domain: &[f64; 2],
    p_size: &[f64; 2],
    resolution: usize,
    padding: &[f64; 4],
) -> kurbo::BezPath {
    build_implicit_plot_path_from_source_cached(
        env, source, p_x_domain, p_y_domain, p_size, resolution, padding, None,
    )
}

/// Build an implicit plot contour path from a `FuncSource` with optional cache.
pub fn build_implicit_plot_path_from_source_cached(
    env: &mut Environment,
    source: &FuncSource,
    p_x_domain: &[f64; 2],
    p_y_domain: &[f64; 2],
    p_size: &[f64; 2],
    resolution: usize,
    padding: &[f64; 4],
    cache: Option<&crate::timeline::EvalCaches>,
) -> kurbo::BezPath {
    let mut path = kurbo::BezPath::new();
    let x_cells = resolution.max(8);
    let aspect = if p_size[0] <= f64::EPSILON {
        1.0
    } else {
        p_size[1] / p_size[0]
    };
    let y_cells = ((x_cells as f64) * aspect).round().max(8.0) as usize;
    let dx = (p_x_domain[1] - p_x_domain[0]) / x_cells as f64;
    let dy = (p_y_domain[1] - p_y_domain[0]) / y_cells as f64;

    let mut fast_evaluator = FastImplicitEvaluator::try_compile_with_cache(source, env, cache);
    let mut grid = vec![vec![f64::NAN; x_cells + 1]; y_cells + 1];

    if let Some(ref mut fast) = fast_evaluator {
        let mut scratch4 = SmallVec::<[[f64; 4]; 32]>::new();
        let row_len = x_cells + 1;
        for (yi, row) in grid.iter_mut().enumerate() {
            let y = p_y_domain[0] + yi as f64 * dy;
            let ys = [y; 4];
            let mut xi = 0;
            while xi + 4 <= row_len {
                let xs = [
                    p_x_domain[0] + xi as f64 * dx,
                    p_x_domain[0] + (xi + 1) as f64 * dx,
                    p_x_domain[0] + (xi + 2) as f64 * dx,
                    p_x_domain[0] + (xi + 3) as f64 * dx,
                ];
                let vals = fast.eval_batch4(xs, ys, &mut scratch4);
                row[xi..xi + 4].copy_from_slice(&vals);
                xi += 4;
            }
            while xi < row_len {
                let x = p_x_domain[0] + xi as f64 * dx;
                row[xi] = fast.eval(x, y);
                xi += 1;
            }
        }
    } else {
        crate::timeline::utils::disable_eval_cache();
        for (yi, row) in grid.iter_mut().enumerate() {
            let y = p_y_domain[0] + yi as f64 * dy;
            for (xi, val) in row.iter_mut().enumerate() {
                let x = p_x_domain[0] + xi as f64 * dx;
                *val = eval_implicit_source_slow(source, env, x, y);
            }
        }
        crate::timeline::utils::enable_eval_cache();
    }

    for yi in 0..y_cells {
        let y0 = p_y_domain[0] + yi as f64 * dy;
        let y1 = y0 + dy;
        for xi in 0..x_cells {
            let x0 = p_x_domain[0] + xi as f64 * dx;
            let x1 = x0 + dx;

            let bl = (x0, y0, grid[yi][xi]);
            let br = (x1, y0, grid[yi][xi + 1]);
            let tr = (x1, y1, grid[yi + 1][xi + 1]);
            let tl = (x0, y1, grid[yi + 1][xi]);

            if [bl.2, br.2, tr.2, tl.2].iter().any(|v| !v.is_finite()) {
                continue;
            }

            let bl_in = bl.2 >= 0.0;
            let br_in = br.2 >= 0.0;
            let tr_in = tr.2 >= 0.0;
            let tl_in = tl.2 >= 0.0;

            let mut intersections = Vec::new();
            if bl_in != br_in {
                intersections.push((
                    0,
                    implicit_intersection(bl, br, p_x_domain, p_y_domain, p_size, padding),
                ));
            }
            if br_in != tr_in {
                intersections.push((
                    1,
                    implicit_intersection(br, tr, p_x_domain, p_y_domain, p_size, padding),
                ));
            }
            if tr_in != tl_in {
                intersections.push((
                    2,
                    implicit_intersection(tr, tl, p_x_domain, p_y_domain, p_size, padding),
                ));
            }
            if tl_in != bl_in {
                intersections.push((
                    3,
                    implicit_intersection(tl, bl, p_x_domain, p_y_domain, p_size, padding),
                ));
            }

            match intersections.len() {
                2 => {
                    path.move_to(intersections[0].1);
                    path.line_to(intersections[1].1);
                },
                4 => {
                    let center = if let Some(ref mut fast) = fast_evaluator {
                        fast.eval((x0 + x1) * 0.5, (y0 + y1) * 0.5)
                    } else {
                        eval_implicit_source_slow(source, env, (x0 + x1) * 0.5, (y0 + y1) * 0.5)
                    };
                    let center_positive = center >= 0.0;
                    let edge = |idx: usize| {
                        intersections
                            .iter()
                            .find(|(edge_idx, _)| *edge_idx == idx)
                            .map(|(_, pt)| *pt)
                    };
                    if bl_in == tr_in && br_in == tl_in {
                        let first_pair = if center_positive == bl_in {
                            (0, 3)
                        } else {
                            (0, 1)
                        };
                        let second_pair = if center_positive == bl_in {
                            (1, 2)
                        } else {
                            (2, 3)
                        };
                        if let (Some(a), Some(b)) = (edge(first_pair.0), edge(first_pair.1)) {
                            path.move_to(a);
                            path.line_to(b);
                        }
                        if let (Some(a), Some(b)) = (edge(second_pair.0), edge(second_pair.1)) {
                            path.move_to(a);
                            path.line_to(b);
                        }
                    }
                },
                0 => {},
                1 | 3 => {
                    tracing::debug!(
                        "Implicit plot: degenerate cell with {} intersections at ({}, {})",
                        intersections.len(),
                        xi,
                        yi
                    );
                },
                n => {
                    tracing::warn!(
                        "Implicit plot: unexpected {} intersections in cell ({}, {})",
                        n,
                        xi,
                        yi
                    );
                },
            }
        }
    }

    path
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use super::*;
    use crate::ast::{BinaryOp, Expr, Stmt};
    use crate::test_support::parse;
    use crate::timeline::builtins::standard_environment;
    use crate::timeline::evolve::{BakedData, BakedSeries, BakedTrackState};
    use crate::timeline::{CapturedEnv, EvalCaches};

    fn parse_compiled_expr(src: &str) -> Expr {
        let wrapped = format!("let __x = {src}\n");
        let stmts = parse(&wrapped);
        let Some(Stmt::LetDecl { value, .. }) = stmts.into_iter().next() else {
            panic!("expected LetDecl");
        };
        value
    }

    fn parse_fn_value(src: &str) -> (String, Value) {
        let stmts = parse(src);
        let (name, params, return_type, body) = crate::timeline::fn_eval::collect_user_fns(&stmts)
            .into_iter()
            .next()
            .expect("expected user fn");
        let val = Value::UserFn {
            name: name.clone(),
            params: Arc::new(params),
            return_type,
            body: Arc::new(body),
            function_context: None,
            definition_path: None,
            component_scope: None,
        };
        (name, val)
    }

    fn make_circle_src() -> FuncSource {
        let expr = Expr::Binary(
            Box::new(Expr::Binary(
                Box::new(Expr::Binary(
                    Box::new(Expr::Ident("x".to_string())),
                    BinaryOp::Mul,
                    Box::new(Expr::Ident("x".to_string())),
                )),
                BinaryOp::Add,
                Box::new(Expr::Binary(
                    Box::new(Expr::Ident("y".to_string())),
                    BinaryOp::Mul,
                    Box::new(Expr::Ident("y".to_string())),
                )),
            )),
            BinaryOp::Sub,
            Box::new(Expr::Num(1.0)),
        );
        let compiled = expr;
        FuncSource::Compiled(
            vec!["x".to_string(), "y".to_string()],
            Arc::new(compiled),
            CapturedEnv::default(),
        )
    }

    fn make_radius_src(captures: CapturedEnv) -> FuncSource {
        let expr = Expr::Binary(
            Box::new(Expr::Binary(
                Box::new(Expr::Binary(
                    Box::new(Expr::Ident("x".to_string())),
                    BinaryOp::Mul,
                    Box::new(Expr::Ident("x".to_string())),
                )),
                BinaryOp::Add,
                Box::new(Expr::Binary(
                    Box::new(Expr::Ident("y".to_string())),
                    BinaryOp::Mul,
                    Box::new(Expr::Ident("y".to_string())),
                )),
            )),
            BinaryOp::Sub,
            Box::new(Expr::Binary(
                Box::new(Expr::Ident("r".to_string())),
                BinaryOp::Mul,
                Box::new(Expr::Ident("r".to_string())),
            )),
        );
        let compiled = expr;
        FuncSource::Compiled(vec!["x".to_string(), "y".to_string()], Arc::new(compiled), captures)
    }

    #[test]
    fn test_fast_implicit_evaluator_circle() {
        let env = Environment::new();
        let src = make_circle_src();

        let mut fast =
            FastImplicitEvaluator::try_compile(&src, &env).expect("compile fast implicit");
        assert_eq!(fast.eval(0.0, 0.0), -1.0);
        assert_eq!(fast.eval(1.0, 0.0), 0.0);
        assert_eq!(fast.eval(0.0, 1.0), 0.0);
        assert_eq!(fast.eval(2.0, 0.0), 3.0);
    }

    #[test]
    fn test_fast_implicit_evaluator_with_captures_and_caching() {
        let env = Environment::new();
        let mut captures = CapturedEnv::default();
        std::sync::Arc::make_mut(&mut captures.0).insert("r".to_string(), Value::Num(2.0));

        let src = make_radius_src(captures);
        let caches = EvalCaches::default();

        // First compilation: populates cache
        let mut fast1 = FastImplicitEvaluator::try_compile_with_cache(&src, &env, Some(&caches))
            .expect("compile fast implicit 1");
        assert_eq!(fast1.eval(0.0, 0.0), -4.0);
        assert_eq!(fast1.eval(2.0, 0.0), 0.0);

        assert_eq!(caches.fast_plot_programs.borrow().len(), 1);

        // Second compilation: hits cache
        let mut fast2 = FastImplicitEvaluator::try_compile_with_cache(&src, &env, Some(&caches))
            .expect("compile fast implicit 2");
        assert_eq!(fast2.eval(0.0, 2.0), 0.0);
        assert_eq!(caches.fast_plot_programs.borrow().len(), 1);

        // Invalidate cache:
        caches.clear_fast_plot_programs_if_stale();
        // Since content_epoch didn't change, still 1:
        assert_eq!(caches.fast_plot_programs.borrow().len(), 1);

        // Now advance content epoch:
        caches.fast_plot_epoch.set(999);
        caches.clear_fast_plot_programs_if_stale();
        assert_eq!(caches.fast_plot_programs.borrow().len(), 0);
    }

    #[test]
    fn test_fast_implicit_evaluator_user_fn_baked_series_and_blend() {
        let mut env = standard_environment();
        let mut signals = HashMap::new();
        signals.insert(
            "radius_sig".to_string(),
            BakedTrackState::Baked(BakedSeries {
                start_s: 0.0,
                end_s: 2.0,
                sample_rate_hz: 2.0,
                data: BakedData::Number(Arc::from([0.8_f64, 1.0, 1.2, 1.4, 1.6])),
            }),
        );
        env.baked_signals = Some(Arc::new(signals));

        let (fn_name, fn_val) = parse_fn_value(
            "fn ring_sdf(u, v) {\n    let r = radius_sig(abs(u))\n    return u * u + v * v - r * r\n}\n",
        );
        env.set(&fn_name, fn_val);

        let from = FuncSource::Compiled(
            vec!["x".to_string(), "y".to_string()],
            Arc::new(parse_compiled_expr("ring_sdf(x, y)")),
            CapturedEnv::default(),
        );
        let to = make_circle_src();
        let blended = FuncSource::Blend {
            from: Box::new(from),
            to: Box::new(to),
            frozen_progress: 0.35,
        };

        let mut fast = FastImplicitEvaluator::try_compile(&blended, &env)
            .expect("implicit blend with UserFn + BakedSeries should compile via FastScalarPlan");
        assert!(matches!(fast.leaves[0].kind, FastImplicitLeafKind::Program(_)));

        let mut slow_env = env.clone();
        for (x, y) in [
            (-1.5, -0.75),
            (-0.4, 0.9),
            (0.0, 0.0),
            (0.8, -1.1),
            (1.7, 0.3),
        ] {
            let fast_val = fast.eval(x, y);
            let slow_val = eval_implicit_source_slow(&blended, &mut slow_env, x, y);
            assert!(
                (fast_val - slow_val).abs() < 1e-12,
                "mismatch at ({x}, {y}): fast={fast_val}, slow={slow_val}"
            );
        }

        let path = build_implicit_plot_path_from_source(
            &mut env,
            &blended,
            &[-2.0, 2.0],
            &[-2.0, 2.0],
            &[200.0, 200.0],
            16,
            &[0.0; 4],
        );
        assert!(!path.elements().is_empty(), "blended implicit contour should produce segments");
    }
}
