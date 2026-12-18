//! Flat register bytecode compiler and scalar / 4-wide batch evaluator for
//! [`super::FastScalarPlan`].
//!
//! Eliminates recursive `FastScalarExpr` tree pointer chasing and enables
//! 4-wide batched evaluation (`eval_1_batch4`, `eval_2_batch4`) with
//! deduplicated constant/series tables and panic-safe `Clamp` guarding for
//! eager `Select` branches.

use std::collections::HashMap;
use std::sync::Arc;

use smallvec::SmallVec;

use super::FastScalarExpr;
use super::plan::FastPlanStep;
use crate::timeline::evolve::BakedSeries;

/// Compact flat register instruction for scalar and 4-wide batch evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FastOp {
    Const {
        dst: u16,
        idx: u16,
    },
    Copy {
        dst: u16,
        src: u16,
    },
    Neg {
        dst: u16,
        src: u16,
    },
    Not {
        dst: u16,
        src: u16,
    },
    Add {
        dst: u16,
        a: u16,
        b: u16,
    },
    Sub {
        dst: u16,
        a: u16,
        b: u16,
    },
    Mul {
        dst: u16,
        a: u16,
        b: u16,
    },
    MulAdd {
        dst: u16,
        a: u16,
        b: u16,
        c: u16,
    },
    Div {
        dst: u16,
        a: u16,
        b: u16,
    },
    Mod {
        dst: u16,
        a: u16,
        b: u16,
    },
    Pow {
        dst: u16,
        a: u16,
        b: u16,
    },
    Eq {
        dst: u16,
        a: u16,
        b: u16,
    },
    Neq {
        dst: u16,
        a: u16,
        b: u16,
    },
    Lt {
        dst: u16,
        a: u16,
        b: u16,
    },
    Gt {
        dst: u16,
        a: u16,
        b: u16,
    },
    Lte {
        dst: u16,
        a: u16,
        b: u16,
    },
    Gte {
        dst: u16,
        a: u16,
        b: u16,
    },
    And {
        dst: u16,
        a: u16,
        b: u16,
    },
    Or {
        dst: u16,
        a: u16,
        b: u16,
    },
    Select {
        dst: u16,
        cond: u16,
        yes: u16,
        no: u16,
    },
    Sin {
        dst: u16,
        src: u16,
    },
    Cos {
        dst: u16,
        src: u16,
    },
    Tan {
        dst: u16,
        src: u16,
    },
    Sqrt {
        dst: u16,
        src: u16,
    },
    Exp {
        dst: u16,
        src: u16,
    },
    Log {
        dst: u16,
        src: u16,
    },
    Abs {
        dst: u16,
        src: u16,
    },
    Floor {
        dst: u16,
        src: u16,
    },
    Ceil {
        dst: u16,
        src: u16,
    },
    Round {
        dst: u16,
        src: u16,
    },
    Signum {
        dst: u16,
        src: u16,
    },
    Fract {
        dst: u16,
        src: u16,
    },
    Deg {
        dst: u16,
        src: u16,
    },
    Rad {
        dst: u16,
        src: u16,
    },
    Min {
        dst: u16,
        a: u16,
        b: u16,
    },
    Max {
        dst: u16,
        a: u16,
        b: u16,
    },
    Clamp {
        dst: u16,
        val: u16,
        lo: u16,
        hi: u16,
    },
    Lerp {
        dst: u16,
        s: u16,
        e: u16,
        t: u16,
    },
    Hypot {
        dst: u16,
        a: u16,
        b: u16,
    },
    Step {
        dst: u16,
        edge: u16,
        x: u16,
    },
    Atan {
        dst: u16,
        src: u16,
    },
    Atan2 {
        dst: u16,
        y: u16,
        x: u16,
    },
    SeededRand {
        dst: u16,
        src: u16,
    },
    SeededNoise {
        dst: u16,
        seed: u16,
        val: u16,
    },
    SampleSeries {
        dst: u16,
        series_idx: u16,
        component: u8,
        time: u16,
    },
}

/// Compiled flat bytecode representation of a [`super::FastScalarPlan`].
#[derive(Clone, Debug)]
pub(crate) struct FastScalarBytecode {
    pub(crate) ops: Box<[FastOp]>,
    pub(crate) consts: Box<[f64]>,
    pub(crate) series: Box<[Arc<BakedSeries>]>,
    pub(crate) arg0_reg: u16,
    pub(crate) out_reg: u16,
    pub(crate) total_regs: usize,
}

impl FastScalarBytecode {
    /// Compile a plan's steps and output expression into flat register bytecode.
    /// Returns `None` only if register or table indices exceed `u16::MAX`.
    pub(crate) fn compile(
        num_slots: usize,
        steps: &[FastPlanStep],
        output: &FastScalarExpr,
    ) -> Option<Self> {
        let arg0_reg = u16::try_from(num_slots).ok()?;
        let temp_base = num_slots.checked_add(1)?;
        let mut compiler = BytecodeCompiler {
            num_slots,
            arg0_reg,
            temp_sp: temp_base,
            max_regs: temp_base,
            ops: Vec::new(),
            consts: Vec::new(),
            const_map: HashMap::new(),
            series: Vec::new(),
        };

        for step in steps {
            match step {
                FastPlanStep::Let { dst, expr } => {
                    let dst_reg = u16::try_from(*dst).ok()?;
                    compiler.emit_expr(expr, Some(dst_reg))?;
                    compiler.temp_sp = temp_base;
                },
                FastPlanStep::SampleBakedSeries {
                    dst,
                    series,
                    component,
                    time,
                } => {
                    let dst_reg = u16::try_from(*dst).ok()?;
                    let time_reg = compiler.emit_expr(time, None)?;
                    let series_idx = compiler.intern_series(series)?;
                    compiler.ops.push(FastOp::SampleSeries {
                        dst: dst_reg,
                        series_idx,
                        component: *component,
                        time: time_reg,
                    });
                    compiler.temp_sp = temp_base;
                },
            }
        }

        let out_reg = compiler.emit_expr(output, None)?;
        let total_regs = compiler.max_regs.max(out_reg as usize + 1);
        Some(Self {
            ops: compiler.ops.into_boxed_slice(),
            consts: compiler.consts.into_boxed_slice(),
            series: compiler.series.into_boxed_slice(),
            arg0_reg,
            out_reg,
            total_regs,
        })
    }

    #[inline]
    pub(crate) fn eval_1(&self, x: f64, scratch: &mut SmallVec<[f64; 16]>) -> f64 {
        if scratch.len() < self.total_regs {
            scratch.resize(self.total_regs, 0.0);
        }
        let regs = &mut scratch[..self.total_regs];
        regs[self.arg0_reg as usize] = x;
        exec_scalar(&self.ops, &self.consts, &self.series, regs);
        regs[self.out_reg as usize]
    }

    #[inline]
    pub(crate) fn eval_2(
        &self,
        x: f64,
        y: f64,
        y_slot: Option<usize>,
        scratch: &mut SmallVec<[f64; 16]>,
    ) -> f64 {
        if scratch.len() < self.total_regs {
            scratch.resize(self.total_regs, 0.0);
        }
        let regs = &mut scratch[..self.total_regs];
        regs[self.arg0_reg as usize] = x;
        if let Some(slot) = y_slot {
            regs[slot] = y;
        }
        exec_scalar(&self.ops, &self.consts, &self.series, regs);
        regs[self.out_reg as usize]
    }

    #[inline]
    pub(crate) fn eval_args(
        &self,
        args: &[f64],
        extra_param_slots: &[usize],
        scratch: &mut SmallVec<[f64; 16]>,
    ) -> f64 {
        if scratch.len() < self.total_regs {
            scratch.resize(self.total_regs, 0.0);
        }
        let regs = &mut scratch[..self.total_regs];
        regs[self.arg0_reg as usize] = args.first().copied().unwrap_or(0.0);
        for (&slot, &val) in extra_param_slots.iter().zip(args.iter().skip(1)) {
            regs[slot] = val;
        }
        exec_scalar(&self.ops, &self.consts, &self.series, regs);
        regs[self.out_reg as usize]
    }

    #[inline]
    pub(crate) fn eval_1_batch4(
        &self,
        xs: [f64; 4],
        scratch: &mut SmallVec<[f64; 64]>,
    ) -> [f64; 4] {
        let needed = self.total_regs * 4;
        if scratch.len() < needed {
            scratch.resize(needed, 0.0);
        }
        let regs = &mut scratch[..needed];
        store4(regs, self.arg0_reg, xs);
        exec_batch4(&self.ops, &self.consts, &self.series, regs);
        load4(regs, self.out_reg)
    }

    #[inline]
    pub(crate) fn eval_2_batch4(
        &self,
        xs: [f64; 4],
        ys: [f64; 4],
        y_slot: Option<usize>,
        scratch: &mut SmallVec<[f64; 64]>,
    ) -> [f64; 4] {
        let needed = self.total_regs * 4;
        if scratch.len() < needed {
            scratch.resize(needed, 0.0);
        }
        let regs = &mut scratch[..needed];
        store4(regs, self.arg0_reg, xs);
        if let Some(slot) = y_slot {
            store4(regs, slot as u16, ys);
        }
        exec_batch4(&self.ops, &self.consts, &self.series, regs);
        load4(regs, self.out_reg)
    }
}

struct BytecodeCompiler {
    num_slots: usize,
    arg0_reg: u16,
    temp_sp: usize,
    max_regs: usize,
    ops: Vec<FastOp>,
    consts: Vec<f64>,
    const_map: HashMap<u64, u16>,
    series: Vec<Arc<BakedSeries>>,
}

impl BytecodeCompiler {
    fn intern_const(&mut self, val: f64) -> Option<u16> {
        let bits = val.to_bits();
        if let Some(&idx) = self.const_map.get(&bits) {
            return Some(idx);
        }
        let idx = u16::try_from(self.consts.len()).ok()?;
        self.consts.push(val);
        self.const_map.insert(bits, idx);
        Some(idx)
    }

    fn intern_series(&mut self, series: &Arc<BakedSeries>) -> Option<u16> {
        let id = series.content_identity();
        if let Some(pos) = self
            .series
            .iter()
            .position(|s| Arc::ptr_eq(s, series) || s.content_identity() == id)
        {
            return u16::try_from(pos).ok();
        }
        let idx = u16::try_from(self.series.len()).ok()?;
        self.series.push(Arc::clone(series));
        Some(idx)
    }

    fn finish_reg(&mut self, saved_sp: usize, target: Option<u16>) -> Option<u16> {
        let dst = match target {
            Some(t) => {
                self.temp_sp = saved_sp;
                t
            },
            None => {
                let r = u16::try_from(saved_sp).ok()?;
                self.temp_sp = saved_sp + 1;
                r
            },
        };
        self.max_regs = self.max_regs.max(self.temp_sp.max(dst as usize + 1));
        Some(dst)
    }

    fn emit_unary(
        &mut self,
        inner: &FastScalarExpr,
        target: Option<u16>,
        make: fn(u16, u16) -> FastOp,
    ) -> Option<u16> {
        let saved_sp = self.temp_sp;
        let src = self.emit_expr(inner, None)?;
        let dst = self.finish_reg(saved_sp, target)?;
        self.ops.push(make(dst, src));
        Some(dst)
    }

    fn emit_binary(
        &mut self,
        l: &FastScalarExpr,
        r: &FastScalarExpr,
        target: Option<u16>,
        make: fn(u16, u16, u16) -> FastOp,
    ) -> Option<u16> {
        let saved_sp = self.temp_sp;
        let a = self.emit_expr(l, None)?;
        let b = self.emit_expr(r, None)?;
        let dst = self.finish_reg(saved_sp, target)?;
        self.ops.push(make(dst, a, b));
        Some(dst)
    }

    fn emit_ternary(
        &mut self,
        e0: &FastScalarExpr,
        e1: &FastScalarExpr,
        e2: &FastScalarExpr,
        target: Option<u16>,
        make: fn(u16, u16, u16, u16) -> FastOp,
    ) -> Option<u16> {
        let saved_sp = self.temp_sp;
        let r0 = self.emit_expr(e0, None)?;
        let r1 = self.emit_expr(e1, None)?;
        let r2 = self.emit_expr(e2, None)?;
        let dst = self.finish_reg(saved_sp, target)?;
        self.ops.push(make(dst, r0, r1, r2));
        Some(dst)
    }

    fn emit_expr(&mut self, expr: &FastScalarExpr, target: Option<u16>) -> Option<u16> {
        match expr {
            FastScalarExpr::Const(c) => {
                let saved_sp = self.temp_sp;
                let idx = self.intern_const(*c)?;
                let dst = self.finish_reg(saved_sp, target)?;
                self.ops.push(FastOp::Const { dst, idx });
                Some(dst)
            },
            FastScalarExpr::Arg => {
                if let Some(dst) = target {
                    self.ops.push(FastOp::Copy {
                        dst,
                        src: self.arg0_reg,
                    });
                    Some(dst)
                } else {
                    Some(self.arg0_reg)
                }
            },
            FastScalarExpr::Slot(idx) => {
                if *idx >= self.num_slots {
                    return self.emit_expr(&FastScalarExpr::Const(f64::NAN), target);
                }
                let src = u16::try_from(*idx).ok()?;
                if let Some(dst) = target {
                    if dst != src {
                        self.ops.push(FastOp::Copy { dst, src });
                    }
                    Some(dst)
                } else {
                    Some(src)
                }
            },
            FastScalarExpr::Neg(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Neg { dst, src })
            },
            FastScalarExpr::Not(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Not { dst, src })
            },
            FastScalarExpr::Sin(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Sin { dst, src })
            },
            FastScalarExpr::Cos(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Cos { dst, src })
            },
            FastScalarExpr::Tan(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Tan { dst, src })
            },
            FastScalarExpr::Sqrt(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Sqrt { dst, src })
            },
            FastScalarExpr::Exp(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Exp { dst, src })
            },
            FastScalarExpr::Log(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Log { dst, src })
            },
            FastScalarExpr::Abs(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Abs { dst, src })
            },
            FastScalarExpr::Floor(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Floor { dst, src })
            },
            FastScalarExpr::Ceil(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Ceil { dst, src })
            },
            FastScalarExpr::Round(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Round { dst, src })
            },
            FastScalarExpr::Signum(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Signum { dst, src })
            },
            FastScalarExpr::Fract(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Fract { dst, src })
            },
            FastScalarExpr::Deg(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Deg { dst, src })
            },
            FastScalarExpr::Rad(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Rad { dst, src })
            },
            FastScalarExpr::Atan(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::Atan { dst, src })
            },
            FastScalarExpr::SeededRand(a) => {
                self.emit_unary(a, target, |dst, src| FastOp::SeededRand { dst, src })
            },
            FastScalarExpr::Add(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Add { dst, a, b })
            },
            FastScalarExpr::Sub(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Sub { dst, a, b })
            },
            FastScalarExpr::Mul(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Mul { dst, a, b })
            },
            FastScalarExpr::Div(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Div { dst, a, b })
            },
            FastScalarExpr::Mod(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Mod { dst, a, b })
            },
            FastScalarExpr::Pow(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Pow { dst, a, b })
            },
            FastScalarExpr::Eq(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Eq { dst, a, b })
            },
            FastScalarExpr::Neq(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Neq { dst, a, b })
            },
            FastScalarExpr::Lt(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Lt { dst, a, b })
            },
            FastScalarExpr::Gt(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Gt { dst, a, b })
            },
            FastScalarExpr::Lte(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Lte { dst, a, b })
            },
            FastScalarExpr::Gte(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Gte { dst, a, b })
            },
            FastScalarExpr::And(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::And { dst, a, b })
            },
            FastScalarExpr::Or(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Or { dst, a, b })
            },
            FastScalarExpr::Min(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Min { dst, a, b })
            },
            FastScalarExpr::Max(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Max { dst, a, b })
            },
            FastScalarExpr::Hypot(l, r) => {
                self.emit_binary(l, r, target, |dst, a, b| FastOp::Hypot { dst, a, b })
            },
            FastScalarExpr::Step(edge, x) => {
                self.emit_binary(edge, x, target, |dst, edge, x| FastOp::Step { dst, edge, x })
            },
            FastScalarExpr::Atan2(y, x) => {
                self.emit_binary(y, x, target, |dst, y, x| FastOp::Atan2 { dst, y, x })
            },
            FastScalarExpr::SeededNoise(s, v) => {
                self.emit_binary(s, v, target, |dst, seed, val| FastOp::SeededNoise {
                    dst,
                    seed,
                    val,
                })
            },
            FastScalarExpr::MulAdd(a, b, c) => {
                self.emit_ternary(a, b, c, target, |dst, a, b, c| FastOp::MulAdd { dst, a, b, c })
            },
            FastScalarExpr::Select(c, y, n) => {
                self.emit_ternary(c, y, n, target, |dst, cond, yes, no| FastOp::Select {
                    dst,
                    cond,
                    yes,
                    no,
                })
            },
            FastScalarExpr::Clamp(v, lo, hi) => {
                self.emit_ternary(v, lo, hi, target, |dst, val, lo, hi| FastOp::Clamp {
                    dst,
                    val,
                    lo,
                    hi,
                })
            },
            FastScalarExpr::Lerp(s, e, t) => {
                self.emit_ternary(s, e, t, target, |dst, s, e, t| FastOp::Lerp { dst, s, e, t })
            },
        }
    }
}

/// Panic-safe clamp matching `f64::clamp` whenever `lo <= hi` (finite/ordered)
/// and returning `NaN` instead of panicking on inactive eager `Select` lanes.
#[inline(always)]
fn safe_clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if lo <= hi { v.clamp(lo, hi) } else { f64::NAN }
}

#[inline(always)]
fn seeded_rand_f64(seed: f64) -> f64 {
    let hash = crate::timeline::builtins::splitmix64(seed.to_bits());
    hash as f64 / u64::MAX as f64
}

#[inline(always)]
fn load4(regs: &[f64], reg: u16) -> [f64; 4] {
    let base = (reg as usize) * 4;
    [regs[base], regs[base + 1], regs[base + 2], regs[base + 3]]
}

#[inline(always)]
fn store4(regs: &mut [f64], reg: u16, vals: [f64; 4]) {
    let base = (reg as usize) * 4;
    regs[base] = vals[0];
    regs[base + 1] = vals[1];
    regs[base + 2] = vals[2];
    regs[base + 3] = vals[3];
}

#[inline(always)]
fn map1_4(regs: &mut [f64], dst: u16, src: u16, f: impl Fn(f64) -> f64) {
    let s = load4(regs, src);
    store4(regs, dst, [f(s[0]), f(s[1]), f(s[2]), f(s[3])]);
}

#[inline(always)]
fn map2_4(regs: &mut [f64], dst: u16, a: u16, b: u16, f: impl Fn(f64, f64) -> f64) {
    let va = load4(regs, a);
    let vb = load4(regs, b);
    store4(
        regs,
        dst,
        [
            f(va[0], vb[0]),
            f(va[1], vb[1]),
            f(va[2], vb[2]),
            f(va[3], vb[3]),
        ],
    );
}

#[inline(always)]
fn map3_4(regs: &mut [f64], dst: u16, a: u16, b: u16, c: u16, f: impl Fn(f64, f64, f64) -> f64) {
    let va = load4(regs, a);
    let vb = load4(regs, b);
    let vc = load4(regs, c);
    store4(
        regs,
        dst,
        [
            f(va[0], vb[0], vc[0]),
            f(va[1], vb[1], vc[1]),
            f(va[2], vb[2], vc[2]),
            f(va[3], vb[3], vc[3]),
        ],
    );
}

#[inline]
fn exec_scalar(ops: &[FastOp], consts: &[f64], series: &[Arc<BakedSeries>], regs: &mut [f64]) {
    use crate::timeline::builtins::seeded_noise;
    use crate::timeline::utils::{safe_div, safe_rem};

    for &op in ops {
        match op {
            FastOp::Const { dst, idx } => regs[dst as usize] = consts[idx as usize],
            FastOp::Copy { dst, src } => regs[dst as usize] = regs[src as usize],
            FastOp::Neg { dst, src } => regs[dst as usize] = -regs[src as usize],
            FastOp::Not { dst, src } => {
                regs[dst as usize] = if regs[src as usize] != 0.0 { 0.0 } else { 1.0 };
            },
            FastOp::Add { dst, a, b } => regs[dst as usize] = regs[a as usize] + regs[b as usize],
            FastOp::Sub { dst, a, b } => regs[dst as usize] = regs[a as usize] - regs[b as usize],
            FastOp::Mul { dst, a, b } => regs[dst as usize] = regs[a as usize] * regs[b as usize],
            FastOp::MulAdd { dst, a, b, c } => {
                regs[dst as usize] = regs[a as usize] * regs[b as usize] + regs[c as usize];
            },
            FastOp::Div { dst, a, b } => {
                regs[dst as usize] = safe_div(regs[a as usize], regs[b as usize]);
            },
            FastOp::Mod { dst, a, b } => {
                regs[dst as usize] = safe_rem(regs[a as usize], regs[b as usize]);
            },
            FastOp::Pow { dst, a, b } => {
                regs[dst as usize] = regs[a as usize].powf(regs[b as usize]);
            },
            FastOp::Eq { dst, a, b } => {
                regs[dst as usize] = if regs[a as usize] == regs[b as usize] {
                    1.0
                } else {
                    0.0
                };
            },
            FastOp::Neq { dst, a, b } => {
                regs[dst as usize] = if regs[a as usize] != regs[b as usize] {
                    1.0
                } else {
                    0.0
                };
            },
            FastOp::Lt { dst, a, b } => {
                regs[dst as usize] = if regs[a as usize] < regs[b as usize] {
                    1.0
                } else {
                    0.0
                };
            },
            FastOp::Gt { dst, a, b } => {
                regs[dst as usize] = if regs[a as usize] > regs[b as usize] {
                    1.0
                } else {
                    0.0
                };
            },
            FastOp::Lte { dst, a, b } => {
                regs[dst as usize] = if regs[a as usize] <= regs[b as usize] {
                    1.0
                } else {
                    0.0
                };
            },
            FastOp::Gte { dst, a, b } => {
                regs[dst as usize] = if regs[a as usize] >= regs[b as usize] {
                    1.0
                } else {
                    0.0
                };
            },
            FastOp::And { dst, a, b } => {
                regs[dst as usize] = if regs[a as usize] != 0.0 && regs[b as usize] != 0.0 {
                    1.0
                } else {
                    0.0
                };
            },
            FastOp::Or { dst, a, b } => {
                regs[dst as usize] = if regs[a as usize] != 0.0 || regs[b as usize] != 0.0 {
                    1.0
                } else {
                    0.0
                };
            },
            FastOp::Select { dst, cond, yes, no } => {
                regs[dst as usize] = if regs[cond as usize] != 0.0 {
                    regs[yes as usize]
                } else {
                    regs[no as usize]
                };
            },
            FastOp::Sin { dst, src } => regs[dst as usize] = regs[src as usize].sin(),
            FastOp::Cos { dst, src } => regs[dst as usize] = regs[src as usize].cos(),
            FastOp::Tan { dst, src } => regs[dst as usize] = regs[src as usize].tan(),
            FastOp::Sqrt { dst, src } => regs[dst as usize] = regs[src as usize].sqrt(),
            FastOp::Exp { dst, src } => regs[dst as usize] = regs[src as usize].exp(),
            FastOp::Log { dst, src } => regs[dst as usize] = regs[src as usize].ln(),
            FastOp::Abs { dst, src } => regs[dst as usize] = regs[src as usize].abs(),
            FastOp::Floor { dst, src } => regs[dst as usize] = regs[src as usize].floor(),
            FastOp::Ceil { dst, src } => regs[dst as usize] = regs[src as usize].ceil(),
            FastOp::Round { dst, src } => regs[dst as usize] = regs[src as usize].round(),
            FastOp::Signum { dst, src } => regs[dst as usize] = regs[src as usize].signum(),
            FastOp::Fract { dst, src } => regs[dst as usize] = regs[src as usize].fract(),
            FastOp::Deg { dst, src } => {
                regs[dst as usize] = regs[src as usize] * std::f64::consts::PI / 180.0;
            },
            FastOp::Rad { dst, src } => {
                regs[dst as usize] = regs[src as usize] * 180.0 / std::f64::consts::PI;
            },
            FastOp::Min { dst, a, b } => {
                regs[dst as usize] = regs[a as usize].min(regs[b as usize]);
            },
            FastOp::Max { dst, a, b } => {
                regs[dst as usize] = regs[a as usize].max(regs[b as usize]);
            },
            FastOp::Clamp { dst, val, lo, hi } => {
                regs[dst as usize] =
                    safe_clamp(regs[val as usize], regs[lo as usize], regs[hi as usize]);
            },
            FastOp::Lerp { dst, s, e, t } => {
                let sv = regs[s as usize];
                regs[dst as usize] = sv + (regs[e as usize] - sv) * regs[t as usize];
            },
            FastOp::Hypot { dst, a, b } => {
                regs[dst as usize] = regs[a as usize].hypot(regs[b as usize]);
            },
            FastOp::Step { dst, edge, x } => {
                regs[dst as usize] = if regs[x as usize] < regs[edge as usize] {
                    0.0
                } else {
                    1.0
                };
            },
            FastOp::Atan { dst, src } => regs[dst as usize] = regs[src as usize].atan(),
            FastOp::Atan2 { dst, y, x } => {
                regs[dst as usize] = regs[y as usize].atan2(regs[x as usize]);
            },
            FastOp::SeededRand { dst, src } => {
                regs[dst as usize] = seeded_rand_f64(regs[src as usize]);
            },
            FastOp::SeededNoise { dst, seed, val } => {
                regs[dst as usize] = seeded_noise(regs[seed as usize], regs[val as usize]);
            },
            FastOp::SampleSeries {
                dst,
                series_idx,
                component,
                time,
            } => {
                let t_s = regs[time as usize];
                regs[dst as usize] = series[series_idx as usize]
                    .evaluate_component(t_s, component as usize)
                    .unwrap_or(f64::NAN);
            },
        }
    }
}

#[inline]
fn exec_batch4(ops: &[FastOp], consts: &[f64], series: &[Arc<BakedSeries>], regs: &mut [f64]) {
    use crate::timeline::builtins::seeded_noise;
    use crate::timeline::utils::{safe_div, safe_rem};

    for &op in ops {
        match op {
            FastOp::Const { dst, idx } => store4(regs, dst, [consts[idx as usize]; 4]),
            FastOp::Copy { dst, src } => store4(regs, dst, load4(regs, src)),
            FastOp::Neg { dst, src } => map1_4(regs, dst, src, |v| -v),
            FastOp::Not { dst, src } => {
                map1_4(regs, dst, src, |v| if v != 0.0 { 0.0 } else { 1.0 })
            },
            FastOp::Add { dst, a, b } => map2_4(regs, dst, a, b, |x, y| x + y),
            FastOp::Sub { dst, a, b } => map2_4(regs, dst, a, b, |x, y| x - y),
            FastOp::Mul { dst, a, b } => map2_4(regs, dst, a, b, |x, y| x * y),
            FastOp::MulAdd { dst, a, b, c } => map3_4(regs, dst, a, b, c, |x, y, z| x * y + z),
            FastOp::Div { dst, a, b } => map2_4(regs, dst, a, b, safe_div),
            FastOp::Mod { dst, a, b } => map2_4(regs, dst, a, b, safe_rem),
            FastOp::Pow { dst, a, b } => map2_4(regs, dst, a, b, f64::powf),
            FastOp::Eq { dst, a, b } => {
                map2_4(regs, dst, a, b, |x, y| if x == y { 1.0 } else { 0.0 })
            },
            FastOp::Neq { dst, a, b } => {
                map2_4(regs, dst, a, b, |x, y| if x != y { 1.0 } else { 0.0 })
            },
            FastOp::Lt { dst, a, b } => {
                map2_4(regs, dst, a, b, |x, y| if x < y { 1.0 } else { 0.0 })
            },
            FastOp::Gt { dst, a, b } => {
                map2_4(regs, dst, a, b, |x, y| if x > y { 1.0 } else { 0.0 })
            },
            FastOp::Lte { dst, a, b } => {
                map2_4(regs, dst, a, b, |x, y| if x <= y { 1.0 } else { 0.0 })
            },
            FastOp::Gte { dst, a, b } => {
                map2_4(regs, dst, a, b, |x, y| if x >= y { 1.0 } else { 0.0 })
            },
            FastOp::And { dst, a, b } => {
                map2_4(regs, dst, a, b, |x, y| if x != 0.0 && y != 0.0 { 1.0 } else { 0.0 });
            },
            FastOp::Or { dst, a, b } => {
                map2_4(regs, dst, a, b, |x, y| if x != 0.0 || y != 0.0 { 1.0 } else { 0.0 });
            },
            FastOp::Select { dst, cond, yes, no } => {
                map3_4(regs, dst, cond, yes, no, |c, y, n| if c != 0.0 { y } else { n });
            },
            FastOp::Sin { dst, src } => map1_4(regs, dst, src, f64::sin),
            FastOp::Cos { dst, src } => map1_4(regs, dst, src, f64::cos),
            FastOp::Tan { dst, src } => map1_4(regs, dst, src, f64::tan),
            FastOp::Sqrt { dst, src } => map1_4(regs, dst, src, f64::sqrt),
            FastOp::Exp { dst, src } => map1_4(regs, dst, src, f64::exp),
            FastOp::Log { dst, src } => map1_4(regs, dst, src, f64::ln),
            FastOp::Abs { dst, src } => map1_4(regs, dst, src, f64::abs),
            FastOp::Floor { dst, src } => map1_4(regs, dst, src, f64::floor),
            FastOp::Ceil { dst, src } => map1_4(regs, dst, src, f64::ceil),
            FastOp::Round { dst, src } => map1_4(regs, dst, src, f64::round),
            FastOp::Signum { dst, src } => map1_4(regs, dst, src, f64::signum),
            FastOp::Fract { dst, src } => map1_4(regs, dst, src, f64::fract),
            FastOp::Deg { dst, src } => {
                map1_4(regs, dst, src, |v| v * std::f64::consts::PI / 180.0)
            },
            FastOp::Rad { dst, src } => {
                map1_4(regs, dst, src, |v| v * 180.0 / std::f64::consts::PI)
            },
            FastOp::Min { dst, a, b } => map2_4(regs, dst, a, b, f64::min),
            FastOp::Max { dst, a, b } => map2_4(regs, dst, a, b, f64::max),
            FastOp::Clamp { dst, val, lo, hi } => map3_4(regs, dst, val, lo, hi, safe_clamp),
            FastOp::Lerp { dst, s, e, t } => {
                map3_4(regs, dst, s, e, t, |sv, ev, tv| sv + (ev - sv) * tv)
            },
            FastOp::Hypot { dst, a, b } => map2_4(regs, dst, a, b, f64::hypot),
            FastOp::Step { dst, edge, x } => {
                map2_4(regs, dst, edge, x, |e, xv| if xv < e { 0.0 } else { 1.0 });
            },
            FastOp::Atan { dst, src } => map1_4(regs, dst, src, f64::atan),
            FastOp::Atan2 { dst, y, x } => map2_4(regs, dst, y, x, f64::atan2),
            FastOp::SeededRand { dst, src } => map1_4(regs, dst, src, seeded_rand_f64),
            FastOp::SeededNoise { dst, seed, val } => map2_4(regs, dst, seed, val, seeded_noise),
            FastOp::SampleSeries {
                dst,
                series_idx,
                component,
                time,
            } => {
                let s = &series[series_idx as usize];
                let comp = component as usize;
                let ts = load4(regs, time);
                store4(
                    regs,
                    dst,
                    [
                        s.evaluate_component(ts[0], comp).unwrap_or(f64::NAN),
                        s.evaluate_component(ts[1], comp).unwrap_or(f64::NAN),
                        s.evaluate_component(ts[2], comp).unwrap_or(f64::NAN),
                        s.evaluate_component(ts[3], comp).unwrap_or(f64::NAN),
                    ],
                );
            },
        }
    }
}
