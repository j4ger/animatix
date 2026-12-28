//! Expression lowering from AST `Expr` into typed `HirExpr` arena nodes.

use std::sync::Arc;

use animatix_syntax::ast::{BinaryOp, CallArgument, Expr, UnaryOp};
use animatix_syntax::builtins::named_color_rgba;

use super::super::hir::{
    ExprId, HirBinaryOp, HirConst, HirExpr, HirStmt, HirTernaryOp, HirTy, HirUnaryOp,
};
use super::{CompileError, Lowerer};

impl<'a> Lowerer<'a> {
    pub(crate) fn lower_expr(&mut self, expr: &Expr) -> Result<ExprId, CompileError> {
        match expr {
            Expr::Num(n) | Expr::Duration(n) => {
                Ok(self.module.push_expr(HirExpr::Const(HirConst::Scalar(*n)), HirTy::Scalar))
            },
            Expr::Percent(p) => Ok(self
                .module
                .push_expr(HirExpr::Const(HirConst::Scalar(*p / 100.0)), HirTy::Scalar)),
            Expr::Angle(deg) => Ok(self
                .module
                .push_expr(HirExpr::Const(HirConst::Scalar(deg.to_radians())), HirTy::Scalar)),
            Expr::Bool(b) => {
                Ok(self.module.push_expr(HirExpr::Const(HirConst::Bool(*b)), HirTy::Bool))
            },
            Expr::Str(s) => Ok(self
                .module
                .push_expr(HirExpr::Const(HirConst::Str(Arc::from(s.as_str()))), HirTy::Str)),
            Expr::Unit => Ok(self.module.push_expr(HirExpr::Const(HirConst::Unit), HirTy::Unit)),
            Expr::Color([r, g, b, a]) => Ok(self.module.push_expr(
                HirExpr::Const(HirConst::Vec4([
                    *r as f64 / 255.0,
                    *g as f64 / 255.0,
                    *b as f64 / 255.0,
                    *a as f64 / 255.0,
                ])),
                HirTy::Vec4,
            )),
            Expr::Ident(name) => self.lower_ident(name),
            Expr::Path(parts) => self.lower_path(parts),
            Expr::Field(base, field) => self.lower_field(base, field),
            Expr::Tuple(elems) => self.lower_tuple(elems),
            Expr::List(elems) => self.lower_list(elems),
            Expr::Index(container, index) => self.lower_index(container, index),
            Expr::Unary(op, inner) => self.lower_unary(op, inner),
            Expr::Binary(lhs, op, rhs) => self.lower_binary(lhs, op, rhs),
            Expr::Conditional(cond, yes, no) => self.lower_conditional(cond, yes, no),
            Expr::LetChain(bindings, tail) => self.lower_let_chain(bindings, tail),
            Expr::Call(callee, args) => self.lower_call(callee, args),
            other => Err(CompileError::UnsupportedExpr(format!("{other:?}"))),
        }
    }

    fn lower_ident(&mut self, name: &str) -> Result<ExprId, CompileError> {
        if let Some(slot) = self.lookup_slot(name) {
            let ty = self.module.slot(slot).ty;
            return Ok(self.module.push_expr(HirExpr::LoadSlot(slot), ty));
        }
        if let Some(list) = self.lookup_const_list(name).cloned() {
            let ty = list.ty();
            return Ok(self.module.push_expr(HirExpr::Const(HirConst::List(list)), ty));
        }
        if let Some(c) = self.lookup_const_val(name).cloned() {
            let ty = c.ty();
            return Ok(self.module.push_expr(HirExpr::Const(c), ty));
        }
        if let Some(series) = self.ctx.series.get(name) {
            let ty = Self::series_hir_ty(series);
            let sid = self.module.intern_series(Arc::clone(series));
            let t_expr = if let Some(t_slot) = self.lookup_slot("t") {
                self.module.push_expr(HirExpr::LoadSlot(t_slot), HirTy::Scalar)
            } else {
                self.module.push_expr(HirExpr::Const(HirConst::Scalar(0.0)), HirTy::Scalar)
            };
            return Ok(self.module.push_expr(
                HirExpr::SampleSeries {
                    series: sid,
                    time: t_expr,
                    component: None,
                },
                ty,
            ));
        }
        if let Some(c) = animatix_core::builtins::constants::MathConst::from_name(name) {
            return Ok(self
                .module
                .push_expr(HirExpr::Const(HirConst::Scalar(c.value())), HirTy::Scalar));
        }
        if let Some(rgba) = named_color_rgba(name) {
            return Ok(self.module.push_expr(HirExpr::Const(HirConst::Vec4(rgba)), HirTy::Vec4));
        }
        Err(CompileError::UndefinedSymbol(name.to_string()))
    }

    fn lower_path(&mut self, parts: &[String]) -> Result<ExprId, CompileError> {
        if parts.is_empty() {
            return Err(CompileError::UnsupportedExpr("empty path".to_string()));
        }
        if parts.len() == 1 {
            return self.lower_ident(&parts[0]);
        }
        if let Some(slot) = self.lookup_slot(&parts[0]) {
            let mut cur = self.module.push_expr(HirExpr::LoadSlot(slot), self.module.slot(slot).ty);
            for field in &parts[1..] {
                cur = self.lower_field_on(cur, field)?;
            }
            return Ok(cur);
        }
        if self.lookup_const_list(&parts[0]).is_some()
            || self.lookup_const_val(&parts[0]).is_some()
            || self.ctx.series.contains_key(&parts[0])
        {
            let mut cur = self.lower_ident(&parts[0])?;
            for field in &parts[1..] {
                cur = self.lower_field_on(cur, field)?;
            }
            return Ok(cur);
        }
        let target = parts[..parts.len() - 1].join(".");
        let prop = &parts[parts.len() - 1];
        Ok(self.make_host_read(&target, prop))
    }

    fn lower_field(&mut self, base: &Expr, field: &str) -> Result<ExprId, CompileError> {
        if let Some(name) = base.callable_name()
            && self.lookup_slot(&name).is_none()
            && self.lookup_const_list(&name).is_none()
            && self.lookup_const_val(&name).is_none()
            && !self.ctx.series.contains_key(&name)
        {
            return Ok(self.make_host_read(&name, field));
        }
        let base_id = self.lower_expr(base)?;
        self.lower_field_on(base_id, field)
    }

    fn lower_field_on(&mut self, base_id: ExprId, field: &str) -> Result<ExprId, CompileError> {
        let base_ty = self.module.expr(base_id).ty;
        if base_ty.is_vec()
            && let Some(lane) = vec_field_lane(field, base_ty)
        {
            return Ok(self
                .module
                .push_expr(HirExpr::Extract { vec: base_id, lane }, HirTy::Scalar));
        }
        if base_ty.list_elem_ty().is_some() && field == "len" {
            return Ok(self.module.push_expr(HirExpr::ListLen(base_id), HirTy::Scalar));
        }
        Err(CompileError::UnsupportedExpr(format!(
            "unsupported field `.{field}` on type {base_ty:?}"
        )))
    }

    fn lower_tuple(&mut self, elems: &[Expr]) -> Result<ExprId, CompileError> {
        if elems.is_empty() {
            return Ok(self.module.push_expr(HirExpr::Const(HirConst::Unit), HirTy::Unit));
        }
        let Some(vec_ty) = HirTy::vec_of_len(elems.len()) else {
            return Err(CompileError::UnsupportedExpr(format!(
                "tuple of length {} is not a vector",
                elems.len()
            )));
        };
        let mut ids = Vec::with_capacity(elems.len());
        for elem in elems {
            let id = self.lower_expr(elem)?;
            let ty = self.module.expr(id).ty;
            if ty != HirTy::Scalar {
                return Err(CompileError::TypeMismatch {
                    context: "vector literal".to_string(),
                    expected: "Scalar".to_string(),
                    actual: format!("{ty:?}"),
                });
            }
            ids.push(id);
        }
        Ok(self.module.push_expr(HirExpr::MakeVec(ids), vec_ty))
    }

    fn lower_list(&mut self, elems: &[Expr]) -> Result<ExprId, CompileError> {
        if elems.is_empty() {
            return Ok(self.module.push_expr(
                HirExpr::MakeList {
                    elem_ty: HirTy::Scalar,
                    items: Vec::new(),
                },
                HirTy::ListScalar,
            ));
        }
        let mut ids = Vec::with_capacity(elems.len());
        let first = self.lower_expr(&elems[0])?;
        let elem_ty = self.module.expr(first).ty;
        let Some(list_ty) = HirTy::list_of(elem_ty) else {
            return Err(CompileError::TypeMismatch {
                context: "list literal".to_string(),
                expected: "supported list element type".to_string(),
                actual: format!("{elem_ty:?}"),
            });
        };
        ids.push(first);
        for elem in &elems[1..] {
            let id = self.lower_expr(elem)?;
            let ty = self.module.expr(id).ty;
            if ty != elem_ty {
                return Err(CompileError::TypeMismatch {
                    context: "homogeneous list literal".to_string(),
                    expected: format!("{elem_ty:?}"),
                    actual: format!("{ty:?}"),
                });
            }
            ids.push(id);
        }
        Ok(self.module.push_expr(
            HirExpr::MakeList {
                elem_ty,
                items: ids,
            },
            list_ty,
        ))
    }

    fn lower_index(&mut self, container: &Expr, index: &Expr) -> Result<ExprId, CompileError> {
        if let Expr::Ident(name) = container {
            if let Some(rows) = self.ctx.nested_consts.get(name) {
                if let Some(idx) = self.try_eval_const_index(index) {
                    if idx >= 0 && (idx as usize) < rows.len() {
                        let row = rows[idx as usize].clone();
                        let ty = row.ty();
                        return Ok(self.module.push_expr(HirExpr::Const(HirConst::List(row)), ty));
                    }
                    return Err(CompileError::UnsupportedExpr(format!(
                        "nested constant list `{name}` index {idx} out of bounds (len {})",
                        rows.len()
                    )));
                }
                return Err(CompileError::UnsupportedExpr(format!(
                    "non-constant index into nested constant list `{name}`"
                )));
            }
            if let Some(list) = self.lookup_const_list(name).cloned()
                && let Some(idx) = self.try_eval_const_index(index)
            {
                if idx >= 0
                    && let Some(c) = list.const_elem(idx as usize)
                {
                    let ty = c.ty();
                    return Ok(self.module.push_expr(HirExpr::Const(c), ty));
                }
                return Err(CompileError::UnsupportedExpr(format!(
                    "constant list `{name}` index {idx} out of bounds (len {})",
                    list.len()
                )));
            }
        }
        if let Expr::Index(outer, outer_idx) = container
            && let Expr::Ident(name) = outer.as_ref()
            && let Some(rows) = self.ctx.nested_consts.get(name)
            && let Some(ri) = self.try_eval_const_index(outer_idx)
            && let Some(ci) = self.try_eval_const_index(index)
        {
            if ri >= 0
                && (ri as usize) < rows.len()
                && ci >= 0
                && let Some(c) = rows[ri as usize].const_elem(ci as usize)
            {
                let ty = c.ty();
                return Ok(self.module.push_expr(HirExpr::Const(c), ty));
            }
            return Err(CompileError::UnsupportedExpr(format!(
                "nested constant list `{name}[{ri}][{ci}]` out of bounds"
            )));
        }
        let base_id = self.lower_expr(container)?;
        let idx_id = self.lower_expr(index)?;
        let base_ty = self.module.expr(base_id).ty;
        let idx_ty = self.module.expr(idx_id).ty;
        if idx_ty != HirTy::Scalar {
            return Err(CompileError::TypeMismatch {
                context: "index expression".to_string(),
                expected: "Scalar".to_string(),
                actual: format!("{idx_ty:?}"),
            });
        }
        if let Some(elem_ty) = base_ty.list_elem_ty() {
            return Ok(self.module.push_expr(
                HirExpr::IndexList {
                    list: base_id,
                    index: idx_id,
                },
                elem_ty,
            ));
        }
        if base_ty.is_vec()
            && let HirExpr::Const(HirConst::Scalar(c)) = self.module.expr(idx_id).expr
        {
            let lane = c as u8;
            if (lane as u16) < base_ty.f_width() {
                return Ok(self
                    .module
                    .push_expr(HirExpr::Extract { vec: base_id, lane }, HirTy::Scalar));
            }
        }
        Err(CompileError::TypeMismatch {
            context: "indexing".to_string(),
            expected: "List or constant-indexed Vector".to_string(),
            actual: format!("{base_ty:?}"),
        })
    }

    fn lower_unary(&mut self, op: &UnaryOp, inner: &Expr) -> Result<ExprId, CompileError> {
        let arg = self.lower_expr(inner)?;
        let ty = self.module.expr(arg).ty;
        match op {
            UnaryOp::Neg if ty == HirTy::Scalar || ty.is_vec() => Ok(self.module.push_expr(
                HirExpr::Unary {
                    op: HirUnaryOp::Neg,
                    arg,
                },
                ty,
            )),
            UnaryOp::Not if ty == HirTy::Bool => Ok(self.module.push_expr(
                HirExpr::Unary {
                    op: HirUnaryOp::Not,
                    arg,
                },
                HirTy::Bool,
            )),
            _ => Err(CompileError::TypeMismatch {
                context: format!("unary {op:?}"),
                expected: "compatible operand".to_string(),
                actual: format!("{ty:?}"),
            }),
        }
    }

    fn lower_binary(
        &mut self,
        lhs_ast: &Expr,
        op: &BinaryOp,
        rhs_ast: &Expr,
    ) -> Result<ExprId, CompileError> {
        let lhs = self.lower_expr(lhs_ast)?;
        let lt = self.module.expr(lhs).ty;
        let is_short_circuit = matches!(op, BinaryOp::And | BinaryOp::Or);
        let saved_pending = if is_short_circuit {
            Some(std::mem::take(&mut self.pending_stmts))
        } else {
            None
        };
        let rhs_res = self.lower_expr(rhs_ast);
        let rhs_pending = if let Some(saved) = saved_pending {
            std::mem::replace(&mut self.pending_stmts, saved)
        } else {
            Vec::new()
        };
        let rhs = rhs_res?;
        let rt = self.module.expr(rhs).ty;

        if is_short_circuit && !rhs_pending.is_empty() {
            if lt != HirTy::Bool || rt != HirTy::Bool {
                return Err(CompileError::TypeMismatch {
                    context: format!("binary op {op:?}"),
                    expected: "compatible operand types".to_string(),
                    actual: format!("({lt:?}, {rt:?})"),
                });
            }
            let tmp = self.module.push_slot(
                format!("__sc_{}", self.module.slots.len()),
                HirTy::Bool,
                false,
                false,
            );
            let mut eval_rhs = rhs_pending;
            eval_rhs.push(self.module.push_stmt(HirStmt::StoreSlot {
                slot: tmp,
                value: rhs,
            }));
            let short_val = self
                .module
                .push_expr(HirExpr::Const(HirConst::Bool(matches!(op, BinaryOp::Or))), HirTy::Bool);
            let short_stmt = self.module.push_stmt(HirStmt::StoreSlot {
                slot: tmp,
                value: short_val,
            });
            let (then_body, else_body) = if matches!(op, BinaryOp::And) {
                (eval_rhs, vec![short_stmt])
            } else {
                (vec![short_stmt], eval_rhs)
            };
            let if_stmt = self.module.push_stmt(HirStmt::If {
                cond: lhs,
                then_body,
                else_body,
            });
            self.pending_stmts.push(if_stmt);
            return Ok(self.module.push_expr(HirExpr::LoadSlot(tmp), HirTy::Bool));
        }

        if lt == HirTy::Str && rt == HirTy::Str {
            return match op {
                BinaryOp::Add => Ok(self.module.push_expr(
                    HirExpr::Binary {
                        op: HirBinaryOp::StrConcat,
                        lhs,
                        rhs,
                    },
                    HirTy::Str,
                )),
                BinaryOp::Eq => Ok(self.module.push_expr(
                    HirExpr::Binary {
                        op: HirBinaryOp::StrEq,
                        lhs,
                        rhs,
                    },
                    HirTy::Bool,
                )),
                BinaryOp::Neq => Ok(self.module.push_expr(
                    HirExpr::Binary {
                        op: HirBinaryOp::StrNeq,
                        lhs,
                        rhs,
                    },
                    HirTy::Bool,
                )),
                _ => Err(CompileError::TypeMismatch {
                    context: format!("string binary op {op:?}"),
                    expected: "+, ==, or !=".to_string(),
                    actual: format!("{op:?}"),
                }),
            };
        }

        if matches!(op, BinaryOp::Mul) && lt.is_vec() && rt == HirTy::Scalar {
            return Ok(self.module.push_expr(
                HirExpr::Binary {
                    op: HirBinaryOp::VecScale,
                    lhs,
                    rhs,
                },
                lt,
            ));
        }
        if matches!(op, BinaryOp::Mul) && lt == HirTy::Scalar && rt.is_vec() {
            return Ok(self.module.push_expr(
                HirExpr::Binary {
                    op: HirBinaryOp::VecScale,
                    lhs: rhs,
                    rhs: lhs,
                },
                rt,
            ));
        }
        if matches!(op, BinaryOp::Div) && lt.is_vec() && rt == HirTy::Scalar {
            let one = self.module.push_expr(HirExpr::Const(HirConst::Scalar(1.0)), HirTy::Scalar);
            let inv = self.module.push_expr(
                HirExpr::Binary {
                    op: HirBinaryOp::Div,
                    lhs: one,
                    rhs,
                },
                HirTy::Scalar,
            );
            return Ok(self.module.push_expr(
                HirExpr::Binary {
                    op: HirBinaryOp::VecScale,
                    lhs,
                    rhs: inv,
                },
                lt,
            ));
        }

        let hir_op = match op {
            BinaryOp::Add => HirBinaryOp::Add,
            BinaryOp::Sub => HirBinaryOp::Sub,
            BinaryOp::Mul => HirBinaryOp::Mul,
            BinaryOp::Div => HirBinaryOp::Div,
            BinaryOp::Mod => HirBinaryOp::Mod,
            BinaryOp::Pow => HirBinaryOp::Pow,
            BinaryOp::Eq => HirBinaryOp::Eq,
            BinaryOp::Neq => HirBinaryOp::Neq,
            BinaryOp::Lt => HirBinaryOp::Lt,
            BinaryOp::Gt => HirBinaryOp::Gt,
            BinaryOp::Lte => HirBinaryOp::Lte,
            BinaryOp::Gte => HirBinaryOp::Gte,
            BinaryOp::And => HirBinaryOp::And,
            BinaryOp::Or => HirBinaryOp::Or,
        };

        let out_ty = match hir_op {
            HirBinaryOp::Add | HirBinaryOp::Sub | HirBinaryOp::Mul | HirBinaryOp::Div
                if lt == rt && (lt == HirTy::Scalar || lt.is_vec()) =>
            {
                lt
            },
            HirBinaryOp::Mod | HirBinaryOp::Pow if lt == HirTy::Scalar && rt == HirTy::Scalar => {
                HirTy::Scalar
            },
            HirBinaryOp::Eq | HirBinaryOp::Neq
                if lt == rt && matches!(lt, HirTy::Scalar | HirTy::Bool) =>
            {
                HirTy::Bool
            },
            HirBinaryOp::Lt | HirBinaryOp::Gt | HirBinaryOp::Lte | HirBinaryOp::Gte
                if lt == HirTy::Scalar && rt == HirTy::Scalar =>
            {
                HirTy::Bool
            },
            HirBinaryOp::And | HirBinaryOp::Or if lt == HirTy::Bool && rt == HirTy::Bool => {
                HirTy::Bool
            },
            _ => {
                return Err(CompileError::TypeMismatch {
                    context: format!("binary op {op:?}"),
                    expected: "compatible operand types".to_string(),
                    actual: format!("({lt:?}, {rt:?})"),
                });
            },
        };
        Ok(self.module.push_expr(
            HirExpr::Binary {
                op: hir_op,
                lhs,
                rhs,
            },
            out_ty,
        ))
    }

    fn lower_conditional(
        &mut self,
        cond_ast: &Expr,
        yes_ast: &Expr,
        no_ast: &Expr,
    ) -> Result<ExprId, CompileError> {
        let cond = self.lower_expr(cond_ast)?;
        let saved_pending = std::mem::take(&mut self.pending_stmts);

        let yes_res = self.lower_expr(yes_ast);
        let mut yes_pending = std::mem::take(&mut self.pending_stmts);
        let yes = match yes_res {
            Ok(id) => id,
            Err(e) => {
                self.pending_stmts = saved_pending;
                return Err(e);
            },
        };

        let no_res = self.lower_expr(no_ast);
        let mut no_pending = std::mem::replace(&mut self.pending_stmts, saved_pending);
        let no = no_res?;

        let ct = self.module.expr(cond).ty;
        let yt = self.module.expr(yes).ty;
        let nt = self.module.expr(no).ty;
        if ct != HirTy::Bool {
            return Err(CompileError::TypeMismatch {
                context: "conditional expression condition".to_string(),
                expected: "Bool".to_string(),
                actual: format!("{ct:?}"),
            });
        }
        if yt != nt {
            return Err(CompileError::TypeMismatch {
                context: "conditional expression branches".to_string(),
                expected: format!("{yt:?}"),
                actual: format!("{nt:?}"),
            });
        }
        if !yes_pending.is_empty() || !no_pending.is_empty() {
            let tmp = self.module.push_slot(
                format!("__sel_{}", self.module.slots.len()),
                yt,
                false,
                false,
            );
            yes_pending.push(self.module.push_stmt(HirStmt::StoreSlot {
                slot: tmp,
                value: yes,
            }));
            no_pending.push(self.module.push_stmt(HirStmt::StoreSlot {
                slot: tmp,
                value: no,
            }));
            let if_stmt = self.module.push_stmt(HirStmt::If {
                cond,
                then_body: yes_pending,
                else_body: no_pending,
            });
            self.pending_stmts.push(if_stmt);
            return Ok(self.module.push_expr(HirExpr::LoadSlot(tmp), yt));
        }
        Ok(self.module.push_expr(
            HirExpr::Ternary {
                op: HirTernaryOp::Select,
                a: cond,
                b: yes,
                c: no,
            },
            yt,
        ))
    }

    fn lower_let_chain(
        &mut self,
        bindings: &[(String, Expr)],
        tail: &Expr,
    ) -> Result<ExprId, CompileError> {
        self.push_scope();
        for (name, val_expr) in bindings {
            let val = self.lower_expr(val_expr)?;
            let ty = self.module.expr(val).ty;
            let slot = self.bind_slot(name.clone(), ty);
            let stmt = self.module.push_stmt(HirStmt::StoreSlot { slot, value: val });
            self.pending_stmts.push(stmt);
        }
        let res = self.lower_expr(tail);
        self.pop_scope();
        res
    }

    fn try_extract_const_list_arg(&self, expr: &Expr) -> Option<super::super::hir::TypedList> {
        match expr {
            Expr::Ident(name) if self.lookup_slot(name).is_none() => {
                self.lookup_const_list(name).cloned()
            },
            Expr::Index(container, index) => {
                let Expr::Ident(name) = container.as_ref() else {
                    return None;
                };
                let rows = self.ctx.nested_consts.get(name)?;
                let idx = self.try_eval_const_index(index)?;
                if idx >= 0 && (idx as usize) < rows.len() {
                    Some(rows[idx as usize].clone())
                } else {
                    None
                }
            },
            _ => None,
        }
    }

    fn lower_call(&mut self, callee: &Expr, args: &[CallArgument]) -> Result<ExprId, CompileError> {
        let Some(name) = callee.callable_name() else {
            return Err(CompileError::UnsupportedExpr(
                "indirect call expression is not supported in static HIR".to_string(),
            ));
        };
        if let Some(series) = self.ctx.series.get(&name) {
            if args.len() != 1 || args[0].is_named() {
                return Err(CompileError::InvalidArity {
                    name,
                    expected: "1".to_string(),
                    actual: args.len(),
                });
            }
            let ty = Self::series_hir_ty(series);
            let sid = self.module.intern_series(Arc::clone(series));
            let time = self.lower_expr(&args[0].value)?;
            return Ok(self.module.push_expr(
                HirExpr::SampleSeries {
                    series: sid,
                    time,
                    component: None,
                },
                ty,
            ));
        }
        if let Some(id) = self.lower_builtin_call(&name, args)? {
            return Ok(id);
        }
        if self.ctx.functions.contains_key(&name) {
            if args.iter().any(|a| a.is_named()) {
                return Err(CompileError::UnsupportedExpr(format!(
                    "named arguments to `{name}` are not supported in static HIR"
                )));
            }
            let mut arg_tys = Vec::with_capacity(args.len());
            let mut const_list_args = Vec::with_capacity(args.len());
            let mut runtime_arg_ids = Vec::with_capacity(args.len());
            for a in args {
                if let Some(list) = self.try_extract_const_list_arg(&a.value) {
                    arg_tys.push(list.ty());
                    const_list_args.push(Some(list));
                } else {
                    let id = self.lower_expr(&a.value)?;
                    arg_tys.push(self.module.expr(id).ty);
                    const_list_args.push(None);
                    runtime_arg_ids.push(id);
                }
            }
            let Some((fn_id, ret_ty)) = self.ensure_user_fn(&name, &arg_tys, &const_list_args)?
            else {
                return Err(CompileError::UndefinedSymbol(name));
            };
            return Ok(self.module.push_expr(
                HirExpr::CallFn {
                    func: fn_id,
                    args: runtime_arg_ids,
                },
                ret_ty,
            ));
        }
        if let Some(&ret_ty) = self.ctx.host_fn_returns.get(&name) {
            let arg_ids: Vec<ExprId> =
                args.iter().map(|a| self.lower_expr(&a.value)).collect::<Result<_, _>>()?;
            return Ok(self.module.push_expr(
                HirExpr::HostCall {
                    name,
                    args: arg_ids,
                },
                ret_ty,
            ));
        }
        Err(CompileError::UndefinedSymbol(name))
    }
}

fn vec_field_lane(field: &str, ty: HirTy) -> Option<u8> {
    let lane = match field {
        "x" | "r" => 0,
        "y" | "g" => 1,
        "z" | "b" => 2,
        "w" | "a" => 3,
        _ => return None,
    };
    if (lane as u16) < ty.f_width() {
        Some(lane)
    } else {
        None
    }
}
