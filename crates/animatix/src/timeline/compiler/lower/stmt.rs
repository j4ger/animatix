//! Statement lowering from AST `Stmt` slices into typed `HirStmt` arena nodes.

use animatix_syntax::ast::{AssignOp, Expr, LoopPattern, Stmt, TargetSegment};

use super::super::hir::{
    ExprId, HirBinaryOp, HirConst, HirExpr, HirStmt, HirTy, RangeKind, StmtId,
};
use super::{CompileError, Lowerer};

impl<'a> Lowerer<'a> {
    pub(crate) fn lower_stmts(&mut self, stmts: &[Stmt]) -> Result<Vec<StmtId>, CompileError> {
        let mut out = Vec::new();
        for stmt in stmts {
            self.lower_stmt(stmt, &mut out)?;
        }
        Ok(out)
    }

    fn flush_pending(&mut self, out: &mut Vec<StmtId>) {
        if !self.pending_stmts.is_empty() {
            out.append(&mut self.pending_stmts);
        }
    }

    fn lower_stmt(&mut self, stmt: &Stmt, out: &mut Vec<StmtId>) -> Result<(), CompileError> {
        match stmt {
            Stmt::Comment(..) => Ok(()),
            Stmt::LetDecl { name, value, .. } => {
                let val_id = self.lower_expr(value)?;
                self.flush_pending(out);
                let ty = self.module.expr(val_id).ty;
                let slot = self.bind_slot(name.clone(), ty);
                out.push(self.module.push_stmt(HirStmt::StoreSlot {
                    slot,
                    value: val_id,
                }));
                Ok(())
            },
            Stmt::StateDecl { name, value, .. } => {
                let val_id = self.lower_expr(value)?;
                self.flush_pending(out);
                let slot = if let Some(existing) = self.lookup_slot(name) {
                    existing
                } else {
                    let ty = self.module.expr(val_id).ty;
                    self.bind_slot(name.clone(), ty)
                };
                out.push(self.module.push_stmt(HirStmt::StoreSlot {
                    slot,
                    value: val_id,
                }));
                Ok(())
            },
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                ..
            } => self.lower_assignment(target, property, *op, value, out),
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                ..
            } => self.lower_assignment(target, property, AssignOp::Set, value, out),
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                let cond = self.lower_expr(condition)?;
                self.flush_pending(out);
                if self.module.expr(cond).ty != HirTy::Bool {
                    return Err(CompileError::TypeMismatch {
                        context: "if statement condition".to_string(),
                        expected: "Bool".to_string(),
                        actual: format!("{:?}", self.module.expr(cond).ty),
                    });
                }
                self.push_scope();
                let then_body = self.lower_stmts(then_branch)?;
                self.pop_scope();
                let else_body = if let Some(eb) = else_branch {
                    self.push_scope();
                    let body = self.lower_stmts(eb)?;
                    self.pop_scope();
                    body
                } else {
                    Vec::new()
                };
                out.push(self.module.push_stmt(HirStmt::If {
                    cond,
                    then_body,
                    else_body,
                }));
                Ok(())
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                ..
            } => self.lower_for_loop(var, index_var.as_deref(), iterable, body, out),
            Stmt::Return { value, .. } => {
                let val = match value {
                    Some(expr) => {
                        let id = self.lower_expr(expr)?;
                        self.flush_pending(out);
                        Some(id)
                    },
                    None => None,
                };
                out.push(self.module.push_stmt(HirStmt::Return(val)));
                Ok(())
            },
            Stmt::Block { body, .. } => {
                self.push_scope();
                let lowered = self.lower_stmts(body)?;
                self.pop_scope();
                out.extend(lowered);
                Ok(())
            },
            Stmt::Expr { expr, .. } => {
                let id = self.lower_expr(expr)?;
                self.flush_pending(out);
                out.push(self.module.push_stmt(HirStmt::Expr(id)));
                Ok(())
            },
            other => Err(CompileError::UnsupportedStmt(format!("{other:?}"))),
        }
    }

    fn lower_assignment(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        op: AssignOp,
        value: &Expr,
        out: &mut Vec<StmtId>,
    ) -> Result<(), CompileError> {
        let rhs = self.lower_expr(value)?;
        self.flush_pending(out);

        // Local or state variable assignment (`x = expr` or `x += expr` -> empty target, property = var name;
        // or single static target with empty property).
        if target.is_empty() || (target.len() == 1 && property.is_empty()) {
            let var_name = if target.is_empty() {
                property
            } else {
                target[0]
                    .as_static_str()
                    .ok_or_else(|| CompileError::UnsupportedStmt("dynamic target segment".into()))?
            };
            let Some(slot) = self.lookup_slot(var_name) else {
                return Err(CompileError::UndefinedSymbol(var_name.to_string()));
            };
            let slot_ty = self.module.slot(slot).ty;
            let final_val = if op == AssignOp::Set {
                rhs
            } else {
                let lhs = self.module.push_expr(HirExpr::LoadSlot(slot), slot_ty);
                self.apply_compound_op(op, lhs, rhs)?
            };
            out.push(self.module.push_stmt(HirStmt::StoreSlot {
                slot,
                value: final_val,
            }));
            return Ok(());
        }

        // Static or compile-time-constant-indexed actor property write (`actor.prop = expr`, `cell[0].prop = expr`).
        let mut segments: Vec<String> = Vec::with_capacity(target.len());
        for seg in target {
            match seg {
                TargetSegment::Static(s) => segments.push(s.clone()),
                TargetSegment::Indexed { base, index } => {
                    let const_idx = match index.as_ref() {
                        Expr::Num(n) => Some(*n),
                        Expr::Ident(name) => self.lookup_const_scalar(name),
                        _ => None,
                    };
                    if let Some(n) = const_idx
                        && n.is_finite()
                        && n >= 0.0
                        && n.fract() == 0.0
                        && n < u32::MAX as f64
                    {
                        segments.push(format!("{base}__{}", n as usize));
                    } else {
                        return Err(CompileError::UnsupportedStmt(
                            "dynamic array target segment in assignment".to_string(),
                        ));
                    }
                },
                _ => {
                    return Err(CompileError::UnsupportedStmt(
                        "dynamic array target segment in assignment".to_string(),
                    ));
                },
            }
        }
        let target_str = segments.join(".");
        let final_val = match op {
            AssignOp::Set => rhs,
            _ => {
                let cur = self.make_host_read(&target_str, property);
                self.apply_compound_op(op, cur, rhs)?
            },
        };
        let val_ty = self.module.expr(final_val).ty;
        let desc = self.make_host_write_desc(&target_str, property, val_ty);
        let write_id = self.module.intern_host_write(desc);
        out.push(self.module.push_stmt(HirStmt::HostWrite {
            target: write_id,
            value: final_val,
        }));
        Ok(())
    }

    fn apply_compound_op(
        &mut self,
        op: AssignOp,
        lhs: ExprId,
        rhs: ExprId,
    ) -> Result<ExprId, CompileError> {
        let bin_op = match op {
            AssignOp::Set => return Ok(rhs),
            AssignOp::AddAssign => HirBinaryOp::Add,
            AssignOp::SubAssign => HirBinaryOp::Sub,
            AssignOp::MulAssign => HirBinaryOp::Mul,
        };
        let lt = self.module.expr(lhs).ty;
        let rt = self.module.expr(rhs).ty;
        if bin_op == HirBinaryOp::Mul && lt.is_vec() && rt == HirTy::Scalar {
            return Ok(self.module.push_expr(
                HirExpr::Binary {
                    op: HirBinaryOp::VecScale,
                    lhs,
                    rhs,
                },
                lt,
            ));
        }
        if lt != rt {
            return Err(CompileError::TypeMismatch {
                context: format!("compound assignment {op}"),
                expected: format!("{lt:?}"),
                actual: format!("{rt:?}"),
            });
        }
        Ok(self.module.push_expr(
            HirExpr::Binary {
                op: bin_op,
                lhs,
                rhs,
            },
            lt,
        ))
    }

    fn lower_for_loop(
        &mut self,
        var: &LoopPattern,
        index_var: Option<&str>,
        iterable: &Expr,
        body: &[Stmt],
        out: &mut Vec<StmtId>,
    ) -> Result<(), CompileError> {
        // Single-iteration capture scope emitted by `collect_scoped_modifiers`:
        // `for (a, b, ...) in [(v0, v1, ...)] { body }`.
        if let LoopPattern::Tuple(names) = var
            && index_var.is_none()
            && let Expr::List(items) = iterable
            && items.len() == 1
            && let Expr::List(values) | Expr::Tuple(values) = &items[0]
            && names.len() == values.len()
        {
            self.push_scope();
            for (name, val_expr) in names.iter().zip(values.iter()) {
                let val_id = self.lower_expr(val_expr)?;
                self.flush_pending(out);
                let ty = self.module.expr(val_id).ty;
                let slot = self.bind_slot(name.clone(), ty);
                if let HirExpr::Const(HirConst::Scalar(n)) = self.module.expr(val_id).expr {
                    self.record_const_scalar(name.clone(), n);
                }
                out.push(self.module.push_stmt(HirStmt::StoreSlot {
                    slot,
                    value: val_id,
                }));
            }
            let lowered_body = self.lower_stmts(body)?;
            self.pop_scope();
            out.extend(lowered_body);
            return Ok(());
        }

        let LoopPattern::Single(var_name) = var else {
            return Err(CompileError::UnsupportedStmt(
                "tuple destructuring in for-loop is not supported in static HIR".to_string(),
            ));
        };

        if let Some(kind) = self.try_lower_range_iterable(iterable)? {
            self.flush_pending(out);
            self.push_scope();
            let var_slot = self.bind_slot(var_name.clone(), HirTy::Scalar);
            let index_slot = index_var.map(|iv| self.bind_slot(iv.to_string(), HirTy::Scalar));
            let lowered_body = self.lower_stmts(body)?;
            self.pop_scope();
            out.push(self.module.push_stmt(HirStmt::ForRange {
                var_slot,
                index_slot,
                kind,
                body: lowered_body,
            }));
            return Ok(());
        }

        let list_id = self.lower_expr(iterable)?;
        self.flush_pending(out);
        let list_ty = self.module.expr(list_id).ty;
        let Some(elem_ty) = list_ty.list_elem_ty() else {
            return Err(CompileError::TypeMismatch {
                context: "for-loop iterable".to_string(),
                expected: "range(), linspace(), or List".to_string(),
                actual: format!("{list_ty:?}"),
            });
        };
        self.push_scope();
        let var_slot = self.bind_slot(var_name.clone(), elem_ty);
        let index_slot = index_var.map(|iv| self.bind_slot(iv.to_string(), HirTy::Scalar));
        let lowered_body = self.lower_stmts(body)?;
        self.pop_scope();
        out.push(self.module.push_stmt(HirStmt::ForList {
            var_slot,
            index_slot,
            list: list_id,
            body: lowered_body,
        }));
        Ok(())
    }

    fn try_lower_range_iterable(&mut self, expr: &Expr) -> Result<Option<RangeKind>, CompileError> {
        let Expr::Call(callee, args) = expr else {
            return Ok(None);
        };
        if args.iter().any(|a| a.is_named()) {
            return Ok(None);
        }
        let Some(name) = callee.callable_name() else {
            return Ok(None);
        };
        match name.as_str() {
            "range" => {
                let zero =
                    self.module.push_expr(HirExpr::Const(HirConst::Scalar(0.0)), HirTy::Scalar);
                let one =
                    self.module.push_expr(HirExpr::Const(HirConst::Scalar(1.0)), HirTy::Scalar);
                let (start, end, step) = match args.len() {
                    1 => (zero, self.lower_expr(&args[0].value)?, one),
                    2 => (self.lower_expr(&args[0].value)?, self.lower_expr(&args[1].value)?, one),
                    3 => (
                        self.lower_expr(&args[0].value)?,
                        self.lower_expr(&args[1].value)?,
                        self.lower_expr(&args[2].value)?,
                    ),
                    n => {
                        return Err(CompileError::InvalidArity {
                            name,
                            expected: "1..=3".to_string(),
                            actual: n,
                        });
                    },
                };
                Ok(Some(RangeKind::Step { start, end, step }))
            },
            "linspace" => {
                if args.len() != 3 {
                    return Err(CompileError::InvalidArity {
                        name,
                        expected: "3".to_string(),
                        actual: args.len(),
                    });
                }
                Ok(Some(RangeKind::Linspace {
                    start: self.lower_expr(&args[0].value)?,
                    end: self.lower_expr(&args[1].value)?,
                    count: self.lower_expr(&args[2].value)?,
                }))
            },
            _ => Ok(None),
        }
    }
}
