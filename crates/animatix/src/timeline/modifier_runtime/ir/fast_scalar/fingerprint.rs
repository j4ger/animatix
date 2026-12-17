//! Exact structural fingerprinting for compiled [`FastScalarExpr`] and plan DAGs.
//!
//! Used by content-addressed plot caches (`PreSampledParametricCurve`) so sibling
//! curves (e.g. core + glow trails over the same `evolve` `BakedSeries`) share
//! pre-sampled buffers with zero hash-collision risk.

use std::sync::Arc;

use crate::timeline::evolve::BakedSeries;

use super::FastScalarExpr;
use super::plan::{FastPlanStep, FastScalarPlan, FastVec2Plan};

pub(crate) fn append_expr_fingerprint(expr: &FastScalarExpr, out: &mut Vec<u64>) {
    match expr {
        FastScalarExpr::Const(c) => {
            out.push(1);
            out.push(c.to_bits());
        },
        FastScalarExpr::Arg => out.push(2),
        FastScalarExpr::Slot(idx) => {
            out.push(3);
            out.push(*idx as u64);
        },
        _ if append_unary_fingerprint(expr, out) => {},
        _ if append_binary_fingerprint(expr, out) => {},
        _ => append_ternary_fingerprint(expr, out),
    }
}

fn append_unary_fingerprint(expr: &FastScalarExpr, out: &mut Vec<u64>) -> bool {
    let (tag, inner) = match expr {
        FastScalarExpr::Neg(a) => (4, a),
        FastScalarExpr::Not(a) => (5, a),
        FastScalarExpr::Sin(a) => (22, a),
        FastScalarExpr::Cos(a) => (23, a),
        FastScalarExpr::Tan(a) => (24, a),
        FastScalarExpr::Sqrt(a) => (25, a),
        FastScalarExpr::Exp(a) => (26, a),
        FastScalarExpr::Log(a) => (27, a),
        FastScalarExpr::Abs(a) => (28, a),
        FastScalarExpr::Floor(a) => (29, a),
        FastScalarExpr::Ceil(a) => (30, a),
        FastScalarExpr::Round(a) => (31, a),
        FastScalarExpr::Signum(a) => (32, a),
        FastScalarExpr::Fract(a) => (33, a),
        FastScalarExpr::Deg(a) => (34, a),
        FastScalarExpr::Rad(a) => (35, a),
        FastScalarExpr::Atan(a) => (42, a),
        FastScalarExpr::SeededRand(a) => (44, a),
        _ => return false,
    };
    out.push(tag);
    append_expr_fingerprint(inner, out);
    true
}

fn append_binary_fingerprint(expr: &FastScalarExpr, out: &mut Vec<u64>) -> bool {
    let (tag, a, b) = match expr {
        FastScalarExpr::Add(a, b) => (6, a, b),
        FastScalarExpr::Sub(a, b) => (7, a, b),
        FastScalarExpr::Mul(a, b) => (8, a, b),
        FastScalarExpr::Div(a, b) => (10, a, b),
        FastScalarExpr::Mod(a, b) => (11, a, b),
        FastScalarExpr::Pow(a, b) => (12, a, b),
        FastScalarExpr::Eq(a, b) => (13, a, b),
        FastScalarExpr::Neq(a, b) => (14, a, b),
        FastScalarExpr::Lt(a, b) => (15, a, b),
        FastScalarExpr::Gt(a, b) => (16, a, b),
        FastScalarExpr::Lte(a, b) => (17, a, b),
        FastScalarExpr::Gte(a, b) => (18, a, b),
        FastScalarExpr::And(a, b) => (19, a, b),
        FastScalarExpr::Or(a, b) => (20, a, b),
        FastScalarExpr::Min(a, b) => (36, a, b),
        FastScalarExpr::Max(a, b) => (37, a, b),
        FastScalarExpr::Hypot(a, b) => (40, a, b),
        FastScalarExpr::Step(a, b) => (41, a, b),
        FastScalarExpr::Atan2(a, b) => (43, a, b),
        FastScalarExpr::SeededNoise(a, b) => (45, a, b),
        _ => return false,
    };
    out.push(tag);
    append_expr_fingerprint(a, out);
    append_expr_fingerprint(b, out);
    true
}

fn append_ternary_fingerprint(expr: &FastScalarExpr, out: &mut Vec<u64>) {
    let (tag, a, b, c) = match expr {
        FastScalarExpr::MulAdd(a, b, c) => (9, a, b, c),
        FastScalarExpr::Select(a, b, c) => (21, a, b, c),
        FastScalarExpr::Clamp(a, b, c) => (38, a, b, c),
        FastScalarExpr::Lerp(a, b, c) => (39, a, b, c),
        _ => unreachable!("all FastScalarExpr variants handled"),
    };
    out.push(tag);
    append_expr_fingerprint(a, out);
    append_expr_fingerprint(b, out);
    append_expr_fingerprint(c, out);
}

fn append_steps_fingerprint(
    steps: &[FastPlanStep],
    out: &mut Vec<u64>,
    pinned: &mut Vec<Arc<BakedSeries>>,
) {
    out.push(steps.len() as u64);
    for step in steps {
        match step {
            FastPlanStep::Let { dst, expr } => {
                out.push(100);
                out.push(*dst as u64);
                append_expr_fingerprint(expr, out);
            },
            FastPlanStep::SampleBakedSeries {
                dst,
                series,
                component,
                time,
            } => {
                out.push(101);
                out.push(*dst as u64);
                out.push(u64::from(*component));
                let (ptr, len, start_b, end_b, rate_b) = series.content_identity();
                out.push(ptr as u64);
                out.push(len as u64);
                out.push(start_b);
                out.push(end_b);
                out.push(rate_b);
                append_expr_fingerprint(time, out);
                pinned.push(Arc::clone(series));
            },
        }
    }
}

impl FastScalarPlan {
    /// Append an exact structural fingerprint of this plan and collect strong
    /// `Arc<BakedSeries>` pins so backing sample pointers stay live while cached.
    #[allow(dead_code)]
    pub(crate) fn append_fingerprint(
        &self,
        out: &mut Vec<u64>,
        pinned: &mut Vec<Arc<BakedSeries>>,
    ) {
        out.push(self.num_slots as u64);
        out.push(self.extra_param_slots.len() as u64);
        for &slot in &self.extra_param_slots {
            out.push(slot as u64);
        }
        append_steps_fingerprint(&self.steps, out, pinned);
        append_expr_fingerprint(&self.output, out);
    }
}

impl FastVec2Plan {
    /// Append an exact structural fingerprint of this Vec2 plan and collect strong
    /// `Arc<BakedSeries>` pins so backing sample pointers stay live while cached.
    pub(crate) fn append_fingerprint(
        &self,
        out: &mut Vec<u64>,
        pinned: &mut Vec<Arc<BakedSeries>>,
    ) {
        out.push(self.num_slots as u64);
        out.push(self.extra_param_slots.len() as u64);
        for &slot in &self.extra_param_slots {
            out.push(slot as u64);
        }
        append_steps_fingerprint(&self.steps, out, pinned);
        append_expr_fingerprint(&self.x_out, out);
        append_expr_fingerprint(&self.y_out, out);
    }
}
