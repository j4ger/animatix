//! Pass 4: Straight-line CSE (value numbering) and loop-invariant expression hoisting.

use std::collections::{HashMap, HashSet};

use super::super::hir::{
    ExprId, HirBinaryOp, HirConst, HirExpr, HirModule, HirStmt, HirTernaryOp, HirTy, HirUnaryOp,
    RangeKind, SeriesId, SlotId, StmtId,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ValueKey {
    ConstScalar(u64),
    ConstBool(bool),
    LoadSlot(SlotId),
    Unary(HirUnaryOp, ExprId),
    Binary(HirBinaryOp, ExprId, ExprId),
    Ternary(HirTernaryOp, ExprId, ExprId, ExprId),
    MakeVec(Vec<ExprId>),
    Extract(ExprId, u8),
    SampleSeries(SeriesId, ExprId, Option<u8>),
    CurveAt(ExprId, ExprId),
    CurveSmooth(ExprId, ExprId, ExprId),
}

/// Value-numbering table paired with a reverse `SlotId -> [(ValueKey, ExprId)]`
/// dependency index so `StoreSlot` invalidation is O(affected entries) amortized
/// instead of walking the expression DAG across every live entry.
#[derive(Clone, Default)]
struct CseTable {
    map: HashMap<ValueKey, ExprId>,
    slot_keys: HashMap<SlotId, Vec<(ValueKey, ExprId)>>,
}

impl CseTable {
    fn get(&self, key: &ValueKey) -> Option<ExprId> {
        self.map.get(key).copied()
    }

    fn insert(
        &mut self,
        module: &HirModule,
        slot_memo: &mut Vec<Option<Vec<SlotId>>>,
        key: ValueKey,
        expr_id: ExprId,
    ) {
        let slots = slots_read_by_expr(module, expr_id, slot_memo);
        for &slot in slots {
            self.slot_keys.entry(slot).or_default().push((key.clone(), expr_id));
        }
        self.map.insert(key, expr_id);
    }

    fn invalidate_slot(&mut self, slot: SlotId) {
        if let Some(entries) = self.slot_keys.remove(&slot) {
            for (key, eid) in entries {
                if self.map.get(&key) == Some(&eid) {
                    self.map.remove(&key);
                }
            }
        }
    }

    fn clear(&mut self) {
        self.map.clear();
        self.slot_keys.clear();
    }
}

fn extend_unique_slots(dst: &mut Vec<SlotId>, src: &[SlotId]) {
    for &slot in src {
        if !dst.contains(&slot) {
            dst.push(slot);
        }
    }
}

fn slots_read_by_expr<'a>(
    module: &HirModule,
    expr_id: ExprId,
    memo: &'a mut Vec<Option<Vec<SlotId>>>,
) -> &'a [SlotId] {
    let idx = expr_id.0 as usize;
    if idx >= memo.len() {
        memo.resize(idx + 1, None);
    }
    if memo[idx].is_none() {
        let slots = match module.expr(expr_id).expr.clone() {
            HirExpr::LoadSlot(s) => vec![s],
            HirExpr::Unary { arg, .. } | HirExpr::Extract { vec: arg, .. } => {
                slots_read_by_expr(module, arg, memo).to_vec()
            },
            HirExpr::Binary { lhs, rhs, .. } | HirExpr::CurveAt { curve: lhs, t: rhs } => {
                let mut v = slots_read_by_expr(module, lhs, memo).to_vec();
                let right = slots_read_by_expr(module, rhs, memo).to_vec();
                extend_unique_slots(&mut v, &right);
                v
            },
            HirExpr::Ternary { a, b, c, .. }
            | HirExpr::CurveSmooth {
                curve: a,
                t: b,
                tau: c,
            } => {
                let mut v = slots_read_by_expr(module, a, memo).to_vec();
                let mid = slots_read_by_expr(module, b, memo).to_vec();
                let tail = slots_read_by_expr(module, c, memo).to_vec();
                extend_unique_slots(&mut v, &mid);
                extend_unique_slots(&mut v, &tail);
                v
            },
            HirExpr::MakeVec(items) => {
                let mut v = Vec::new();
                for item in items {
                    let child = slots_read_by_expr(module, item, memo).to_vec();
                    extend_unique_slots(&mut v, &child);
                }
                v
            },
            HirExpr::SampleSeries { time, .. } => slots_read_by_expr(module, time, memo).to_vec(),
            _ => Vec::new(),
        };
        memo[idx] = Some(slots);
    }
    memo[idx].as_deref().unwrap()
}

pub(super) fn cse_and_hoist(module: &mut HirModule) {
    let body = std::mem::take(&mut module.body);
    let mut table = CseTable::default();
    let mut slot_memo: Vec<Option<Vec<SlotId>>> = Vec::new();
    module.body = cse_stmt_list(module, &body, &mut table, &mut slot_memo);
    if let Some(out) = module.output {
        module.output = Some(cse_expr(module, out, &mut table, &mut slot_memo));
    }
}

fn cse_stmt_list(
    module: &mut HirModule,
    stmts: &[StmtId],
    table: &mut CseTable,
    slot_memo: &mut Vec<Option<Vec<SlotId>>>,
) -> Vec<StmtId> {
    let mut out = Vec::with_capacity(stmts.len());
    for &sid in stmts {
        let stmt = module.stmt(sid).clone();
        match stmt {
            HirStmt::StoreSlot { slot, value } => {
                let v = cse_expr(module, value, table, slot_memo);
                // Invalidate value-numbering entries that read `slot`.
                table.invalidate_slot(slot);
                out.push(module.push_stmt(HirStmt::StoreSlot { slot, value: v }));
            },
            HirStmt::HostWrite { target, value } => {
                let v = cse_expr(module, value, table, slot_memo);
                out.push(module.push_stmt(HirStmt::HostWrite { target, value: v }));
            },
            HirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let c = cse_expr(module, cond, table, slot_memo);
                let mut then_tbl = table.clone();
                let mut else_tbl = table.clone();
                let new_then = cse_stmt_list(module, &then_body, &mut then_tbl, slot_memo);
                let new_else = cse_stmt_list(module, &else_body, &mut else_tbl, slot_memo);
                table.clear();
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
                        start: cse_expr(module, start, table, slot_memo),
                        end: cse_expr(module, end, table, slot_memo),
                        step: cse_expr(module, step, table, slot_memo),
                    },
                    RangeKind::Linspace { start, end, count } => RangeKind::Linspace {
                        start: cse_expr(module, start, table, slot_memo),
                        end: cse_expr(module, end, table, slot_memo),
                        count: cse_expr(module, count, table, slot_memo),
                    },
                };
                let (hoisted, new_body) =
                    hoist_loop_invariants(module, var_slot, index_slot, &body);
                out.extend(hoisted);
                table.clear();
                let mut loop_tbl = CseTable::default();
                let cse_body = cse_stmt_list(module, &new_body, &mut loop_tbl, slot_memo);
                out.push(module.push_stmt(HirStmt::ForRange {
                    var_slot,
                    index_slot,
                    kind: new_kind,
                    body: cse_body,
                }));
            },
            HirStmt::ForList {
                var_slot,
                index_slot,
                list,
                body,
            } => {
                let l = cse_expr(module, list, table, slot_memo);
                let (hoisted, new_body) =
                    hoist_loop_invariants(module, var_slot, index_slot, &body);
                out.extend(hoisted);
                table.clear();
                let mut loop_tbl = CseTable::default();
                let cse_body = cse_stmt_list(module, &new_body, &mut loop_tbl, slot_memo);
                out.push(module.push_stmt(HirStmt::ForList {
                    var_slot,
                    index_slot,
                    list: l,
                    body: cse_body,
                }));
            },
            HirStmt::Return(opt) => {
                let v = opt.map(|e| cse_expr(module, e, table, slot_memo));
                out.push(module.push_stmt(HirStmt::Return(v)));
            },
            HirStmt::Expr(e) => {
                let ce = cse_expr(module, e, table, slot_memo);
                out.push(module.push_stmt(HirStmt::Expr(ce)));
            },
        }
    }
    out
}

fn cse_expr(
    module: &mut HirModule,
    expr_id: ExprId,
    table: &mut CseTable,
    slot_memo: &mut Vec<Option<Vec<SlotId>>>,
) -> ExprId {
    let node = module.expr(expr_id).clone();
    let ty = node.ty;
    let (rebuilt, key) = match node.expr {
        HirExpr::Const(HirConst::Scalar(v)) => {
            let k = ValueKey::ConstScalar(v.to_bits());
            if let Some(existing) = table.get(&k) {
                return existing;
            }
            table.insert(module, slot_memo, k, expr_id);
            return expr_id;
        },
        HirExpr::Const(HirConst::Bool(b)) => {
            let k = ValueKey::ConstBool(b);
            if let Some(existing) = table.get(&k) {
                return existing;
            }
            table.insert(module, slot_memo, k, expr_id);
            return expr_id;
        },
        HirExpr::LoadSlot(s) => {
            let k = ValueKey::LoadSlot(s);
            if let Some(existing) = table.get(&k) {
                return existing;
            }
            table.insert(module, slot_memo, k, expr_id);
            return expr_id;
        },
        HirExpr::Unary { op, arg } => {
            let a = cse_expr(module, arg, table, slot_memo);
            (HirExpr::Unary { op, arg: a }, Some(ValueKey::Unary(op, a)))
        },
        HirExpr::Binary { op, lhs, rhs } => {
            let l = cse_expr(module, lhs, table, slot_memo);
            let r = cse_expr(module, rhs, table, slot_memo);
            (HirExpr::Binary { op, lhs: l, rhs: r }, Some(ValueKey::Binary(op, l, r)))
        },
        HirExpr::Ternary { op, a, b, c } => {
            let na = cse_expr(module, a, table, slot_memo);
            let nb = cse_expr(module, b, table, slot_memo);
            let nc = cse_expr(module, c, table, slot_memo);
            (
                HirExpr::Ternary {
                    op,
                    a: na,
                    b: nb,
                    c: nc,
                },
                Some(ValueKey::Ternary(op, na, nb, nc)),
            )
        },
        HirExpr::MakeVec(items) => {
            let ni: Vec<ExprId> =
                items.into_iter().map(|e| cse_expr(module, e, table, slot_memo)).collect();
            let k = ValueKey::MakeVec(ni.clone());
            (HirExpr::MakeVec(ni), Some(k))
        },
        HirExpr::Extract { vec, lane } => {
            let nv = cse_expr(module, vec, table, slot_memo);
            (HirExpr::Extract { vec: nv, lane }, Some(ValueKey::Extract(nv, lane)))
        },
        HirExpr::SampleSeries {
            series,
            time,
            component,
        } => {
            let nt = cse_expr(module, time, table, slot_memo);
            (
                HirExpr::SampleSeries {
                    series,
                    time: nt,
                    component,
                },
                Some(ValueKey::SampleSeries(series, nt, component)),
            )
        },
        HirExpr::CurveAt { curve, t } => {
            let nc = cse_expr(module, curve, table, slot_memo);
            let nt = cse_expr(module, t, table, slot_memo);
            (HirExpr::CurveAt { curve: nc, t: nt }, Some(ValueKey::CurveAt(nc, nt)))
        },
        HirExpr::CurveSmooth { curve, t, tau } => {
            let nc = cse_expr(module, curve, table, slot_memo);
            let nt = cse_expr(module, t, table, slot_memo);
            let ntau = cse_expr(module, tau, table, slot_memo);
            (
                HirExpr::CurveSmooth {
                    curve: nc,
                    t: nt,
                    tau: ntau,
                },
                Some(ValueKey::CurveSmooth(nc, nt, ntau)),
            )
        },
        HirExpr::MakeList { elem_ty, items } => {
            let ni = items.into_iter().map(|e| cse_expr(module, e, table, slot_memo)).collect();
            (HirExpr::MakeList { elem_ty, items: ni }, None)
        },
        HirExpr::IndexList { list, index } => {
            let nl = cse_expr(module, list, table, slot_memo);
            let ni = cse_expr(module, index, table, slot_memo);
            (
                HirExpr::IndexList {
                    list: nl,
                    index: ni,
                },
                None,
            )
        },
        HirExpr::ListLen(l) => (HirExpr::ListLen(cse_expr(module, l, table, slot_memo)), None),
        HirExpr::SumList(l) => (HirExpr::SumList(cse_expr(module, l, table, slot_memo)), None),
        HirExpr::ListMin(l) => (HirExpr::ListMin(cse_expr(module, l, table, slot_memo)), None),
        HirExpr::ListMax(l) => (HirExpr::ListMax(cse_expr(module, l, table, slot_memo)), None),
        HirExpr::Format { spec, args } => {
            let na = args.into_iter().map(|e| cse_expr(module, e, table, slot_memo)).collect();
            (HirExpr::Format { spec, args: na }, None)
        },
        HirExpr::HostCall { name, args } => {
            let na = args.into_iter().map(|e| cse_expr(module, e, table, slot_memo)).collect();
            (HirExpr::HostCall { name, args: na }, None)
        },
        HirExpr::CallFn { func, args } => {
            let na = args.into_iter().map(|e| cse_expr(module, e, table, slot_memo)).collect();
            (HirExpr::CallFn { func, args: na }, None)
        },
        HirExpr::Const(_) | HirExpr::HostRead(_) => return expr_id,
    };

    if let Some(k) = key {
        if let Some(existing) = table.get(&k) {
            return existing;
        }
        let id = module.push_expr(rebuilt, ty);
        table.insert(module, slot_memo, k, id);
        id
    } else {
        module.push_expr(rebuilt, ty)
    }
}

fn hoist_loop_invariants(
    module: &mut HirModule,
    var_slot: SlotId,
    index_slot: Option<SlotId>,
    body: &[StmtId],
) -> (Vec<StmtId>, Vec<StmtId>) {
    let mut dirty = HashSet::new();
    dirty.insert(var_slot);
    if let Some(i) = index_slot {
        dirty.insert(i);
    }
    collect_mutated_slots(module, body, &mut dirty);

    let mut hoisted = Vec::new();
    let mut new_body = Vec::with_capacity(body.len());
    for &sid in body {
        let stmt = module.stmt(sid).clone();
        match stmt {
            HirStmt::StoreSlot { slot, value } => {
                let v = hoist_in_expr(module, value, &dirty, &mut hoisted);
                new_body.push(module.push_stmt(HirStmt::StoreSlot { slot, value: v }));
            },
            HirStmt::HostWrite { target, value } => {
                let v = hoist_in_expr(module, value, &dirty, &mut hoisted);
                new_body.push(module.push_stmt(HirStmt::HostWrite { target, value: v }));
            },
            _ => new_body.push(sid),
        }
    }
    (hoisted, new_body)
}

fn collect_mutated_slots(module: &HirModule, stmts: &[StmtId], out: &mut HashSet<SlotId>) {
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
                collect_mutated_slots(module, then_body, out);
                collect_mutated_slots(module, else_body, out);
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
                if let Some(i) = index_slot {
                    out.insert(*i);
                }
                collect_mutated_slots(module, body, out);
            },
            _ => {},
        }
    }
}

fn hoist_in_expr(
    module: &mut HirModule,
    expr_id: ExprId,
    dirty: &HashSet<SlotId>,
    hoisted: &mut Vec<StmtId>,
) -> ExprId {
    let ty = module.expr(expr_id).ty;
    if is_hoistable_invariant(module, expr_id, dirty) && ty != HirTy::Unit {
        let slot = module.push_slot("_hoist", ty, false, false);
        let stmt = module.push_stmt(HirStmt::StoreSlot {
            slot,
            value: expr_id,
        });
        hoisted.push(stmt);
        return module.push_expr(HirExpr::LoadSlot(slot), ty);
    }
    let node = module.expr(expr_id).clone();
    match node.expr {
        HirExpr::Unary { op, arg } => {
            let a = hoist_in_expr(module, arg, dirty, hoisted);
            if a == arg {
                expr_id
            } else {
                module.push_expr(HirExpr::Unary { op, arg: a }, ty)
            }
        },
        HirExpr::Binary { op, lhs, rhs } => {
            let l = hoist_in_expr(module, lhs, dirty, hoisted);
            let r = hoist_in_expr(module, rhs, dirty, hoisted);
            if l == lhs && r == rhs {
                expr_id
            } else {
                module.push_expr(HirExpr::Binary { op, lhs: l, rhs: r }, ty)
            }
        },
        HirExpr::Ternary { op, a, b, c } => {
            let na = hoist_in_expr(module, a, dirty, hoisted);
            let nb = hoist_in_expr(module, b, dirty, hoisted);
            let nc = hoist_in_expr(module, c, dirty, hoisted);
            if na == a && nb == b && nc == c {
                expr_id
            } else {
                module.push_expr(
                    HirExpr::Ternary {
                        op,
                        a: na,
                        b: nb,
                        c: nc,
                    },
                    ty,
                )
            }
        },
        _ => expr_id,
    }
}

fn is_hoistable_invariant(module: &HirModule, expr_id: ExprId, dirty: &HashSet<SlotId>) -> bool {
    match &module.expr(expr_id).expr {
        // Trivial leaves aren't worth hoisting into a slot.
        HirExpr::Const(_) | HirExpr::LoadSlot(_) => false,
        _ => is_pure_and_invariant(module, expr_id, dirty),
    }
}

fn is_pure_and_invariant(module: &HirModule, expr_id: ExprId, dirty: &HashSet<SlotId>) -> bool {
    match &module.expr(expr_id).expr {
        HirExpr::Const(_) => true,
        HirExpr::LoadSlot(s) => !dirty.contains(s),
        HirExpr::Unary { arg, .. } | HirExpr::Extract { vec: arg, .. } => {
            is_pure_and_invariant(module, *arg, dirty)
        },
        HirExpr::Binary { lhs, rhs, .. } => {
            is_pure_and_invariant(module, *lhs, dirty) && is_pure_and_invariant(module, *rhs, dirty)
        },
        HirExpr::Ternary { a, b, c, .. } => {
            is_pure_and_invariant(module, *a, dirty)
                && is_pure_and_invariant(module, *b, dirty)
                && is_pure_and_invariant(module, *c, dirty)
        },
        HirExpr::MakeVec(items) => items.iter().all(|&e| is_pure_and_invariant(module, e, dirty)),
        _ => false,
    }
}
