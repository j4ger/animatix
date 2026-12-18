//! Pass 2: Bounded static `for` loop unrolling (`<= 64` iterations for `range`,
//! `linspace`, and constant `TypedList`), shared across `plot`, `evolve`, and `always`.

use std::collections::HashMap;

use super::super::hir::{
    ExprId, HirConst, HirExpr, HirModule, HirStmt, HirTy, RangeKind, SlotId, StmtId, TypedList,
};
use super::clone_stmts_with_subst;

pub(crate) const MAX_UNROLL_ITERS: usize = 64;

pub(super) fn unroll_static_loops(module: &mut HirModule) {
    let body = std::mem::take(&mut module.body);
    module.body = unroll_stmt_list(module, &body);
}

fn unroll_stmt_list(module: &mut HirModule, stmts: &[StmtId]) -> Vec<StmtId> {
    let mut out = Vec::with_capacity(stmts.len());
    for &sid in stmts {
        let stmt = module.stmt(sid).clone();
        match stmt {
            HirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let new_then = unroll_stmt_list(module, &then_body);
                let new_else = unroll_stmt_list(module, &else_body);
                out.push(module.push_stmt(HirStmt::If {
                    cond,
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
                let inner_body = unroll_stmt_list(module, &body);
                if let Some(vals) = eval_static_range(module, &kind) {
                    let empty_remap = HashMap::new();
                    for (idx, val) in vals.into_iter().enumerate() {
                        let mut subst = HashMap::new();
                        let v_expr =
                            module.push_expr(HirExpr::Const(HirConst::Scalar(val)), HirTy::Scalar);
                        subst.insert(var_slot, v_expr);
                        if let Some(i_slot) = index_slot {
                            let i_expr = module.push_expr(
                                HirExpr::Const(HirConst::Scalar(idx as f64)),
                                HirTy::Scalar,
                            );
                            subst.insert(i_slot, i_expr);
                        }
                        let iter_stmts =
                            clone_stmts_with_subst(module, &inner_body, &subst, &empty_remap, None);
                        out.extend(iter_stmts);
                    }
                } else {
                    out.push(module.push_stmt(HirStmt::ForRange {
                        var_slot,
                        index_slot,
                        kind,
                        body: inner_body,
                    }));
                }
            },
            HirStmt::ForList {
                var_slot,
                index_slot,
                list,
                body,
            } => {
                let inner_body = unroll_stmt_list(module, &body);
                if let Some(elem_exprs) = extract_static_list_items(module, list) {
                    let empty_remap = HashMap::new();
                    for (idx, elem_expr) in elem_exprs.into_iter().enumerate() {
                        let mut subst: HashMap<SlotId, ExprId> = HashMap::new();
                        subst.insert(var_slot, elem_expr);
                        if let Some(i_slot) = index_slot {
                            let i_expr = module.push_expr(
                                HirExpr::Const(HirConst::Scalar(idx as f64)),
                                HirTy::Scalar,
                            );
                            subst.insert(i_slot, i_expr);
                        }
                        let iter_stmts =
                            clone_stmts_with_subst(module, &inner_body, &subst, &empty_remap, None);
                        out.extend(iter_stmts);
                    }
                } else {
                    out.push(module.push_stmt(HirStmt::ForList {
                        var_slot,
                        index_slot,
                        list,
                        body: inner_body,
                    }));
                }
            },
            _ => out.push(sid),
        }
    }
    out
}

fn const_scalar(module: &HirModule, id: ExprId) -> Option<f64> {
    match module.expr(id).expr {
        HirExpr::Const(HirConst::Scalar(v)) if v.is_finite() => Some(v),
        _ => None,
    }
}

fn eval_static_range(module: &HirModule, kind: &RangeKind) -> Option<Vec<f64>> {
    match kind {
        RangeKind::Step { start, end, step } => {
            let s = const_scalar(module, *start)?;
            let e = const_scalar(module, *end)?;
            let st = const_scalar(module, *step)?;
            if st == 0.0 {
                return None;
            }
            let mut vals = Vec::new();
            let mut cur = s;
            while (st > 0.0 && cur < e) || (st < 0.0 && cur > e) {
                if vals.len() >= MAX_UNROLL_ITERS {
                    return None;
                }
                vals.push(cur);
                cur += st;
            }
            Some(vals)
        },
        RangeKind::Linspace { start, end, count } => {
            let s = const_scalar(module, *start)?;
            let e = const_scalar(module, *end)?;
            let c = const_scalar(module, *count)?;
            if c < 0.0 || c.fract() != 0.0 {
                return None;
            }
            let n = c as usize;
            if n > MAX_UNROLL_ITERS {
                return None;
            }
            if n == 0 {
                return Some(Vec::new());
            }
            if n == 1 {
                return Some(vec![s]);
            }
            let denom = (n - 1) as f64;
            let vals = (0..n).map(|i| s + (e - s) * (i as f64 / denom)).collect();
            Some(vals)
        },
    }
}

fn extract_static_list_items(module: &mut HirModule, list_id: ExprId) -> Option<Vec<ExprId>> {
    match module.expr(list_id).expr.clone() {
        HirExpr::MakeList { items, .. } if items.len() <= MAX_UNROLL_ITERS => Some(items),
        HirExpr::Const(HirConst::List(list)) if list.len() <= MAX_UNROLL_ITERS => {
            let items = match list {
                TypedList::Scalar(xs) => xs
                    .iter()
                    .map(|&v| module.push_expr(HirExpr::Const(HirConst::Scalar(v)), HirTy::Scalar))
                    .collect(),
                TypedList::Vec2(xs) => xs
                    .iter()
                    .map(|&v| module.push_expr(HirExpr::Const(HirConst::Vec2(v)), HirTy::Vec2))
                    .collect(),
                TypedList::Vec3(xs) => xs
                    .iter()
                    .map(|&v| module.push_expr(HirExpr::Const(HirConst::Vec3(v)), HirTy::Vec3))
                    .collect(),
                TypedList::Vec4(xs) => xs
                    .iter()
                    .map(|&v| module.push_expr(HirExpr::Const(HirConst::Vec4(v)), HirTy::Vec4))
                    .collect(),
                TypedList::Str(xs) => xs
                    .iter()
                    .map(|v| module.push_expr(HirExpr::Const(HirConst::Str(v.clone())), HirTy::Str))
                    .collect(),
                TypedList::Handle(xs) => xs
                    .iter()
                    .map(|&v| module.push_expr(HirExpr::Const(HirConst::Handle(v)), HirTy::Handle))
                    .collect(),
            };
            Some(items)
        },
        _ => None,
    }
}
