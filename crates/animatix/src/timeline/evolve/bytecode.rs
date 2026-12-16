//! Flat stack-bytecode compiler and evaluator for `evolve` step programs.
//!
//! Compiles `EvolveOp` trees (including `FastScalarExpr`, `if`/`else` branches,
//! and short-circuiting boolean/select expressions) into a single contiguous
//! `Vec<BcInstr>` so the hot integration loop executes with zero `Box` pointer
//! chasing and zero per-step heap allocations.

use crate::ast::Stmt;
use crate::timeline::env::Environment;
use crate::timeline::modifier_runtime::ir::FastScalarExpr;

use super::lower::{EvolveOp, SyncVar};

/// A single flat bytecode instruction for `evolve` step execution.
#[derive(Debug, Clone, Copy)]
pub(super) enum BcInstr {
    Const(f64),
    Load(u32),
    Store(u32),
    StoreBool(u32),
    StoreVec2(u32),
    StoreVec3(u32),
    /// Pop top of stack; if `== 0.0`, jump to `pc = target`.
    JumpIfZero(u32),
    /// Peek top of stack (do not pop); if `== 0.0`, jump to `pc = target`.
    JumpIfZeroPeek(u32),
    /// Peek top of stack (do not pop); if `!= 0.0`, jump to `pc = target`.
    JumpIfNonZeroPeek(u32),
    /// Unconditional jump to `pc = target`.
    Jump(u32),
    /// Discard top of stack.
    Pop,
    /// Normalize top of stack to `0.0` / `1.0`.
    ToBool,
    /// Execute fallback AST statement at `fallbacks[idx]`.
    Fallback(u32),

    // Unary ops
    Neg,
    Not,
    Sin,
    Cos,
    Tan,
    Sqrt,
    Exp,
    Log,
    Abs,
    Floor,
    Ceil,
    Round,
    Signum,
    Fract,
    Deg,
    Rad,
    Atan,
    SeededRand,

    // Binary ops
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    Neq,
    Lt,
    Gt,
    Lte,
    Gte,
    Min,
    Max,
    Hypot,
    Step,
    Atan2,
    SeededNoise,

    // Ternary ops
    MulAdd,
    Clamp,
    Lerp,
}

/// Borrowed reference to a fallback AST statement inside a `LoweredEvolveProgram`.
pub(super) struct FallbackRef<'a> {
    pub stmt: &'a Stmt,
    pub sync_in: &'a [SyncVar],
    pub sync_out: &'a [SyncVar],
}

/// Compiled flat bytecode program for one `evolve` block.
pub(super) struct CompiledBlock<'a> {
    instrs: Vec<BcInstr>,
    fallbacks: Vec<FallbackRef<'a>>,
    max_stack: usize,
}

impl<'a> CompiledBlock<'a> {
    /// Compile a lowered `EvolveOp` slice into a contiguous flat bytecode stream.
    pub(super) fn compile(ops: &'a [EvolveOp]) -> Self {
        let mut compiler = Compiler {
            instrs: Vec::with_capacity(ops.len() * 6),
            fallbacks: Vec::new(),
            depth: 0,
            max_depth: 0,
        };
        compiler.emit_ops(ops);
        Self {
            instrs: compiler.instrs,
            fallbacks: compiler.fallbacks,
            max_stack: compiler.max_depth.max(4),
        }
    }

    /// Allocate a reusable evaluation stack sized for this compiled block.
    pub(super) fn new_stack(&self) -> Vec<f64> {
        vec![0.0; self.max_stack]
    }

    /// Execute one integration step in-place against `slots`.
    #[inline]
    pub(super) fn exec<F>(
        &self,
        slots: &mut [f64],
        stack: &mut [f64],
        mut scratch_env: Option<&mut Environment>,
        mut run_fallback: F,
    ) where
        F: FnMut(&FallbackRef<'a>, &mut [f64], &mut Environment),
    {
        let instrs = &self.instrs;
        let len = instrs.len();
        let mut pc: usize = 0;
        let mut sp: usize = 0;

        while pc < len {
            let instr = instrs[pc];
            pc += 1;
            match instr {
                BcInstr::Const(c) => {
                    stack[sp] = c;
                    sp += 1;
                },
                BcInstr::Load(idx) => {
                    stack[sp] = slots[idx as usize];
                    sp += 1;
                },
                BcInstr::Store(dst) => {
                    sp -= 1;
                    slots[dst as usize] = stack[sp];
                },
                BcInstr::StoreBool(dst) => {
                    sp -= 1;
                    slots[dst as usize] = if stack[sp] != 0.0 { 1.0 } else { 0.0 };
                },
                BcInstr::StoreVec2(dst) => {
                    sp -= 2;
                    let d = dst as usize;
                    slots[d] = stack[sp];
                    slots[d + 1] = stack[sp + 1];
                },
                BcInstr::StoreVec3(dst) => {
                    sp -= 3;
                    let d = dst as usize;
                    slots[d] = stack[sp];
                    slots[d + 1] = stack[sp + 1];
                    slots[d + 2] = stack[sp + 2];
                },
                BcInstr::JumpIfZero(target) => {
                    sp -= 1;
                    if stack[sp] == 0.0 {
                        pc = target as usize;
                    }
                },
                BcInstr::JumpIfZeroPeek(target) => {
                    if stack[sp - 1] == 0.0 {
                        pc = target as usize;
                    }
                },
                BcInstr::JumpIfNonZeroPeek(target) => {
                    if stack[sp - 1] != 0.0 {
                        pc = target as usize;
                    }
                },
                BcInstr::Jump(target) => {
                    pc = target as usize;
                },
                BcInstr::Pop => {
                    sp -= 1;
                },
                BcInstr::ToBool => {
                    let v = stack[sp - 1];
                    stack[sp - 1] = if v != 0.0 { 1.0 } else { 0.0 };
                },
                BcInstr::Fallback(idx) => {
                    if let Some(env) = scratch_env.as_deref_mut() {
                        run_fallback(&self.fallbacks[idx as usize], slots, env);
                    }
                },

                BcInstr::Neg => stack[sp - 1] = -stack[sp - 1],
                BcInstr::Not => {
                    stack[sp - 1] = if stack[sp - 1] != 0.0 { 0.0 } else { 1.0 };
                },
                BcInstr::Sin => stack[sp - 1] = stack[sp - 1].sin(),
                BcInstr::Cos => stack[sp - 1] = stack[sp - 1].cos(),
                BcInstr::Tan => stack[sp - 1] = stack[sp - 1].tan(),
                BcInstr::Sqrt => stack[sp - 1] = stack[sp - 1].sqrt(),
                BcInstr::Exp => stack[sp - 1] = stack[sp - 1].exp(),
                BcInstr::Log => stack[sp - 1] = stack[sp - 1].ln(),
                BcInstr::Abs => stack[sp - 1] = stack[sp - 1].abs(),
                BcInstr::Floor => stack[sp - 1] = stack[sp - 1].floor(),
                BcInstr::Ceil => stack[sp - 1] = stack[sp - 1].ceil(),
                BcInstr::Round => stack[sp - 1] = stack[sp - 1].round(),
                BcInstr::Signum => stack[sp - 1] = stack[sp - 1].signum(),
                BcInstr::Fract => stack[sp - 1] = stack[sp - 1].fract(),
                BcInstr::Deg => stack[sp - 1] *= std::f64::consts::PI / 180.0,
                BcInstr::Rad => stack[sp - 1] *= 180.0 / std::f64::consts::PI,
                BcInstr::Atan => stack[sp - 1] = stack[sp - 1].atan(),
                BcInstr::SeededRand => {
                    let hash = crate::timeline::builtins::splitmix64(stack[sp - 1].to_bits());
                    stack[sp - 1] = hash as f64 / u64::MAX as f64;
                },

                BcInstr::Add => {
                    sp -= 1;
                    stack[sp - 1] += stack[sp];
                },
                BcInstr::Sub => {
                    sp -= 1;
                    stack[sp - 1] -= stack[sp];
                },
                BcInstr::Mul => {
                    sp -= 1;
                    stack[sp - 1] *= stack[sp];
                },
                BcInstr::Div => {
                    sp -= 1;
                    stack[sp - 1] = crate::timeline::utils::safe_div(stack[sp - 1], stack[sp]);
                },
                BcInstr::Mod => {
                    sp -= 1;
                    stack[sp - 1] = crate::timeline::utils::safe_rem(stack[sp - 1], stack[sp]);
                },
                BcInstr::Pow => {
                    sp -= 1;
                    stack[sp - 1] = stack[sp - 1].powf(stack[sp]);
                },
                BcInstr::Eq => {
                    sp -= 1;
                    stack[sp - 1] = if stack[sp - 1] == stack[sp] { 1.0 } else { 0.0 };
                },
                BcInstr::Neq => {
                    sp -= 1;
                    stack[sp - 1] = if stack[sp - 1] != stack[sp] { 1.0 } else { 0.0 };
                },
                BcInstr::Lt => {
                    sp -= 1;
                    stack[sp - 1] = if stack[sp - 1] < stack[sp] { 1.0 } else { 0.0 };
                },
                BcInstr::Gt => {
                    sp -= 1;
                    stack[sp - 1] = if stack[sp - 1] > stack[sp] { 1.0 } else { 0.0 };
                },
                BcInstr::Lte => {
                    sp -= 1;
                    stack[sp - 1] = if stack[sp - 1] <= stack[sp] { 1.0 } else { 0.0 };
                },
                BcInstr::Gte => {
                    sp -= 1;
                    stack[sp - 1] = if stack[sp - 1] >= stack[sp] { 1.0 } else { 0.0 };
                },
                BcInstr::Min => {
                    sp -= 1;
                    stack[sp - 1] = stack[sp - 1].min(stack[sp]);
                },
                BcInstr::Max => {
                    sp -= 1;
                    stack[sp - 1] = stack[sp - 1].max(stack[sp]);
                },
                BcInstr::Hypot => {
                    sp -= 1;
                    stack[sp - 1] = stack[sp - 1].hypot(stack[sp]);
                },
                BcInstr::Step => {
                    sp -= 1;
                    // Stack order: [edge, x_val]
                    stack[sp - 1] = if stack[sp] < stack[sp - 1] { 0.0 } else { 1.0 };
                },
                BcInstr::Atan2 => {
                    sp -= 1;
                    stack[sp - 1] = stack[sp - 1].atan2(stack[sp]);
                },
                BcInstr::SeededNoise => {
                    sp -= 1;
                    stack[sp - 1] =
                        crate::timeline::builtins::seeded_noise(stack[sp - 1], stack[sp]);
                },

                BcInstr::MulAdd => {
                    sp -= 2;
                    stack[sp - 1] = stack[sp - 1] * stack[sp] + stack[sp + 1];
                },
                BcInstr::Clamp => {
                    sp -= 2;
                    stack[sp - 1] = stack[sp - 1].clamp(stack[sp], stack[sp + 1]);
                },
                BcInstr::Lerp => {
                    sp -= 2;
                    let s = stack[sp - 1];
                    let e = stack[sp];
                    let t = stack[sp + 1];
                    stack[sp - 1] = s + (e - s) * t;
                },
            }
        }
    }
}

struct Compiler<'a> {
    instrs: Vec<BcInstr>,
    fallbacks: Vec<FallbackRef<'a>>,
    depth: usize,
    max_depth: usize,
}

impl<'a> Compiler<'a> {
    fn push_depth(&mut self, n: usize) {
        self.depth += n;
        if self.depth > self.max_depth {
            self.max_depth = self.depth;
        }
    }

    fn pop_depth(&mut self, n: usize) {
        self.depth = self.depth.saturating_sub(n);
    }

    fn emit_ops(&mut self, ops: &'a [EvolveOp]) {
        for op in ops {
            match op {
                EvolveOp::AssignScalar { dst, expr } => {
                    self.emit_expr(expr);
                    self.instrs.push(BcInstr::Store(*dst as u32));
                    self.pop_depth(1);
                },
                EvolveOp::AssignVec2 { dst, exprs } => {
                    self.emit_expr(&exprs[0]);
                    self.emit_expr(&exprs[1]);
                    self.instrs.push(BcInstr::StoreVec2(*dst as u32));
                    self.pop_depth(2);
                },
                EvolveOp::AssignVec3 { dst, exprs } => {
                    self.emit_expr(&exprs[0]);
                    self.emit_expr(&exprs[1]);
                    self.emit_expr(&exprs[2]);
                    self.instrs.push(BcInstr::StoreVec3(*dst as u32));
                    self.pop_depth(3);
                },
                EvolveOp::AssignBool { dst, expr } => {
                    self.emit_expr(expr);
                    self.instrs.push(BcInstr::StoreBool(*dst as u32));
                    self.pop_depth(1);
                },
                EvolveOp::Branch {
                    cond,
                    then_ops,
                    else_ops,
                } => {
                    self.emit_expr(cond);
                    let jz_idx = self.instrs.len();
                    self.instrs.push(BcInstr::JumpIfZero(0));
                    self.pop_depth(1);

                    let saved_depth = self.depth;
                    self.emit_ops(then_ops);
                    if else_ops.is_empty() {
                        let end_pc = self.instrs.len() as u32;
                        self.instrs[jz_idx] = BcInstr::JumpIfZero(end_pc);
                    } else {
                        let jmp_idx = self.instrs.len();
                        self.instrs.push(BcInstr::Jump(0));
                        let else_pc = self.instrs.len() as u32;
                        self.instrs[jz_idx] = BcInstr::JumpIfZero(else_pc);
                        self.depth = saved_depth;
                        self.emit_ops(else_ops);
                        let end_pc = self.instrs.len() as u32;
                        self.instrs[jmp_idx] = BcInstr::Jump(end_pc);
                    }
                    self.depth = saved_depth;
                },
                EvolveOp::FallbackStmt {
                    stmt,
                    sync_in,
                    sync_out,
                } => {
                    let idx = self.fallbacks.len() as u32;
                    self.fallbacks.push(FallbackRef {
                        stmt: stmt.as_ref(),
                        sync_in,
                        sync_out,
                    });
                    self.instrs.push(BcInstr::Fallback(idx));
                },
            }
        }
    }

    fn emit_expr(&mut self, expr: &FastScalarExpr) {
        match expr {
            FastScalarExpr::Const(c) => {
                self.instrs.push(BcInstr::Const(*c));
                self.push_depth(1);
            },
            FastScalarExpr::Arg => {
                self.instrs.push(BcInstr::Const(0.0));
                self.push_depth(1);
            },
            FastScalarExpr::Slot(idx) => {
                self.instrs.push(BcInstr::Load(*idx as u32));
                self.push_depth(1);
            },
            FastScalarExpr::Neg(a) => self.emit_unary(a, BcInstr::Neg),
            FastScalarExpr::Not(a) => self.emit_unary(a, BcInstr::Not),
            FastScalarExpr::Sin(a) => self.emit_unary(a, BcInstr::Sin),
            FastScalarExpr::Cos(a) => self.emit_unary(a, BcInstr::Cos),
            FastScalarExpr::Tan(a) => self.emit_unary(a, BcInstr::Tan),
            FastScalarExpr::Sqrt(a) => self.emit_unary(a, BcInstr::Sqrt),
            FastScalarExpr::Exp(a) => self.emit_unary(a, BcInstr::Exp),
            FastScalarExpr::Log(a) => self.emit_unary(a, BcInstr::Log),
            FastScalarExpr::Abs(a) => self.emit_unary(a, BcInstr::Abs),
            FastScalarExpr::Floor(a) => self.emit_unary(a, BcInstr::Floor),
            FastScalarExpr::Ceil(a) => self.emit_unary(a, BcInstr::Ceil),
            FastScalarExpr::Round(a) => self.emit_unary(a, BcInstr::Round),
            FastScalarExpr::Signum(a) => self.emit_unary(a, BcInstr::Signum),
            FastScalarExpr::Fract(a) => self.emit_unary(a, BcInstr::Fract),
            FastScalarExpr::Deg(a) => self.emit_unary(a, BcInstr::Deg),
            FastScalarExpr::Rad(a) => self.emit_unary(a, BcInstr::Rad),
            FastScalarExpr::Atan(a) => self.emit_unary(a, BcInstr::Atan),
            FastScalarExpr::SeededRand(a) => self.emit_unary(a, BcInstr::SeededRand),

            FastScalarExpr::Add(l, r) => self.emit_binary(l, r, BcInstr::Add),
            FastScalarExpr::Sub(l, r) => self.emit_binary(l, r, BcInstr::Sub),
            FastScalarExpr::Mul(l, r) => self.emit_binary(l, r, BcInstr::Mul),
            FastScalarExpr::Div(l, r) => self.emit_binary(l, r, BcInstr::Div),
            FastScalarExpr::Mod(l, r) => self.emit_binary(l, r, BcInstr::Mod),
            FastScalarExpr::Pow(l, r) => self.emit_binary(l, r, BcInstr::Pow),
            FastScalarExpr::Eq(l, r) => self.emit_binary(l, r, BcInstr::Eq),
            FastScalarExpr::Neq(l, r) => self.emit_binary(l, r, BcInstr::Neq),
            FastScalarExpr::Lt(l, r) => self.emit_binary(l, r, BcInstr::Lt),
            FastScalarExpr::Gt(l, r) => self.emit_binary(l, r, BcInstr::Gt),
            FastScalarExpr::Lte(l, r) => self.emit_binary(l, r, BcInstr::Lte),
            FastScalarExpr::Gte(l, r) => self.emit_binary(l, r, BcInstr::Gte),
            FastScalarExpr::Min(l, r) => self.emit_binary(l, r, BcInstr::Min),
            FastScalarExpr::Max(l, r) => self.emit_binary(l, r, BcInstr::Max),
            FastScalarExpr::Hypot(l, r) => self.emit_binary(l, r, BcInstr::Hypot),
            FastScalarExpr::Step(edge, x) => self.emit_binary(edge, x, BcInstr::Step),
            FastScalarExpr::Atan2(y, x) => self.emit_binary(y, x, BcInstr::Atan2),
            FastScalarExpr::SeededNoise(s, v) => self.emit_binary(s, v, BcInstr::SeededNoise),

            FastScalarExpr::MulAdd(a, b, c) => self.emit_ternary(a, b, c, BcInstr::MulAdd),
            FastScalarExpr::Clamp(v, lo, hi) => self.emit_ternary(v, lo, hi, BcInstr::Clamp),
            FastScalarExpr::Lerp(s, e, t) => self.emit_ternary(s, e, t, BcInstr::Lerp),

            FastScalarExpr::And(l, r) => {
                self.emit_expr(l);
                let jz_idx = self.instrs.len();
                self.instrs.push(BcInstr::JumpIfZeroPeek(0));
                self.instrs.push(BcInstr::Pop);
                self.pop_depth(1);
                self.emit_expr(r);
                self.instrs.push(BcInstr::ToBool);
                let end_pc = self.instrs.len() as u32;
                self.instrs[jz_idx] = BcInstr::JumpIfZeroPeek(end_pc);
            },
            FastScalarExpr::Or(l, r) => {
                self.emit_expr(l);
                self.instrs.push(BcInstr::ToBool);
                let jnz_idx = self.instrs.len();
                self.instrs.push(BcInstr::JumpIfNonZeroPeek(0));
                self.instrs.push(BcInstr::Pop);
                self.pop_depth(1);
                self.emit_expr(r);
                self.instrs.push(BcInstr::ToBool);
                let end_pc = self.instrs.len() as u32;
                self.instrs[jnz_idx] = BcInstr::JumpIfNonZeroPeek(end_pc);
            },
            FastScalarExpr::Select(cond, then_e, else_e) => {
                self.emit_expr(cond);
                let jz_idx = self.instrs.len();
                self.instrs.push(BcInstr::JumpIfZero(0));
                self.pop_depth(1);
                let saved = self.depth;
                self.emit_expr(then_e);
                let jmp_idx = self.instrs.len();
                self.instrs.push(BcInstr::Jump(0));
                let else_pc = self.instrs.len() as u32;
                self.instrs[jz_idx] = BcInstr::JumpIfZero(else_pc);
                self.depth = saved;
                self.emit_expr(else_e);
                let end_pc = self.instrs.len() as u32;
                self.instrs[jmp_idx] = BcInstr::Jump(end_pc);
                self.depth = saved + 1;
            },
        }
    }

    fn emit_unary(&mut self, inner: &FastScalarExpr, op: BcInstr) {
        self.emit_expr(inner);
        self.instrs.push(op);
    }

    fn emit_binary(&mut self, l: &FastScalarExpr, r: &FastScalarExpr, op: BcInstr) {
        self.emit_expr(l);
        self.emit_expr(r);
        self.instrs.push(op);
        self.pop_depth(1);
    }

    fn emit_ternary(
        &mut self,
        a: &FastScalarExpr,
        b: &FastScalarExpr,
        c: &FastScalarExpr,
        op: BcInstr,
    ) {
        self.emit_expr(a);
        self.emit_expr(b);
        self.emit_expr(c);
        self.instrs.push(op);
        self.pop_depth(2);
    }
}
