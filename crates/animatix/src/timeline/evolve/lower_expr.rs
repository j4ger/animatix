//! Expression lowering and SROA vector scalarization for `evolve` blocks.
//!
//! Lowers scalar, boolean, `Vec2`, and `Vec3` expressions directly into
//! [`FastScalarExpr`] trees reading from flat `slots: &[f64]`, with pure-numeric
//! user function / closure inlining up to depth 4.

use crate::ast::{BinaryOp, CallArgument, Expr, Stmt, UnaryOp};
use crate::timeline::env::{CapturedEnv, Environment, Value};
use crate::timeline::modifier_runtime::ir::{BuiltinFn, CompiledExpr, FastScalarExpr};

use super::lower::{LowerCtx, StateKind};

const MAX_INLINE_DEPTH: usize = 4;

/// Compile-time typed scalarized value produced by SROA expression lowering.
#[derive(Clone, Debug)]
pub(super) enum FastVal {
    Scalar(FastScalarExpr),
    Bool(FastScalarExpr),
    Vec2([FastScalarExpr; 2]),
    Vec3([FastScalarExpr; 3]),
}

impl FastVal {
    pub(super) fn kind(&self) -> StateKind {
        match self {
            Self::Scalar(_) => StateKind::Number,
            Self::Bool(_) => StateKind::Bool,
            Self::Vec2(_) => StateKind::Vec2,
            Self::Vec3(_) => StateKind::Vec3,
        }
    }

    pub(super) fn from_slot(kind: StateKind, slot_start: usize) -> Self {
        match kind {
            StateKind::Number => Self::Scalar(FastScalarExpr::Slot(slot_start)),
            StateKind::Bool => Self::Bool(FastScalarExpr::Slot(slot_start)),
            StateKind::Vec2 => Self::Vec2([
                FastScalarExpr::Slot(slot_start),
                FastScalarExpr::Slot(slot_start + 1),
            ]),
            StateKind::Vec3 => Self::Vec3([
                FastScalarExpr::Slot(slot_start),
                FastScalarExpr::Slot(slot_start + 1),
                FastScalarExpr::Slot(slot_start + 2),
            ]),
        }
    }

    pub(super) fn from_const_value(val: &Value) -> Option<Self> {
        match val {
            Value::Num(n) | Value::Duration(n) => Some(Self::Scalar(FastScalarExpr::Const(*n))),
            Value::Bool(b) => Some(Self::Bool(FastScalarExpr::Const(if *b { 1.0 } else { 0.0 }))),
            Value::Vec2([x, y]) => {
                Some(Self::Vec2([FastScalarExpr::Const(*x), FastScalarExpr::Const(*y)]))
            },
            Value::Vec3([x, y, z]) => Some(Self::Vec3([
                FastScalarExpr::Const(*x),
                FastScalarExpr::Const(*y),
                FastScalarExpr::Const(*z),
            ])),
            _ => None,
        }
    }

    pub(super) fn into_scalar(self) -> Option<FastScalarExpr> {
        match self {
            Self::Scalar(e) => Some(e),
            _ => None,
        }
    }

    pub(super) fn into_condition(self) -> Option<FastScalarExpr> {
        match self {
            Self::Bool(e) | Self::Scalar(e) => Some(e),
            _ => None,
        }
    }
}

pub(super) fn lower_expr(
    ctx: &mut LowerCtx<'_>,
    expr: &Expr,
    params: &[(String, FastVal)],
    depth: usize,
) -> Option<FastVal> {
    match expr {
        Expr::Num(n) | Expr::Duration(n) => Some(FastVal::Scalar(FastScalarExpr::Const(*n))),
        Expr::Bool(b) => Some(FastVal::Bool(FastScalarExpr::Const(if *b { 1.0 } else { 0.0 }))),
        Expr::Ident(name) => lower_ident(ctx, name, params),
        Expr::Path(parts) if parts.len() == 2 => {
            let base = lower_ident(ctx, &parts[0], params)?;
            extract_field(base, &parts[1])
        },
        Expr::Field(recv, field) => {
            let base = lower_expr(ctx, recv, params, depth)?;
            extract_field(base, field)
        },
        Expr::Index(recv, idx) => {
            let base = lower_expr(ctx, recv, params, depth)?;
            let idx_val = lower_const_index(idx)?;
            extract_index(base, idx_val)
        },
        Expr::Tuple(items) => lower_tuple(ctx, items, params, depth),
        Expr::Unary(op, inner) => {
            let v = lower_expr(ctx, inner, params, depth)?;
            lower_unary(op, v)
        },
        Expr::Binary(l, op, r) => {
            let lv = lower_expr(ctx, l, params, depth)?;
            let rv = lower_expr(ctx, r, params, depth)?;
            lower_binary(op, lv, rv)
        },
        Expr::Conditional(cond, then_e, else_e) => {
            let c = lower_expr(ctx, cond, params, depth)?.into_condition()?;
            let t = lower_expr(ctx, then_e, params, depth)?;
            let e = lower_expr(ctx, else_e, params, depth)?;
            lower_select(c, t, e)
        },
        Expr::LetChain(bindings, tail) => {
            let mut local_params = params.to_vec();
            for (name, val_expr) in bindings {
                let lowered = lower_expr(ctx, val_expr, &local_params, depth)?;
                local_params.push((name.clone(), lowered));
            }
            lower_expr(ctx, tail, &local_params, depth)
        },
        Expr::Call(callee, args) => lower_call(ctx, callee, args, params, depth),
        _ => None,
    }
}

fn lower_ident(
    ctx: &mut LowerCtx<'_>,
    name: &str,
    params: &[(String, FastVal)],
) -> Option<FastVal> {
    for (p_name, p_val) in params.iter().rev() {
        if p_name == name {
            return Some(p_val.clone());
        }
    }
    if name == "t" {
        return Some(FastVal::Scalar(FastScalarExpr::Slot(ctx.slot_t)));
    }
    if name == "elapsed" {
        return Some(FastVal::Scalar(FastScalarExpr::Slot(ctx.slot_elapsed)));
    }
    if name == "dt" {
        return Some(FastVal::Scalar(FastScalarExpr::Slot(ctx.slot_dt)));
    }
    if let Some((kind, slot_start)) = ctx.lookup_local_or_state(name) {
        return Some(FastVal::from_slot(kind, slot_start));
    }
    if let Some((kind, slot_start)) = ctx.resolve_upstream_dep(name) {
        return Some(FastVal::from_slot(kind, slot_start));
    }
    if let Some(val) = ctx.initial_env.get_path(name) {
        return FastVal::from_const_value(&val);
    }
    None
}

fn extract_field(base: FastVal, field: &str) -> Option<FastVal> {
    match (base, field) {
        (FastVal::Vec2([x, _]), "x") | (FastVal::Vec3([x, _, _]), "x") => Some(FastVal::Scalar(x)),
        (FastVal::Vec2([_, y]), "y") | (FastVal::Vec3([_, y, _]), "y") => Some(FastVal::Scalar(y)),
        (FastVal::Vec3([_, _, z]), "z") => Some(FastVal::Scalar(z)),
        _ => None,
    }
}

fn extract_index(base: FastVal, idx: usize) -> Option<FastVal> {
    match (base, idx) {
        (FastVal::Vec2([x, _]), 0) | (FastVal::Vec3([x, _, _]), 0) => Some(FastVal::Scalar(x)),
        (FastVal::Vec2([_, y]), 1) | (FastVal::Vec3([_, y, _]), 1) => Some(FastVal::Scalar(y)),
        (FastVal::Vec3([_, _, z]), 2) => Some(FastVal::Scalar(z)),
        _ => None,
    }
}

fn lower_const_index(expr: &Expr) -> Option<usize> {
    match expr {
        Expr::Num(n) if *n >= 0.0 && n.fract() == 0.0 => Some(*n as usize),
        _ => None,
    }
}

fn lower_tuple(
    ctx: &mut LowerCtx<'_>,
    items: &[Expr],
    params: &[(String, FastVal)],
    depth: usize,
) -> Option<FastVal> {
    match items {
        [a, b] => {
            let x = lower_expr(ctx, a, params, depth)?.into_scalar()?;
            let y = lower_expr(ctx, b, params, depth)?.into_scalar()?;
            Some(FastVal::Vec2([x, y]))
        },
        [a, b, c] => {
            let x = lower_expr(ctx, a, params, depth)?.into_scalar()?;
            let y = lower_expr(ctx, b, params, depth)?.into_scalar()?;
            let z = lower_expr(ctx, c, params, depth)?.into_scalar()?;
            Some(FastVal::Vec3([x, y, z]))
        },
        _ => None,
    }
}

fn lower_unary(op: &UnaryOp, val: FastVal) -> Option<FastVal> {
    match (op, val) {
        (UnaryOp::Neg, FastVal::Scalar(e)) => {
            Some(FastVal::Scalar(FastScalarExpr::Neg(Box::new(e))))
        },
        (UnaryOp::Neg, FastVal::Vec2([x, y])) => Some(FastVal::Vec2([
            FastScalarExpr::Neg(Box::new(x)),
            FastScalarExpr::Neg(Box::new(y)),
        ])),
        (UnaryOp::Neg, FastVal::Vec3([x, y, z])) => Some(FastVal::Vec3([
            FastScalarExpr::Neg(Box::new(x)),
            FastScalarExpr::Neg(Box::new(y)),
            FastScalarExpr::Neg(Box::new(z)),
        ])),
        (UnaryOp::Not, FastVal::Bool(e)) | (UnaryOp::Not, FastVal::Scalar(e)) => {
            Some(FastVal::Bool(FastScalarExpr::Not(Box::new(e))))
        },
        _ => None,
    }
}

fn build_scalar_binary(op: &BinaryOp, l: FastScalarExpr, r: FastScalarExpr) -> FastVal {
    match op {
        BinaryOp::Add => FastVal::Scalar(match (l, r) {
            (FastScalarExpr::Mul(a, b), rhs) => FastScalarExpr::MulAdd(a, b, Box::new(rhs)),
            (lhs, FastScalarExpr::Mul(a, b)) => FastScalarExpr::MulAdd(a, b, Box::new(lhs)),
            (lhs, rhs) => FastScalarExpr::Add(Box::new(lhs), Box::new(rhs)),
        }),
        BinaryOp::Sub => FastVal::Scalar(FastScalarExpr::Sub(Box::new(l), Box::new(r))),
        BinaryOp::Mul => FastVal::Scalar(FastScalarExpr::Mul(Box::new(l), Box::new(r))),
        BinaryOp::Div => FastVal::Scalar(FastScalarExpr::Div(Box::new(l), Box::new(r))),
        BinaryOp::Mod => FastVal::Scalar(FastScalarExpr::Mod(Box::new(l), Box::new(r))),
        BinaryOp::Pow => FastVal::Scalar(FastScalarExpr::Pow(Box::new(l), Box::new(r))),
        BinaryOp::Eq => FastVal::Bool(FastScalarExpr::Eq(Box::new(l), Box::new(r))),
        BinaryOp::Neq => FastVal::Bool(FastScalarExpr::Neq(Box::new(l), Box::new(r))),
        BinaryOp::Lt => FastVal::Bool(FastScalarExpr::Lt(Box::new(l), Box::new(r))),
        BinaryOp::Gt => FastVal::Bool(FastScalarExpr::Gt(Box::new(l), Box::new(r))),
        BinaryOp::Lte => FastVal::Bool(FastScalarExpr::Lte(Box::new(l), Box::new(r))),
        BinaryOp::Gte => FastVal::Bool(FastScalarExpr::Gte(Box::new(l), Box::new(r))),
        BinaryOp::And => FastVal::Bool(FastScalarExpr::And(Box::new(l), Box::new(r))),
        BinaryOp::Or => FastVal::Bool(FastScalarExpr::Or(Box::new(l), Box::new(r))),
    }
}

fn lower_binary(op: &BinaryOp, lv: FastVal, rv: FastVal) -> Option<FastVal> {
    match (lv, rv) {
        (FastVal::Scalar(l), FastVal::Scalar(r)) => Some(build_scalar_binary(op, l, r)),
        (FastVal::Bool(l), FastVal::Bool(r)) => match op {
            BinaryOp::And => Some(FastVal::Bool(FastScalarExpr::And(Box::new(l), Box::new(r)))),
            BinaryOp::Or => Some(FastVal::Bool(FastScalarExpr::Or(Box::new(l), Box::new(r)))),
            BinaryOp::Eq => Some(FastVal::Bool(FastScalarExpr::Eq(Box::new(l), Box::new(r)))),
            BinaryOp::Neq => Some(FastVal::Bool(FastScalarExpr::Neq(Box::new(l), Box::new(r)))),
            _ => None,
        },
        (FastVal::Vec2([ax, ay]), FastVal::Vec2([bx, by])) => match op {
            BinaryOp::Add => Some(FastVal::Vec2([
                FastScalarExpr::Add(Box::new(ax), Box::new(bx)),
                FastScalarExpr::Add(Box::new(ay), Box::new(by)),
            ])),
            BinaryOp::Sub => Some(FastVal::Vec2([
                FastScalarExpr::Sub(Box::new(ax), Box::new(bx)),
                FastScalarExpr::Sub(Box::new(ay), Box::new(by)),
            ])),
            BinaryOp::Eq => Some(FastVal::Bool(FastScalarExpr::And(
                Box::new(FastScalarExpr::Eq(Box::new(ax), Box::new(bx))),
                Box::new(FastScalarExpr::Eq(Box::new(ay), Box::new(by))),
            ))),
            BinaryOp::Neq => Some(FastVal::Bool(FastScalarExpr::Or(
                Box::new(FastScalarExpr::Neq(Box::new(ax), Box::new(bx))),
                Box::new(FastScalarExpr::Neq(Box::new(ay), Box::new(by))),
            ))),
            _ => None,
        },
        (FastVal::Vec2([ax, ay]), FastVal::Scalar(s)) => match op {
            BinaryOp::Mul => Some(FastVal::Vec2([
                FastScalarExpr::Mul(Box::new(ax), Box::new(s.clone())),
                FastScalarExpr::Mul(Box::new(ay), Box::new(s)),
            ])),
            BinaryOp::Div => Some(FastVal::Vec2([
                FastScalarExpr::Div(Box::new(ax), Box::new(s.clone())),
                FastScalarExpr::Div(Box::new(ay), Box::new(s)),
            ])),
            _ => None,
        },
        (FastVal::Scalar(s), FastVal::Vec2([ax, ay])) if *op == BinaryOp::Mul => {
            Some(FastVal::Vec2([
                FastScalarExpr::Mul(Box::new(s.clone()), Box::new(ax)),
                FastScalarExpr::Mul(Box::new(s), Box::new(ay)),
            ]))
        },
        (FastVal::Vec3([ax, ay, az]), FastVal::Vec3([bx, by, bz])) => match op {
            BinaryOp::Add => Some(FastVal::Vec3([
                FastScalarExpr::Add(Box::new(ax), Box::new(bx)),
                FastScalarExpr::Add(Box::new(ay), Box::new(by)),
                FastScalarExpr::Add(Box::new(az), Box::new(bz)),
            ])),
            BinaryOp::Sub => Some(FastVal::Vec3([
                FastScalarExpr::Sub(Box::new(ax), Box::new(bx)),
                FastScalarExpr::Sub(Box::new(ay), Box::new(by)),
                FastScalarExpr::Sub(Box::new(az), Box::new(bz)),
            ])),
            BinaryOp::Eq => Some(FastVal::Bool(FastScalarExpr::And(
                Box::new(FastScalarExpr::And(
                    Box::new(FastScalarExpr::Eq(Box::new(ax), Box::new(bx))),
                    Box::new(FastScalarExpr::Eq(Box::new(ay), Box::new(by))),
                )),
                Box::new(FastScalarExpr::Eq(Box::new(az), Box::new(bz))),
            ))),
            BinaryOp::Neq => Some(FastVal::Bool(FastScalarExpr::Or(
                Box::new(FastScalarExpr::Or(
                    Box::new(FastScalarExpr::Neq(Box::new(ax), Box::new(bx))),
                    Box::new(FastScalarExpr::Neq(Box::new(ay), Box::new(by))),
                )),
                Box::new(FastScalarExpr::Neq(Box::new(az), Box::new(bz))),
            ))),
            _ => None,
        },
        (FastVal::Vec3([ax, ay, az]), FastVal::Scalar(s)) => match op {
            BinaryOp::Mul => Some(FastVal::Vec3([
                FastScalarExpr::Mul(Box::new(ax), Box::new(s.clone())),
                FastScalarExpr::Mul(Box::new(ay), Box::new(s.clone())),
                FastScalarExpr::Mul(Box::new(az), Box::new(s)),
            ])),
            BinaryOp::Div => Some(FastVal::Vec3([
                FastScalarExpr::Div(Box::new(ax), Box::new(s.clone())),
                FastScalarExpr::Div(Box::new(ay), Box::new(s.clone())),
                FastScalarExpr::Div(Box::new(az), Box::new(s)),
            ])),
            _ => None,
        },
        (FastVal::Scalar(s), FastVal::Vec3([ax, ay, az])) if *op == BinaryOp::Mul => {
            Some(FastVal::Vec3([
                FastScalarExpr::Mul(Box::new(s.clone()), Box::new(ax)),
                FastScalarExpr::Mul(Box::new(s.clone()), Box::new(ay)),
                FastScalarExpr::Mul(Box::new(s), Box::new(az)),
            ]))
        },
        _ => None,
    }
}

fn lower_select(cond: FastScalarExpr, then_v: FastVal, else_v: FastVal) -> Option<FastVal> {
    match (then_v, else_v) {
        (FastVal::Scalar(t), FastVal::Scalar(e)) => Some(FastVal::Scalar(FastScalarExpr::Select(
            Box::new(cond),
            Box::new(t),
            Box::new(e),
        ))),
        (FastVal::Bool(t), FastVal::Bool(e)) => {
            Some(FastVal::Bool(FastScalarExpr::Select(Box::new(cond), Box::new(t), Box::new(e))))
        },
        (FastVal::Vec2([tx, ty]), FastVal::Vec2([ex, ey])) => Some(FastVal::Vec2([
            FastScalarExpr::Select(Box::new(cond.clone()), Box::new(tx), Box::new(ex)),
            FastScalarExpr::Select(Box::new(cond), Box::new(ty), Box::new(ey)),
        ])),
        (FastVal::Vec3([tx, ty, tz]), FastVal::Vec3([ex, ey, ez])) => Some(FastVal::Vec3([
            FastScalarExpr::Select(Box::new(cond.clone()), Box::new(tx), Box::new(ex)),
            FastScalarExpr::Select(Box::new(cond.clone()), Box::new(ty), Box::new(ey)),
            FastScalarExpr::Select(Box::new(cond), Box::new(tz), Box::new(ez)),
        ])),
        _ => None,
    }
}

fn lower_call(
    ctx: &mut LowerCtx<'_>,
    callee: &Expr,
    args: &[CallArgument],
    params: &[(String, FastVal)],
    depth: usize,
) -> Option<FastVal> {
    let raw_name = callee.callable_name()?;
    let name = raw_name.strip_prefix("std::").unwrap_or(raw_name.as_str());

    if name == "prev" && args.len() == 1 && args[0].name.is_none() {
        if let Expr::Ident(state_name) = &args[0].value {
            let (kind, prev_slot) = ctx.ensure_prev_slot(state_name)?;
            return Some(FastVal::from_slot(kind, prev_slot));
        }
        return None;
    }

    if args.iter().any(|a| a.name.is_some()) {
        return None;
    }

    let mut lowered_args = Vec::with_capacity(args.len());
    for arg in args {
        lowered_args.push(lower_expr(ctx, &arg.value, params, depth)?);
    }

    if let Some(val) = lower_vector_builtin(name, &lowered_args) {
        return Some(val);
    }
    if let Some(val) = lower_scalar_builtin(name, &lowered_args, ctx.initial_env) {
        return Some(val);
    }

    if depth < MAX_INLINE_DEPTH {
        return try_inline_user_callable(ctx, &raw_name, &lowered_args, depth);
    }
    None
}

fn lower_vector_builtin(name: &str, args: &[FastVal]) -> Option<FastVal> {
    match (name, args) {
        ("vec2", [FastVal::Scalar(x), FastVal::Scalar(y)]) => {
            Some(FastVal::Vec2([x.clone(), y.clone()]))
        },
        ("vec3", [FastVal::Scalar(x), FastVal::Scalar(y), FastVal::Scalar(z)]) => {
            Some(FastVal::Vec3([x.clone(), y.clone(), z.clone()]))
        },
        ("length", [FastVal::Vec2([x, y])]) => {
            Some(FastVal::Scalar(FastScalarExpr::Hypot(Box::new(x.clone()), Box::new(y.clone()))))
        },
        ("length", [FastVal::Vec3([x, y, z])]) => Some(FastVal::Scalar(vec3_length_expr(x, y, z))),
        ("distance", [a, b]) => {
            let diff = lower_binary(&BinaryOp::Sub, a.clone(), b.clone())?;
            lower_vector_builtin("length", &[diff])
        },
        ("dot", [FastVal::Vec2([ax, ay]), FastVal::Vec2([bx, by])]) => {
            Some(FastVal::Scalar(FastScalarExpr::MulAdd(
                Box::new(ax.clone()),
                Box::new(bx.clone()),
                Box::new(FastScalarExpr::Mul(Box::new(ay.clone()), Box::new(by.clone()))),
            )))
        },
        ("dot", [FastVal::Vec3([ax, ay, az]), FastVal::Vec3([bx, by, bz])]) => {
            let xy = FastScalarExpr::MulAdd(
                Box::new(ax.clone()),
                Box::new(bx.clone()),
                Box::new(FastScalarExpr::Mul(Box::new(ay.clone()), Box::new(by.clone()))),
            );
            Some(FastVal::Scalar(FastScalarExpr::MulAdd(
                Box::new(az.clone()),
                Box::new(bz.clone()),
                Box::new(xy),
            )))
        },
        ("cross", [FastVal::Vec3([ax, ay, az]), FastVal::Vec3([bx, by, bz])]) => {
            Some(FastVal::Vec3([
                FastScalarExpr::Sub(
                    Box::new(FastScalarExpr::Mul(Box::new(ay.clone()), Box::new(bz.clone()))),
                    Box::new(FastScalarExpr::Mul(Box::new(az.clone()), Box::new(by.clone()))),
                ),
                FastScalarExpr::Sub(
                    Box::new(FastScalarExpr::Mul(Box::new(az.clone()), Box::new(bx.clone()))),
                    Box::new(FastScalarExpr::Mul(Box::new(ax.clone()), Box::new(bz.clone()))),
                ),
                FastScalarExpr::Sub(
                    Box::new(FastScalarExpr::Mul(Box::new(ax.clone()), Box::new(by.clone()))),
                    Box::new(FastScalarExpr::Mul(Box::new(ay.clone()), Box::new(bx.clone()))),
                ),
            ]))
        },
        ("normalize", [FastVal::Vec2([x, y])]) => {
            let len = FastScalarExpr::Hypot(Box::new(x.clone()), Box::new(y.clone()));
            let guard =
                FastScalarExpr::Gt(Box::new(len.clone()), Box::new(FastScalarExpr::Const(1e-12)));
            Some(FastVal::Vec2([
                FastScalarExpr::Select(
                    Box::new(guard.clone()),
                    Box::new(FastScalarExpr::Div(Box::new(x.clone()), Box::new(len.clone()))),
                    Box::new(FastScalarExpr::Const(0.0)),
                ),
                FastScalarExpr::Select(
                    Box::new(guard),
                    Box::new(FastScalarExpr::Div(Box::new(y.clone()), Box::new(len))),
                    Box::new(FastScalarExpr::Const(0.0)),
                ),
            ]))
        },
        ("normalize", [FastVal::Vec3([x, y, z])]) => {
            let len = vec3_length_expr(x, y, z);
            let guard =
                FastScalarExpr::Gt(Box::new(len.clone()), Box::new(FastScalarExpr::Const(1e-12)));
            Some(FastVal::Vec3([
                FastScalarExpr::Select(
                    Box::new(guard.clone()),
                    Box::new(FastScalarExpr::Div(Box::new(x.clone()), Box::new(len.clone()))),
                    Box::new(FastScalarExpr::Const(0.0)),
                ),
                FastScalarExpr::Select(
                    Box::new(guard.clone()),
                    Box::new(FastScalarExpr::Div(Box::new(y.clone()), Box::new(len.clone()))),
                    Box::new(FastScalarExpr::Const(0.0)),
                ),
                FastScalarExpr::Select(
                    Box::new(guard),
                    Box::new(FastScalarExpr::Div(Box::new(z.clone()), Box::new(len))),
                    Box::new(FastScalarExpr::Const(0.0)),
                ),
            ]))
        },
        (
            "lerp",
            [
                FastVal::Vec2([ax, ay]),
                FastVal::Vec2([bx, by]),
                FastVal::Scalar(t),
            ],
        ) => Some(FastVal::Vec2([
            FastScalarExpr::Lerp(Box::new(ax.clone()), Box::new(bx.clone()), Box::new(t.clone())),
            FastScalarExpr::Lerp(Box::new(ay.clone()), Box::new(by.clone()), Box::new(t.clone())),
        ])),
        (
            "lerp",
            [
                FastVal::Vec3([ax, ay, az]),
                FastVal::Vec3([bx, by, bz]),
                FastVal::Scalar(t),
            ],
        ) => Some(FastVal::Vec3([
            FastScalarExpr::Lerp(Box::new(ax.clone()), Box::new(bx.clone()), Box::new(t.clone())),
            FastScalarExpr::Lerp(Box::new(ay.clone()), Box::new(by.clone()), Box::new(t.clone())),
            FastScalarExpr::Lerp(Box::new(az.clone()), Box::new(bz.clone()), Box::new(t.clone())),
        ])),
        _ => None,
    }
}

fn vec3_length_expr(x: &FastScalarExpr, y: &FastScalarExpr, z: &FastScalarExpr) -> FastScalarExpr {
    let x2 = FastScalarExpr::Mul(Box::new(x.clone()), Box::new(x.clone()));
    let y2 = FastScalarExpr::Mul(Box::new(y.clone()), Box::new(y.clone()));
    let z2 = FastScalarExpr::Mul(Box::new(z.clone()), Box::new(z.clone()));
    let sum = FastScalarExpr::Add(
        Box::new(FastScalarExpr::Add(Box::new(x2), Box::new(y2))),
        Box::new(z2),
    );
    FastScalarExpr::Sqrt(Box::new(sum))
}

fn lower_scalar_builtin(name: &str, args: &[FastVal], env: &Environment) -> Option<FastVal> {
    let canonical = match name {
        "log" => "ln",
        "sign" => "signum",
        "deg_to_rad" => "deg",
        "rad_to_deg" => "rad",
        other => other,
    };
    if !crate::timeline::builtins::is_standard_callable(canonical, env) {
        return None;
    }
    let expr = match (canonical, args) {
        ("sin", [FastVal::Scalar(a)]) => FastScalarExpr::Sin(Box::new(a.clone())),
        ("cos", [FastVal::Scalar(a)]) => FastScalarExpr::Cos(Box::new(a.clone())),
        ("tan", [FastVal::Scalar(a)]) => FastScalarExpr::Tan(Box::new(a.clone())),
        ("sqrt", [FastVal::Scalar(a)]) => FastScalarExpr::Sqrt(Box::new(a.clone())),
        ("exp", [FastVal::Scalar(a)]) => FastScalarExpr::Exp(Box::new(a.clone())),
        ("ln", [FastVal::Scalar(a)]) => FastScalarExpr::Log(Box::new(a.clone())),
        ("abs", [FastVal::Scalar(a)]) => FastScalarExpr::Abs(Box::new(a.clone())),
        ("floor", [FastVal::Scalar(a)]) => FastScalarExpr::Floor(Box::new(a.clone())),
        ("ceil", [FastVal::Scalar(a)]) => FastScalarExpr::Ceil(Box::new(a.clone())),
        ("round", [FastVal::Scalar(a)]) => FastScalarExpr::Round(Box::new(a.clone())),
        ("signum", [FastVal::Scalar(a)]) => FastScalarExpr::Signum(Box::new(a.clone())),
        ("fract", [FastVal::Scalar(a)]) => FastScalarExpr::Fract(Box::new(a.clone())),
        ("deg", [FastVal::Scalar(a)]) => FastScalarExpr::Deg(Box::new(a.clone())),
        ("rad", [FastVal::Scalar(a)]) => FastScalarExpr::Rad(Box::new(a.clone())),
        ("atan", [FastVal::Scalar(a)]) => FastScalarExpr::Atan(Box::new(a.clone())),
        ("seeded_rand", [FastVal::Scalar(a)]) => FastScalarExpr::SeededRand(Box::new(a.clone())),
        ("min", [FastVal::Scalar(a), FastVal::Scalar(b)]) => {
            FastScalarExpr::Min(Box::new(a.clone()), Box::new(b.clone()))
        },
        ("max", [FastVal::Scalar(a), FastVal::Scalar(b)]) => {
            FastScalarExpr::Max(Box::new(a.clone()), Box::new(b.clone()))
        },
        ("hypot", [FastVal::Scalar(a), FastVal::Scalar(b)]) => {
            FastScalarExpr::Hypot(Box::new(a.clone()), Box::new(b.clone()))
        },
        ("pow", [FastVal::Scalar(a), FastVal::Scalar(b)]) => {
            FastScalarExpr::Pow(Box::new(a.clone()), Box::new(b.clone()))
        },
        ("rem", [FastVal::Scalar(a), FastVal::Scalar(b)]) => {
            FastScalarExpr::Mod(Box::new(a.clone()), Box::new(b.clone()))
        },
        ("step", [FastVal::Scalar(a), FastVal::Scalar(b)]) => {
            FastScalarExpr::Step(Box::new(a.clone()), Box::new(b.clone()))
        },
        ("atan2", [FastVal::Scalar(a), FastVal::Scalar(b)]) => {
            FastScalarExpr::Atan2(Box::new(a.clone()), Box::new(b.clone()))
        },
        ("seeded_noise", [FastVal::Scalar(a), FastVal::Scalar(b)]) => {
            FastScalarExpr::SeededNoise(Box::new(a.clone()), Box::new(b.clone()))
        },
        ("clamp", [FastVal::Scalar(v), FastVal::Scalar(lo), FastVal::Scalar(hi)]) => {
            FastScalarExpr::Clamp(Box::new(v.clone()), Box::new(lo.clone()), Box::new(hi.clone()))
        },
        ("lerp", [FastVal::Scalar(s), FastVal::Scalar(e), FastVal::Scalar(t)]) => {
            FastScalarExpr::Lerp(Box::new(s.clone()), Box::new(e.clone()), Box::new(t.clone()))
        },
        _ => return None,
    };
    Some(FastVal::Scalar(expr))
}

fn try_inline_user_callable(
    ctx: &mut LowerCtx<'_>,
    name: &str,
    args: &[FastVal],
    depth: usize,
) -> Option<FastVal> {
    let val = ctx.initial_env.get_path(name)?;
    match val {
        Value::UserFn { params, body, .. } => {
            if params.len() != args.len() {
                return None;
            }
            let mut bound: Vec<(String, FastVal)> = params
                .iter()
                .zip(args.iter())
                .map(|(p, a)| (p.name.clone(), a.clone()))
                .collect();
            inline_user_fn_body(ctx, &body, &mut bound, depth + 1)
        },
        Value::Closure(c_params, c_body, c_captures) => {
            if c_params.len() != args.len() {
                return None;
            }
            let bound: Vec<(String, FastVal)> =
                c_params.into_iter().zip(args.iter().cloned()).collect();
            lower_compiled_expr(ctx, &c_body, &bound, &c_captures, depth + 1)
        },
        _ => None,
    }
}

fn inline_user_fn_body(
    ctx: &mut LowerCtx<'_>,
    body: &[Stmt],
    bound: &mut Vec<(String, FastVal)>,
    depth: usize,
) -> Option<FastVal> {
    let mut last_val: Option<FastVal> = None;
    for stmt in body {
        match stmt {
            Stmt::Comment(..) => {},
            Stmt::LetDecl { name, value, .. } => {
                let lowered = lower_expr(ctx, value, bound, depth)?;
                bound.push((name.clone(), lowered));
            },
            Stmt::Return {
                value: Some(expr), ..
            } => {
                return lower_expr(ctx, expr, bound, depth);
            },
            Stmt::Expr { expr, .. } => {
                last_val = Some(lower_expr(ctx, expr, bound, depth)?);
            },
            _ => return None,
        }
    }
    last_val
}

fn lower_compiled_expr(
    ctx: &mut LowerCtx<'_>,
    expr: &CompiledExpr,
    params: &[(String, FastVal)],
    captures: &CapturedEnv,
    depth: usize,
) -> Option<FastVal> {
    match expr {
        CompiledExpr::Const(v) => FastVal::from_const_value(v),
        CompiledExpr::LoadEnv(name) => {
            for (p_name, p_val) in params.iter().rev() {
                if p_name == name {
                    return Some(p_val.clone());
                }
            }
            if let Some(v) = captures.0.get(name) {
                return FastVal::from_const_value(v);
            }
            lower_ident(ctx, name, params)
        },
        CompiledExpr::Field(recv, field) => {
            let base = lower_compiled_expr(ctx, recv, params, captures, depth)?;
            extract_field(base, field)
        },
        CompiledExpr::MakeVec(items) => match items.as_slice() {
            [a, b] => Some(FastVal::Vec2([
                lower_compiled_expr(ctx, a, params, captures, depth)?.into_scalar()?,
                lower_compiled_expr(ctx, b, params, captures, depth)?.into_scalar()?,
            ])),
            [a, b, c] => Some(FastVal::Vec3([
                lower_compiled_expr(ctx, a, params, captures, depth)?.into_scalar()?,
                lower_compiled_expr(ctx, b, params, captures, depth)?.into_scalar()?,
                lower_compiled_expr(ctx, c, params, captures, depth)?.into_scalar()?,
            ])),
            _ => None,
        },
        CompiledExpr::Unary(op, inner) => {
            let v = lower_compiled_expr(ctx, inner, params, captures, depth)?;
            lower_unary(op, v)
        },
        CompiledExpr::Binary(l, op, r) => {
            let lv = lower_compiled_expr(ctx, l, params, captures, depth)?;
            let rv = lower_compiled_expr(ctx, r, params, captures, depth)?;
            lower_binary(op, lv, rv)
        },
        CompiledExpr::Select(c, t, e) => {
            let cv = lower_compiled_expr(ctx, c, params, captures, depth)?.into_condition()?;
            let tv = lower_compiled_expr(ctx, t, params, captures, depth)?;
            let ev = lower_compiled_expr(ctx, e, params, captures, depth)?;
            lower_select(cv, tv, ev)
        },
        CompiledExpr::CallBuiltin(builtin, args) => {
            let mut lowered = Vec::with_capacity(args.len());
            for arg in args {
                lowered.push(lower_compiled_expr(ctx, arg, params, captures, depth)?);
            }
            let name = builtin_fn_name(builtin)?;
            lower_vector_builtin(name, &lowered)
                .or_else(|| lower_scalar_builtin(name, &lowered, ctx.initial_env))
        },
        _ => None,
    }
}

fn builtin_fn_name(b: &BuiltinFn) -> Option<&'static str> {
    Some(match b {
        BuiltinFn::Sin => "sin",
        BuiltinFn::Cos => "cos",
        BuiltinFn::Tan => "tan",
        BuiltinFn::Sqrt => "sqrt",
        BuiltinFn::Exp => "exp",
        BuiltinFn::Log => "ln",
        BuiltinFn::Abs => "abs",
        BuiltinFn::Floor => "floor",
        BuiltinFn::Ceil => "ceil",
        BuiltinFn::Round => "round",
        BuiltinFn::Signum => "signum",
        BuiltinFn::Fract => "fract",
        BuiltinFn::Deg => "deg",
        BuiltinFn::Rad => "rad",
        BuiltinFn::Min => "min",
        BuiltinFn::Max => "max",
        BuiltinFn::Clamp => "clamp",
        BuiltinFn::Lerp => "lerp",
        BuiltinFn::Hypot => "hypot",
        BuiltinFn::Pow => "pow",
        BuiltinFn::Rem => "rem",
        BuiltinFn::Step => "step",
        BuiltinFn::Atan => "atan",
        BuiltinFn::Atan2 => "atan2",
        BuiltinFn::SeededRand => "seeded_rand",
        BuiltinFn::SeededNoise => "seeded_noise",
        _ => return None,
    })
}
