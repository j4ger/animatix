//! Static overload resolution for builtins and compile-time `format()` parsing.

use std::sync::Arc;

use animatix_syntax::ast::{CallArgument, Expr};

use super::super::hir::{
    ExprId, FormatPart, FormatSpec, HirBinaryOp, HirConst, HirExpr, HirStmt, HirTernaryOp, HirTy,
    HirUnaryOp, TypedList,
};
use super::{CompileError, Lowerer};

impl<'a> Lowerer<'a> {
    pub(super) fn lower_builtin_call(
        &mut self,
        name: &str,
        args: &[CallArgument],
    ) -> Result<Option<ExprId>, CompileError> {
        if args.iter().any(|a| a.is_named()) {
            return Ok(None);
        }
        if name == "format" {
            return self.lower_format_call(args).map(Some);
        }
        if name == "len"
            && args.len() == 1
            && let Expr::Ident(id_name) = &args[0].value
            && self.lookup_slot(id_name).is_none()
        {
            if let Some(rows) = self.ctx.nested_consts.get(id_name) {
                return Ok(Some(self.module.push_expr(
                    HirExpr::Const(HirConst::Scalar(rows.len() as f64)),
                    HirTy::Scalar,
                )));
            }
            if let Some(list) = self.lookup_const_list(id_name) {
                return Ok(Some(self.module.push_expr(
                    HirExpr::Const(HirConst::Scalar(list.len() as f64)),
                    HirTy::Scalar,
                )));
            }
        }
        if name == "list_map" {
            return self.lower_list_map_call(args).map(Some);
        }
        if matches!(name, "sum" | "stats::sum")
            && args.len() == 1
            && let Expr::Call(inner_callee, inner_args) = &args[0].value
            && inner_callee.callable_name().as_deref() == Some("list_map")
            && inner_args.len() == 2
            && inner_args.iter().all(|a| !a.is_named())
        {
            return self.lower_sum_list_map(&inner_args[0].value, &inner_args[1].value).map(Some);
        }
        let arg_ids: Vec<ExprId> =
            args.iter().map(|a| self.lower_expr(&a.value)).collect::<Result<_, _>>()?;

        if let Some(id) = self.try_lower_unary_builtin(name, &arg_ids)? {
            return Ok(Some(id));
        }
        if let Some(id) = self.try_lower_binary_builtin(name, &arg_ids)? {
            return Ok(Some(id));
        }
        if let Some(id) = self.try_lower_ternary_builtin(name, &arg_ids)? {
            return Ok(Some(id));
        }
        if let Some(id) = self.try_lower_scalar_op_builtin(name, &arg_ids)? {
            return Ok(Some(id));
        }
        self.try_lower_special_builtin(name, &arg_ids)
    }

    fn try_lower_unary_builtin(
        &mut self,
        name: &str,
        args: &[ExprId],
    ) -> Result<Option<ExprId>, CompileError> {
        let op = match name {
            "sin" => HirUnaryOp::Sin,
            "cos" => HirUnaryOp::Cos,
            "tan" => HirUnaryOp::Tan,
            "sqrt" => HirUnaryOp::Sqrt,
            "exp" => HirUnaryOp::Exp,
            "ln" | "log" => HirUnaryOp::Ln,
            "abs" => HirUnaryOp::Abs,
            "floor" => HirUnaryOp::Floor,
            "ceil" => HirUnaryOp::Ceil,
            "round" => HirUnaryOp::Round,
            "length" => HirUnaryOp::VecLen,
            "normalize" => HirUnaryOp::VecNorm,
            _ => return Ok(None),
        };
        if args.len() != 1 {
            return Err(CompileError::InvalidArity {
                name: name.to_string(),
                expected: "1".to_string(),
                actual: args.len(),
            });
        }
        let arg = args[0];
        let ty = self.module.expr(arg).ty;
        let out_ty = match op {
            HirUnaryOp::Abs if ty == HirTy::Scalar || ty.is_vec() => ty,
            HirUnaryOp::VecLen if ty.is_vec() => HirTy::Scalar,
            HirUnaryOp::VecNorm if ty.is_vec() => ty,
            _ if ty == HirTy::Scalar => HirTy::Scalar,
            _ => {
                return Err(CompileError::TypeMismatch {
                    context: format!("call to `{name}`"),
                    expected: "Scalar or Vector".to_string(),
                    actual: format!("{ty:?}"),
                });
            },
        };
        Ok(Some(self.module.push_expr(HirExpr::Unary { op, arg }, out_ty)))
    }

    fn try_lower_binary_builtin(
        &mut self,
        name: &str,
        args: &[ExprId],
    ) -> Result<Option<ExprId>, CompileError> {
        let op = match name {
            "min" => HirBinaryOp::Min,
            "max" => HirBinaryOp::Max,
            "pow" => HirBinaryOp::Pow,
            "dot" => HirBinaryOp::Dot,
            "cross" => HirBinaryOp::Cross,
            "distance" => HirBinaryOp::Distance,
            _ => return Ok(None),
        };
        if args.len() != 2 {
            return Err(CompileError::InvalidArity {
                name: name.to_string(),
                expected: "2".to_string(),
                actual: args.len(),
            });
        }
        let (lhs, rhs) = (args[0], args[1]);
        let (lt, rt) = (self.module.expr(lhs).ty, self.module.expr(rhs).ty);
        let out_ty = match op {
            HirBinaryOp::Min | HirBinaryOp::Max
                if lt == rt && (lt == HirTy::Scalar || lt.is_vec()) =>
            {
                lt
            },
            HirBinaryOp::Dot | HirBinaryOp::Distance if lt == rt && lt.is_vec() => HirTy::Scalar,
            HirBinaryOp::Cross if lt == HirTy::Vec3 && rt == HirTy::Vec3 => HirTy::Vec3,
            _ if lt == HirTy::Scalar && rt == HirTy::Scalar => HirTy::Scalar,
            _ => {
                return Err(CompileError::TypeMismatch {
                    context: format!("call to `{name}`"),
                    expected: "matching numeric operands".to_string(),
                    actual: format!("({lt:?}, {rt:?})"),
                });
            },
        };
        Ok(Some(self.module.push_expr(HirExpr::Binary { op, lhs, rhs }, out_ty)))
    }

    fn try_lower_ternary_builtin(
        &mut self,
        name: &str,
        args: &[ExprId],
    ) -> Result<Option<ExprId>, CompileError> {
        let op = match name {
            "clamp" => HirTernaryOp::Clamp,
            "lerp" | "mix" => HirTernaryOp::Lerp,
            _ => return Ok(None),
        };
        if args.len() != 3 {
            return Err(CompileError::InvalidArity {
                name: name.to_string(),
                expected: "3".to_string(),
                actual: args.len(),
            });
        }
        let (a, b, c) = (args[0], args[1], args[2]);
        let (ta, tb, tc) = (self.module.expr(a).ty, self.module.expr(b).ty, self.module.expr(c).ty);
        let out_ty = match op {
            HirTernaryOp::Lerp
                if ta == tb && (ta == HirTy::Scalar || ta.is_vec()) && tc == HirTy::Scalar =>
            {
                ta
            },
            HirTernaryOp::Clamp if ta == tb && tb == tc && (ta == HirTy::Scalar || ta.is_vec()) => {
                ta
            },

            _ => {
                return Err(CompileError::TypeMismatch {
                    context: format!("call to `{name}`"),
                    expected: "valid ternary numeric types".to_string(),
                    actual: format!("({ta:?}, {tb:?}, {tc:?})"),
                });
            },
        };
        Ok(Some(self.module.push_expr(HirExpr::Ternary { op, a, b, c }, out_ty)))
    }

    fn try_lower_scalar_op_builtin(
        &mut self,
        name: &str,
        args: &[ExprId],
    ) -> Result<Option<ExprId>, CompileError> {
        use animatix_core::builtins::scalar::{BuiltinCaps, ScalarArity, ScalarOp};
        let Some(op) = ScalarOp::from_name(name) else {
            return Ok(None);
        };
        if !op.caps().contains(BuiltinCaps::VM_CAPABLE) {
            return Ok(None);
        }
        let expected = op.arity() as usize;
        if args.len() != expected {
            return Err(CompileError::InvalidArity {
                name: name.to_string(),
                expected: expected.to_string(),
                actual: args.len(),
            });
        }
        for &arg in args {
            let ty = self.module.expr(arg).ty;
            if ty != HirTy::Scalar {
                return Err(CompileError::TypeMismatch {
                    context: format!("call to `{name}`"),
                    expected: "Scalar".to_string(),
                    actual: format!("{ty:?}"),
                });
            }
        }
        let expr = match op.arity() {
            ScalarArity::Unary => HirExpr::Unary {
                op: HirUnaryOp::Scalar(op),
                arg: args[0],
            },
            ScalarArity::Binary => HirExpr::Binary {
                op: HirBinaryOp::Scalar(op),
                lhs: args[0],
                rhs: args[1],
            },
            ScalarArity::Ternary => HirExpr::Ternary {
                op: HirTernaryOp::Scalar(op),
                a: args[0],
                b: args[1],
                c: args[2],
            },
        };
        Ok(Some(self.module.push_expr(expr, HirTy::Scalar)))
    }

    fn try_lower_special_builtin(
        &mut self,
        name: &str,
        args: &[ExprId],
    ) -> Result<Option<ExprId>, CompileError> {
        match name {
            "vec2" | "vec3" | "vec4" | "rgb" | "rgba" => self.lower_vec_ctor(name, args).map(Some),
            "len" => {
                if args.len() != 1 {
                    return Err(CompileError::InvalidArity {
                        name: name.to_string(),
                        expected: "1".to_string(),
                        actual: args.len(),
                    });
                }
                let ty = self.module.expr(args[0]).ty;
                if ty.list_elem_ty().is_none() {
                    return Err(CompileError::TypeMismatch {
                        context: "len()".to_string(),
                        expected: "List".to_string(),
                        actual: format!("{ty:?}"),
                    });
                }
                Ok(Some(self.module.push_expr(HirExpr::ListLen(args[0]), HirTy::Scalar)))
            },
            "sum" | "stats::sum" => {
                if args.len() != 1 {
                    return Err(CompileError::InvalidArity {
                        name: name.to_string(),
                        expected: "1".to_string(),
                        actual: args.len(),
                    });
                }
                let ty = self.module.expr(args[0]).ty;
                if ty == HirTy::ListScalar {
                    Ok(Some(self.module.push_expr(HirExpr::SumList(args[0]), HirTy::Scalar)))
                } else if ty.is_vec() {
                    Ok(Some(self.module.push_expr(
                        HirExpr::Unary {
                            op: HirUnaryOp::SumVec,
                            arg: args[0],
                        },
                        HirTy::Scalar,
                    )))
                } else {
                    Err(CompileError::TypeMismatch {
                        context: "sum()".to_string(),
                        expected: "ListScalar or Vector".to_string(),
                        actual: format!("{ty:?}"),
                    })
                }
            },
            "list_min" | "stats::min" => self.lower_list_extremum_id(name, args, false).map(Some),
            "list_max" | "stats::max" => self.lower_list_extremum_id(name, args, true).map(Some),
            "curve_at" | "curve::at" => {
                if args.len() != 2 {
                    return Err(CompileError::InvalidArity {
                        name: name.to_string(),
                        expected: "2".to_string(),
                        actual: args.len(),
                    });
                }
                let curve_ty = self.module.expr(args[0]).ty;
                if curve_ty != HirTy::ListScalar {
                    return Err(CompileError::TypeMismatch {
                        context: "curve_at()".to_string(),
                        expected: "ListScalar".to_string(),
                        actual: format!("{curve_ty:?}"),
                    });
                }
                Ok(Some(self.module.push_expr(
                    HirExpr::CurveAt {
                        curve: args[0],
                        t: args[1],
                    },
                    HirTy::Scalar,
                )))
            },
            "curve_smooth" | "curve::smooth" => {
                if args.len() != 3 {
                    return Err(CompileError::InvalidArity {
                        name: name.to_string(),
                        expected: "3".to_string(),
                        actual: args.len(),
                    });
                }
                let curve_ty = self.module.expr(args[0]).ty;
                if curve_ty != HirTy::ListScalar {
                    return Err(CompileError::TypeMismatch {
                        context: "curve_smooth()".to_string(),
                        expected: "ListScalar".to_string(),
                        actual: format!("{curve_ty:?}"),
                    });
                }
                Ok(Some(self.module.push_expr(
                    HirExpr::CurveSmooth {
                        curve: args[0],
                        t: args[1],
                        tau: args[2],
                    },
                    HirTy::Scalar,
                )))
            },
            _ => Ok(None),
        }
    }

    fn lower_list_extremum_id(
        &mut self,
        name: &str,
        args: &[ExprId],
        is_max: bool,
    ) -> Result<ExprId, CompileError> {
        if args.len() != 1 {
            return Err(CompileError::InvalidArity {
                name: name.to_string(),
                expected: "1".to_string(),
                actual: args.len(),
            });
        }
        let arg = args[0];
        let ty = self.module.expr(arg).ty;
        if ty != HirTy::ListScalar {
            return Err(CompileError::TypeMismatch {
                context: format!("{name}()"),
                expected: "ListScalar".to_string(),
                actual: format!("{ty:?}"),
            });
        }
        match &self.module.expr(arg).expr {
            HirExpr::Const(HirConst::List(list)) if list.is_empty() => {
                return Err(CompileError::UnsupportedExpr(format!(
                    "{name}() on empty constant list"
                )));
            },
            HirExpr::MakeList { items, .. } if items.is_empty() => {
                return Err(CompileError::UnsupportedExpr(format!(
                    "{name}() on empty constant list"
                )));
            },
            _ => {},
        }
        let hir = if is_max {
            HirExpr::ListMax(arg)
        } else {
            HirExpr::ListMin(arg)
        };
        Ok(self.module.push_expr(hir, HirTy::Scalar))
    }

    fn resolve_unary_map_cb(&self, cb_expr: &Expr) -> Result<(String, Expr), CompileError> {
        match cb_expr {
            Expr::Closure(params, body) => {
                if params.len() != 1 {
                    return Err(CompileError::InvalidArity {
                        name: "list_map callback".to_string(),
                        expected: "1".to_string(),
                        actual: params.len(),
                    });
                }
                Ok((params[0].clone(), (**body).clone()))
            },
            Expr::Ident(fn_name) => {
                let Some(def) = self.ctx.functions.get(fn_name) else {
                    return Err(CompileError::UnsupportedExpr(format!(
                        "list_map callback `{fn_name}` is not a known pure function"
                    )));
                };
                if def.params.len() != 1 {
                    return Err(CompileError::InvalidArity {
                        name: fn_name.clone(),
                        expected: "1".to_string(),
                        actual: def.params.len(),
                    });
                }
                let param_name = def.params[0].0.clone();
                let call = Expr::Call(
                    Box::new(Expr::Ident(fn_name.clone())),
                    vec![CallArgument::positional(Expr::Ident(param_name.clone()))],
                );
                Ok((param_name, call))
            },
            other => Err(CompileError::UnsupportedExpr(format!(
                "list_map callback must be a unary closure or function ident, got {other:?}"
            ))),
        }
    }

    fn eval_map_cb_const_list(
        &mut self,
        param: &str,
        body: &Expr,
        row: &TypedList,
    ) -> Result<ExprId, CompileError> {
        self.push_scope();
        self.record_const_list(param.to_string(), row.clone());
        let res = self.lower_expr(body);
        self.pop_scope();
        res
    }

    fn eval_map_cb_item_expr(
        &mut self,
        param: &str,
        body: &Expr,
        item_expr: ExprId,
    ) -> Result<ExprId, CompileError> {
        let item_ty = self.module.expr(item_expr).ty;
        let tmp = self.module.push_slot(
            format!("__map_item_{}", self.module.slots.len()),
            item_ty,
            false,
            false,
        );
        let store = self.module.push_stmt(HirStmt::StoreSlot {
            slot: tmp,
            value: item_expr,
        });
        self.pending_stmts.push(store);
        self.push_scope();
        let slot = self.bind_slot(param.to_string(), item_ty);
        let load_tmp = self.module.push_expr(HirExpr::LoadSlot(tmp), item_ty);
        let bind_stmt = self.module.push_stmt(HirStmt::StoreSlot {
            slot,
            value: load_tmp,
        });
        self.pending_stmts.push(bind_stmt);
        let res = self.lower_expr(body);
        self.pop_scope();
        res
    }

    fn lower_list_map_call(&mut self, args: &[CallArgument]) -> Result<ExprId, CompileError> {
        if args.len() != 2 {
            return Err(CompileError::InvalidArity {
                name: "list_map".to_string(),
                expected: "2".to_string(),
                actual: args.len(),
            });
        }
        let (param, body) = self.resolve_unary_map_cb(&args[1].value)?;
        if let Expr::Ident(src_name) = &args[0].value
            && self.lookup_slot(src_name).is_none()
            && let Some(rows) = self.ctx.nested_consts.get(src_name).cloned()
        {
            if rows.is_empty() {
                return Ok(self.module.push_expr(
                    HirExpr::MakeList {
                        elem_ty: HirTy::Scalar,
                        items: Vec::new(),
                    },
                    HirTy::ListScalar,
                ));
            }
            let mut mapped = Vec::with_capacity(rows.len());
            for row in &rows {
                mapped.push(self.eval_map_cb_const_list(&param, &body, row)?);
            }
            let elem_ty = self.module.expr(mapped[0]).ty;
            let Some(list_ty) = HirTy::list_of(elem_ty) else {
                return Err(CompileError::TypeMismatch {
                    context: "list_map() result".to_string(),
                    expected: "supported list element type".to_string(),
                    actual: format!("{elem_ty:?}"),
                });
            };
            for &id in &mapped[1..] {
                let ty = self.module.expr(id).ty;
                if ty != elem_ty {
                    return Err(CompileError::TypeMismatch {
                        context: "list_map() homogeneous result".to_string(),
                        expected: format!("{elem_ty:?}"),
                        actual: format!("{ty:?}"),
                    });
                }
            }
            return Ok(self.module.push_expr(
                HirExpr::MakeList {
                    elem_ty,
                    items: mapped,
                },
                list_ty,
            ));
        }

        if let Expr::List(elems) = &args[0].value {
            if elems.is_empty() {
                return Ok(self.module.push_expr(
                    HirExpr::MakeList {
                        elem_ty: HirTy::Scalar,
                        items: Vec::new(),
                    },
                    HirTy::ListScalar,
                ));
            }
            let mut mapped = Vec::with_capacity(elems.len());
            for elem in elems {
                let item_id = self.lower_expr(elem)?;
                mapped.push(self.eval_map_cb_item_expr(&param, &body, item_id)?);
            }
            let elem_ty = self.module.expr(mapped[0]).ty;
            let Some(list_ty) = HirTy::list_of(elem_ty) else {
                return Err(CompileError::TypeMismatch {
                    context: "list_map() result".to_string(),
                    expected: "supported list element type".to_string(),
                    actual: format!("{elem_ty:?}"),
                });
            };
            for &id in &mapped[1..] {
                let ty = self.module.expr(id).ty;
                if ty != elem_ty {
                    return Err(CompileError::TypeMismatch {
                        context: "list_map() homogeneous result".to_string(),
                        expected: format!("{elem_ty:?}"),
                        actual: format!("{ty:?}"),
                    });
                }
            }
            return Ok(self.module.push_expr(
                HirExpr::MakeList {
                    elem_ty,
                    items: mapped,
                },
                list_ty,
            ));
        }

        Err(CompileError::UnsupportedExpr(
            "list_map() in static HIR requires a 2D constant list or inline list literal (or wrapped in sum(list_map(...)))".to_string(),
        ))
    }

    fn lower_sum_list_map(
        &mut self,
        src_expr: &Expr,
        cb_expr: &Expr,
    ) -> Result<ExprId, CompileError> {
        let (param, body) = self.resolve_unary_map_cb(cb_expr)?;
        // Static unroll for 2D constant lists.
        if let Expr::Ident(src_name) = src_expr
            && self.lookup_slot(src_name).is_none()
            && let Some(rows) = self.ctx.nested_consts.get(src_name).cloned()
        {
            if rows.is_empty() {
                return Ok(self
                    .module
                    .push_expr(HirExpr::Const(HirConst::Scalar(0.0)), HirTy::Scalar));
            }
            let mut acc = self.eval_map_cb_const_list(&param, &body, &rows[0])?;
            for row in &rows[1..] {
                let val = self.eval_map_cb_const_list(&param, &body, row)?;
                acc = self.module.push_expr(
                    HirExpr::Binary {
                        op: HirBinaryOp::Add,
                        lhs: acc,
                        rhs: val,
                    },
                    HirTy::Scalar,
                );
            }
            return Ok(acc);
        }

        let list_id = self.lower_expr(src_expr)?;
        let list_ty = self.module.expr(list_id).ty;
        if list_ty != HirTy::ListScalar {
            return Err(CompileError::TypeMismatch {
                context: "sum(list_map(...))".to_string(),
                expected: "ListScalar".to_string(),
                actual: format!("{list_ty:?}"),
            });
        }

        let acc_slot = self.module.push_slot(
            format!("__sum_map_acc_{}", self.module.slots.len()),
            HirTy::Scalar,
            false,
            false,
        );
        let zero = self.module.push_expr(HirExpr::Const(HirConst::Scalar(0.0)), HirTy::Scalar);
        let init_acc = self.module.push_stmt(HirStmt::StoreSlot {
            slot: acc_slot,
            value: zero,
        });
        self.pending_stmts.push(init_acc);

        let list_slot = self.module.push_slot(
            format!("__sum_map_list_{}", self.module.slots.len()),
            list_ty,
            false,
            false,
        );
        let store_list = self.module.push_stmt(HirStmt::StoreSlot {
            slot: list_slot,
            value: list_id,
        });
        self.pending_stmts.push(store_list);
        let list_load = self.module.push_expr(HirExpr::LoadSlot(list_slot), list_ty);

        let saved_pending = std::mem::take(&mut self.pending_stmts);
        self.push_scope();
        let elem_slot = self.bind_slot(param, HirTy::Scalar);
        let body_res = self.lower_expr(&body);
        self.pop_scope();
        let mut loop_body = std::mem::replace(&mut self.pending_stmts, saved_pending);
        let mapped_val = body_res?;
        let mapped_ty = self.module.expr(mapped_val).ty;
        if mapped_ty != HirTy::Scalar {
            return Err(CompileError::TypeMismatch {
                context: "sum(list_map(...)) callback".to_string(),
                expected: "Scalar".to_string(),
                actual: format!("{mapped_ty:?}"),
            });
        }
        let acc_load = self.module.push_expr(HirExpr::LoadSlot(acc_slot), HirTy::Scalar);
        let next_acc = self.module.push_expr(
            HirExpr::Binary {
                op: HirBinaryOp::Add,
                lhs: acc_load,
                rhs: mapped_val,
            },
            HirTy::Scalar,
        );
        loop_body.push(self.module.push_stmt(HirStmt::StoreSlot {
            slot: acc_slot,
            value: next_acc,
        }));
        let for_stmt = self.module.push_stmt(HirStmt::ForList {
            var_slot: elem_slot,
            index_slot: None,
            list: list_load,
            body: loop_body,
        });
        self.pending_stmts.push(for_stmt);
        Ok(self.module.push_expr(HirExpr::LoadSlot(acc_slot), HirTy::Scalar))
    }

    fn lower_vec_ctor(&mut self, name: &str, args: &[ExprId]) -> Result<ExprId, CompileError> {
        let (expected_len, out_ty, pad_one) = match name {
            "vec2" => (2, HirTy::Vec2, false),
            "vec3" => (3, HirTy::Vec3, false),
            "vec4" | "rgba" => (4, HirTy::Vec4, false),
            "rgb" => (3, HirTy::Vec4, true),
            _ => unreachable!(),
        };
        if args.len() != expected_len {
            return Err(CompileError::InvalidArity {
                name: name.to_string(),
                expected: expected_len.to_string(),
                actual: args.len(),
            });
        }
        for &arg in args {
            let ty = self.module.expr(arg).ty;
            if ty != HirTy::Scalar {
                return Err(CompileError::TypeMismatch {
                    context: format!("{name}()"),
                    expected: "Scalar".to_string(),
                    actual: format!("{ty:?}"),
                });
            }
        }
        let mut elems = args.to_vec();
        if pad_one {
            elems.push(self.module.push_expr(HirExpr::Const(HirConst::Scalar(1.0)), HirTy::Scalar));
        }
        Ok(self.module.push_expr(HirExpr::MakeVec(elems), out_ty))
    }

    fn lower_format_call(&mut self, args: &[CallArgument]) -> Result<ExprId, CompileError> {
        let Some((first, rest)) = args.split_first() else {
            return Ok(self
                .module
                .push_expr(HirExpr::Const(HirConst::Str(Arc::from(""))), HirTy::Str));
        };
        let animatix_syntax::ast::Expr::Str(template) = &first.value else {
            return Err(CompileError::InvalidFormat(
                "format() template must be a string literal".to_string(),
            ));
        };
        let lowered_args: Vec<ExprId> =
            rest.iter().map(|a| self.lower_expr(&a.value)).collect::<Result<_, _>>()?;
        let arg_tys: Vec<HirTy> = lowered_args.iter().map(|&id| self.module.expr(id).ty).collect();
        let spec = parse_format_spec(template, &arg_tys);
        let spec_id = self.module.intern_format_spec(spec);
        Ok(self.module.push_expr(
            HirExpr::Format {
                spec: spec_id,
                args: lowered_args,
            },
            HirTy::Str,
        ))
    }
}

/// Parse a `format()` template string at compile time into static [`FormatSpec`] parts,
/// matching `eval_shared::format` semantics (`{}`, `{:.N}`, `{:.Nf}`, `{{`, `}}`).
pub(crate) fn parse_format_spec(template: &str, arg_tys: &[HirTy]) -> FormatSpec {
    let bytes = template.as_bytes();
    let mut parts = Vec::new();
    let mut lit_buf = String::new();
    let mut byte_pos = 0usize;
    let mut arg_index = 0usize;

    let flush_lit = |buf: &mut String, out: &mut Vec<FormatPart>| {
        if !buf.is_empty() {
            out.push(FormatPart::Literal(Arc::from(buf.as_str())));
            buf.clear();
        }
    };

    while let Some(offset) = template[byte_pos..].find(['{', '}']) {
        let brace = byte_pos + offset;
        lit_buf.push_str(&template[byte_pos..brace]);
        if bytes[brace] == b'{' {
            if bytes.get(brace + 1) == Some(&b'{') {
                lit_buf.push('{');
                byte_pos = brace + 2;
                continue;
            }
            let Some(close_off) = template[brace..].find('}') else {
                lit_buf.push_str(&template[brace..]);
                byte_pos = template.len();
                break;
            };
            let close = brace + close_off;
            let spec_str = &template[brace + 1..close];
            let spec = animatix_core::format::FormatArgSpec::parse_placeholder(spec_str)
                .unwrap_or_default();
            if arg_index < arg_tys.len() {
                flush_lit(&mut lit_buf, &mut parts);
                parts.push(FormatPart::Arg {
                    arg_idx: arg_index as u16,
                    ty: arg_tys[arg_index],
                    spec,
                });
                arg_index += 1;
            } else {
                lit_buf.push_str(&template[brace..=close]);
            }
            byte_pos = close + 1;
        } else {
            lit_buf.push('}');
            byte_pos = if bytes.get(brace + 1) == Some(&b'}') {
                brace + 2
            } else {
                brace + 1
            };
        }
    }
    lit_buf.push_str(&template[byte_pos..]);
    flush_lit(&mut lit_buf, &mut parts);
    FormatSpec { parts }
}
