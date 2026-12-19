//! Static overload resolution for builtins and compile-time `format()` parsing.

use std::sync::Arc;

use animatix_syntax::ast::CallArgument;

use super::super::hir::{
    ExprId, FormatPart, FormatSpec, HirBinaryOp, HirConst, HirExpr, HirTernaryOp, HirTy, HirUnaryOp,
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
            "asin" => HirUnaryOp::Asin,
            "acos" => HirUnaryOp::Acos,
            "atan" => HirUnaryOp::Atan,
            "sinh" => HirUnaryOp::Sinh,
            "cosh" => HirUnaryOp::Cosh,
            "tanh" => HirUnaryOp::Tanh,
            "sqrt" => HirUnaryOp::Sqrt,
            "cbrt" => HirUnaryOp::Cbrt,
            "exp" => HirUnaryOp::Exp,
            "ln" | "log" => HirUnaryOp::Ln,
            "log2" => HirUnaryOp::Log2,
            "log10" => HirUnaryOp::Log10,
            "abs" => HirUnaryOp::Abs,
            "floor" => HirUnaryOp::Floor,
            "ceil" => HirUnaryOp::Ceil,
            "round" => HirUnaryOp::Round,
            "signum" | "sign" => HirUnaryOp::Signum,
            "fract" => HirUnaryOp::Fract,
            "deg" => HirUnaryOp::Deg,
            "rad" => HirUnaryOp::Rad,
            "seeded_rand" => HirUnaryOp::SeededRand,
            "factorial" => HirUnaryOp::Factorial,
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
            "hypot" => HirBinaryOp::Hypot,
            "step" => HirBinaryOp::Step,
            "atan2" => HirBinaryOp::Atan2,
            "seeded_noise" => HirBinaryOp::SeededNoise,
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
            "smoothstep" => HirTernaryOp::Smoothstep,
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
            HirTernaryOp::Smoothstep
                if ta == HirTy::Scalar && tb == HirTy::Scalar && tc == HirTy::Scalar =>
            {
                HirTy::Scalar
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
            "sum" => {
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
            "curve_at" => {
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
            "curve_smooth" => {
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
