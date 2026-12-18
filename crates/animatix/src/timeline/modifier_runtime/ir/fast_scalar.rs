mod bytecode;
mod compile;
mod fingerprint;
mod inline;
mod plan;
#[cfg(test)]
mod tests;
mod unroll;

pub(crate) use compile::{
    FastSlotKey, boolean_result, compile_fast_scalar, compile_fast_scalar_slots,
    compile_fast_scalar_with_env, compile_fast_vec2, compile_fast_vec2_slots,
    compile_fast_vec2_with_env, compile_fast_vec3_slots, fast_scalar_intrinsics_are_standard,
    mark_numeric_slots, resolve_slot_values,
};
pub(crate) use inline::compile_fast_vec3_inlined;
pub(crate) use plan::{
    FastCallablePlan, FastScalarPlan, FastVec2Plan, FrozenPlanDeps, compile_fast_scalar_plan_1,
    compile_fast_scalar_plan_2, compile_fast_vec2_plan_1, compile_frozen_closure_plan,
    compile_frozen_user_fn_plan,
};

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
        self.contains_leaf(false)
    }

    fn contains_leaf(&self, include_slots: bool) -> bool {
        match self {
            Self::Const(_) => false,
            Self::Slot(_) => include_slots,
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
            | Self::SeededRand(inner) => inner.contains_leaf(include_slots),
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
            | Self::SeededNoise(l, r) => {
                l.contains_leaf(include_slots) || r.contains_leaf(include_slots)
            },
            Self::Select(c, t, e)
            | Self::Clamp(c, t, e)
            | Self::Lerp(c, t, e)
            | Self::MulAdd(c, t, e) => {
                c.contains_leaf(include_slots)
                    || t.contains_leaf(include_slots)
                    || e.contains_leaf(include_slots)
            },
        }
    }

    /// Constant-fold pure constant subtrees while keeping both `Arg` and dynamic `Slot`s intact.
    pub(crate) fn fold_slots_preserve_dynamic(&self) -> FastScalarExpr {
        if !self.contains_leaf(true) {
            return Self::Const(self.eval(0.0, &[]));
        }
        match self {
            Self::Const(c) => Self::Const(*c),
            Self::Arg => Self::Arg,
            Self::Slot(idx) => Self::Slot(*idx),
            Self::Neg(inner) => Self::Neg(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Not(inner) => Self::Not(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Add(l, r) => {
                match (l.fold_slots_preserve_dynamic(), r.fold_slots_preserve_dynamic()) {
                    (Self::Mul(a, b), r) => Self::MulAdd(a, b, Box::new(r)),
                    (l, Self::Mul(a, b)) => Self::MulAdd(a, b, Box::new(l)),
                    (l, r) => Self::Add(Box::new(l), Box::new(r)),
                }
            },
            Self::Sub(l, r) => Self::Sub(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Mul(l, r) => Self::Mul(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::MulAdd(a, b, c) => Self::MulAdd(
                Box::new(a.fold_slots_preserve_dynamic()),
                Box::new(b.fold_slots_preserve_dynamic()),
                Box::new(c.fold_slots_preserve_dynamic()),
            ),
            Self::Div(l, r) => Self::Div(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Mod(l, r) => Self::Mod(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Pow(l, r) => Self::Pow(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Eq(l, r) => Self::Eq(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Neq(l, r) => Self::Neq(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Lt(l, r) => Self::Lt(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Gt(l, r) => Self::Gt(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Lte(l, r) => Self::Lte(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Gte(l, r) => Self::Gte(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::And(l, r) => Self::And(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Or(l, r) => Self::Or(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Select(c, t, e) => Self::Select(
                Box::new(c.fold_slots_preserve_dynamic()),
                Box::new(t.fold_slots_preserve_dynamic()),
                Box::new(e.fold_slots_preserve_dynamic()),
            ),
            Self::Sin(inner) => Self::Sin(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Cos(inner) => Self::Cos(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Tan(inner) => Self::Tan(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Sqrt(inner) => Self::Sqrt(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Exp(inner) => Self::Exp(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Log(inner) => Self::Log(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Abs(inner) => Self::Abs(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Floor(inner) => Self::Floor(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Ceil(inner) => Self::Ceil(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Round(inner) => Self::Round(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Signum(inner) => Self::Signum(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Fract(inner) => Self::Fract(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Deg(inner) => Self::Deg(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Rad(inner) => Self::Rad(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Min(l, r) => Self::Min(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Max(l, r) => Self::Max(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Clamp(v, lo, hi) => Self::Clamp(
                Box::new(v.fold_slots_preserve_dynamic()),
                Box::new(lo.fold_slots_preserve_dynamic()),
                Box::new(hi.fold_slots_preserve_dynamic()),
            ),
            Self::Lerp(s, e, t) => Self::Lerp(
                Box::new(s.fold_slots_preserve_dynamic()),
                Box::new(e.fold_slots_preserve_dynamic()),
                Box::new(t.fold_slots_preserve_dynamic()),
            ),
            Self::Hypot(l, r) => Self::Hypot(
                Box::new(l.fold_slots_preserve_dynamic()),
                Box::new(r.fold_slots_preserve_dynamic()),
            ),
            Self::Step(edge, x) => Self::Step(
                Box::new(edge.fold_slots_preserve_dynamic()),
                Box::new(x.fold_slots_preserve_dynamic()),
            ),
            Self::Atan(inner) => Self::Atan(Box::new(inner.fold_slots_preserve_dynamic())),
            Self::Atan2(y, x) => Self::Atan2(
                Box::new(y.fold_slots_preserve_dynamic()),
                Box::new(x.fold_slots_preserve_dynamic()),
            ),
            Self::SeededRand(inner) => {
                Self::SeededRand(Box::new(inner.fold_slots_preserve_dynamic()))
            },
            Self::SeededNoise(seed, val) => Self::SeededNoise(
                Box::new(seed.fold_slots_preserve_dynamic()),
                Box::new(val.fold_slots_preserve_dynamic()),
            ),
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
