//! Pass 1: Topological function inlining (`CallFn` -> inlined HIR with size/depth budget).

use std::collections::{HashMap, HashSet};

use super::super::hir::{
    ExprId, FnId, HirBinaryOp, HirConst, HirExpr, HirModule, HirStmt, HirTernaryOp, HirTy,
    RangeKind, SlotId, StmtId,
};
use super::{clone_expr_with_subst, clone_stmts_with_subst};

const MAX_INLINE_DEPTH: usize = 8;
const MAX_INLINE_STMTS: usize = 128;

pub(super) fn inline_functions(module: &mut HirModule) {
    if module.functions.is_empty() {
        return;
    }

    // Inline callees inside user functions first (bottom-up up to budget).
    for _ in 0..MAX_INLINE_DEPTH {
        let mut changed = false;
        let fn_count = module.functions.len();
        for idx in 0..fn_count {
            let body = module.functions[idx].body.clone();
            let tail = module.functions[idx].tail;
            let mut new_body = Vec::new();
            let body_changed = inline_stmt_list(module, &body, &mut new_body, 0);
            let mut tail_stmts = Vec::new();
            let (new_tail, tail_changed) = if let Some(t) = tail {
                let (nt, c) = inline_expr(module, t, &mut tail_stmts, 0);
                (Some(nt), c)
            } else {
                (None, false)
            };
            if body_changed || tail_changed {
                new_body.extend(tail_stmts);
                module.functions[idx].body = new_body;
                module.functions[idx].tail = new_tail;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // Inline calls in the module root body and output expression.
    let root_body = std::mem::take(&mut module.body);
    let mut new_root_body = Vec::new();
    inline_stmt_list(module, &root_body, &mut new_root_body, 0);
    if let Some(out) = module.output {
        let mut extra = Vec::new();
        let (new_out, _) = inline_expr(module, out, &mut extra, 0);
        new_root_body.extend(extra);
        module.output = Some(new_out);
    }
    module.body = new_root_body;
}

fn inline_stmt_list(
    module: &mut HirModule,
    stmts: &[StmtId],
    out: &mut Vec<StmtId>,
    depth: usize,
) -> bool {
    let mut changed = false;
    for &sid in stmts {
        let stmt = module.stmt(sid).clone();
        match stmt {
            HirStmt::StoreSlot { slot, value } => {
                let (v, c) = inline_expr(module, value, out, depth);
                changed |= c;
                out.push(module.push_stmt(HirStmt::StoreSlot { slot, value: v }));
            },
            HirStmt::HostWrite { target, value } => {
                let (v, c) = inline_expr(module, value, out, depth);
                changed |= c;
                out.push(module.push_stmt(HirStmt::HostWrite { target, value: v }));
            },
            HirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let (cond_id, c0) = inline_expr(module, cond, out, depth);
                let mut new_then = Vec::new();
                let mut new_else = Vec::new();
                let c1 = inline_stmt_list(module, &then_body, &mut new_then, depth);
                let c2 = inline_stmt_list(module, &else_body, &mut new_else, depth);
                changed |= c0 || c1 || c2;
                out.push(module.push_stmt(HirStmt::If {
                    cond: cond_id,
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
                let (new_kind, c0) = match kind {
                    RangeKind::Step { start, end, step } => {
                        let (s, cs) = inline_expr(module, start, out, depth);
                        let (e, ce) = inline_expr(module, end, out, depth);
                        let (st, cst) = inline_expr(module, step, out, depth);
                        (
                            RangeKind::Step {
                                start: s,
                                end: e,
                                step: st,
                            },
                            cs || ce || cst,
                        )
                    },
                    RangeKind::Linspace { start, end, count } => {
                        let (s, cs) = inline_expr(module, start, out, depth);
                        let (e, ce) = inline_expr(module, end, out, depth);
                        let (cn, ccn) = inline_expr(module, count, out, depth);
                        (
                            RangeKind::Linspace {
                                start: s,
                                end: e,
                                count: cn,
                            },
                            cs || ce || ccn,
                        )
                    },
                };
                let mut new_body = Vec::new();
                let c1 = inline_stmt_list(module, &body, &mut new_body, depth);
                changed |= c0 || c1;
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
                let (list_id, c0) = inline_expr(module, list, out, depth);
                let mut new_body = Vec::new();
                let c1 = inline_stmt_list(module, &body, &mut new_body, depth);
                changed |= c0 || c1;
                out.push(module.push_stmt(HirStmt::ForList {
                    var_slot,
                    index_slot,
                    list: list_id,
                    body: new_body,
                }));
            },
            HirStmt::Return(opt) => {
                let new_opt = if let Some(e) = opt {
                    let (ne, c) = inline_expr(module, e, out, depth);
                    changed |= c;
                    Some(ne)
                } else {
                    None
                };
                out.push(module.push_stmt(HirStmt::Return(new_opt)));
            },
            HirStmt::Expr(e) => {
                let (ne, c) = inline_expr(module, e, out, depth);
                changed |= c;
                out.push(module.push_stmt(HirStmt::Expr(ne)));
            },
        }
    }
    changed
}

fn inline_expr(
    module: &mut HirModule,
    expr_id: ExprId,
    pre_stmts: &mut Vec<StmtId>,
    depth: usize,
) -> (ExprId, bool) {
    let node = module.expr(expr_id).clone();
    let ty = node.ty;
    match node.expr {
        HirExpr::CallFn { func, args } if depth < MAX_INLINE_DEPTH => {
            let mut inlined_args = Vec::with_capacity(args.len());
            for a in args {
                let (ia, _) = inline_expr(module, a, pre_stmts, depth);
                inlined_args.push(ia);
            }
            if let Some(res) = try_inline_call(module, func, &inlined_args, pre_stmts, depth) {
                return (res, true);
            }
            (
                module.push_expr(
                    HirExpr::CallFn {
                        func,
                        args: inlined_args,
                    },
                    ty,
                ),
                false,
            )
        },
        HirExpr::Unary { op, arg } => {
            let (a, c) = inline_expr(module, arg, pre_stmts, depth);
            if !c {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::Unary { op, arg: a }, ty), true)
        },
        HirExpr::Binary { op, lhs, rhs } => {
            let (l, c1) = inline_expr(module, lhs, pre_stmts, depth);
            if matches!(op, HirBinaryOp::And | HirBinaryOp::Or) {
                let mut rhs_stmts = Vec::new();
                let (r, c2) = inline_expr(module, rhs, &mut rhs_stmts, depth);
                if !rhs_stmts.is_empty() {
                    let tmp = module.push_slot("_sc_tmp", HirTy::Bool, false, false);
                    let store_r = module.push_stmt(HirStmt::StoreSlot {
                        slot: tmp,
                        value: r,
                    });
                    rhs_stmts.push(store_r);
                    let short_val = module.push_expr(
                        HirExpr::Const(HirConst::Bool(op == HirBinaryOp::Or)),
                        HirTy::Bool,
                    );
                    let store_short = module.push_stmt(HirStmt::StoreSlot {
                        slot: tmp,
                        value: short_val,
                    });
                    let (then_body, else_body) = if op == HirBinaryOp::And {
                        (rhs_stmts, vec![store_short])
                    } else {
                        (vec![store_short], rhs_stmts)
                    };
                    let if_stmt = module.push_stmt(HirStmt::If {
                        cond: l,
                        then_body,
                        else_body,
                    });
                    pre_stmts.push(if_stmt);
                    return (module.push_expr(HirExpr::LoadSlot(tmp), HirTy::Bool), true);
                }
                if !(c1 || c2) {
                    return (expr_id, false);
                }
                return (module.push_expr(HirExpr::Binary { op, lhs: l, rhs: r }, ty), true);
            }
            let (r, c2) = inline_expr(module, rhs, pre_stmts, depth);
            if !(c1 || c2) {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::Binary { op, lhs: l, rhs: r }, ty), true)
        },
        HirExpr::Ternary { op, a, b, c } => {
            let (na, c1) = inline_expr(module, a, pre_stmts, depth);
            if op == HirTernaryOp::Select {
                let mut then_stmts = Vec::new();
                let mut else_stmts = Vec::new();
                let (nb, c2) = inline_expr(module, b, &mut then_stmts, depth);
                let (nc, c3) = inline_expr(module, c, &mut else_stmts, depth);
                if !then_stmts.is_empty() || !else_stmts.is_empty() {
                    let tmp = module.push_slot("_sel_tmp", ty, false, false);
                    let store_b = module.push_stmt(HirStmt::StoreSlot {
                        slot: tmp,
                        value: nb,
                    });
                    let store_c = module.push_stmt(HirStmt::StoreSlot {
                        slot: tmp,
                        value: nc,
                    });
                    then_stmts.push(store_b);
                    else_stmts.push(store_c);
                    let if_stmt = module.push_stmt(HirStmt::If {
                        cond: na,
                        then_body: then_stmts,
                        else_body: else_stmts,
                    });
                    pre_stmts.push(if_stmt);
                    return (module.push_expr(HirExpr::LoadSlot(tmp), ty), true);
                }
                if !(c1 || c2 || c3) {
                    return (expr_id, false);
                }
                return (
                    module.push_expr(
                        HirExpr::Ternary {
                            op,
                            a: na,
                            b: nb,
                            c: nc,
                        },
                        ty,
                    ),
                    true,
                );
            }
            let (nb, c2) = inline_expr(module, b, pre_stmts, depth);
            let (nc, c3) = inline_expr(module, c, pre_stmts, depth);
            if !(c1 || c2 || c3) {
                return (expr_id, false);
            }
            (
                module.push_expr(
                    HirExpr::Ternary {
                        op,
                        a: na,
                        b: nb,
                        c: nc,
                    },
                    ty,
                ),
                true,
            )
        },
        HirExpr::MakeVec(items) => {
            let mut changed = false;
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                let (ni, c) = inline_expr(module, it, pre_stmts, depth);
                changed |= c;
                out.push(ni);
            }
            if !changed {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::MakeVec(out), ty), true)
        },
        HirExpr::Extract { vec, lane } => {
            let (nv, c) = inline_expr(module, vec, pre_stmts, depth);
            if !c {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::Extract { vec: nv, lane }, ty), true)
        },
        HirExpr::MakeList { elem_ty, items } => {
            let mut changed = false;
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                let (ni, c) = inline_expr(module, it, pre_stmts, depth);
                changed |= c;
                out.push(ni);
            }
            if !changed {
                return (expr_id, false);
            }
            (
                module.push_expr(
                    HirExpr::MakeList {
                        elem_ty,
                        items: out,
                    },
                    ty,
                ),
                true,
            )
        },
        HirExpr::IndexList { list, index } => {
            let (nl, c1) = inline_expr(module, list, pre_stmts, depth);
            let (ni, c2) = inline_expr(module, index, pre_stmts, depth);
            if !(c1 || c2) {
                return (expr_id, false);
            }
            (
                module.push_expr(
                    HirExpr::IndexList {
                        list: nl,
                        index: ni,
                    },
                    ty,
                ),
                true,
            )
        },
        HirExpr::Format { spec, args } => {
            let mut changed = false;
            let mut out = Vec::with_capacity(args.len());
            for it in args {
                let (ni, c) = inline_expr(module, it, pre_stmts, depth);
                changed |= c;
                out.push(ni);
            }
            if !changed {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::Format { spec, args: out }, ty), true)
        },
        HirExpr::ListLen(arg) => {
            let (na, c) = inline_expr(module, arg, pre_stmts, depth);
            if !c {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::ListLen(na), ty), true)
        },
        HirExpr::SumList(arg) => {
            let (na, c) = inline_expr(module, arg, pre_stmts, depth);
            if !c {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::SumList(na), ty), true)
        },
        HirExpr::ListMin(arg) => {
            let (na, c) = inline_expr(module, arg, pre_stmts, depth);
            if !c {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::ListMin(na), ty), true)
        },
        HirExpr::ListMax(arg) => {
            let (na, c) = inline_expr(module, arg, pre_stmts, depth);
            if !c {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::ListMax(na), ty), true)
        },
        HirExpr::SampleSeries {
            series,
            time,
            component,
        } => {
            let (nt, c) = inline_expr(module, time, pre_stmts, depth);
            if !c {
                return (expr_id, false);
            }
            (
                module.push_expr(
                    HirExpr::SampleSeries {
                        series,
                        time: nt,
                        component,
                    },
                    ty,
                ),
                true,
            )
        },
        HirExpr::CurveAt { curve, t } => {
            let (nc, c1) = inline_expr(module, curve, pre_stmts, depth);
            let (nt, c2) = inline_expr(module, t, pre_stmts, depth);
            if !(c1 || c2) {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::CurveAt { curve: nc, t: nt }, ty), true)
        },
        HirExpr::CurveSmooth { curve, t, tau } => {
            let (nc, c1) = inline_expr(module, curve, pre_stmts, depth);
            let (nt, c2) = inline_expr(module, t, pre_stmts, depth);
            let (ntau, c3) = inline_expr(module, tau, pre_stmts, depth);
            if !(c1 || c2 || c3) {
                return (expr_id, false);
            }
            (
                module.push_expr(
                    HirExpr::CurveSmooth {
                        curve: nc,
                        t: nt,
                        tau: ntau,
                    },
                    ty,
                ),
                true,
            )
        },
        HirExpr::HostCall { name, args } => {
            let mut changed = false;
            let mut out = Vec::with_capacity(args.len());
            for it in args {
                let (ni, c) = inline_expr(module, it, pre_stmts, depth);
                changed |= c;
                out.push(ni);
            }
            if !changed {
                return (expr_id, false);
            }
            (module.push_expr(HirExpr::HostCall { name, args: out }, ty), true)
        },
        HirExpr::Const(_)
        | HirExpr::LoadSlot(_)
        | HirExpr::HostRead(_)
        | HirExpr::CallFn { .. } => (expr_id, false),
    }
}

fn try_inline_call(
    module: &mut HirModule,
    func: FnId,
    args: &[ExprId],
    pre_stmts: &mut Vec<StmtId>,
    depth: usize,
) -> Option<ExprId> {
    let f = module.functions[func.0 as usize].clone();
    if f.body.len() > MAX_INLINE_STMTS || f.param_slots.len() != args.len() {
        return None;
    }

    // Bind each argument into a fresh local slot so arguments are evaluated once.
    let mut slot_remap: HashMap<SlotId, SlotId> = HashMap::new();
    for (&param_slot, &arg_expr) in f.param_slots.iter().zip(args.iter()) {
        let info = module.slot(param_slot).clone();
        let fresh = module.push_slot(format!("_inl_{}", info.name), info.ty, false, false);
        slot_remap.insert(param_slot, fresh);
        let store = module.push_stmt(HirStmt::StoreSlot {
            slot: fresh,
            value: arg_expr,
        });
        pre_stmts.push(store);
    }

    // Remap any local slots written inside the callee body so repeated calls don't collide.
    let mut written_locals = HashSet::new();
    collect_written_slots(module, &f.body, &mut written_locals);
    for local in written_locals {
        slot_remap.entry(local).or_insert_with(|| {
            let info = module.slot(local).clone();
            module.push_slot(format!("_inl_{}", info.name), info.ty, false, false)
        });
    }

    let empty_expr_map = HashMap::new();
    if f.body.is_empty()
        && let Some(tail) = f.tail
    {
        let cloned = clone_expr_with_subst(module, tail, &empty_expr_map, &slot_remap);
        let (inlined, _) = inline_expr(module, cloned, pre_stmts, depth + 1);
        return Some(inlined);
    }

    let ret_slot = module.push_slot(format!("_ret_{}", f.name), f.ret_ty, false, false);
    let cloned_body =
        clone_stmts_with_subst(module, &f.body, &empty_expr_map, &slot_remap, Some(ret_slot));
    inline_stmt_list(module, &cloned_body, pre_stmts, depth + 1);
    if let Some(tail) = f.tail {
        let cloned_tail = clone_expr_with_subst(module, tail, &empty_expr_map, &slot_remap);
        let (inlined_tail, _) = inline_expr(module, cloned_tail, pre_stmts, depth + 1);
        let store = module.push_stmt(HirStmt::StoreSlot {
            slot: ret_slot,
            value: inlined_tail,
        });
        pre_stmts.push(store);
    }
    Some(module.push_expr(HirExpr::LoadSlot(ret_slot), f.ret_ty))
}

fn collect_written_slots(module: &HirModule, stmts: &[StmtId], out: &mut HashSet<SlotId>) {
    for &sid in stmts {
        match module.stmt(sid) {
            HirStmt::StoreSlot { slot, .. } => {
                out.insert(*slot);
            },
            HirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_written_slots(module, then_body, out);
                collect_written_slots(module, else_body, out);
            },
            HirStmt::ForRange {
                var_slot,
                index_slot,
                body,
                ..
            }
            | HirStmt::ForList {
                var_slot,
                index_slot,
                body,
                ..
            } => {
                out.insert(*var_slot);
                if let Some(idx) = index_slot {
                    out.insert(*idx);
                }
                collect_written_slots(module, body, out);
            },
            _ => {},
        }
    }
}
