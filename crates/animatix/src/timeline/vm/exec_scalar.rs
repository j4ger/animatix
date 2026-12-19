//! Zero-allocation scalar/vector register VM executor and shared math kernels.

use smallvec::SmallVec;

use crate::timeline::builtins::{seeded_noise, splitmix64};
use crate::timeline::compiler::TypedList;
use crate::timeline::utils::{safe_div, safe_rem};

use super::isa::{CompiledProgram, Instr, ObjVal, Opcode};

impl CompiledProgram {
    /// Evaluate a 1-parameter scalar program with zero heap allocations.
    #[inline]
    pub fn eval_scalar_1(&self, x: f64, scratch: &mut SmallVec<[f64; 32]>) -> f64 {
        let regs = prepare_f_scratch(self.f_reg_count as usize, scratch);
        if let Some(p0) = self.param_slots.first() {
            regs[p0.reg as usize] = x;
        }
        self.exec_slots(regs);
        self.output_slot.map_or(0.0, |r| regs[r as usize])
    }

    /// Evaluate a 2-parameter scalar program with zero heap allocations.
    #[inline]
    pub fn eval_scalar_2(&self, x: f64, y: f64, scratch: &mut SmallVec<[f64; 32]>) -> f64 {
        let regs = prepare_f_scratch(self.f_reg_count as usize, scratch);
        if let Some(p0) = self.param_slots.first() {
            regs[p0.reg as usize] = x;
        }
        if let Some(p1) = self.param_slots.get(1) {
            regs[p1.reg as usize] = y;
        }
        self.exec_slots(regs);
        self.output_slot.map_or(0.0, |r| regs[r as usize])
    }

    /// Evaluate a 2-parameter `Vec2` program with zero heap allocations.
    #[inline]
    pub fn eval_vec2_2(&self, x: f64, y: f64, scratch: &mut SmallVec<[f64; 32]>) -> [f64; 2] {
        let regs = prepare_f_scratch(self.f_reg_count as usize, scratch);
        if let Some(p0) = self.param_slots.first() {
            regs[p0.reg as usize] = x;
        }
        if let Some(p1) = self.param_slots.get(1) {
            regs[p1.reg as usize] = y;
        }
        self.exec_slots(regs);
        match self.output_slot {
            Some(r) => [regs[r as usize], regs[r as usize + 1]],
            None => [0.0, 0.0],
        }
    }

    /// Evaluate a 2-parameter `Vec3` program with zero heap allocations.
    #[inline]
    pub fn eval_vec3_2(&self, x: f64, y: f64, scratch: &mut SmallVec<[f64; 32]>) -> [f64; 3] {
        let regs = prepare_f_scratch(self.f_reg_count as usize, scratch);
        if let Some(p0) = self.param_slots.first() {
            regs[p0.reg as usize] = x;
        }
        if let Some(p1) = self.param_slots.get(1) {
            regs[p1.reg as usize] = y;
        }
        self.exec_slots(regs);
        match self.output_slot {
            Some(r) => [regs[r as usize], regs[r as usize + 1], regs[r as usize + 2]],
            None => [0.0, 0.0, 0.0],
        }
    }

    /// Populate pre-deduplicated read-only F-rail constant registers once before execution.
    #[inline(always)]
    pub fn init_f_consts(&self, f_regs: &mut [f64]) {
        if self.f_const_inits.is_empty() {
            return;
        }
        for &(r, v) in &self.f_const_inits {
            f_regs[r as usize] = v;
        }
    }

    /// Execute in-place over caller-owned `f_regs`, initializing read-only constants first.
    #[inline(always)]
    pub fn exec_slots(&self, f_regs: &mut [f64]) {
        self.init_f_consts(f_regs);
        self.exec_slots_preinit(f_regs);
    }

    /// Execute in-place over caller-owned `f_regs` assuming [`Self::init_f_consts`] was
    /// already called (used by `evolve` step loops to avoid reloading constants per step).
    #[inline]
    pub fn exec_slots_preinit(&self, f_regs: &mut [f64]) {
        let code = &self.code;
        if !self.has_control_flow {
            for &instr in code {
                exec_f_instr(self, instr, f_regs);
            }
            return;
        }
        let len = code.len();
        let mut pc = 0usize;
        while pc < len {
            let instr = code[pc];
            pc += 1;
            match instr.op {
                Opcode::Jump => pc = instr.dst as usize,
                Opcode::JumpIfZero => {
                    if f_regs[instr.a as usize] == 0.0 {
                        pc = instr.dst as usize;
                    }
                },
                Opcode::JumpIfNonZero => {
                    if f_regs[instr.a as usize] != 0.0 {
                        pc = instr.dst as usize;
                    }
                },
                Opcode::Return => break,
                _ => exec_f_instr(self, instr, f_regs),
            }
        }
    }
}

#[inline(always)]
fn prepare_f_scratch(needed: usize, scratch: &mut SmallVec<[f64; 32]>) -> &mut [f64] {
    if scratch.len() < needed {
        scratch.resize(needed, 0.0);
    }
    &mut scratch[..needed]
}

/// Execute a single non-control-flow F-rail instruction. Shared by `exec_slots` and `exec_full`.
#[inline(always)]
pub(super) fn exec_f_instr(prog: &CompiledProgram, instr: Instr, f: &mut [f64]) {
    let d = instr.dst as usize;
    let a = instr.a as usize;
    let b = instr.b as usize;
    match instr.op {
        Opcode::LoadFConst => f[d] = prog.f_consts[a],
        Opcode::MovF => {
            let w = (instr.flags as usize).max(1);
            for i in 0..w {
                f[d + i] = f[a + i];
            }
        },
        Opcode::NegF => f[d] = -f[a],
        Opcode::NotB => f[d] = if f[a] != 0.0 { 0.0 } else { 1.0 },
        Opcode::SinF => f[d] = f[a].sin(),
        Opcode::CosF => f[d] = f[a].cos(),
        Opcode::TanF => f[d] = f[a].tan(),
        Opcode::AsinF => f[d] = f[a].asin(),
        Opcode::AcosF => f[d] = f[a].acos(),
        Opcode::AtanF => f[d] = f[a].atan(),
        Opcode::SinhF => f[d] = f[a].sinh(),
        Opcode::CoshF => f[d] = f[a].cosh(),
        Opcode::TanhF => f[d] = f[a].tanh(),
        Opcode::SqrtF => f[d] = f[a].sqrt(),
        Opcode::CbrtF => f[d] = f[a].cbrt(),
        Opcode::ExpF => f[d] = f[a].exp(),
        Opcode::LnF => f[d] = f[a].ln(),
        Opcode::Log2F => f[d] = f[a].log2(),
        Opcode::Log10F => f[d] = f[a].log10(),
        Opcode::AbsF => f[d] = f[a].abs(),
        Opcode::FloorF => f[d] = f[a].floor(),
        Opcode::CeilF => f[d] = f[a].ceil(),
        Opcode::RoundF => f[d] = f[a].round(),
        Opcode::SignumF => f[d] = f[a].signum(),
        Opcode::FractF => f[d] = f[a].fract(),
        Opcode::DegF => f[d] = f[a] * std::f64::consts::PI / 180.0,
        Opcode::RadF => f[d] = f[a] * 180.0 / std::f64::consts::PI,
        Opcode::SeededRandF => f[d] = seeded_rand_f64(f[a]),
        Opcode::FactorialF => f[d] = factorial_f64(f[a]),

        Opcode::AddF => f[d] = f[a] + f[b],
        Opcode::SubF => f[d] = f[a] - f[b],
        Opcode::MulF => f[d] = f[a] * f[b],
        Opcode::DivF => f[d] = safe_div(f[a], f[b]),
        Opcode::ModF => f[d] = safe_rem(f[a], f[b]),
        Opcode::PowF => f[d] = f[a].powf(f[b]),
        Opcode::EqF => f[d] = if f[a] == f[b] { 1.0 } else { 0.0 },
        Opcode::NeqF => f[d] = if f[a] != f[b] { 1.0 } else { 0.0 },
        Opcode::LtF => f[d] = if f[a] < f[b] { 1.0 } else { 0.0 },
        Opcode::GtF => f[d] = if f[a] > f[b] { 1.0 } else { 0.0 },
        Opcode::LteF => f[d] = if f[a] <= f[b] { 1.0 } else { 0.0 },
        Opcode::GteF => f[d] = if f[a] >= f[b] { 1.0 } else { 0.0 },
        Opcode::AndB => f[d] = if f[a] != 0.0 && f[b] != 0.0 { 1.0 } else { 0.0 },
        Opcode::OrB => f[d] = if f[a] != 0.0 || f[b] != 0.0 { 1.0 } else { 0.0 },
        Opcode::MinF => f[d] = f[a].min(f[b]),
        Opcode::MaxF => f[d] = f[a].max(f[b]),
        Opcode::HypotF => f[d] = f[a].hypot(f[b]),
        Opcode::StepF => f[d] = if f[b] < f[a] { 0.0 } else { 1.0 },
        Opcode::Atan2F => f[d] = f[a].atan2(f[b]),
        Opcode::SeededNoiseF => f[d] = seeded_noise(f[a], f[b]),

        Opcode::MulAddF => f[d] += f[a] * f[b],
        Opcode::ClampF => f[d] = safe_clamp(f[a], f[a + 1], f[a + 2]),
        Opcode::LerpF => f[d] = f[a] + (f[a + 1] - f[a]) * f[a + 2],
        Opcode::SelectF => f[d] = if f[a] != 0.0 { f[a + 1] } else { f[a + 2] },
        Opcode::SmoothstepF => f[d] = smoothstep_f64(f[a], f[a + 1], f[a + 2]),
        Opcode::CallScalar1 => {
            f[d] = animatix_core::builtins::scalar::ScalarOp::from_u8(instr.flags)
                .map_or(f64::NAN, |op| op.eval1(f[a]));
        },
        Opcode::CallScalar2 => {
            f[d] = animatix_core::builtins::scalar::ScalarOp::from_u8(instr.flags)
                .map_or(f64::NAN, |op| op.eval2(f[a], f[b]));
        },
        Opcode::CallScalar3 => {
            f[d] = animatix_core::builtins::scalar::ScalarOp::from_u8(instr.flags)
                .map_or(f64::NAN, |op| op.eval3(f[a], f[a + 1], f[a + 2]));
        },

        Opcode::SampleSeries => {
            let series = &prog.series[b];
            let t_s = f[a];
            if instr.flags == 0xFF {
                series.evaluate_into_slots(t_s, f, d);
            } else {
                f[d] = series.evaluate_component(t_s, instr.flags as usize).unwrap_or(f64::NAN);
            }
        },
        Opcode::CurveAt if instr.flags == 1 => {
            if let ObjVal::List(TypedList::Scalar(pts)) = &prog.o_consts[a] {
                f[d] = curve_at_f64(pts, f[b]);
            } else {
                f[d] = f64::NAN;
            }
        },
        Opcode::CurveSmooth if instr.flags == 1 => {
            if let ObjVal::List(TypedList::Scalar(pts)) = &prog.o_consts[a] {
                f[d] = curve_smooth_f64(pts, f[b], f[b + 1]);
            } else {
                f[d] = f64::NAN;
            }
        },
        _ => exec_vec_instr(instr, f),
    }
}

#[inline(always)]
fn exec_vec_instr(instr: Instr, f: &mut [f64]) {
    let d = instr.dst as usize;
    let a = instr.a as usize;
    let b = instr.b as usize;
    let w = instr.flags as usize;
    match instr.op {
        Opcode::NegV => {
            for i in 0..w {
                f[d + i] = -f[a + i];
            }
        },
        Opcode::AbsV => {
            for i in 0..w {
                f[d + i] = f[a + i].abs();
            }
        },
        Opcode::AddV => {
            for i in 0..w {
                f[d + i] = f[a + i] + f[b + i];
            }
        },
        Opcode::SubV => {
            for i in 0..w {
                f[d + i] = f[a + i] - f[b + i];
            }
        },
        Opcode::MulV => {
            for i in 0..w {
                f[d + i] = f[a + i] * f[b + i];
            }
        },
        Opcode::DivV => {
            for i in 0..w {
                f[d + i] = safe_div(f[a + i], f[b + i]);
            }
        },
        Opcode::MinV => {
            for i in 0..w {
                f[d + i] = f[a + i].min(f[b + i]);
            }
        },
        Opcode::MaxV => {
            for i in 0..w {
                f[d + i] = f[a + i].max(f[b + i]);
            }
        },
        Opcode::ScaleV => {
            let s = f[b];
            for i in 0..w {
                f[d + i] = f[a + i] * s;
            }
        },
        Opcode::DotV => {
            let mut acc = 0.0;
            for i in 0..w {
                acc += f[a + i] * f[b + i];
            }
            f[d] = acc;
        },
        Opcode::CrossV3 => {
            let (ax, ay, az) = (f[a], f[a + 1], f[a + 2]);
            let (bx, by, bz) = (f[b], f[b + 1], f[b + 2]);
            f[d] = ay * bz - az * by;
            f[d + 1] = az * bx - ax * bz;
            f[d + 2] = ax * by - ay * bx;
        },
        Opcode::LenV => {
            let mut acc = 0.0;
            for i in 0..w {
                acc += f[a + i] * f[a + i];
            }
            f[d] = acc.sqrt();
        },
        Opcode::NormV => {
            let mut acc = 0.0;
            for i in 0..w {
                acc += f[a + i] * f[a + i];
            }
            let len = acc.sqrt();
            if len > 0.0 {
                for i in 0..w {
                    f[d + i] = f[a + i] / len;
                }
            } else {
                for i in 0..w {
                    f[d + i] = 0.0;
                }
            }
        },
        Opcode::DistV => {
            let mut acc = 0.0;
            for i in 0..w {
                let diff = f[a + i] - f[b + i];
                acc += diff * diff;
            }
            f[d] = acc.sqrt();
        },
        Opcode::SumV => {
            let mut acc = 0.0;
            for i in 0..w {
                acc += f[a + i];
            }
            f[d] = acc;
        },
        _ => {},
    }
}

/// Panic-safe clamp matching `fast_scalar/bytecode.rs` (`NaN` when `lo > hi`).
#[inline(always)]
pub(super) fn safe_clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if lo <= hi { v.clamp(lo, hi) } else { f64::NAN }
}

/// Deterministic splitmix64-based `seeded_rand` matching `fast_scalar/bytecode.rs`.
#[inline(always)]
pub(super) fn seeded_rand_f64(seed: f64) -> f64 {
    let hash = splitmix64(seed.to_bits());
    hash as f64 / u64::MAX as f64
}

/// Exact `factorial` matching `eval_shared/builtins.rs`.
#[inline(always)]
pub(super) fn factorial_f64(n: f64) -> f64 {
    if n < 0.0 || n.fract() != 0.0 || n > 170.0 {
        return f64::NAN;
    }
    let mut acc = 1.0_f64;
    for k in 2..=(n as u64) {
        acc *= k as f64;
    }
    acc
}

/// Hermite `smoothstep(edge0, edge1, x)`.
#[inline(always)]
pub(super) fn smoothstep_f64(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = safe_div(x - edge0, edge1 - edge0).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Piecewise-linear curve evaluation over packed `[t0, v0, t1, v1, ...]`,
/// matching `eval_shared::curves::curve_at_slice` bit-for-bit.
pub(super) fn curve_at_f64(pts: &[f64], t: f64) -> f64 {
    let n = pts.len() / 2;
    if n == 0 {
        return 0.0;
    }
    if n == 1 || t <= pts[0] {
        return pts[1];
    }
    if t >= pts[(n - 1) * 2] {
        return pts[(n - 1) * 2 + 1];
    }
    let mut low = 0usize;
    let mut high = n;
    while low < high {
        let mid = low + (high - low) / 2;
        let pt = pts[mid * 2];
        if pt < t {
            low = mid + 1;
        } else if pt > t {
            high = mid;
        } else {
            return pts[mid * 2 + 1];
        }
    }
    if low == 0 {
        pts[1]
    } else if low >= n {
        pts[(n - 1) * 2 + 1]
    } else {
        let (t0, v0) = (pts[(low - 1) * 2], pts[(low - 1) * 2 + 1]);
        let (t1, v1) = (pts[low * 2], pts[low * 2 + 1]);
        let dt = t1 - t0;
        if dt <= 1e-12 {
            v0
        } else {
            v0 + ((t - t0) / dt) * (v1 - v0)
        }
    }
}

/// Exponentially smoothed curve evaluation over packed `[t0, v0, t1, v1, ...]`,
/// matching `eval_shared::curves::curve_smooth_slice` bit-for-bit.
pub(super) fn curve_smooth_f64(pts: &[f64], t: f64, tau: f64) -> f64 {
    let n = pts.len() / 2;
    if n == 0 {
        return 0.0;
    }
    if n == 1 || tau <= 0.0 {
        return curve_at_f64(pts, t);
    }
    let t0 = pts[0];
    let t_last = pts[(n - 1) * 2];
    let duration = t_last - t0;
    let w = 5.0 * tau;
    let u_start = t - w;
    let is_loop = duration > 0.0 && (pts[1] - pts[(n - 1) * 2 + 1]).abs() < 1e-4;

    let integrate_seg = |u1: f64, u2: f64, v1: f64, v2: f64, target_t: f64| -> f64 {
        if u2 <= u1 {
            return 0.0;
        }
        let e1 = (-(target_t - u1) / tau).exp();
        let e2 = (-(target_t - u2) / tau).exp();
        let di0 = e2 - e1;
        let du = u2 - u1;
        if du <= 1e-12 {
            return v1 * di0;
        }
        let b = (v2 - v1) / du;
        let a = v1 - b * u1;
        let di1 = (u2 - tau) * e2 - (u1 - tau) * e1;
        a * di0 + b * di1
    };

    let mut total_integral = 0.0;
    let mut integrate_window = |win_start: f64, win_end: f64, target_t: f64| {
        if win_end <= win_start {
            return;
        }
        if win_start < t0 {
            let v0 = pts[1];
            total_integral += integrate_seg(win_start, win_end.min(t0), v0, v0, target_t);
        }
        let seg_start = win_start.max(t0);
        let seg_end = win_end.min(t_last);
        if seg_end > seg_start {
            let mut low = 0usize;
            let mut high = n;
            while low < high {
                let mid = low + (high - low) / 2;
                if pts[mid * 2] < seg_start {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            for i in low.saturating_sub(1)..n - 1 {
                let (pt1, pv1) = (pts[i * 2], pts[i * 2 + 1]);
                if pt1 >= seg_end {
                    break;
                }
                let (pt2, pv2) = (pts[(i + 1) * 2], pts[(i + 1) * 2 + 1]);
                let ov_s = seg_start.max(pt1);
                let ov_e = seg_end.min(pt2);
                if ov_e > ov_s {
                    let v_s = if pt2 - pt1 > 1e-12 {
                        pv1 + (ov_s - pt1) / (pt2 - pt1) * (pv2 - pv1)
                    } else {
                        pv1
                    };
                    let v_e = if pt2 - pt1 > 1e-12 {
                        pv1 + (ov_e - pt1) / (pt2 - pt1) * (pv2 - pv1)
                    } else {
                        pv2
                    };
                    total_integral += integrate_seg(ov_s, ov_e, v_s, v_e, target_t);
                }
            }
        }
        if win_end > t_last {
            let v_last = pts[(n - 1) * 2 + 1];
            total_integral +=
                integrate_seg(win_start.max(t_last), win_end, v_last, v_last, target_t);
        }
    };

    if is_loop && u_start < t0 {
        integrate_window(t0, t, t);
        let wrap_start = (t_last - (t0 - u_start)).max(t0);
        integrate_window(wrap_start, t_last, t + duration);
    } else {
        integrate_window(u_start, t, t);
    }

    let total_weight = 1.0 - (-5.0_f64).exp();
    if total_weight > 0.0 {
        total_integral / total_weight
    } else {
        total_integral
    }
}
