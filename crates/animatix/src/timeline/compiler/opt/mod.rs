//! HIR optimization pipeline:
//! 1. Topological function inlining (`inline`)
//! 2. Bounded static `for` loop unrolling (`unroll`)
//! 3. Constant folding, dead `If` pruning, and algebraic peepholes (`fold`)
//! 4. Straight-line CSE (value numbering) and invariant expression hoisting (`cse`)

use std::collections::HashMap;

use super::hir::{ExprId, HirExpr, HirModule, HirStmt, RangeKind, SlotId, StmtId};

mod cse;
mod fold;
mod inline;
mod unroll;

/// Run all optimization passes on an [`HirModule`] in place.
pub fn optimize_module(module: &mut HirModule) {
    inline::inline_functions(module);
    fold::fold_and_simplify(module);
    unroll::unroll_static_loops(module);
    fold::fold_and_simplify(module);
    cse::cse_and_hoist(module);
}

/// Clone an expression subtree while substituting any `LoadSlot(s)` present in
/// `slot_expr_map` (to an `ExprId`) or `slot_remap` (to a new `SlotId`).
pub(super) fn clone_expr_with_subst(
    module: &mut HirModule,
    expr_id: ExprId,
    slot_expr_map: &HashMap<SlotId, ExprId>,
    slot_remap: &HashMap<SlotId, SlotId>,
) -> ExprId {
    let node = module.expr(expr_id).clone();
    let ty = node.ty;
    let new_expr = match node.expr {
        HirExpr::Const(c) => HirExpr::Const(c),
        HirExpr::LoadSlot(s) => {
            if let Some(&replacement) = slot_expr_map.get(&s) {
                return replacement;
            }
            let mapped = slot_remap.get(&s).copied().unwrap_or(s);
            HirExpr::LoadSlot(mapped)
        },
        HirExpr::HostRead(h) => HirExpr::HostRead(h),
        HirExpr::Unary { op, arg } => HirExpr::Unary {
            op,
            arg: clone_expr_with_subst(module, arg, slot_expr_map, slot_remap),
        },
        HirExpr::Binary { op, lhs, rhs } => HirExpr::Binary {
            op,
            lhs: clone_expr_with_subst(module, lhs, slot_expr_map, slot_remap),
            rhs: clone_expr_with_subst(module, rhs, slot_expr_map, slot_remap),
        },
        HirExpr::Ternary { op, a, b, c } => HirExpr::Ternary {
            op,
            a: clone_expr_with_subst(module, a, slot_expr_map, slot_remap),
            b: clone_expr_with_subst(module, b, slot_expr_map, slot_remap),
            c: clone_expr_with_subst(module, c, slot_expr_map, slot_remap),
        },
        HirExpr::MakeVec(items) => HirExpr::MakeVec(
            items
                .into_iter()
                .map(|e| clone_expr_with_subst(module, e, slot_expr_map, slot_remap))
                .collect(),
        ),
        HirExpr::Extract { vec, lane } => HirExpr::Extract {
            vec: clone_expr_with_subst(module, vec, slot_expr_map, slot_remap),
            lane,
        },
        HirExpr::MakeList { elem_ty, items } => HirExpr::MakeList {
            elem_ty,
            items: items
                .into_iter()
                .map(|e| clone_expr_with_subst(module, e, slot_expr_map, slot_remap))
                .collect(),
        },
        HirExpr::IndexList { list, index } => HirExpr::IndexList {
            list: clone_expr_with_subst(module, list, slot_expr_map, slot_remap),
            index: clone_expr_with_subst(module, index, slot_expr_map, slot_remap),
        },
        HirExpr::ListLen(l) => {
            HirExpr::ListLen(clone_expr_with_subst(module, l, slot_expr_map, slot_remap))
        },
        HirExpr::SumList(l) => {
            HirExpr::SumList(clone_expr_with_subst(module, l, slot_expr_map, slot_remap))
        },
        HirExpr::ListMin(l) => {
            HirExpr::ListMin(clone_expr_with_subst(module, l, slot_expr_map, slot_remap))
        },
        HirExpr::ListMax(l) => {
            HirExpr::ListMax(clone_expr_with_subst(module, l, slot_expr_map, slot_remap))
        },
        HirExpr::SampleSeries {
            series,
            time,
            component,
        } => HirExpr::SampleSeries {
            series,
            time: clone_expr_with_subst(module, time, slot_expr_map, slot_remap),
            component,
        },
        HirExpr::CurveAt { curve, t } => HirExpr::CurveAt {
            curve: clone_expr_with_subst(module, curve, slot_expr_map, slot_remap),
            t: clone_expr_with_subst(module, t, slot_expr_map, slot_remap),
        },
        HirExpr::CurveSmooth { curve, t, tau } => HirExpr::CurveSmooth {
            curve: clone_expr_with_subst(module, curve, slot_expr_map, slot_remap),
            t: clone_expr_with_subst(module, t, slot_expr_map, slot_remap),
            tau: clone_expr_with_subst(module, tau, slot_expr_map, slot_remap),
        },
        HirExpr::Format { spec, args } => HirExpr::Format {
            spec,
            args: args
                .into_iter()
                .map(|e| clone_expr_with_subst(module, e, slot_expr_map, slot_remap))
                .collect(),
        },
        HirExpr::CallFn { func, args } => HirExpr::CallFn {
            func,
            args: args
                .into_iter()
                .map(|e| clone_expr_with_subst(module, e, slot_expr_map, slot_remap))
                .collect(),
        },
        HirExpr::HostCall { name, args } => HirExpr::HostCall {
            name,
            args: args
                .into_iter()
                .map(|e| clone_expr_with_subst(module, e, slot_expr_map, slot_remap))
                .collect(),
        },
    };
    module.push_expr(new_expr, ty)
}

/// Clone a statement list with slot substitution/remapping and optional `Return` rewrite.
pub(super) fn clone_stmts_with_subst(
    module: &mut HirModule,
    stmts: &[StmtId],
    slot_expr_map: &HashMap<SlotId, ExprId>,
    slot_remap: &HashMap<SlotId, SlotId>,
    return_slot: Option<SlotId>,
) -> Vec<StmtId> {
    let mut out = Vec::with_capacity(stmts.len());
    for &sid in stmts {
        let stmt = module.stmt(sid).clone();
        let new_stmt = match stmt {
            HirStmt::StoreSlot { slot, value } => {
                let mapped = slot_remap.get(&slot).copied().unwrap_or(slot);
                let val = clone_expr_with_subst(module, value, slot_expr_map, slot_remap);
                HirStmt::StoreSlot {
                    slot: mapped,
                    value: val,
                }
            },
            HirStmt::HostWrite { target, value } => HirStmt::HostWrite {
                target,
                value: clone_expr_with_subst(module, value, slot_expr_map, slot_remap),
            },
            HirStmt::If {
                cond,
                then_body,
                else_body,
            } => HirStmt::If {
                cond: clone_expr_with_subst(module, cond, slot_expr_map, slot_remap),
                then_body: clone_stmts_with_subst(
                    module,
                    &then_body,
                    slot_expr_map,
                    slot_remap,
                    return_slot,
                ),
                else_body: clone_stmts_with_subst(
                    module,
                    &else_body,
                    slot_expr_map,
                    slot_remap,
                    return_slot,
                ),
            },
            HirStmt::ForRange {
                var_slot,
                index_slot,
                kind,
                body,
            } => {
                let kind = match kind {
                    RangeKind::Step { start, end, step } => RangeKind::Step {
                        start: clone_expr_with_subst(module, start, slot_expr_map, slot_remap),
                        end: clone_expr_with_subst(module, end, slot_expr_map, slot_remap),
                        step: clone_expr_with_subst(module, step, slot_expr_map, slot_remap),
                    },
                    RangeKind::Linspace { start, end, count } => RangeKind::Linspace {
                        start: clone_expr_with_subst(module, start, slot_expr_map, slot_remap),
                        end: clone_expr_with_subst(module, end, slot_expr_map, slot_remap),
                        count: clone_expr_with_subst(module, count, slot_expr_map, slot_remap),
                    },
                };
                HirStmt::ForRange {
                    var_slot: slot_remap.get(&var_slot).copied().unwrap_or(var_slot),
                    index_slot: index_slot.map(|s| slot_remap.get(&s).copied().unwrap_or(s)),
                    kind,
                    body: clone_stmts_with_subst(
                        module,
                        &body,
                        slot_expr_map,
                        slot_remap,
                        return_slot,
                    ),
                }
            },
            HirStmt::ForList {
                var_slot,
                index_slot,
                list,
                body,
            } => HirStmt::ForList {
                var_slot: slot_remap.get(&var_slot).copied().unwrap_or(var_slot),
                index_slot: index_slot.map(|s| slot_remap.get(&s).copied().unwrap_or(s)),
                list: clone_expr_with_subst(module, list, slot_expr_map, slot_remap),
                body: clone_stmts_with_subst(module, &body, slot_expr_map, slot_remap, return_slot),
            },
            HirStmt::Return(opt) => {
                let mapped_val =
                    opt.map(|e| clone_expr_with_subst(module, e, slot_expr_map, slot_remap));
                if let (Some(ret_slot), Some(val)) = (return_slot, mapped_val) {
                    HirStmt::StoreSlot {
                        slot: ret_slot,
                        value: val,
                    }
                } else {
                    HirStmt::Return(mapped_val)
                }
            },
            HirStmt::Expr(e) => {
                HirStmt::Expr(clone_expr_with_subst(module, e, slot_expr_map, slot_remap))
            },
        };
        out.push(module.push_stmt(new_stmt));
    }
    out
}
