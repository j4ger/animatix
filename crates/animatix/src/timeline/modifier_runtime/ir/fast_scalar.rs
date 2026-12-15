use super::types::{BuiltinFn, CompiledExpr};
use crate::ast::{BinaryOp, UnaryOp};
use crate::timeline::env::CapturedEnv;
use crate::timeline::{Environment, Value};

/// Pre-indexed compiled expression for high-throughput scalar math evaluation (curve plot
/// sampling): direct floating-point operations and slot indexing against a contiguous
/// `&[f64]` slice, with no AST matching or string identifier lookups.
#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq)]
pub enum FastScalarExpr {
    Const(f64),
    Arg,
    Slot(usize),
    Neg(Box<FastScalarExpr>),
    Not(Box<FastScalarExpr>),
    Add(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Sub(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Mul(Box<FastScalarExpr>, Box<FastScalarExpr>),
    MulAdd(Box<FastScalarExpr>, Box<FastScalarExpr>, Box<FastScalarExpr>),
    Div(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Mod(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Pow(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Eq(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Neq(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Lt(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Gt(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Lte(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Gte(Box<FastScalarExpr>, Box<FastScalarExpr>),
    And(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Or(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Select(Box<FastScalarExpr>, Box<FastScalarExpr>, Box<FastScalarExpr>),
    Sin(Box<FastScalarExpr>),
    Cos(Box<FastScalarExpr>),
    Tan(Box<FastScalarExpr>),
    Sqrt(Box<FastScalarExpr>),
    Exp(Box<FastScalarExpr>),
    Log(Box<FastScalarExpr>),
    Abs(Box<FastScalarExpr>),
    Floor(Box<FastScalarExpr>),
    Ceil(Box<FastScalarExpr>),
    Round(Box<FastScalarExpr>),
    Signum(Box<FastScalarExpr>),
    Fract(Box<FastScalarExpr>),
    Deg(Box<FastScalarExpr>),
    Rad(Box<FastScalarExpr>),
    Min(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Max(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Clamp(Box<FastScalarExpr>, Box<FastScalarExpr>, Box<FastScalarExpr>),
    Lerp(Box<FastScalarExpr>, Box<FastScalarExpr>, Box<FastScalarExpr>),
    Hypot(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Step(Box<FastScalarExpr>, Box<FastScalarExpr>),
    Atan(Box<FastScalarExpr>),
    Atan2(Box<FastScalarExpr>, Box<FastScalarExpr>),
    SeededRand(Box<FastScalarExpr>),
    SeededNoise(Box<FastScalarExpr>, Box<FastScalarExpr>),
}

impl FastScalarExpr {
    // Native keeps the tight inlining across its hot callers; on wasm32 this
    // 43-arm recursive evaluator would otherwise be copied into every caller
    // and dominate the engine's code budget.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub(crate) fn eval(&self, x: f64, slots: &[f64]) -> f64 {
        match self {
            Self::Const(c) => *c,
            Self::Arg => x,
            Self::Slot(idx) => slots.get(*idx).copied().unwrap_or(f64::NAN),
            Self::Neg(inner) => -inner.eval(x, slots),
            Self::Not(inner) => {
                if inner.eval(x, slots) != 0.0 {
                    0.0
                } else {
                    1.0
                }
            },
            Self::Add(l, r) => l.eval(x, slots) + r.eval(x, slots),
            Self::Sub(l, r) => l.eval(x, slots) - r.eval(x, slots),
            Self::Mul(l, r) => l.eval(x, slots) * r.eval(x, slots),
            Self::MulAdd(a, b, c) => a.eval(x, slots) * b.eval(x, slots) + c.eval(x, slots),
            Self::Div(l, r) => crate::timeline::utils::safe_div(l.eval(x, slots), r.eval(x, slots)),
            Self::Mod(l, r) => crate::timeline::utils::safe_rem(l.eval(x, slots), r.eval(x, slots)),
            Self::Pow(l, r) => l.eval(x, slots).powf(r.eval(x, slots)),
            Self::Eq(l, r) => {
                if l.eval(x, slots) == r.eval(x, slots) {
                    1.0
                } else {
                    0.0
                }
            },
            Self::Neq(l, r) => {
                if l.eval(x, slots) != r.eval(x, slots) {
                    1.0
                } else {
                    0.0
                }
            },
            Self::Lt(l, r) => {
                if l.eval(x, slots) < r.eval(x, slots) {
                    1.0
                } else {
                    0.0
                }
            },
            Self::Gt(l, r) => {
                if l.eval(x, slots) > r.eval(x, slots) {
                    1.0
                } else {
                    0.0
                }
            },
            Self::Lte(l, r) => {
                if l.eval(x, slots) <= r.eval(x, slots) {
                    1.0
                } else {
                    0.0
                }
            },
            Self::Gte(l, r) => {
                if l.eval(x, slots) >= r.eval(x, slots) {
                    1.0
                } else {
                    0.0
                }
            },
            Self::And(l, r) => {
                if l.eval(x, slots) != 0.0 && r.eval(x, slots) != 0.0 {
                    1.0
                } else {
                    0.0
                }
            },
            Self::Or(l, r) => {
                if l.eval(x, slots) != 0.0 || r.eval(x, slots) != 0.0 {
                    1.0
                } else {
                    0.0
                }
            },
            Self::Select(cond, then_expr, else_expr) => {
                if cond.eval(x, slots) != 0.0 {
                    then_expr.eval(x, slots)
                } else {
                    else_expr.eval(x, slots)
                }
            },
            Self::Sin(inner) => inner.eval(x, slots).sin(),
            Self::Cos(inner) => inner.eval(x, slots).cos(),
            Self::Tan(inner) => inner.eval(x, slots).tan(),
            Self::Sqrt(inner) => inner.eval(x, slots).sqrt(),
            Self::Exp(inner) => inner.eval(x, slots).exp(),
            Self::Log(inner) => inner.eval(x, slots).ln(),
            Self::Abs(inner) => inner.eval(x, slots).abs(),
            Self::Floor(inner) => inner.eval(x, slots).floor(),
            Self::Ceil(inner) => inner.eval(x, slots).ceil(),
            Self::Round(inner) => inner.eval(x, slots).round(),
            Self::Signum(inner) => inner.eval(x, slots).signum(),
            Self::Fract(inner) => inner.eval(x, slots).fract(),
            Self::Deg(inner) => inner.eval(x, slots) * std::f64::consts::PI / 180.0,
            Self::Rad(inner) => inner.eval(x, slots) * 180.0 / std::f64::consts::PI,
            Self::Min(l, r) => l.eval(x, slots).min(r.eval(x, slots)),
            Self::Max(l, r) => l.eval(x, slots).max(r.eval(x, slots)),
            Self::Clamp(val, lo, hi) => {
                val.eval(x, slots).clamp(lo.eval(x, slots), hi.eval(x, slots))
            },
            Self::Lerp(s, e, t) => {
                let sv = s.eval(x, slots);
                let ev = e.eval(x, slots);
                let tv = t.eval(x, slots);
                sv + (ev - sv) * tv
            },
            Self::Hypot(l, r) => l.eval(x, slots).hypot(r.eval(x, slots)),
            Self::Step(edge, x_val) => {
                if x_val.eval(x, slots) < edge.eval(x, slots) {
                    0.0
                } else {
                    1.0
                }
            },
            Self::Atan(inner) => inner.eval(x, slots).atan(),
            Self::Atan2(y, x_val) => y.eval(x, slots).atan2(x_val.eval(x, slots)),
            Self::SeededRand(inner) => {
                let seed = inner.eval(x, slots);
                let hash = crate::timeline::builtins::splitmix64(seed.to_bits());
                hash as f64 / u64::MAX as f64
            },
            Self::SeededNoise(seed, val) => {
                crate::timeline::builtins::seeded_noise(seed.eval(x, slots), val.eval(x, slots))
            },
        }
    }

    pub(crate) fn contains_arg(&self) -> bool {
        match self {
            Self::Const(_) | Self::Slot(_) => false,
            Self::Arg => true,
            Self::Neg(inner)
            | Self::Not(inner)
            | Self::Sin(inner)
            | Self::Cos(inner)
            | Self::Tan(inner)
            | Self::Sqrt(inner)
            | Self::Exp(inner)
            | Self::Log(inner)
            | Self::Abs(inner)
            | Self::Floor(inner)
            | Self::Ceil(inner)
            | Self::Round(inner)
            | Self::Signum(inner)
            | Self::Fract(inner)
            | Self::Deg(inner)
            | Self::Rad(inner)
            | Self::Atan(inner)
            | Self::SeededRand(inner) => inner.contains_arg(),
            Self::Add(l, r)
            | Self::Sub(l, r)
            | Self::Mul(l, r)
            | Self::Div(l, r)
            | Self::Mod(l, r)
            | Self::Pow(l, r)
            | Self::Eq(l, r)
            | Self::Neq(l, r)
            | Self::Lt(l, r)
            | Self::Gt(l, r)
            | Self::Lte(l, r)
            | Self::Gte(l, r)
            | Self::And(l, r)
            | Self::Or(l, r)
            | Self::Min(l, r)
            | Self::Max(l, r)
            | Self::Hypot(l, r)
            | Self::Step(l, r)
            | Self::Atan2(l, r)
            | Self::SeededNoise(l, r) => l.contains_arg() || r.contains_arg(),
            Self::Select(c, t, e) => c.contains_arg() || t.contains_arg() || e.contains_arg(),
            Self::Clamp(v, lo, hi) => v.contains_arg() || lo.contains_arg() || hi.contains_arg(),
            Self::Lerp(s, e, t) => s.contains_arg() || e.contains_arg() || t.contains_arg(),
            Self::MulAdd(a, b, c) => a.contains_arg() || b.contains_arg() || c.contains_arg(),
        }
    }

    pub(crate) fn fold_slots(&self, slots: &[f64]) -> FastScalarExpr {
        if !self.contains_arg() {
            return Self::Const(self.eval(0.0, slots));
        }
        match self {
            Self::Const(c) => Self::Const(*c),
            Self::Arg => Self::Arg,
            Self::Slot(idx) => Self::Const(slots.get(*idx).copied().unwrap_or(f64::NAN)),
            Self::Neg(inner) => Self::Neg(Box::new(inner.fold_slots(slots))),
            Self::Not(inner) => Self::Not(Box::new(inner.fold_slots(slots))),
            Self::Add(l, r) => match (l.fold_slots(slots), r.fold_slots(slots)) {
                (Self::Mul(a, b), r) => Self::MulAdd(a, b, Box::new(r)),
                (l, Self::Mul(a, b)) => Self::MulAdd(a, b, Box::new(l)),
                (l, r) => Self::Add(Box::new(l), Box::new(r)),
            },
            Self::Sub(l, r) => {
                Self::Sub(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Mul(l, r) => {
                Self::Mul(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::MulAdd(a, b, c) => Self::MulAdd(
                Box::new(a.fold_slots(slots)),
                Box::new(b.fold_slots(slots)),
                Box::new(c.fold_slots(slots)),
            ),
            Self::Div(l, r) => {
                Self::Div(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Mod(l, r) => {
                Self::Mod(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Pow(l, r) => {
                Self::Pow(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Eq(l, r) => {
                Self::Eq(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Neq(l, r) => {
                Self::Neq(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Lt(l, r) => {
                Self::Lt(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Gt(l, r) => {
                Self::Gt(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Lte(l, r) => {
                Self::Lte(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Gte(l, r) => {
                Self::Gte(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::And(l, r) => {
                Self::And(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Or(l, r) => {
                Self::Or(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Select(c, t, e) => Self::Select(
                Box::new(c.fold_slots(slots)),
                Box::new(t.fold_slots(slots)),
                Box::new(e.fold_slots(slots)),
            ),
            Self::Sin(inner) => Self::Sin(Box::new(inner.fold_slots(slots))),
            Self::Cos(inner) => Self::Cos(Box::new(inner.fold_slots(slots))),
            Self::Tan(inner) => Self::Tan(Box::new(inner.fold_slots(slots))),
            Self::Sqrt(inner) => Self::Sqrt(Box::new(inner.fold_slots(slots))),
            Self::Exp(inner) => Self::Exp(Box::new(inner.fold_slots(slots))),
            Self::Log(inner) => Self::Log(Box::new(inner.fold_slots(slots))),
            Self::Abs(inner) => Self::Abs(Box::new(inner.fold_slots(slots))),
            Self::Floor(inner) => Self::Floor(Box::new(inner.fold_slots(slots))),
            Self::Ceil(inner) => Self::Ceil(Box::new(inner.fold_slots(slots))),
            Self::Round(inner) => Self::Round(Box::new(inner.fold_slots(slots))),
            Self::Signum(inner) => Self::Signum(Box::new(inner.fold_slots(slots))),
            Self::Fract(inner) => Self::Fract(Box::new(inner.fold_slots(slots))),
            Self::Deg(inner) => Self::Deg(Box::new(inner.fold_slots(slots))),
            Self::Rad(inner) => Self::Rad(Box::new(inner.fold_slots(slots))),
            Self::Min(l, r) => {
                Self::Min(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Max(l, r) => {
                Self::Max(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Clamp(v, lo, hi) => Self::Clamp(
                Box::new(v.fold_slots(slots)),
                Box::new(lo.fold_slots(slots)),
                Box::new(hi.fold_slots(slots)),
            ),
            Self::Lerp(s, e, t) => Self::Lerp(
                Box::new(s.fold_slots(slots)),
                Box::new(e.fold_slots(slots)),
                Box::new(t.fold_slots(slots)),
            ),
            Self::Hypot(l, r) => {
                Self::Hypot(Box::new(l.fold_slots(slots)), Box::new(r.fold_slots(slots)))
            },
            Self::Step(edge, x) => {
                Self::Step(Box::new(edge.fold_slots(slots)), Box::new(x.fold_slots(slots)))
            },
            Self::Atan(inner) => Self::Atan(Box::new(inner.fold_slots(slots))),
            Self::Atan2(y, x) => {
                Self::Atan2(Box::new(y.fold_slots(slots)), Box::new(x.fold_slots(slots)))
            },
            Self::SeededRand(inner) => Self::SeededRand(Box::new(inner.fold_slots(slots))),
            Self::SeededNoise(seed, val) => {
                Self::SeededNoise(Box::new(seed.fold_slots(slots)), Box::new(val.fold_slots(slots)))
            },
        }
    }
}

pub(crate) fn boolean_result(expr: &CompiledExpr) -> bool {
    match expr {
        CompiledExpr::Const(Value::Bool(_)) | CompiledExpr::Unary(UnaryOp::Not, _) => true,
        CompiledExpr::Binary(_, op, _) => matches!(
            op,
            BinaryOp::Eq
                | BinaryOp::Neq
                | BinaryOp::Lt
                | BinaryOp::Gt
                | BinaryOp::Lte
                | BinaryOp::Gte
                | BinaryOp::And
                | BinaryOp::Or
        ),
        CompiledExpr::Select(_, yes, no) => boolean_result(yes) && boolean_result(no),
        CompiledExpr::LetChain(_, tail) => boolean_result(tail),
        _ => false, // Remaining scalar leaves are numeric or use generic evaluation.
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FastSlotKey<'a> {
    Env(&'a str),
    Local(usize, &'a str),
}

pub(crate) fn compile_fast_scalar<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slot_names: &mut Vec<&'a str>,
) -> Option<FastScalarExpr> {
    let mut keys: Vec<FastSlotKey<'a>> = slot_names.iter().copied().map(FastSlotKey::Env).collect();
    let compiled = compile_fast_scalar_slots(expr, arg_name, &mut keys)?;
    if keys.iter().any(|k| matches!(k, FastSlotKey::Local(..))) {
        return None;
    }
    *slot_names = keys
        .into_iter()
        .map(|k| match k {
            FastSlotKey::Env(name) => name,
            FastSlotKey::Local(..) => unreachable!(),
        })
        .collect();
    Some(compiled)
}

pub(crate) fn compile_fast_scalar_slots<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slots: &mut Vec<FastSlotKey<'a>>,
) -> Option<FastScalarExpr> {
    match expr {
        CompiledExpr::Const(Value::Num(n)) => Some(FastScalarExpr::Const(*n)),
        CompiledExpr::LoadEnv(name) => {
            if name == arg_name {
                Some(FastScalarExpr::Arg)
            } else {
                let key = FastSlotKey::Env(name.as_str());
                let slot = if let Some(idx) = slots.iter().position(|k| *k == key) {
                    idx
                } else {
                    let idx = slots.len();
                    slots.push(key);
                    idx
                };
                Some(FastScalarExpr::Slot(slot))
            }
        },
        CompiledExpr::ModifierLocal(local_idx, name) => {
            let key = FastSlotKey::Local(*local_idx, name.as_str());
            let slot = if let Some(idx) = slots.iter().position(|k| *k == key) {
                idx
            } else {
                let idx = slots.len();
                slots.push(key);
                idx
            };
            Some(FastScalarExpr::Slot(slot))
        },
        CompiledExpr::Unary(op, inner) => {
            if *op == UnaryOp::Neg && boolean_result(inner) {
                return None;
            }
            let inner_fast = compile_fast_scalar_slots(inner, arg_name, slots)?;
            match op {
                UnaryOp::Neg => Some(FastScalarExpr::Neg(Box::new(inner_fast))),
                UnaryOp::Not => Some(FastScalarExpr::Not(Box::new(inner_fast))),
                UnaryOp::Ref => None,
            }
        },
        CompiledExpr::Binary(left, op, right) => {
            if matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::Mod
                    | BinaryOp::Pow
            ) && (boolean_result(left) || boolean_result(right))
            {
                return None;
            }
            let l = compile_fast_scalar_slots(left, arg_name, slots)?;
            let r = compile_fast_scalar_slots(right, arg_name, slots)?;
            Some(match op {
                BinaryOp::Add => match (l, r) {
                    (FastScalarExpr::Mul(a, b), r) => FastScalarExpr::MulAdd(a, b, Box::new(r)),
                    (l, FastScalarExpr::Mul(a, b)) => FastScalarExpr::MulAdd(a, b, Box::new(l)),
                    (l, r) => FastScalarExpr::Add(Box::new(l), Box::new(r)),
                },
                BinaryOp::Sub => FastScalarExpr::Sub(Box::new(l), Box::new(r)),
                BinaryOp::Mul => FastScalarExpr::Mul(Box::new(l), Box::new(r)),
                BinaryOp::Div => FastScalarExpr::Div(Box::new(l), Box::new(r)),
                BinaryOp::Mod => FastScalarExpr::Mod(Box::new(l), Box::new(r)),
                BinaryOp::Pow => FastScalarExpr::Pow(Box::new(l), Box::new(r)),
                BinaryOp::Eq => FastScalarExpr::Eq(Box::new(l), Box::new(r)),
                BinaryOp::Neq => FastScalarExpr::Neq(Box::new(l), Box::new(r)),
                BinaryOp::Lt => FastScalarExpr::Lt(Box::new(l), Box::new(r)),
                BinaryOp::Gt => FastScalarExpr::Gt(Box::new(l), Box::new(r)),
                BinaryOp::Lte => FastScalarExpr::Lte(Box::new(l), Box::new(r)),
                BinaryOp::Gte => FastScalarExpr::Gte(Box::new(l), Box::new(r)),
                BinaryOp::And => FastScalarExpr::And(Box::new(l), Box::new(r)),
                BinaryOp::Or => FastScalarExpr::Or(Box::new(l), Box::new(r)),
            })
        },
        CompiledExpr::Select(cond, then_expr, else_expr) => {
            let c = compile_fast_scalar_slots(cond, arg_name, slots)?;
            let t = compile_fast_scalar_slots(then_expr, arg_name, slots)?;
            let e = compile_fast_scalar_slots(else_expr, arg_name, slots)?;
            Some(FastScalarExpr::Select(Box::new(c), Box::new(t), Box::new(e)))
        },
        CompiledExpr::CallBuiltin(_, args) if args.iter().any(boolean_result) => None,
        CompiledExpr::CallBuiltin(builtin, args) => match builtin {
            BuiltinFn::Sin if args.len() == 1 => Some(FastScalarExpr::Sin(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Cos if args.len() == 1 => Some(FastScalarExpr::Cos(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Tan if args.len() == 1 => Some(FastScalarExpr::Tan(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Sqrt if args.len() == 1 => Some(FastScalarExpr::Sqrt(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Exp if args.len() == 1 => Some(FastScalarExpr::Exp(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Log if args.len() == 1 => Some(FastScalarExpr::Log(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Abs if args.len() == 1 => Some(FastScalarExpr::Abs(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Floor if args.len() == 1 => Some(FastScalarExpr::Floor(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Ceil if args.len() == 1 => Some(FastScalarExpr::Ceil(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Round if args.len() == 1 => Some(FastScalarExpr::Round(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Signum if args.len() == 1 => Some(FastScalarExpr::Signum(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Fract if args.len() == 1 => Some(FastScalarExpr::Fract(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Deg if args.len() == 1 => Some(FastScalarExpr::Deg(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Rad if args.len() == 1 => Some(FastScalarExpr::Rad(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::Min if args.len() == 2 => Some(FastScalarExpr::Min(
                Box::new(compile_fast_scalar_slots(&args[0], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[1], arg_name, slots)?),
            )),
            BuiltinFn::Max if args.len() == 2 => Some(FastScalarExpr::Max(
                Box::new(compile_fast_scalar_slots(&args[0], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[1], arg_name, slots)?),
            )),
            BuiltinFn::Clamp if args.len() == 3 => Some(FastScalarExpr::Clamp(
                Box::new(compile_fast_scalar_slots(&args[0], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[1], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[2], arg_name, slots)?),
            )),
            BuiltinFn::Lerp if args.len() == 3 => Some(FastScalarExpr::Lerp(
                Box::new(compile_fast_scalar_slots(&args[0], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[1], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[2], arg_name, slots)?),
            )),
            BuiltinFn::Hypot if args.len() == 2 => Some(FastScalarExpr::Hypot(
                Box::new(compile_fast_scalar_slots(&args[0], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[1], arg_name, slots)?),
            )),
            BuiltinFn::Pow if args.len() == 2 => Some(FastScalarExpr::Pow(
                Box::new(compile_fast_scalar_slots(&args[0], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[1], arg_name, slots)?),
            )),
            BuiltinFn::Rem if args.len() == 2 => Some(FastScalarExpr::Mod(
                Box::new(compile_fast_scalar_slots(&args[0], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[1], arg_name, slots)?),
            )),
            BuiltinFn::Step if args.len() == 2 => Some(FastScalarExpr::Step(
                Box::new(compile_fast_scalar_slots(&args[0], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[1], arg_name, slots)?),
            )),
            BuiltinFn::Atan2 if args.len() == 2 => Some(FastScalarExpr::Atan2(
                Box::new(compile_fast_scalar_slots(&args[0], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[1], arg_name, slots)?),
            )),
            BuiltinFn::Atan if args.len() == 1 => Some(FastScalarExpr::Atan(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::SeededRand if args.len() == 1 => Some(FastScalarExpr::SeededRand(Box::new(
                compile_fast_scalar_slots(&args[0], arg_name, slots)?,
            ))),
            BuiltinFn::SeededNoise if args.len() == 2 => Some(FastScalarExpr::SeededNoise(
                Box::new(compile_fast_scalar_slots(&args[0], arg_name, slots)?),
                Box::new(compile_fast_scalar_slots(&args[1], arg_name, slots)?),
            )),
            _ => None,
        },
        CompiledExpr::CallNamed(name, args) if args.len() == 1 && args[0].0.is_none() => {
            match name.as_str() {
                "deg_to_rad" => Some(FastScalarExpr::Deg(Box::new(compile_fast_scalar_slots(
                    &args[0].1, arg_name, slots,
                )?))),
                "rad_to_deg" => Some(FastScalarExpr::Rad(Box::new(compile_fast_scalar_slots(
                    &args[0].1, arg_name, slots,
                )?))),
                _ => None,
            }
        },
        _ => None,
    }
}

/// Compile a scalar specialization only when every intrinsic call resolves to
/// the standard library implementation in the current lexical environment.
/// The full VM remains the fallback for a user or plugin shadow of a builtin.
pub(crate) fn compile_fast_scalar_with_env<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slot_names: &mut Vec<&'a str>,
    env: &Environment,
) -> Option<FastScalarExpr> {
    if !fast_scalar_intrinsics_are_standard(expr, env) {
        return None;
    }
    compile_fast_scalar(expr, arg_name, slot_names)
}

/// Compile a vector specialization after the same lexical intrinsic check.
pub(crate) fn compile_fast_vec2_with_env<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slot_names: &mut Vec<&'a str>,
    env: &Environment,
) -> Option<(FastScalarExpr, FastScalarExpr)> {
    if !fast_scalar_intrinsics_are_standard(expr, env) {
        return None;
    }
    compile_fast_vec2(expr, arg_name, slot_names)
}

/// Check intrinsic identity separately from compilation so cached plot
/// programs are revalidated against each lexical environment on cache hits.
pub(crate) fn fast_scalar_intrinsics_are_standard(expr: &CompiledExpr, env: &Environment) -> bool {
    fn builtin_name(builtin: &BuiltinFn) -> &'static str {
        match builtin {
            BuiltinFn::Sin => "sin",
            BuiltinFn::Cos => "cos",
            BuiltinFn::Lerp => "lerp",
            BuiltinFn::Format => "format",
            BuiltinFn::Tan => "tan",
            BuiltinFn::Sqrt => "sqrt",
            BuiltinFn::Exp => "exp",
            BuiltinFn::Log => "ln",
            BuiltinFn::Atan2 => "atan2",
            BuiltinFn::Clamp => "clamp",
            BuiltinFn::Abs => "abs",
            BuiltinFn::Min => "min",
            BuiltinFn::Max => "max",
            BuiltinFn::Floor => "floor",
            BuiltinFn::Ceil => "ceil",
            BuiltinFn::Deg => "deg",
            BuiltinFn::Rad => "rad",
            BuiltinFn::ListSwap => "list_swap",
            BuiltinFn::ListSet => "list_set",
            BuiltinFn::Signum => "signum",
            BuiltinFn::Fract => "fract",
            BuiltinFn::Hypot => "hypot",
            BuiltinFn::Pow => "pow",
            BuiltinFn::Rem => "rem",
            BuiltinFn::Step => "step",
            BuiltinFn::Round => "round",
            BuiltinFn::Factorial => "factorial",
            BuiltinFn::SumList => "sum",
            BuiltinFn::CurveAt => "curve_at",
            BuiltinFn::CurveSmooth => "curve_smooth",
            BuiltinFn::SeededRand => "seeded_rand",
            BuiltinFn::Atan => "atan",
            BuiltinFn::SeededNoise => "seeded_noise",
        }
    }

    match expr {
        CompiledExpr::CallBuiltin(builtin, args) => {
            crate::timeline::builtins::is_standard_callable(builtin_name(builtin), env)
                && args.iter().all(|argument| fast_scalar_intrinsics_are_standard(argument, env))
        },
        CompiledExpr::Unary(_, inner) => fast_scalar_intrinsics_are_standard(inner, env),
        CompiledExpr::Binary(left, _, right) => {
            fast_scalar_intrinsics_are_standard(left, env)
                && fast_scalar_intrinsics_are_standard(right, env)
        },
        CompiledExpr::Select(condition, yes, no) => {
            fast_scalar_intrinsics_are_standard(condition, env)
                && fast_scalar_intrinsics_are_standard(yes, env)
                && fast_scalar_intrinsics_are_standard(no, env)
        },
        CompiledExpr::MakeVec(items) | CompiledExpr::MakeList(items) => {
            items.iter().all(|item| fast_scalar_intrinsics_are_standard(item, env))
        },
        _ => true,
    }
}

pub(crate) fn compile_fast_vec2<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slot_names: &mut Vec<&'a str>,
) -> Option<(FastScalarExpr, FastScalarExpr)> {
    let mut keys: Vec<FastSlotKey<'a>> = slot_names.iter().copied().map(FastSlotKey::Env).collect();
    let compiled = compile_fast_vec2_slots(expr, arg_name, &mut keys)?;
    if keys.iter().any(|k| matches!(k, FastSlotKey::Local(..))) {
        return None;
    }
    *slot_names = keys
        .into_iter()
        .map(|k| match k {
            FastSlotKey::Env(name) => name,
            FastSlotKey::Local(..) => unreachable!(),
        })
        .collect();
    Some(compiled)
}

pub(crate) fn compile_fast_vec2_slots<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slots: &mut Vec<FastSlotKey<'a>>,
) -> Option<(FastScalarExpr, FastScalarExpr)> {
    if let CompiledExpr::MakeVec(items) = expr
        && items.len() == 2
        && !items.iter().any(boolean_result)
    {
        let x = compile_fast_scalar_slots(&items[0], arg_name, slots)?;
        let y = compile_fast_scalar_slots(&items[1], arg_name, slots)?;
        return Some((x, y));
    }
    None
}

pub(crate) fn compile_fast_vec3_slots<'a>(
    expr: &'a CompiledExpr,
    arg_name: &str,
    slots: &mut Vec<FastSlotKey<'a>>,
) -> Option<(FastScalarExpr, FastScalarExpr, FastScalarExpr)> {
    if let CompiledExpr::MakeVec(items) = expr
        && items.len() == 3
        && !items.iter().any(boolean_result)
    {
        let x = compile_fast_scalar_slots(&items[0], arg_name, slots)?;
        let y = compile_fast_scalar_slots(&items[1], arg_name, slots)?;
        let z = compile_fast_scalar_slots(&items[2], arg_name, slots)?;
        return Some((x, y, z));
    }
    None
}

/// Mark every slot index that is consumed in a numeric (non-boolean-condition) context.
pub(crate) fn mark_numeric_slots(expr: &FastScalarExpr, as_condition: bool, numeric: &mut [bool]) {
    match expr {
        FastScalarExpr::Const(_) | FastScalarExpr::Arg => {},
        FastScalarExpr::Slot(idx) => {
            if !as_condition && let Some(flag) = numeric.get_mut(*idx) {
                *flag = true;
            }
        },
        FastScalarExpr::Not(inner) => mark_numeric_slots(inner, true, numeric),
        FastScalarExpr::And(l, r) | FastScalarExpr::Or(l, r) => {
            mark_numeric_slots(l, true, numeric);
            mark_numeric_slots(r, true, numeric);
        },
        FastScalarExpr::Select(cond, then_expr, else_expr) => {
            mark_numeric_slots(cond, true, numeric);
            mark_numeric_slots(then_expr, as_condition, numeric);
            mark_numeric_slots(else_expr, as_condition, numeric);
        },
        FastScalarExpr::Neg(inner)
        | FastScalarExpr::Sin(inner)
        | FastScalarExpr::Cos(inner)
        | FastScalarExpr::Tan(inner)
        | FastScalarExpr::Sqrt(inner)
        | FastScalarExpr::Exp(inner)
        | FastScalarExpr::Log(inner)
        | FastScalarExpr::Abs(inner)
        | FastScalarExpr::Floor(inner)
        | FastScalarExpr::Ceil(inner)
        | FastScalarExpr::Round(inner)
        | FastScalarExpr::Signum(inner)
        | FastScalarExpr::Fract(inner)
        | FastScalarExpr::Deg(inner)
        | FastScalarExpr::Rad(inner)
        | FastScalarExpr::Atan(inner)
        | FastScalarExpr::SeededRand(inner) => mark_numeric_slots(inner, false, numeric),
        FastScalarExpr::Add(l, r)
        | FastScalarExpr::Sub(l, r)
        | FastScalarExpr::Mul(l, r)
        | FastScalarExpr::Div(l, r)
        | FastScalarExpr::Mod(l, r)
        | FastScalarExpr::Pow(l, r)
        | FastScalarExpr::Eq(l, r)
        | FastScalarExpr::Neq(l, r)
        | FastScalarExpr::Lt(l, r)
        | FastScalarExpr::Gt(l, r)
        | FastScalarExpr::Lte(l, r)
        | FastScalarExpr::Gte(l, r)
        | FastScalarExpr::Min(l, r)
        | FastScalarExpr::Max(l, r)
        | FastScalarExpr::Hypot(l, r)
        | FastScalarExpr::Step(l, r)
        | FastScalarExpr::Atan2(l, r)
        | FastScalarExpr::SeededNoise(l, r) => {
            mark_numeric_slots(l, false, numeric);
            mark_numeric_slots(r, false, numeric);
        },
        FastScalarExpr::MulAdd(a, b, c)
        | FastScalarExpr::Clamp(a, b, c)
        | FastScalarExpr::Lerp(a, b, c) => {
            mark_numeric_slots(a, false, numeric);
            mark_numeric_slots(b, false, numeric);
            mark_numeric_slots(c, false, numeric);
        },
    }
}

pub(crate) fn resolve_slot_values(
    slot_names: &[&str],
    env: &Environment,
    captures: &CapturedEnv,
    out: &mut Vec<f64>,
) -> bool {
    out.clear();
    for name in slot_names {
        if let Some(Value::Num(n)) = env.get_path(name) {
            out.push(n);
        } else if let Some(Value::Num(n)) = captures.0.get(*name) {
            out.push(*n);
        } else {
            return false;
        }
    }
    true
}

/// Compile a 1-argument Vec3 closure body directly into three constant-folded
/// `FastScalarExpr` trees against the current immutable frame `env` and
/// `captures`, inlining pure numeric helper closures up to `max_depth` levels.
pub(crate) fn compile_fast_vec3_inlined(
    expr: &CompiledExpr,
    arg_name: &str,
    env: &Environment,
    captures: &CapturedEnv,
    max_depth: usize,
) -> Option<[FastScalarExpr; 3]> {
    if !env.bindings.iter().all(Option::is_none) {
        return None;
    }
    let params = [(arg_name, FastScalarExpr::Arg)];
    compile_vec3_inlined_inner(expr, &params, env, captures, max_depth)
}

fn compile_vec3_inlined_inner(
    expr: &CompiledExpr,
    params: &[(&str, FastScalarExpr)],
    env: &Environment,
    captures: &CapturedEnv,
    depth: usize,
) -> Option<[FastScalarExpr; 3]> {
    if !fast_scalar_intrinsics_are_standard(expr, env) {
        return None;
    }
    match expr {
        CompiledExpr::MakeVec(items) if items.len() == 3 && !items.iter().any(boolean_result) => {
            let x =
                compile_scalar_inlined(&items[0], params, env, captures, depth)?.fold_slots(&[]);
            let y =
                compile_scalar_inlined(&items[1], params, env, captures, depth)?.fold_slots(&[]);
            let z =
                compile_scalar_inlined(&items[2], params, env, captures, depth)?.fold_slots(&[]);
            Some([x, y, z])
        },
        CompiledExpr::CallNamed(name, call_args) if depth > 0 => {
            if call_args.iter().any(|(arg_label, _)| arg_label.is_some()) {
                return None;
            }
            let Value::Closure(c_params, c_body, c_captures) =
                lookup_value_for_inline(name, env, captures)?
            else {
                return None;
            };
            if c_params.len() != call_args.len() {
                return None;
            }
            let mut bound: Vec<(&str, FastScalarExpr)> = Vec::with_capacity(c_params.len());
            for (p_name, (_, arg_expr)) in c_params.iter().zip(call_args.iter()) {
                let compiled_arg =
                    compile_scalar_inlined(arg_expr, params, env, captures, depth - 1)?;
                bound.push((p_name.as_str(), compiled_arg));
            }
            compile_vec3_inlined_inner(&c_body, &bound, env, &c_captures, depth - 1)
        },
        _ => None,
    }
}

fn lookup_value_for_inline(name: &str, env: &Environment, captures: &CapturedEnv) -> Option<Value> {
    if let Some(v) = env.get_path(name) {
        Some(v)
    } else {
        captures.0.get(name).cloned()
    }
}

fn compile_scalar_inlined(
    expr: &CompiledExpr,
    params: &[(&str, FastScalarExpr)],
    env: &Environment,
    captures: &CapturedEnv,
    depth: usize,
) -> Option<FastScalarExpr> {
    match expr {
        CompiledExpr::Const(Value::Num(n)) => Some(FastScalarExpr::Const(*n)),
        CompiledExpr::Const(Value::Bool(b)) => {
            Some(FastScalarExpr::Const(if *b { 1.0 } else { 0.0 }))
        },
        CompiledExpr::LoadEnv(name) => {
            for (p_name, p_expr) in params.iter().rev() {
                if *p_name == name {
                    return Some(p_expr.clone());
                }
            }
            match lookup_value_for_inline(name, env, captures)? {
                Value::Num(n) => Some(FastScalarExpr::Const(n)),
                Value::Bool(b) => Some(FastScalarExpr::Const(if b { 1.0 } else { 0.0 })),
                _ => None,
            }
        },
        CompiledExpr::Unary(UnaryOp::Neg, inner) => Some(FastScalarExpr::Neg(Box::new(
            compile_scalar_inlined(inner, params, env, captures, depth)?,
        ))),
        CompiledExpr::Unary(UnaryOp::Not, inner) => Some(FastScalarExpr::Not(Box::new(
            compile_scalar_inlined(inner, params, env, captures, depth)?,
        ))),
        CompiledExpr::Binary(l, op, r) => {
            let l = Box::new(compile_scalar_inlined(l, params, env, captures, depth)?);
            let r = Box::new(compile_scalar_inlined(r, params, env, captures, depth)?);
            Some(match op {
                BinaryOp::Add => FastScalarExpr::Add(l, r),
                BinaryOp::Sub => FastScalarExpr::Sub(l, r),
                BinaryOp::Mul => FastScalarExpr::Mul(l, r),
                BinaryOp::Div => FastScalarExpr::Div(l, r),
                BinaryOp::Mod => FastScalarExpr::Mod(l, r),
                BinaryOp::Pow => FastScalarExpr::Pow(l, r),
                BinaryOp::Eq => FastScalarExpr::Eq(l, r),
                BinaryOp::Neq => FastScalarExpr::Neq(l, r),
                BinaryOp::Lt => FastScalarExpr::Lt(l, r),
                BinaryOp::Gt => FastScalarExpr::Gt(l, r),
                BinaryOp::Lte => FastScalarExpr::Lte(l, r),
                BinaryOp::Gte => FastScalarExpr::Gte(l, r),
                BinaryOp::And => FastScalarExpr::And(l, r),
                BinaryOp::Or => FastScalarExpr::Or(l, r),
            })
        },
        CompiledExpr::Select(cond, then_e, else_e) => Some(FastScalarExpr::Select(
            Box::new(compile_scalar_inlined(cond, params, env, captures, depth)?),
            Box::new(compile_scalar_inlined(then_e, params, env, captures, depth)?),
            Box::new(compile_scalar_inlined(else_e, params, env, captures, depth)?),
        )),
        CompiledExpr::CallBuiltin(builtin, args) => match builtin {
            BuiltinFn::Sin if args.len() == 1 => Some(FastScalarExpr::Sin(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Cos if args.len() == 1 => Some(FastScalarExpr::Cos(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Tan if args.len() == 1 => Some(FastScalarExpr::Tan(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Sqrt if args.len() == 1 => Some(FastScalarExpr::Sqrt(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Exp if args.len() == 1 => Some(FastScalarExpr::Exp(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Log if args.len() == 1 => Some(FastScalarExpr::Log(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Abs if args.len() == 1 => Some(FastScalarExpr::Abs(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Floor if args.len() == 1 => Some(FastScalarExpr::Floor(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Ceil if args.len() == 1 => Some(FastScalarExpr::Ceil(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Round if args.len() == 1 => Some(FastScalarExpr::Round(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Signum if args.len() == 1 => Some(FastScalarExpr::Signum(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Fract if args.len() == 1 => Some(FastScalarExpr::Fract(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Deg if args.len() == 1 => Some(FastScalarExpr::Deg(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Rad if args.len() == 1 => Some(FastScalarExpr::Rad(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::Min if args.len() == 2 => Some(FastScalarExpr::Min(
                Box::new(compile_scalar_inlined(&args[0], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[1], params, env, captures, depth)?),
            )),
            BuiltinFn::Max if args.len() == 2 => Some(FastScalarExpr::Max(
                Box::new(compile_scalar_inlined(&args[0], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[1], params, env, captures, depth)?),
            )),
            BuiltinFn::Clamp if args.len() == 3 => Some(FastScalarExpr::Clamp(
                Box::new(compile_scalar_inlined(&args[0], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[1], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[2], params, env, captures, depth)?),
            )),
            BuiltinFn::Lerp if args.len() == 3 => Some(FastScalarExpr::Lerp(
                Box::new(compile_scalar_inlined(&args[0], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[1], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[2], params, env, captures, depth)?),
            )),
            BuiltinFn::Hypot if args.len() == 2 => Some(FastScalarExpr::Hypot(
                Box::new(compile_scalar_inlined(&args[0], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[1], params, env, captures, depth)?),
            )),
            BuiltinFn::Pow if args.len() == 2 => Some(FastScalarExpr::Pow(
                Box::new(compile_scalar_inlined(&args[0], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[1], params, env, captures, depth)?),
            )),
            BuiltinFn::Rem if args.len() == 2 => Some(FastScalarExpr::Mod(
                Box::new(compile_scalar_inlined(&args[0], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[1], params, env, captures, depth)?),
            )),
            BuiltinFn::Step if args.len() == 2 => Some(FastScalarExpr::Step(
                Box::new(compile_scalar_inlined(&args[0], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[1], params, env, captures, depth)?),
            )),
            BuiltinFn::Atan2 if args.len() == 2 => Some(FastScalarExpr::Atan2(
                Box::new(compile_scalar_inlined(&args[0], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[1], params, env, captures, depth)?),
            )),
            BuiltinFn::Atan if args.len() == 1 => Some(FastScalarExpr::Atan(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::SeededRand if args.len() == 1 => Some(FastScalarExpr::SeededRand(Box::new(
                compile_scalar_inlined(&args[0], params, env, captures, depth)?,
            ))),
            BuiltinFn::SeededNoise if args.len() == 2 => Some(FastScalarExpr::SeededNoise(
                Box::new(compile_scalar_inlined(&args[0], params, env, captures, depth)?),
                Box::new(compile_scalar_inlined(&args[1], params, env, captures, depth)?),
            )),
            _ => None,
        },
        CompiledExpr::CallNamed(name, call_args) if depth > 0 => {
            if call_args.iter().any(|(arg_label, _)| arg_label.is_some()) {
                return None;
            }
            let Value::Closure(c_params, c_body, c_captures) =
                lookup_value_for_inline(name, env, captures)?
            else {
                return None;
            };
            if c_params.len() != call_args.len()
                || !fast_scalar_intrinsics_are_standard(&c_body, env)
            {
                return None;
            }
            let mut bound: Vec<(&str, FastScalarExpr)> = Vec::with_capacity(c_params.len());
            for (p_name, (_, arg_expr)) in c_params.iter().zip(call_args.iter()) {
                let compiled_arg =
                    compile_scalar_inlined(arg_expr, params, env, captures, depth - 1)?;
                bound.push((p_name.as_str(), compiled_arg));
            }
            compile_scalar_inlined(&c_body, &bound, env, &c_captures, depth - 1)
        },
        _ => None,
    }
}
