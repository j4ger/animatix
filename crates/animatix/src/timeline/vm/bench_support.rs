//! Internal benchmark harness for `timeline::compiler` + `timeline::vm::CompiledProgram`.
//!
//! Hidden from public docs; consumed by `crates/animatix/benches/vm.rs` so release
//! benchmarks can measure `exec_scalar` vs `exec_batch4` and in-place `evolve`
//! step execution without exposing compiler internals as stable public API.

use animatix_syntax::ast::{AssignOp, BinaryOp, Expr, LoopPattern, Stmt, UnaryOp};
use smallvec::SmallVec;

use crate::timeline::compiler::{
    CompileContext, HirTy, UserFnDef, compile_evolve_step, compile_expr, compile_scalar_fn,
};

use super::isa::CompiledProgram;

/// Compiled Dual-Rail VM workload handle for Criterion benchmarks.
pub struct CompiledVmBench {
    program: CompiledProgram,
}

fn num(v: f64) -> Expr {
    Expr::Num(v)
}

fn ident(s: &str) -> Expr {
    Expr::Ident(s.to_string())
}

fn bin(l: Expr, op: BinaryOp, r: Expr) -> Expr {
    Expr::Binary(Box::new(l), op, Box::new(r))
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::call(name, args)
}

fn let_stmt(name: &str, value: Expr) -> Stmt {
    Stmt::LetDecl {
        is_pub: false,
        name: name.to_string(),
        value,
        span: None,
    }
}

fn assign_var(name: &str, op: AssignOp, value: Expr) -> Stmt {
    Stmt::Assignment {
        target: Vec::new(),
        property: name.to_string(),
        op,
        value,
        modifiers: Vec::new(),
        easing: None,
        value_span: None,
        span: None,
    }
}

impl CompiledVmBench {
    /// Compile a 12-term 1D Fourier square-wave sum via `compile_scalar_fn`
    /// (exercises user-function inlining + static `for` loop unrolling + FMA/CSE).
    pub fn fourier_1d_12_terms() -> Self {
        let harmonic = UserFnDef {
            name: "harmonic".to_string(),
            params: vec![("x".into(), HirTy::Scalar), ("k".into(), HirTy::Scalar)],
            ret_ty: HirTy::Scalar,
            body: Vec::new(),
            tail: Some(bin(
                call("sin", vec![bin(ident("k"), BinaryOp::Mul, ident("x"))]),
                BinaryOp::Div,
                ident("k"),
            )),
        };
        let body = vec![
            let_stmt("acc", num(0.0)),
            Stmt::ForLoop {
                var: LoopPattern::Single("n".into()),
                index_var: None,
                iterable: call("range", vec![num(1.0), num(24.0), num(2.0)]),
                body: vec![assign_var(
                    "acc",
                    AssignOp::AddAssign,
                    call("harmonic", vec![ident("x"), ident("n")]),
                )],
                modifiers: Vec::new(),
                span: None,
            },
        ];
        let ctx = CompileContext::default().with_fn(harmonic);
        let program = compile_scalar_fn(&[("x", HirTy::Scalar)], &body, Some(&ident("acc")), &ctx)
            .expect("compile 12-term Fourier");
        assert!(program.supports_batch4, "Fourier 1D must support batch4");
        Self { program }
    }

    /// Compile a 2D scalar field `f(x, y) -> Scalar` via `compile_expr`.
    pub fn scalar_field_2d() -> Self {
        let ctx = CompileContext::default()
            .with_param("x", HirTy::Scalar)
            .with_param("y", HirTy::Scalar);
        let r = call(
            "sqrt",
            vec![bin(
                bin(ident("x"), BinaryOp::Mul, ident("x")),
                BinaryOp::Add,
                bin(ident("y"), BinaryOp::Mul, ident("y")),
            )],
        );
        let expr = bin(
            bin(
                call("sin", vec![bin(ident("x"), BinaryOp::Mul, num(1.7))]),
                BinaryOp::Mul,
                call("cos", vec![bin(ident("y"), BinaryOp::Mul, num(1.3))]),
            ),
            BinaryOp::Add,
            bin(num(0.5), BinaryOp::Mul, call("sin", vec![bin(r, BinaryOp::Mul, num(2.0))])),
        );
        let program = compile_expr(&expr, &ctx).expect("compile 2D scalar field");
        assert!(program.supports_batch4, "2D scalar field must support batch4");
        Self { program }
    }

    /// Compile a 2D vector field `v(x, y) -> Vec2` via `compile_expr`.
    pub fn vector_field_2d() -> Self {
        let ctx = CompileContext::default()
            .with_param("x", HirTy::Scalar)
            .with_param("y", HirTy::Scalar);
        let r2 = bin(
            bin(
                bin(ident("x"), BinaryOp::Mul, ident("x")),
                BinaryOp::Add,
                bin(ident("y"), BinaryOp::Mul, ident("y")),
            ),
            BinaryOp::Add,
            num(0.25),
        );
        let vx = bin(
            bin(Expr::Unary(UnaryOp::Neg, Box::new(ident("y"))), BinaryOp::Div, r2.clone()),
            BinaryOp::Add,
            bin(num(0.3), BinaryOp::Mul, call("cos", vec![ident("x")])),
        );
        let vy = bin(
            bin(ident("x"), BinaryOp::Div, r2),
            BinaryOp::Add,
            bin(num(0.3), BinaryOp::Mul, call("sin", vec![ident("y")])),
        );
        let expr = Expr::Tuple(vec![vx, vy]);
        let program = compile_expr(&expr, &ctx).expect("compile 2D vector field");
        assert!(program.supports_batch4, "2D vector field must support batch4");
        Self { program }
    }

    /// Compile a stateful 2D damped orbital `evolve` step body via `compile_evolve_step`.
    pub fn evolve_orbital_step() -> Self {
        let state_slots = [
            ("x", HirTy::Scalar),
            ("y", HirTy::Scalar),
            ("vx", HirTy::Scalar),
            ("vy", HirTy::Scalar),
            ("t", HirTy::Scalar),
            ("dt", HirTy::Scalar),
        ];
        let body = vec![
            let_stmt(
                "r2",
                bin(
                    bin(
                        bin(ident("x"), BinaryOp::Mul, ident("x")),
                        BinaryOp::Add,
                        bin(ident("y"), BinaryOp::Mul, ident("y")),
                    ),
                    BinaryOp::Add,
                    num(0.1),
                ),
            ),
            let_stmt("inv", bin(num(1.0), BinaryOp::Div, call("sqrt", vec![ident("r2")]))),
            let_stmt(
                "ax",
                bin(
                    bin(
                        bin(num(-4.0), BinaryOp::Mul, bin(ident("x"), BinaryOp::Mul, ident("inv"))),
                        BinaryOp::Sub,
                        bin(num(0.05), BinaryOp::Mul, ident("vx")),
                    ),
                    BinaryOp::Add,
                    bin(
                        num(0.2),
                        BinaryOp::Mul,
                        call("sin", vec![bin(ident("t"), BinaryOp::Mul, num(2.0))]),
                    ),
                ),
            ),
            let_stmt(
                "ay",
                bin(
                    bin(
                        bin(num(-4.0), BinaryOp::Mul, bin(ident("y"), BinaryOp::Mul, ident("inv"))),
                        BinaryOp::Sub,
                        bin(num(0.05), BinaryOp::Mul, ident("vy")),
                    ),
                    BinaryOp::Add,
                    bin(
                        num(0.2),
                        BinaryOp::Mul,
                        call("cos", vec![bin(ident("t"), BinaryOp::Mul, num(2.0))]),
                    ),
                ),
            ),
            assign_var("vx", AssignOp::AddAssign, bin(ident("ax"), BinaryOp::Mul, ident("dt"))),
            assign_var("vy", AssignOp::AddAssign, bin(ident("ay"), BinaryOp::Mul, ident("dt"))),
            assign_var("x", AssignOp::AddAssign, bin(ident("vx"), BinaryOp::Mul, ident("dt"))),
            assign_var("y", AssignOp::AddAssign, bin(ident("vy"), BinaryOp::Mul, ident("dt"))),
            assign_var("t", AssignOp::AddAssign, ident("dt")),
        ];
        let program = compile_evolve_step(&state_slots, &body, &CompileContext::default())
            .expect("compile evolve orbital step");
        Self { program }
    }

    /// Evaluate a 1D program sample-by-sample via `exec_scalar`.
    #[inline]
    pub fn eval_1d_scalar(&self, xs: &[f64]) -> f64 {
        let mut scratch = SmallVec::<[f64; 32]>::new();
        let mut sum = 0.0;
        for &x in xs {
            sum += self.program.eval_scalar_1(x, &mut scratch);
        }
        sum
    }

    /// Evaluate a 1D program 4 lanes at a time via `exec_batch4`.
    #[inline]
    pub fn eval_1d_batch4(&self, xs: &[f64]) -> f64 {
        let mut scratch = SmallVec::<[[f64; 4]; 32]>::new();
        let mut sum = 0.0;
        let mut chunks = xs.chunks_exact(4);
        for chunk in &mut chunks {
            let out = self
                .program
                .eval_1_batch4([chunk[0], chunk[1], chunk[2], chunk[3]], &mut scratch);
            sum += out[0] + out[1] + out[2] + out[3];
        }
        let mut scalar_scratch = SmallVec::<[f64; 32]>::new();
        for &x in chunks.remainder() {
            sum += self.program.eval_scalar_1(x, &mut scalar_scratch);
        }
        sum
    }

    /// Evaluate a 2D scalar field over `ys x xs` via `exec_scalar`.
    #[inline]
    pub fn eval_2d_scalar_grid(&self, xs: &[f64], ys: &[f64]) -> f64 {
        let mut scratch = SmallVec::<[f64; 32]>::new();
        let mut sum = 0.0;
        for &y in ys {
            for &x in xs {
                sum += self.program.eval_scalar_2(x, y, &mut scratch);
            }
        }
        sum
    }

    /// Evaluate a 2D scalar field over `ys x xs` via `exec_batch4`.
    #[inline]
    pub fn eval_2d_scalar_grid_batch4(&self, xs: &[f64], ys: &[f64]) -> f64 {
        let mut scratch = SmallVec::<[[f64; 4]; 32]>::new();
        let mut scalar_scratch = SmallVec::<[f64; 32]>::new();
        let mut sum = 0.0;
        for &y in ys {
            let yv = [y; 4];
            let mut chunks = xs.chunks_exact(4);
            for chunk in &mut chunks {
                let out = self.program.eval_2_batch4(
                    [chunk[0], chunk[1], chunk[2], chunk[3]],
                    yv,
                    &mut scratch,
                );
                sum += out[0] + out[1] + out[2] + out[3];
            }
            for &x in chunks.remainder() {
                sum += self.program.eval_scalar_2(x, y, &mut scalar_scratch);
            }
        }
        sum
    }

    /// Evaluate a 2D `Vec2` field over `ys x xs` via `exec_scalar`.
    #[inline]
    pub fn eval_2d_vector_grid(&self, xs: &[f64], ys: &[f64]) -> [f64; 2] {
        let mut scratch = SmallVec::<[f64; 32]>::new();
        let mut sum = [0.0, 0.0];
        for &y in ys {
            for &x in xs {
                let v = self.program.eval_vec2_2(x, y, &mut scratch);
                sum[0] += v[0];
                sum[1] += v[1];
            }
        }
        sum
    }

    /// Evaluate a 2D `Vec2` field over `ys x xs` via `exec_batch4`.
    #[inline]
    pub fn eval_2d_vector_grid_batch4(&self, xs: &[f64], ys: &[f64]) -> [f64; 2] {
        let mut scratch = SmallVec::<[[f64; 4]; 32]>::new();
        let mut scalar_scratch = SmallVec::<[f64; 32]>::new();
        let mut sum = [0.0, 0.0];
        for &y in ys {
            let yv = [y; 4];
            let mut chunks = xs.chunks_exact(4);
            for chunk in &mut chunks {
                let out = self.program.eval_vec2_2_batch4(
                    [chunk[0], chunk[1], chunk[2], chunk[3]],
                    yv,
                    &mut scratch,
                );
                for lane in out {
                    sum[0] += lane[0];
                    sum[1] += lane[1];
                }
            }
            for &x in chunks.remainder() {
                let v = self.program.eval_vec2_2(x, y, &mut scalar_scratch);
                sum[0] += v[0];
                sum[1] += v[1];
            }
        }
        sum
    }

    /// Run `steps` in-place `evolve` step iterations over `f_regs` via `exec_slots`.
    #[inline]
    pub fn run_evolve_steps(&self, steps: usize, dt: f64) -> [f64; 2] {
        let mut regs = vec![0.0; self.program.f_reg_count as usize];
        let x_reg = self.program.state_slots[0].reg as usize;
        let y_reg = self.program.state_slots[1].reg as usize;
        let vx_reg = self.program.state_slots[2].reg as usize;
        let vy_reg = self.program.state_slots[3].reg as usize;
        let t_reg = self.program.state_slots[4].reg as usize;
        let dt_reg = self.program.state_slots[5].reg as usize;
        regs[x_reg] = 1.2;
        regs[y_reg] = -0.4;
        regs[vx_reg] = 0.0;
        regs[vy_reg] = 0.8;
        regs[t_reg] = 0.0;
        regs[dt_reg] = dt;
        self.program.init_f_consts(&mut regs);
        for _ in 0..steps {
            self.program.exec_slots_preinit(&mut regs);
        }
        [regs[x_reg], regs[y_reg]]
    }
}
