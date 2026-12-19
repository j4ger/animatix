//! 4-wide batched register VM evaluator running the exact same [`CompiledProgram`]
//! instructions over `[[f64; 4]]` register slices with bit-exact scalar parity.

use smallvec::SmallVec;

use crate::timeline::builtins::seeded_noise;
use crate::timeline::compiler::TypedList;
use crate::timeline::utils::{safe_div, safe_rem};

use super::exec_scalar::{
    curve_at_f64, curve_smooth_f64, factorial_f64, safe_clamp, seeded_rand_f64, smoothstep_f64,
};
use super::isa::{CompiledProgram, Instr, ObjVal, Opcode};

impl CompiledProgram {
    /// Evaluate a 1-parameter scalar program across 4 lanes simultaneously.
    #[inline]
    pub fn eval_1_batch4(&self, xs: [f64; 4], scratch: &mut SmallVec<[[f64; 4]; 32]>) -> [f64; 4] {
        debug_assert!(self.supports_batch4);
        let regs = prepare_batch4_scratch(self.f_reg_count as usize, scratch);
        if let Some(p0) = self.param_slots.first() {
            regs[p0.reg as usize] = xs;
        }
        exec_batch4_loop(self, regs);
        self.output_slot.map_or([0.0; 4], |r| regs[r as usize])
    }

    /// Evaluate a 2-parameter scalar program across 4 lanes simultaneously.
    #[inline]
    pub fn eval_2_batch4(
        &self,
        xs: [f64; 4],
        ys: [f64; 4],
        scratch: &mut SmallVec<[[f64; 4]; 32]>,
    ) -> [f64; 4] {
        debug_assert!(self.supports_batch4);
        let regs = prepare_batch4_scratch(self.f_reg_count as usize, scratch);
        if let Some(p0) = self.param_slots.first() {
            regs[p0.reg as usize] = xs;
        }
        if let Some(p1) = self.param_slots.get(1) {
            regs[p1.reg as usize] = ys;
        }
        exec_batch4_loop(self, regs);
        self.output_slot.map_or([0.0; 4], |r| regs[r as usize])
    }

    /// Evaluate a 2-parameter `Vec2` program across 4 lanes simultaneously.
    #[inline]
    pub fn eval_vec2_2_batch4(
        &self,
        xs: [f64; 4],
        ys: [f64; 4],
        scratch: &mut SmallVec<[[f64; 4]; 32]>,
    ) -> [[f64; 2]; 4] {
        debug_assert!(self.supports_batch4);
        let regs = prepare_batch4_scratch(self.f_reg_count as usize, scratch);
        if let Some(p0) = self.param_slots.first() {
            regs[p0.reg as usize] = xs;
        }
        if let Some(p1) = self.param_slots.get(1) {
            regs[p1.reg as usize] = ys;
        }
        exec_batch4_loop(self, regs);
        match self.output_slot {
            Some(r) => {
                let rx = regs[r as usize];
                let ry = regs[r as usize + 1];
                [
                    [rx[0], ry[0]],
                    [rx[1], ry[1]],
                    [rx[2], ry[2]],
                    [rx[3], ry[3]],
                ]
            },
            None => [[0.0; 2]; 4],
        }
    }
}

#[inline(always)]
fn prepare_batch4_scratch(
    needed: usize,
    scratch: &mut SmallVec<[[f64; 4]; 32]>,
) -> &mut [[f64; 4]] {
    if scratch.len() < needed {
        scratch.resize(needed, [0.0; 4]);
    }
    &mut scratch[..needed]
}

#[inline(always)]
fn map1(v: [f64; 4], f: impl Fn(f64) -> f64) -> [f64; 4] {
    [f(v[0]), f(v[1]), f(v[2]), f(v[3])]
}

#[inline(always)]
fn map2(a: [f64; 4], b: [f64; 4], f: impl Fn(f64, f64) -> f64) -> [f64; 4] {
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2]), f(a[3], b[3])]
}

#[inline(always)]
fn map3(a: [f64; 4], b: [f64; 4], c: [f64; 4], f: impl Fn(f64, f64, f64) -> f64) -> [f64; 4] {
    [
        f(a[0], b[0], c[0]),
        f(a[1], b[1], c[1]),
        f(a[2], b[2], c[2]),
        f(a[3], b[3], c[3]),
    ]
}

#[inline]
fn exec_batch4_loop(prog: &CompiledProgram, f: &mut [[f64; 4]]) {
    for &(r, v) in &prog.f_const_inits {
        f[r as usize] = [v; 4];
    }
    for &instr in &prog.code {
        exec_batch4_instr(prog, instr, f);
    }
}

#[inline(always)]
fn exec_batch4_instr(prog: &CompiledProgram, instr: Instr, f: &mut [[f64; 4]]) {
    let d = instr.dst as usize;
    let a = instr.a as usize;
    let b = instr.b as usize;
    match instr.op {
        Opcode::LoadFConst => f[d] = [prog.f_consts[a]; 4],
        Opcode::MovF => {
            let w = (instr.flags as usize).max(1);
            for i in 0..w {
                f[d + i] = f[a + i];
            }
        },
        Opcode::NegF => f[d] = map1(f[a], |v| -v),
        Opcode::NotB => f[d] = map1(f[a], |v| if v != 0.0 { 0.0 } else { 1.0 }),
        Opcode::SinF => f[d] = map1(f[a], f64::sin),
        Opcode::CosF => f[d] = map1(f[a], f64::cos),
        Opcode::TanF => f[d] = map1(f[a], f64::tan),
        Opcode::AsinF => f[d] = map1(f[a], f64::asin),
        Opcode::AcosF => f[d] = map1(f[a], f64::acos),
        Opcode::AtanF => f[d] = map1(f[a], f64::atan),
        Opcode::SinhF => f[d] = map1(f[a], f64::sinh),
        Opcode::CoshF => f[d] = map1(f[a], f64::cosh),
        Opcode::TanhF => f[d] = map1(f[a], f64::tanh),
        Opcode::SqrtF => f[d] = map1(f[a], f64::sqrt),
        Opcode::CbrtF => f[d] = map1(f[a], f64::cbrt),
        Opcode::ExpF => f[d] = map1(f[a], f64::exp),
        Opcode::LnF => f[d] = map1(f[a], f64::ln),
        Opcode::Log2F => f[d] = map1(f[a], f64::log2),
        Opcode::Log10F => f[d] = map1(f[a], f64::log10),
        Opcode::AbsF => f[d] = map1(f[a], f64::abs),
        Opcode::FloorF => f[d] = map1(f[a], f64::floor),
        Opcode::CeilF => f[d] = map1(f[a], f64::ceil),
        Opcode::RoundF => f[d] = map1(f[a], f64::round),
        Opcode::SignumF => f[d] = map1(f[a], f64::signum),
        Opcode::FractF => f[d] = map1(f[a], f64::fract),
        Opcode::DegF => f[d] = map1(f[a], |v| v * std::f64::consts::PI / 180.0),
        Opcode::RadF => f[d] = map1(f[a], |v| v * 180.0 / std::f64::consts::PI),
        Opcode::SeededRandF => f[d] = map1(f[a], seeded_rand_f64),
        Opcode::FactorialF => f[d] = map1(f[a], factorial_f64),

        Opcode::AddF => f[d] = map2(f[a], f[b], |x, y| x + y),
        Opcode::SubF => f[d] = map2(f[a], f[b], |x, y| x - y),
        Opcode::MulF => f[d] = map2(f[a], f[b], |x, y| x * y),
        Opcode::DivF => f[d] = map2(f[a], f[b], safe_div),
        Opcode::ModF => f[d] = map2(f[a], f[b], safe_rem),
        Opcode::PowF => f[d] = map2(f[a], f[b], f64::powf),
        Opcode::EqF => f[d] = map2(f[a], f[b], |x, y| if x == y { 1.0 } else { 0.0 }),
        Opcode::NeqF => f[d] = map2(f[a], f[b], |x, y| if x != y { 1.0 } else { 0.0 }),
        Opcode::LtF => f[d] = map2(f[a], f[b], |x, y| if x < y { 1.0 } else { 0.0 }),
        Opcode::GtF => f[d] = map2(f[a], f[b], |x, y| if x > y { 1.0 } else { 0.0 }),
        Opcode::LteF => f[d] = map2(f[a], f[b], |x, y| if x <= y { 1.0 } else { 0.0 }),
        Opcode::GteF => f[d] = map2(f[a], f[b], |x, y| if x >= y { 1.0 } else { 0.0 }),
        Opcode::AndB => {
            f[d] = map2(f[a], f[b], |x, y| if x != 0.0 && y != 0.0 { 1.0 } else { 0.0 });
        },
        Opcode::OrB => {
            f[d] = map2(f[a], f[b], |x, y| if x != 0.0 || y != 0.0 { 1.0 } else { 0.0 });
        },
        Opcode::MinF => f[d] = map2(f[a], f[b], f64::min),
        Opcode::MaxF => f[d] = map2(f[a], f[b], f64::max),
        Opcode::HypotF => f[d] = map2(f[a], f[b], f64::hypot),
        Opcode::StepF => f[d] = map2(f[a], f[b], |e, x| if x < e { 0.0 } else { 1.0 }),
        Opcode::Atan2F => f[d] = map2(f[a], f[b], f64::atan2),
        Opcode::SeededNoiseF => f[d] = map2(f[a], f[b], seeded_noise),

        Opcode::MulAddF => f[d] = map3(f[a], f[b], f[d], |x, y, z| x * y + z),
        Opcode::ClampF => f[d] = map3(f[a], f[a + 1], f[a + 2], safe_clamp),
        Opcode::LerpF => f[d] = map3(f[a], f[a + 1], f[a + 2], |s, e, t| s + (e - s) * t),
        Opcode::SelectF => {
            f[d] = map3(f[a], f[a + 1], f[a + 2], |c, y, n| if c != 0.0 { y } else { n });
        },
        Opcode::SmoothstepF => f[d] = map3(f[a], f[a + 1], f[a + 2], smoothstep_f64),
        Opcode::CallScalar1 => {
            f[d] = match animatix_core::builtins::scalar::ScalarOp::from_u8(instr.flags) {
                Some(op) => map1(f[a], |v| op.eval1(v)),
                None => [f64::NAN; 4],
            };
        },
        Opcode::CallScalar2 => {
            f[d] = match animatix_core::builtins::scalar::ScalarOp::from_u8(instr.flags) {
                Some(op) => map2(f[a], f[b], |x, y| op.eval2(x, y)),
                None => [f64::NAN; 4],
            };
        },
        Opcode::CallScalar3 => {
            f[d] = match animatix_core::builtins::scalar::ScalarOp::from_u8(instr.flags) {
                Some(op) => map3(f[a], f[a + 1], f[a + 2], |x, y, z| op.eval3(x, y, z)),
                None => [f64::NAN; 4],
            };
        },

        Opcode::SampleSeries => {
            let s = &prog.series[b];
            let ts = f[a];
            if instr.flags == 0xFF {
                let comps = s.numeric_component_count().unwrap_or(1);
                for c in 0..comps {
                    f[d + c] = [
                        s.evaluate_component(ts[0], c).unwrap_or(f64::NAN),
                        s.evaluate_component(ts[1], c).unwrap_or(f64::NAN),
                        s.evaluate_component(ts[2], c).unwrap_or(f64::NAN),
                        s.evaluate_component(ts[3], c).unwrap_or(f64::NAN),
                    ];
                }
            } else {
                let c = instr.flags as usize;
                f[d] = [
                    s.evaluate_component(ts[0], c).unwrap_or(f64::NAN),
                    s.evaluate_component(ts[1], c).unwrap_or(f64::NAN),
                    s.evaluate_component(ts[2], c).unwrap_or(f64::NAN),
                    s.evaluate_component(ts[3], c).unwrap_or(f64::NAN),
                ];
            }
        },
        Opcode::CurveAt if instr.flags == 1 => {
            if let ObjVal::List(TypedList::Scalar(pts)) = &prog.o_consts[a] {
                f[d] = map1(f[b], |t| curve_at_f64(pts, t));
            } else {
                f[d] = [f64::NAN; 4];
            }
        },
        Opcode::CurveSmooth if instr.flags == 1 => {
            if let ObjVal::List(TypedList::Scalar(pts)) = &prog.o_consts[a] {
                f[d] = map2(f[b], f[b + 1], |t, tau| curve_smooth_f64(pts, t, tau));
            } else {
                f[d] = [f64::NAN; 4];
            }
        },
        _ => exec_batch4_vec(instr, f),
    }
}

#[inline(always)]
fn exec_batch4_vec(instr: Instr, f: &mut [[f64; 4]]) {
    let d = instr.dst as usize;
    let a = instr.a as usize;
    let b = instr.b as usize;
    let w = instr.flags as usize;
    match instr.op {
        Opcode::NegV => {
            for i in 0..w {
                f[d + i] = map1(f[a + i], |v| -v);
            }
        },
        Opcode::AbsV => {
            for i in 0..w {
                f[d + i] = map1(f[a + i], f64::abs);
            }
        },
        Opcode::AddV => {
            for i in 0..w {
                f[d + i] = map2(f[a + i], f[b + i], |x, y| x + y);
            }
        },
        Opcode::SubV => {
            for i in 0..w {
                f[d + i] = map2(f[a + i], f[b + i], |x, y| x - y);
            }
        },
        Opcode::MulV => {
            for i in 0..w {
                f[d + i] = map2(f[a + i], f[b + i], |x, y| x * y);
            }
        },
        Opcode::DivV => {
            for i in 0..w {
                f[d + i] = map2(f[a + i], f[b + i], safe_div);
            }
        },
        Opcode::MinV => {
            for i in 0..w {
                f[d + i] = map2(f[a + i], f[b + i], f64::min);
            }
        },
        Opcode::MaxV => {
            for i in 0..w {
                f[d + i] = map2(f[a + i], f[b + i], f64::max);
            }
        },
        Opcode::ScaleV => {
            let s = f[b];
            for i in 0..w {
                f[d + i] = map2(f[a + i], s, |x, sc| x * sc);
            }
        },
        Opcode::DotV => {
            let mut acc = [0.0; 4];
            for i in 0..w {
                for lane in 0..4 {
                    acc[lane] += f[a + i][lane] * f[b + i][lane];
                }
            }
            f[d] = acc;
        },
        Opcode::CrossV3 => {
            let (ax, ay, az) = (f[a], f[a + 1], f[a + 2]);
            let (bx, by, bz) = (f[b], f[b + 1], f[b + 2]);
            f[d] = [
                ay[0] * bz[0] - az[0] * by[0],
                ay[1] * bz[1] - az[1] * by[1],
                ay[2] * bz[2] - az[2] * by[2],
                ay[3] * bz[3] - az[3] * by[3],
            ];
            f[d + 1] = [
                az[0] * bx[0] - ax[0] * bz[0],
                az[1] * bx[1] - ax[1] * bz[1],
                az[2] * bx[2] - ax[2] * bz[2],
                az[3] * bx[3] - ax[3] * bz[3],
            ];
            f[d + 2] = [
                ax[0] * by[0] - ay[0] * bx[0],
                ax[1] * by[1] - ay[1] * bx[1],
                ax[2] * by[2] - ay[2] * bx[2],
                ax[3] * by[3] - ay[3] * bx[3],
            ];
        },
        Opcode::LenV => {
            let mut acc = [0.0; 4];
            for i in 0..w {
                for lane in 0..4 {
                    acc[lane] += f[a + i][lane] * f[a + i][lane];
                }
            }
            f[d] = map1(acc, f64::sqrt);
        },
        Opcode::NormV => {
            let mut acc = [0.0; 4];
            for i in 0..w {
                for lane in 0..4 {
                    acc[lane] += f[a + i][lane] * f[a + i][lane];
                }
            }
            let len = map1(acc, f64::sqrt);
            for i in 0..w {
                f[d + i] = map2(f[a + i], len, |v, l| if l > 0.0 { v / l } else { 0.0 });
            }
        },
        Opcode::DistV => {
            let mut acc = [0.0; 4];
            for i in 0..w {
                for lane in 0..4 {
                    let diff = f[a + i][lane] - f[b + i][lane];
                    acc[lane] += diff * diff;
                }
            }
            f[d] = map1(acc, f64::sqrt);
        },
        Opcode::SumV => {
            let mut acc = [0.0; 4];
            for i in 0..w {
                for lane in 0..4 {
                    acc[lane] += f[a + i][lane];
                }
            }
            f[d] = acc;
        },
        _ => {},
    }
}
