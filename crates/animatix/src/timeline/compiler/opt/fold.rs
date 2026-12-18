//! Pass 3: Constant folding, dead `If` pruning, and algebraic peepholes
//! (`a * b + c -> MulAdd`, `pow(x, 2) -> x * x`, `pow(x, 0.5) -> sqrt(x)`,
//! `MakeVec -> Extract` elimination, and identity simplifications).

use std::collections::HashMap;
use std::sync::Arc;

use crate::timeline::builtins::{seeded_noise, splitmix64};
use crate::timeline::utils::{safe_div, safe_rem};

use super::super::hir::{
    ExprId, HirBinaryOp, HirConst, HirExpr, HirModule, HirStmt, HirTernaryOp, HirTy, HirUnaryOp,
    RangeKind, SlotId, StmtId, TypedList,
};

pub(super) fn fold_and_simplify(module: &mut HirModule) {
    let mut env: HashMap<SlotId, HirConst> = HashMap::new();
    let body = std::mem::take(&mut module.body);
    module.body = fold_stmt_list(module, &body, &mut env);
    if let Some(out) = module.output {
        module.output = Some(fold_expr(module, out, &env));
    }
}

fn fold_stmt_list(
    module: &mut HirModule,
    stmts: &[StmtId],
    env: &mut HashMap<SlotId, HirConst>,
) -> Vec<StmtId> {
    let mut out = Vec::with_capacity(stmts.len());
    for &sid in stmts {
        let stmt = module.stmt(sid).clone();
        match stmt {
            HirStmt::StoreSlot { slot, value } => {
                let v = fold_expr(module, value, env);
                let is_state = module.slot(slot).is_state;
                if let HirExpr::Const(c) = &module.expr(v).expr {
                    if !is_state {
                        env.insert(slot, c.clone());
                    } else {
                        env.remove(&slot);
                    }
                } else {
                    env.remove(&slot);
                }
                out.push(module.push_stmt(HirStmt::StoreSlot { slot, value: v }));
            },
            HirStmt::HostWrite { target, value } => {
                let v = fold_expr(module, value, env);
                out.push(module.push_stmt(HirStmt::HostWrite { target, value: v }));
            },
            HirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let c = fold_expr(module, cond, env);
                if let HirExpr::Const(HirConst::Bool(b)) = module.expr(c).expr {
                    let chosen = if b { &then_body } else { &else_body };
                    let folded = fold_stmt_list(module, chosen, env);
                    out.extend(folded);
                    continue;
                }
                let mut then_env = env.clone();
                let mut else_env = env.clone();
                let new_then = fold_stmt_list(module, &then_body, &mut then_env);
                let new_else = fold_stmt_list(module, &else_body, &mut else_env);
                // Conservative merge: keep only bindings identical in both branches.
                env.retain(|k, v| then_env.get(k) == Some(v) && else_env.get(k) == Some(v));
                out.push(module.push_stmt(HirStmt::If {
                    cond: c,
                    then_body: new_then,
                    else_body: new_else,
                }));
            },
            HirStmt::ForRange {
                var_slot,
                index_slot,
                kind,
                body,
            } => {
                let new_kind = match kind {
                    RangeKind::Step { start, end, step } => RangeKind::Step {
                        start: fold_expr(module, start, env),
                        end: fold_expr(module, end, env),
                        step: fold_expr(module, step, env),
                    },
                    RangeKind::Linspace { start, end, count } => RangeKind::Linspace {
                        start: fold_expr(module, start, env),
                        end: fold_expr(module, end, env),
                        count: fold_expr(module, count, env),
                    },
                };
                env.clear();
                let new_body = fold_stmt_list(module, &body, env);
                env.clear();
                out.push(module.push_stmt(HirStmt::ForRange {
                    var_slot,
                    index_slot,
                    kind: new_kind,
                    body: new_body,
                }));
            },
            HirStmt::ForList {
                var_slot,
                index_slot,
                list,
                body,
            } => {
                let l = fold_expr(module, list, env);
                env.clear();
                let new_body = fold_stmt_list(module, &body, env);
                env.clear();
                out.push(module.push_stmt(HirStmt::ForList {
                    var_slot,
                    index_slot,
                    list: l,
                    body: new_body,
                }));
            },
            HirStmt::Return(opt) => {
                let v = opt.map(|e| fold_expr(module, e, env));
                out.push(module.push_stmt(HirStmt::Return(v)));
            },
            HirStmt::Expr(e) => {
                let fe = fold_expr(module, e, env);
                out.push(module.push_stmt(HirStmt::Expr(fe)));
            },
        }
    }
    out
}

fn fold_expr(module: &mut HirModule, expr_id: ExprId, env: &HashMap<SlotId, HirConst>) -> ExprId {
    let node = module.expr(expr_id).clone();
    let ty = node.ty;
    match node.expr {
        HirExpr::Const(_) | HirExpr::HostRead(_) => expr_id,
        HirExpr::LoadSlot(slot) => {
            if let Some(c) = env.get(&slot) {
                module.push_expr(HirExpr::Const(c.clone()), ty)
            } else {
                expr_id
            }
        },
        HirExpr::Unary { op, arg } => {
            let a = fold_expr(module, arg, env);
            fold_unary(module, op, a, ty)
        },
        HirExpr::Binary { op, lhs, rhs } => {
            let l = fold_expr(module, lhs, env);
            let r = fold_expr(module, rhs, env);
            fold_binary(module, op, l, r, ty)
        },
        HirExpr::Ternary { op, a, b, c } => {
            let fa = fold_expr(module, a, env);
            let fb = fold_expr(module, b, env);
            let fc = fold_expr(module, c, env);
            fold_ternary(module, op, fa, fb, fc, ty)
        },
        HirExpr::MakeVec(items) => {
            let folded: Vec<ExprId> =
                items.into_iter().map(|e| fold_expr(module, e, env)).collect();
            let scalars: Option<Vec<f64>> = folded
                .iter()
                .map(|&id| match module.expr(id).expr {
                    HirExpr::Const(HirConst::Scalar(v)) => Some(v),
                    _ => None,
                })
                .collect();
            if let Some(vals) = scalars {
                let c = match vals.as_slice() {
                    [x, y] => Some(HirConst::Vec2([*x, *y])),
                    [x, y, z] => Some(HirConst::Vec3([*x, *y, *z])),
                    [x, y, z, w] => Some(HirConst::Vec4([*x, *y, *z, *w])),
                    _ => None,
                };
                if let Some(vc) = c {
                    return module.push_expr(HirExpr::Const(vc), ty);
                }
            }
            module.push_expr(HirExpr::MakeVec(folded), ty)
        },
        HirExpr::Extract { vec, lane } => {
            let v = fold_expr(module, vec, env);
            match module.expr(v).expr.clone() {
                HirExpr::MakeVec(items) if (lane as usize) < items.len() => items[lane as usize],
                HirExpr::Const(HirConst::Vec2(a)) if lane < 2 => module
                    .push_expr(HirExpr::Const(HirConst::Scalar(a[lane as usize])), HirTy::Scalar),
                HirExpr::Const(HirConst::Vec3(a)) if lane < 3 => module
                    .push_expr(HirExpr::Const(HirConst::Scalar(a[lane as usize])), HirTy::Scalar),
                HirExpr::Const(HirConst::Vec4(a)) if lane < 4 => module
                    .push_expr(HirExpr::Const(HirConst::Scalar(a[lane as usize])), HirTy::Scalar),
                _ => module.push_expr(HirExpr::Extract { vec: v, lane }, ty),
            }
        },
        HirExpr::MakeList { elem_ty, items } => {
            let folded: Vec<ExprId> =
                items.into_iter().map(|e| fold_expr(module, e, env)).collect();
            if let Some(list) = try_fold_const_list(module, elem_ty, &folded) {
                return module.push_expr(HirExpr::Const(HirConst::List(list)), ty);
            }
            module.push_expr(
                HirExpr::MakeList {
                    elem_ty,
                    items: folded,
                },
                ty,
            )
        },
        HirExpr::IndexList { list, index } => {
            let l = fold_expr(module, list, env);
            let i = fold_expr(module, index, env);
            module.push_expr(HirExpr::IndexList { list: l, index: i }, ty)
        },
        HirExpr::ListLen(list) => {
            let l = fold_expr(module, list, env);
            match &module.expr(l).expr {
                HirExpr::Const(HirConst::List(tl)) => module
                    .push_expr(HirExpr::Const(HirConst::Scalar(tl.len() as f64)), HirTy::Scalar),
                HirExpr::MakeList { items, .. } => module
                    .push_expr(HirExpr::Const(HirConst::Scalar(items.len() as f64)), HirTy::Scalar),
                _ => module.push_expr(HirExpr::ListLen(l), ty),
            }
        },
        HirExpr::SumList(list) => {
            let l = fold_expr(module, list, env);
            if let HirExpr::Const(HirConst::List(tl)) = &module.expr(l).expr
                && let Some(sum) = tl.sum_scalar()
            {
                return module.push_expr(HirExpr::Const(HirConst::Scalar(sum)), HirTy::Scalar);
            }
            module.push_expr(HirExpr::SumList(l), ty)
        },
        HirExpr::SampleSeries {
            series,
            time,
            component,
        } => {
            let t = fold_expr(module, time, env);
            module.push_expr(
                HirExpr::SampleSeries {
                    series,
                    time: t,
                    component,
                },
                ty,
            )
        },
        HirExpr::CurveAt { curve, t } => {
            let c = fold_expr(module, curve, env);
            let ft = fold_expr(module, t, env);
            module.push_expr(HirExpr::CurveAt { curve: c, t: ft }, ty)
        },
        HirExpr::CurveSmooth { curve, t, tau } => {
            let c = fold_expr(module, curve, env);
            let ft = fold_expr(module, t, env);
            let ftau = fold_expr(module, tau, env);
            module.push_expr(
                HirExpr::CurveSmooth {
                    curve: c,
                    t: ft,
                    tau: ftau,
                },
                ty,
            )
        },
        HirExpr::Format { spec, args } => {
            let fa = args.into_iter().map(|e| fold_expr(module, e, env)).collect();
            module.push_expr(HirExpr::Format { spec, args: fa }, ty)
        },
        HirExpr::CallFn { func, args } => {
            let fa = args.into_iter().map(|e| fold_expr(module, e, env)).collect();
            module.push_expr(HirExpr::CallFn { func, args: fa }, ty)
        },
        HirExpr::HostCall { name, args } => {
            let fa = args.into_iter().map(|e| fold_expr(module, e, env)).collect();
            module.push_expr(HirExpr::HostCall { name, args: fa }, ty)
        },
    }
}

fn fold_unary(module: &mut HirModule, op: HirUnaryOp, arg: ExprId, ty: HirTy) -> ExprId {
    match (op, module.expr(arg).expr.clone()) {
        (
            HirUnaryOp::Neg,
            HirExpr::Unary {
                op: HirUnaryOp::Neg,
                arg: inner,
            },
        ) => return inner,
        (
            HirUnaryOp::Not,
            HirExpr::Unary {
                op: HirUnaryOp::Not,
                arg: inner,
            },
        ) => return inner,
        (HirUnaryOp::Not, HirExpr::Const(HirConst::Bool(b))) => {
            return module.push_expr(HirExpr::Const(HirConst::Bool(!b)), HirTy::Bool);
        },
        (_, HirExpr::Const(HirConst::Scalar(v))) => {
            if let Some(res) = eval_const_unary_scalar(op, v) {
                return module.push_expr(HirExpr::Const(HirConst::Scalar(res)), HirTy::Scalar);
            }
        },
        _ => {},
    }
    module.push_expr(HirExpr::Unary { op, arg }, ty)
}

fn fold_binary(
    module: &mut HirModule,
    op: HirBinaryOp,
    lhs: ExprId,
    rhs: ExprId,
    ty: HirTy,
) -> ExprId {
    let lexpr = module.expr(lhs).expr.clone();
    let rexpr = module.expr(rhs).expr.clone();

    if let (HirExpr::Const(HirConst::Scalar(a)), HirExpr::Const(HirConst::Scalar(b))) =
        (&lexpr, &rexpr)
        && let Some(c) = eval_const_binary_scalar(op, *a, *b)
    {
        return module.push_expr(HirExpr::Const(c), ty);
    }
    if let (HirExpr::Const(HirConst::Bool(a)), HirExpr::Const(HirConst::Bool(b))) = (&lexpr, &rexpr)
    {
        let res = match op {
            HirBinaryOp::And => Some(*a && *b),
            HirBinaryOp::Or => Some(*a || *b),
            HirBinaryOp::Eq => Some(*a == *b),
            HirBinaryOp::Neq => Some(*a != *b),
            _ => None,
        };
        if let Some(bval) = res {
            return module.push_expr(HirExpr::Const(HirConst::Bool(bval)), HirTy::Bool);
        }
    }

    // Algebraic peepholes on scalar ops.
    if ty == HirTy::Scalar {
        match op {
            HirBinaryOp::Add => {
                if matches!(rexpr, HirExpr::Const(HirConst::Scalar(0.0))) {
                    return lhs;
                }
                if matches!(lexpr, HirExpr::Const(HirConst::Scalar(0.0))) {
                    return rhs;
                }
                // FMA fusion: (a * b) + c -> MulAdd(a, b, c)
                if let HirExpr::Binary {
                    op: HirBinaryOp::Mul,
                    lhs: a,
                    rhs: b,
                } = lexpr
                {
                    return module.push_expr(
                        HirExpr::Ternary {
                            op: HirTernaryOp::MulAdd,
                            a,
                            b,
                            c: rhs,
                        },
                        HirTy::Scalar,
                    );
                }
                if let HirExpr::Binary {
                    op: HirBinaryOp::Mul,
                    lhs: a,
                    rhs: b,
                } = rexpr
                {
                    return module.push_expr(
                        HirExpr::Ternary {
                            op: HirTernaryOp::MulAdd,
                            a,
                            b,
                            c: lhs,
                        },
                        HirTy::Scalar,
                    );
                }
            },
            HirBinaryOp::Sub => {
                if matches!(rexpr, HirExpr::Const(HirConst::Scalar(0.0))) {
                    return lhs;
                }
            },
            HirBinaryOp::Mul => {
                if matches!(rexpr, HirExpr::Const(HirConst::Scalar(1.0))) {
                    return lhs;
                }
                if matches!(lexpr, HirExpr::Const(HirConst::Scalar(1.0))) {
                    return rhs;
                }
            },
            HirBinaryOp::Div => {
                if matches!(rexpr, HirExpr::Const(HirConst::Scalar(1.0))) {
                    return lhs;
                }
            },
            HirBinaryOp::Pow => {
                if let HirExpr::Const(HirConst::Scalar(exp)) = rexpr {
                    if exp == 2.0 {
                        return module.push_expr(
                            HirExpr::Binary {
                                op: HirBinaryOp::Mul,
                                lhs,
                                rhs: lhs,
                            },
                            HirTy::Scalar,
                        );
                    }
                    if exp == 0.5 {
                        return module.push_expr(
                            HirExpr::Unary {
                                op: HirUnaryOp::Sqrt,
                                arg: lhs,
                            },
                            HirTy::Scalar,
                        );
                    }
                    if exp == 1.0 {
                        return lhs;
                    }
                    if exp == 0.0 {
                        return module
                            .push_expr(HirExpr::Const(HirConst::Scalar(1.0)), HirTy::Scalar);
                    }
                }
            },
            _ => {},
        }
    }

    module.push_expr(HirExpr::Binary { op, lhs, rhs }, ty)
}

fn fold_ternary(
    module: &mut HirModule,
    op: HirTernaryOp,
    a: ExprId,
    b: ExprId,
    c: ExprId,
    ty: HirTy,
) -> ExprId {
    if op == HirTernaryOp::Select
        && let HirExpr::Const(HirConst::Bool(cond)) = module.expr(a).expr
    {
        return if cond { b } else { c };
    }
    if ty == HirTy::Scalar
        && let (
            HirExpr::Const(HirConst::Scalar(va)),
            HirExpr::Const(HirConst::Scalar(vb)),
            HirExpr::Const(HirConst::Scalar(vc)),
        ) = (&module.expr(a).expr, &module.expr(b).expr, &module.expr(c).expr)
    {
        let res = match op {
            HirTernaryOp::MulAdd => va * vb + vc,
            HirTernaryOp::Clamp => {
                if vb <= vc {
                    va.clamp(*vb, *vc)
                } else {
                    f64::NAN
                }
            },
            HirTernaryOp::Lerp => va + (vb - va) * vc,
            HirTernaryOp::Smoothstep => {
                let t = safe_div(vc - va, vb - va).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            },
            HirTernaryOp::Select => unreachable!(),
        };
        return module.push_expr(HirExpr::Const(HirConst::Scalar(res)), HirTy::Scalar);
    }
    module.push_expr(HirExpr::Ternary { op, a, b, c }, ty)
}

fn eval_const_unary_scalar(op: HirUnaryOp, v: f64) -> Option<f64> {
    Some(match op {
        HirUnaryOp::Neg => -v,
        HirUnaryOp::Sin => v.sin(),
        HirUnaryOp::Cos => v.cos(),
        HirUnaryOp::Tan => v.tan(),
        HirUnaryOp::Asin => v.asin(),
        HirUnaryOp::Acos => v.acos(),
        HirUnaryOp::Atan => v.atan(),
        HirUnaryOp::Sinh => v.sinh(),
        HirUnaryOp::Cosh => v.cosh(),
        HirUnaryOp::Tanh => v.tanh(),
        HirUnaryOp::Sqrt => v.sqrt(),
        HirUnaryOp::Cbrt => v.cbrt(),
        HirUnaryOp::Exp => v.exp(),
        HirUnaryOp::Ln => v.ln(),
        HirUnaryOp::Log2 => v.log2(),
        HirUnaryOp::Log10 => v.log10(),
        HirUnaryOp::Abs => v.abs(),
        HirUnaryOp::Floor => v.floor(),
        HirUnaryOp::Ceil => v.ceil(),
        HirUnaryOp::Round => v.round(),
        HirUnaryOp::Signum => v.signum(),
        HirUnaryOp::Fract => v.fract(),
        HirUnaryOp::Deg => v * std::f64::consts::PI / 180.0,
        HirUnaryOp::Rad => v * 180.0 / std::f64::consts::PI,
        HirUnaryOp::SeededRand => splitmix64(v.to_bits()) as f64 / u64::MAX as f64,
        HirUnaryOp::Factorial => {
            if v < 0.0 || v.fract() != 0.0 || v > 170.0 {
                f64::NAN
            } else {
                let mut acc = 1.0;
                for k in 2..=(v as u64) {
                    acc *= k as f64;
                }
                acc
            }
        },
        _ => return None,
    })
}

fn eval_const_binary_scalar(op: HirBinaryOp, a: f64, b: f64) -> Option<HirConst> {
    Some(match op {
        HirBinaryOp::Add => HirConst::Scalar(a + b),
        HirBinaryOp::Sub => HirConst::Scalar(a - b),
        HirBinaryOp::Mul => HirConst::Scalar(a * b),
        HirBinaryOp::Div => HirConst::Scalar(safe_div(a, b)),
        HirBinaryOp::Mod => HirConst::Scalar(safe_rem(a, b)),
        HirBinaryOp::Pow => HirConst::Scalar(a.powf(b)),
        HirBinaryOp::Min => HirConst::Scalar(a.min(b)),
        HirBinaryOp::Max => HirConst::Scalar(a.max(b)),
        HirBinaryOp::Hypot => HirConst::Scalar(a.hypot(b)),
        HirBinaryOp::Step => HirConst::Scalar(if b < a { 0.0 } else { 1.0 }),
        HirBinaryOp::Atan2 => HirConst::Scalar(a.atan2(b)),
        HirBinaryOp::SeededNoise => HirConst::Scalar(seeded_noise(a, b)),
        HirBinaryOp::Eq => HirConst::Bool(a == b),
        HirBinaryOp::Neq => HirConst::Bool(a != b),
        HirBinaryOp::Lt => HirConst::Bool(a < b),
        HirBinaryOp::Gt => HirConst::Bool(a > b),
        HirBinaryOp::Lte => HirConst::Bool(a <= b),
        HirBinaryOp::Gte => HirConst::Bool(a >= b),
        _ => return None,
    })
}

fn try_fold_const_list(module: &HirModule, elem_ty: HirTy, items: &[ExprId]) -> Option<TypedList> {
    match elem_ty {
        HirTy::Scalar => {
            let mut out = Vec::with_capacity(items.len());
            for &id in items {
                let HirExpr::Const(HirConst::Scalar(v)) = module.expr(id).expr else {
                    return None;
                };
                out.push(v);
            }
            Some(TypedList::Scalar(Arc::from(out)))
        },
        HirTy::Vec2 => {
            let mut out = Vec::with_capacity(items.len());
            for &id in items {
                let HirExpr::Const(HirConst::Vec2(v)) = module.expr(id).expr else {
                    return None;
                };
                out.push(v);
            }
            Some(TypedList::Vec2(Arc::from(out)))
        },
        HirTy::Vec3 => {
            let mut out = Vec::with_capacity(items.len());
            for &id in items {
                let HirExpr::Const(HirConst::Vec3(v)) = module.expr(id).expr else {
                    return None;
                };
                out.push(v);
            }
            Some(TypedList::Vec3(Arc::from(out)))
        },
        HirTy::Vec4 => {
            let mut out = Vec::with_capacity(items.len());
            for &id in items {
                let HirExpr::Const(HirConst::Vec4(v)) = module.expr(id).expr else {
                    return None;
                };
                out.push(v);
            }
            Some(TypedList::Vec4(Arc::from(out)))
        },
        HirTy::Str => {
            let mut out = Vec::with_capacity(items.len());
            for &id in items {
                let HirExpr::Const(HirConst::Str(ref v)) = module.expr(id).expr else {
                    return None;
                };
                out.push(Arc::clone(v));
            }
            Some(TypedList::Str(Arc::from(out)))
        },
        HirTy::Handle => {
            let mut out = Vec::with_capacity(items.len());
            for &id in items {
                let HirExpr::Const(HirConst::Handle(v)) = module.expr(id).expr else {
                    return None;
                };
                out.push(v);
            }
            Some(TypedList::Handle(Arc::from(out)))
        },
        _ => None,
    }
}
