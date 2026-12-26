//! Closed-form HIR lowering for pure multi-argument math, geometry, curve, and physics builtins.
//!
//! Every lowering helper here matches `crate::timeline::eval_shared::builtins` semantics
//! (including zero-span, zero-vector, `ramp <= 0`, `max_len <= 0`, and total-internal-reflection
//! guards) while keeping all expressions on the static Dual-Rail F-register / Batch4 SIMD path.

use animatix_core::builtins::scalar::ScalarOp;

use super::super::hir::{
    ExprId, HirBinaryOp, HirConst, HirExpr, HirStmt, HirTernaryOp, HirTy, HirUnaryOp,
};
use super::{CompileError, Lowerer};

impl<'a> Lowerer<'a> {
    pub(super) fn try_lower_math_curve_phys_builtin(
        &mut self,
        bare_name: &str,
        args: &[ExprId],
    ) -> Result<Option<ExprId>, CompileError> {
        match bare_name {
            "remap" => self.lower_remap(bare_name, args, false).map(Some),
            "remap_clamped" => self.lower_remap(bare_name, args, true).map(Some),
            "rotate_vec2" => self.lower_rotate_vec2(args).map(Some),
            "reflect" => self.lower_reflect(args).map(Some),
            "project" => self.lower_project(args).map(Some),
            "angle_between" => self.lower_angle_between(args).map(Some),
            "phys::damp" => self.lower_phys_damp(args).map(Some),
            "phys::clamp_length" => self.lower_phys_clamp_length(args).map(Some),
            "phys::from_polar" => self.lower_phys_from_polar(args).map(Some),
            "phys::from_spherical" => self.lower_phys_from_spherical(args).map(Some),
            "phys::refract" => self.lower_phys_refract(args).map(Some),
            "phys::rotate_vec3" => self.lower_phys_rotate_vec3(args).map(Some),
            "curve::bezier2" => self.lower_curve_bezier2(args).map(Some),
            "curve::bezier3" => self.lower_curve_bezier3(args).map(Some),
            "curve::catmull_rom" => self.lower_curve_catmull_rom(args).map(Some),
            "curve::smooth_pulse" => self.lower_curve_smooth_pulse(args).map(Some),
            _ => Ok(None),
        }
    }

    fn bind_temp_expr(&mut self, prefix: &str, expr_id: ExprId) -> ExprId {
        if matches!(self.module.expr(expr_id).expr, HirExpr::Const(_) | HirExpr::LoadSlot(_)) {
            return expr_id;
        }
        let ty = self.module.expr(expr_id).ty;
        let slot = self.module.push_slot(
            format!("__{prefix}_{}", self.module.slots.len()),
            ty,
            false,
            false,
        );
        let store = self.module.push_stmt(HirStmt::StoreSlot {
            slot,
            value: expr_id,
        });
        self.pending_stmts.push(store);
        self.module.push_expr(HirExpr::LoadSlot(slot), ty)
    }

    #[inline]
    fn scalar_lit(&mut self, v: f64) -> ExprId {
        self.module.push_expr(HirExpr::Const(HirConst::Scalar(v)), HirTy::Scalar)
    }

    fn zero_vec_of(&mut self, ty: HirTy) -> ExprId {
        let z = self.scalar_lit(0.0);
        let items = vec![z; ty.f_width() as usize];
        self.module.push_expr(HirExpr::MakeVec(items), ty)
    }

    #[inline]
    fn push_un(&mut self, op: HirUnaryOp, arg: ExprId, ty: HirTy) -> ExprId {
        self.module.push_expr(HirExpr::Unary { op, arg }, ty)
    }

    #[inline]
    fn push_bin(&mut self, op: HirBinaryOp, lhs: ExprId, rhs: ExprId, ty: HirTy) -> ExprId {
        self.module.push_expr(HirExpr::Binary { op, lhs, rhs }, ty)
    }

    #[inline]
    fn push_sel(&mut self, cond: ExprId, yes: ExprId, no: ExprId, ty: HirTy) -> ExprId {
        self.module.push_expr(
            HirExpr::Ternary {
                op: HirTernaryOp::Select,
                a: cond,
                b: yes,
                c: no,
            },
            ty,
        )
    }

    fn expect_arity(name: &str, args: &[ExprId], expected: usize) -> Result<(), CompileError> {
        if args.len() != expected {
            return Err(CompileError::InvalidArity {
                name: name.to_string(),
                expected: expected.to_string(),
                actual: args.len(),
            });
        }
        Ok(())
    }

    fn expect_all_scalars(&self, name: &str, args: &[ExprId]) -> Result<(), CompileError> {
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
        Ok(())
    }

    fn expect_matching_vec2_or_vec3(
        &self,
        name: &str,
        a: ExprId,
        b: ExprId,
    ) -> Result<HirTy, CompileError> {
        let (ta, tb) = (self.module.expr(a).ty, self.module.expr(b).ty);
        if ta == tb && matches!(ta, HirTy::Vec2 | HirTy::Vec3) {
            Ok(ta)
        } else {
            Err(CompileError::TypeMismatch {
                context: format!("call to `{name}`"),
                expected: "two Vec2 or two Vec3 values".to_string(),
                actual: format!("({ta:?}, {tb:?})"),
            })
        }
    }

    fn extract_lane(&mut self, expr: ExprId, ty: HirTy, lane: u8) -> ExprId {
        if ty == HirTy::Scalar {
            expr
        } else {
            self.module.push_expr(HirExpr::Extract { vec: expr, lane }, HirTy::Scalar)
        }
    }

    fn pack_lanes(&mut self, lanes: Vec<ExprId>, ty: HirTy) -> ExprId {
        if ty == HirTy::Scalar {
            lanes[0]
        } else {
            self.module.push_expr(HirExpr::MakeVec(lanes), ty)
        }
    }

    fn lower_remap(
        &mut self,
        name: &str,
        args: &[ExprId],
        clamped: bool,
    ) -> Result<ExprId, CompileError> {
        Self::expect_arity(name, args, 5)?;
        self.expect_all_scalars(name, args)?;
        let x = self.bind_temp_expr("remap_x", args[0]);
        let in_lo = self.bind_temp_expr("remap_ilo", args[1]);
        let in_hi = self.bind_temp_expr("remap_ihi", args[2]);
        let out_lo = self.bind_temp_expr("remap_olo", args[3]);
        let out_hi = self.bind_temp_expr("remap_ohi", args[4]);

        let span_raw = self.push_bin(HirBinaryOp::Sub, in_hi, in_lo, HirTy::Scalar);
        let span = self.bind_temp_expr("remap_span", span_raw);
        let zero = self.scalar_lit(0.0);
        let is_zero = self.push_bin(HirBinaryOp::Eq, span, zero, HirTy::Bool);

        let num = self.push_bin(HirBinaryOp::Sub, x, in_lo, HirTy::Scalar);
        let mut t = self.push_bin(HirBinaryOp::Div, num, span, HirTy::Scalar);
        if clamped {
            let lo = self.scalar_lit(0.0);
            let hi = self.scalar_lit(1.0);
            t = self.module.push_expr(
                HirExpr::Ternary {
                    op: HirTernaryOp::Clamp,
                    a: t,
                    b: lo,
                    c: hi,
                },
                HirTy::Scalar,
            );
        }
        let out_span = self.push_bin(HirBinaryOp::Sub, out_hi, out_lo, HirTy::Scalar);
        let scaled = self.push_bin(HirBinaryOp::Mul, out_span, t, HirTy::Scalar);
        let mapped = self.push_bin(HirBinaryOp::Add, out_lo, scaled, HirTy::Scalar);
        Ok(self.push_sel(is_zero, out_lo, mapped, HirTy::Scalar))
    }

    fn lower_rotate_vec2(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("rotate_vec2", args, 2)?;
        let (tv, ta) = (self.module.expr(args[0]).ty, self.module.expr(args[1]).ty);
        if tv != HirTy::Vec2 || ta != HirTy::Scalar {
            return Err(CompileError::TypeMismatch {
                context: "call to `rotate_vec2`".to_string(),
                expected: "(Vec2, Scalar)".to_string(),
                actual: format!("({tv:?}, {ta:?})"),
            });
        }
        let v = self.bind_temp_expr("rot2_v", args[0]);
        let angle = self.bind_temp_expr("rot2_a", args[1]);
        let x = self.extract_lane(v, HirTy::Vec2, 0);
        let y = self.extract_lane(v, HirTy::Vec2, 1);
        let s_raw = self.push_un(HirUnaryOp::Scalar(ScalarOp::Sin), angle, HirTy::Scalar);
        let c_raw = self.push_un(HirUnaryOp::Scalar(ScalarOp::Cos), angle, HirTy::Scalar);
        let s = self.bind_temp_expr("rot2_s", s_raw);
        let c = self.bind_temp_expr("rot2_c", c_raw);

        let xc = self.push_bin(HirBinaryOp::Mul, x, c, HirTy::Scalar);
        let ys = self.push_bin(HirBinaryOp::Mul, y, s, HirTy::Scalar);
        let xs = self.push_bin(HirBinaryOp::Mul, x, s, HirTy::Scalar);
        let yc = self.push_bin(HirBinaryOp::Mul, y, c, HirTy::Scalar);
        let rx = self.push_bin(HirBinaryOp::Sub, xc, ys, HirTy::Scalar);
        let ry = self.push_bin(HirBinaryOp::Add, xs, yc, HirTy::Scalar);
        Ok(self.module.push_expr(HirExpr::MakeVec(vec![rx, ry]), HirTy::Vec2))
    }

    fn lower_reflect(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("reflect", args, 2)?;
        let ty = self.expect_matching_vec2_or_vec3("reflect", args[0], args[1])?;
        let v = self.bind_temp_expr("refl_v", args[0]);
        let n = self.bind_temp_expr("refl_n", args[1]);
        let nn_raw = self.push_bin(HirBinaryOp::Dot, n, n, HirTy::Scalar);
        let nn = self.bind_temp_expr("refl_nn", nn_raw);
        let zero = self.scalar_lit(0.0);
        let is_zero = self.push_bin(HirBinaryOp::Eq, nn, zero, HirTy::Bool);

        let vn = self.push_bin(HirBinaryOp::Dot, v, n, HirTy::Scalar);
        let two = self.scalar_lit(2.0);
        let two_vn = self.push_bin(HirBinaryOp::Mul, two, vn, HirTy::Scalar);
        let k = self.push_bin(HirBinaryOp::Div, two_vn, nn, HirTy::Scalar);
        let kn = self.push_bin(HirBinaryOp::VecScale, n, k, ty);
        let reflected = self.push_bin(HirBinaryOp::Sub, v, kn, ty);
        Ok(self.push_sel(is_zero, v, reflected, ty))
    }

    fn lower_project(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("project", args, 2)?;
        let ty = self.expect_matching_vec2_or_vec3("project", args[0], args[1])?;
        let a = self.bind_temp_expr("proj_a", args[0]);
        let b = self.bind_temp_expr("proj_b", args[1]);
        let bb_raw = self.push_bin(HirBinaryOp::Dot, b, b, HirTy::Scalar);
        let bb = self.bind_temp_expr("proj_bb", bb_raw);
        let zero = self.scalar_lit(0.0);
        let is_zero = self.push_bin(HirBinaryOp::Eq, bb, zero, HirTy::Bool);

        let ab = self.push_bin(HirBinaryOp::Dot, a, b, HirTy::Scalar);
        let k = self.push_bin(HirBinaryOp::Div, ab, bb, HirTy::Scalar);
        let projected = self.push_bin(HirBinaryOp::VecScale, b, k, ty);
        let zvec = self.zero_vec_of(ty);
        Ok(self.push_sel(is_zero, zvec, projected, ty))
    }

    fn lower_angle_between(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("angle_between", args, 2)?;
        let _ty = self.expect_matching_vec2_or_vec3("angle_between", args[0], args[1])?;
        let a = self.bind_temp_expr("ang_a", args[0]);
        let b = self.bind_temp_expr("ang_b", args[1]);
        let la = self.push_un(HirUnaryOp::VecLen, a, HirTy::Scalar);
        let lb = self.push_un(HirUnaryOp::VecLen, b, HirTy::Scalar);
        let denom_raw = self.push_bin(HirBinaryOp::Mul, la, lb, HirTy::Scalar);
        let denom = self.bind_temp_expr("ang_den", denom_raw);
        let zero = self.scalar_lit(0.0);
        let is_zero = self.push_bin(HirBinaryOp::Eq, denom, zero, HirTy::Bool);

        let ab = self.push_bin(HirBinaryOp::Dot, a, b, HirTy::Scalar);
        let ratio = self.push_bin(HirBinaryOp::Div, ab, denom, HirTy::Scalar);
        let neg_one = self.scalar_lit(-1.0);
        let pos_one = self.scalar_lit(1.0);
        let cos_t = self.module.push_expr(
            HirExpr::Ternary {
                op: HirTernaryOp::Clamp,
                a: ratio,
                b: neg_one,
                c: pos_one,
            },
            HirTy::Scalar,
        );
        let ang = self.push_un(HirUnaryOp::Scalar(ScalarOp::Acos), cos_t, HirTy::Scalar);
        let z_out = self.scalar_lit(0.0);
        Ok(self.push_sel(is_zero, z_out, ang, HirTy::Scalar))
    }

    fn lower_phys_damp(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("phys::damp", args, 4)?;
        let (t0, t1, t2, t3) = (
            self.module.expr(args[0]).ty,
            self.module.expr(args[1]).ty,
            self.module.expr(args[2]).ty,
            self.module.expr(args[3]).ty,
        );
        if t0 != t1
            || !(t0 == HirTy::Scalar || t0.is_vec())
            || t2 != HirTy::Scalar
            || t3 != HirTy::Scalar
        {
            return Err(CompileError::TypeMismatch {
                context: "call to `phys::damp`".to_string(),
                expected: "(T, T, Scalar, Scalar) where T is Scalar or Vector".to_string(),
                actual: format!("({t0:?}, {t1:?}, {t2:?}, {t3:?})"),
            });
        }
        let cur = self.bind_temp_expr("damp_cur", args[0]);
        let target = self.bind_temp_expr("damp_tgt", args[1]);
        let lambda = self.bind_temp_expr("damp_lam", args[2]);
        let dt = self.bind_temp_expr("damp_dt", args[3]);

        let prod = self.push_bin(HirBinaryOp::Mul, lambda, dt, HirTy::Scalar);
        let neg_prod = self.push_un(HirUnaryOp::Neg, prod, HirTy::Scalar);
        let decay = self.push_un(HirUnaryOp::Scalar(ScalarOp::Exp), neg_prod, HirTy::Scalar);
        let one = self.scalar_lit(1.0);
        let alpha = self.push_bin(HirBinaryOp::Sub, one, decay, HirTy::Scalar);
        Ok(self.module.push_expr(
            HirExpr::Ternary {
                op: HirTernaryOp::Lerp,
                a: cur,
                b: target,
                c: alpha,
            },
            t0,
        ))
    }

    fn lower_phys_clamp_length(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("phys::clamp_length", args, 2)?;
        let (tv, tm) = (self.module.expr(args[0]).ty, self.module.expr(args[1]).ty);
        if !matches!(tv, HirTy::Vec2 | HirTy::Vec3) || tm != HirTy::Scalar {
            return Err(CompileError::TypeMismatch {
                context: "call to `phys::clamp_length`".to_string(),
                expected: "(Vec2 | Vec3, Scalar)".to_string(),
                actual: format!("({tv:?}, {tm:?})"),
            });
        }
        let v = self.bind_temp_expr("clen_v", args[0]);
        let max_len = self.bind_temp_expr("clen_max", args[1]);
        let len_raw = self.push_un(HirUnaryOp::VecLen, v, HirTy::Scalar);
        let len = self.bind_temp_expr("clen_len", len_raw);

        let zero = self.scalar_lit(0.0);
        let non_pos = self.push_bin(HirBinaryOp::Lte, max_len, zero, HirTy::Bool);
        let gt_max = self.push_bin(HirBinaryOp::Gt, len, max_len, HirTy::Bool);
        let gt_zero = self.push_bin(HirBinaryOp::Gt, len, zero, HirTy::Bool);
        let need_scale = self.push_bin(HirBinaryOp::And, gt_max, gt_zero, HirTy::Bool);

        let scale = self.push_bin(HirBinaryOp::Div, max_len, len, HirTy::Scalar);
        let scaled = self.push_bin(HirBinaryOp::VecScale, v, scale, tv);
        let clamped = self.push_sel(need_scale, scaled, v, tv);
        let zvec = self.zero_vec_of(tv);
        Ok(self.push_sel(non_pos, zvec, clamped, tv))
    }

    fn lower_phys_from_polar(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("phys::from_polar", args, 2)?;
        self.expect_all_scalars("phys::from_polar", args)?;
        let r = self.bind_temp_expr("pol_r", args[0]);
        let angle = self.bind_temp_expr("pol_a", args[1]);
        let c = self.push_un(HirUnaryOp::Scalar(ScalarOp::Cos), angle, HirTy::Scalar);
        let s = self.push_un(HirUnaryOp::Scalar(ScalarOp::Sin), angle, HirTy::Scalar);
        let x = self.push_bin(HirBinaryOp::Mul, r, c, HirTy::Scalar);
        let y = self.push_bin(HirBinaryOp::Mul, r, s, HirTy::Scalar);
        Ok(self.module.push_expr(HirExpr::MakeVec(vec![x, y]), HirTy::Vec2))
    }

    fn lower_phys_from_spherical(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("phys::from_spherical", args, 3)?;
        self.expect_all_scalars("phys::from_spherical", args)?;
        let r = self.bind_temp_expr("sph_r", args[0]);
        let theta = self.bind_temp_expr("sph_th", args[1]);
        let phi = self.bind_temp_expr("sph_ph", args[2]);

        let sp = self.push_un(HirUnaryOp::Scalar(ScalarOp::Sin), phi, HirTy::Scalar);
        let cp = self.push_un(HirUnaryOp::Scalar(ScalarOp::Cos), phi, HirTy::Scalar);
        let st = self.push_un(HirUnaryOp::Scalar(ScalarOp::Sin), theta, HirTy::Scalar);
        let ct = self.push_un(HirUnaryOp::Scalar(ScalarOp::Cos), theta, HirTy::Scalar);
        let rsp_raw = self.push_bin(HirBinaryOp::Mul, r, sp, HirTy::Scalar);
        let rsp = self.bind_temp_expr("sph_rsp", rsp_raw);

        let x = self.push_bin(HirBinaryOp::Mul, rsp, ct, HirTy::Scalar);
        let y = self.push_bin(HirBinaryOp::Mul, r, cp, HirTy::Scalar);
        let z = self.push_bin(HirBinaryOp::Mul, rsp, st, HirTy::Scalar);
        Ok(self.module.push_expr(HirExpr::MakeVec(vec![x, y, z]), HirTy::Vec3))
    }

    fn lower_phys_refract(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("phys::refract", args, 3)?;
        let ty = self.expect_matching_vec2_or_vec3("phys::refract", args[0], args[1])?;
        let t_eta = self.module.expr(args[2]).ty;
        if t_eta != HirTy::Scalar {
            return Err(CompileError::TypeMismatch {
                context: "call to `phys::refract`".to_string(),
                expected: "Scalar eta".to_string(),
                actual: format!("{t_eta:?}"),
            });
        }
        let i_vec = self.bind_temp_expr("refr_i", args[0]);
        let n_raw = self.bind_temp_expr("refr_n", args[1]);
        let eta = self.bind_temp_expr("refr_eta", args[2]);

        let n_len_raw = self.push_un(HirUnaryOp::VecLen, n_raw, HirTy::Scalar);
        let n_len = self.bind_temp_expr("refr_nlen", n_len_raw);
        let nn_raw = self.push_un(HirUnaryOp::VecNorm, n_raw, ty);
        let nn = self.bind_temp_expr("refr_nn", nn_raw);

        let ndoti_raw = self.push_bin(HirBinaryOp::Dot, nn, i_vec, HirTy::Scalar);
        let ndoti = self.bind_temp_expr("refr_ndi", ndoti_raw);
        let one = self.scalar_lit(1.0);
        let ndoti2 = self.push_bin(HirBinaryOp::Mul, ndoti, ndoti, HirTy::Scalar);
        let sin2_i = self.push_bin(HirBinaryOp::Sub, one, ndoti2, HirTy::Scalar);
        let eta2 = self.push_bin(HirBinaryOp::Mul, eta, eta, HirTy::Scalar);
        let eta2_sin2 = self.push_bin(HirBinaryOp::Mul, eta2, sin2_i, HirTy::Scalar);
        let one2 = self.scalar_lit(1.0);
        let k_raw = self.push_bin(HirBinaryOp::Sub, one2, eta2_sin2, HirTy::Scalar);
        let k = self.bind_temp_expr("refr_k", k_raw);

        let zero = self.scalar_lit(0.0);
        let k_pos = self.push_bin(HirBinaryOp::Max, k, zero, HirTy::Scalar);
        let sqrt_k = self.push_un(HirUnaryOp::Scalar(ScalarOp::Sqrt), k_pos, HirTy::Scalar);
        let eta_ndi = self.push_bin(HirBinaryOp::Mul, eta, ndoti, HirTy::Scalar);
        let c = self.push_bin(HirBinaryOp::Add, eta_ndi, sqrt_k, HirTy::Scalar);

        let eta_i = self.push_bin(HirBinaryOp::VecScale, i_vec, eta, ty);
        let c_nn = self.push_bin(HirBinaryOp::VecScale, nn, c, ty);
        let refr = self.push_bin(HirBinaryOp::Sub, eta_i, c_nn, ty);

        let z0 = self.scalar_lit(0.0);
        let n_zero = self.push_bin(HirBinaryOp::Eq, n_len, z0, HirTy::Bool);
        let z1 = self.scalar_lit(0.0);
        let tir = self.push_bin(HirBinaryOp::Lt, k, z1, HirTy::Bool);
        let invalid = self.push_bin(HirBinaryOp::Or, n_zero, tir, HirTy::Bool);
        let zvec = self.zero_vec_of(ty);
        Ok(self.push_sel(invalid, zvec, refr, ty))
    }

    fn lower_phys_rotate_vec3(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("phys::rotate_vec3", args, 3)?;
        let (t0, t1, t2) = (
            self.module.expr(args[0]).ty,
            self.module.expr(args[1]).ty,
            self.module.expr(args[2]).ty,
        );
        if t0 != HirTy::Vec3 || t1 != HirTy::Vec3 || t2 != HirTy::Scalar {
            return Err(CompileError::TypeMismatch {
                context: "call to `phys::rotate_vec3`".to_string(),
                expected: "(Vec3, Vec3, Scalar)".to_string(),
                actual: format!("({t0:?}, {t1:?}, {t2:?})"),
            });
        }
        let v = self.bind_temp_expr("rot3_v", args[0]);
        let axis = self.bind_temp_expr("rot3_ax", args[1]);
        let angle = self.bind_temp_expr("rot3_ang", args[2]);

        let alen_raw = self.push_un(HirUnaryOp::VecLen, axis, HirTy::Scalar);
        let alen = self.bind_temp_expr("rot3_alen", alen_raw);
        let k_raw = self.push_un(HirUnaryOp::VecNorm, axis, HirTy::Vec3);
        let k = self.bind_temp_expr("rot3_k", k_raw);
        let s_raw = self.push_un(HirUnaryOp::Scalar(ScalarOp::Sin), angle, HirTy::Scalar);
        let c_raw = self.push_un(HirUnaryOp::Scalar(ScalarOp::Cos), angle, HirTy::Scalar);
        let s = self.bind_temp_expr("rot3_s", s_raw);
        let c = self.bind_temp_expr("rot3_c", c_raw);

        let kxv = self.push_bin(HirBinaryOp::Cross, k, v, HirTy::Vec3);
        let kv_raw = self.push_bin(HirBinaryOp::Dot, k, v, HirTy::Scalar);
        let kv = self.bind_temp_expr("rot3_kv", kv_raw);
        let one = self.scalar_lit(1.0);
        let omc_raw = self.push_bin(HirBinaryOp::Sub, one, c, HirTy::Scalar);
        let omc = self.bind_temp_expr("rot3_omc", omc_raw);

        // Component-wise `v[i]*c + kxv[i]*s + k[i]*kv*omc` matching `eval_phys_rotate_vec3` order.
        let kxv_bound = self.bind_temp_expr("rot3_kxv", kxv);
        let mut lanes = Vec::with_capacity(3);
        for lane in 0..3 {
            let vi = self.extract_lane(v, HirTy::Vec3, lane);
            let kxvi = self.extract_lane(kxv_bound, HirTy::Vec3, lane);
            let ki = self.extract_lane(k, HirTy::Vec3, lane);
            let t_vc = self.push_bin(HirBinaryOp::Mul, vi, c, HirTy::Scalar);
            let t_ks = self.push_bin(HirBinaryOp::Mul, kxvi, s, HirTy::Scalar);
            let ki_kv = self.push_bin(HirBinaryOp::Mul, ki, kv, HirTy::Scalar);
            let t_ko = self.push_bin(HirBinaryOp::Mul, ki_kv, omc, HirTy::Scalar);
            let sum01 = self.push_bin(HirBinaryOp::Add, t_vc, t_ks, HirTy::Scalar);
            lanes.push(self.push_bin(HirBinaryOp::Add, sum01, t_ko, HirTy::Scalar));
        }
        let rot = self.module.push_expr(HirExpr::MakeVec(lanes), HirTy::Vec3);
        let zero = self.scalar_lit(0.0);
        let is_zero = self.push_bin(HirBinaryOp::Eq, alen, zero, HirTy::Bool);
        Ok(self.push_sel(is_zero, v, rot, HirTy::Vec3))
    }

    fn expect_curve_point_ty(
        &self,
        name: &str,
        points: &[ExprId],
        t_arg: ExprId,
    ) -> Result<HirTy, CompileError> {
        let p_ty = self.module.expr(points[0]).ty;
        let t_ty = self.module.expr(t_arg).ty;
        let valid_pts = matches!(p_ty, HirTy::Scalar | HirTy::Vec2 | HirTy::Vec3)
            && points[1..].iter().all(|&id| self.module.expr(id).ty == p_ty);
        if !valid_pts || t_ty != HirTy::Scalar {
            let actual_tys: Vec<String> = points
                .iter()
                .chain(std::iter::once(&t_arg))
                .map(|&id| format!("{:?}", self.module.expr(id).ty))
                .collect();
            return Err(CompileError::TypeMismatch {
                context: format!("call to `{name}`"),
                expected: "matching Scalar/Vec2/Vec3 control points and Scalar t".to_string(),
                actual: format!("({})", actual_tys.join(", ")),
            });
        }
        Ok(p_ty)
    }

    fn lower_curve_bezier2(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("curve::bezier2", args, 4)?;
        let p_ty = self.expect_curve_point_ty("curve::bezier2", &args[..3], args[3])?;
        let p0 = self.bind_temp_expr("bz2_p0", args[0]);
        let p1 = self.bind_temp_expr("bz2_p1", args[1]);
        let p2 = self.bind_temp_expr("bz2_p2", args[2]);
        let t = self.bind_temp_expr("bz2_t", args[3]);

        let one = self.scalar_lit(1.0);
        let u_raw = self.push_bin(HirBinaryOp::Sub, one, t, HirTy::Scalar);
        let u = self.bind_temp_expr("bz2_u", u_raw);
        let uu_raw = self.push_bin(HirBinaryOp::Mul, u, u, HirTy::Scalar);
        let uu = self.bind_temp_expr("bz2_uu", uu_raw);
        let two = self.scalar_lit(2.0);
        let two_u = self.push_bin(HirBinaryOp::Mul, two, u, HirTy::Scalar);
        let two_ut_raw = self.push_bin(HirBinaryOp::Mul, two_u, t, HirTy::Scalar);
        let two_ut = self.bind_temp_expr("bz2_2ut", two_ut_raw);
        let tt_raw = self.push_bin(HirBinaryOp::Mul, t, t, HirTy::Scalar);
        let tt = self.bind_temp_expr("bz2_tt", tt_raw);

        let lane_count = p_ty.f_width() as u8;
        let mut lanes = Vec::with_capacity(lane_count as usize);
        for lane in 0..lane_count {
            let a = self.extract_lane(p0, p_ty, lane);
            let b = self.extract_lane(p1, p_ty, lane);
            let c = self.extract_lane(p2, p_ty, lane);
            let t0 = self.push_bin(HirBinaryOp::Mul, uu, a, HirTy::Scalar);
            let t1 = self.push_bin(HirBinaryOp::Mul, two_ut, b, HirTy::Scalar);
            let t2 = self.push_bin(HirBinaryOp::Mul, tt, c, HirTy::Scalar);
            let s01 = self.push_bin(HirBinaryOp::Add, t0, t1, HirTy::Scalar);
            lanes.push(self.push_bin(HirBinaryOp::Add, s01, t2, HirTy::Scalar));
        }
        Ok(self.pack_lanes(lanes, p_ty))
    }

    fn lower_curve_bezier3(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("curve::bezier3", args, 5)?;
        let p_ty = self.expect_curve_point_ty("curve::bezier3", &args[..4], args[4])?;
        let p0 = self.bind_temp_expr("bz3_p0", args[0]);
        let p1 = self.bind_temp_expr("bz3_p1", args[1]);
        let p2 = self.bind_temp_expr("bz3_p2", args[2]);
        let p3 = self.bind_temp_expr("bz3_p3", args[3]);
        let t = self.bind_temp_expr("bz3_t", args[4]);

        let one = self.scalar_lit(1.0);
        let u_raw = self.push_bin(HirBinaryOp::Sub, one, t, HirTy::Scalar);
        let u = self.bind_temp_expr("bz3_u", u_raw);
        let u2_raw = self.push_bin(HirBinaryOp::Mul, u, u, HirTy::Scalar);
        let u2 = self.bind_temp_expr("bz3_u2", u2_raw);
        let t2_raw = self.push_bin(HirBinaryOp::Mul, t, t, HirTy::Scalar);
        let t2 = self.bind_temp_expr("bz3_t2", t2_raw);

        let w0_raw = self.push_bin(HirBinaryOp::Mul, u2, u, HirTy::Scalar);
        let w0 = self.bind_temp_expr("bz3_w0", w0_raw);
        let three1 = self.scalar_lit(3.0);
        let three_u2 = self.push_bin(HirBinaryOp::Mul, three1, u2, HirTy::Scalar);
        let w1_raw = self.push_bin(HirBinaryOp::Mul, three_u2, t, HirTy::Scalar);
        let w1 = self.bind_temp_expr("bz3_w1", w1_raw);
        let three2 = self.scalar_lit(3.0);
        let three_u = self.push_bin(HirBinaryOp::Mul, three2, u, HirTy::Scalar);
        let w2_raw = self.push_bin(HirBinaryOp::Mul, three_u, t2, HirTy::Scalar);
        let w2 = self.bind_temp_expr("bz3_w2", w2_raw);
        let w3_raw = self.push_bin(HirBinaryOp::Mul, t2, t, HirTy::Scalar);
        let w3 = self.bind_temp_expr("bz3_w3", w3_raw);

        let lane_count = p_ty.f_width() as u8;
        let mut lanes = Vec::with_capacity(lane_count as usize);
        for lane in 0..lane_count {
            let a = self.extract_lane(p0, p_ty, lane);
            let b = self.extract_lane(p1, p_ty, lane);
            let c = self.extract_lane(p2, p_ty, lane);
            let d = self.extract_lane(p3, p_ty, lane);
            let m0 = self.push_bin(HirBinaryOp::Mul, w0, a, HirTy::Scalar);
            let m1 = self.push_bin(HirBinaryOp::Mul, w1, b, HirTy::Scalar);
            let m2 = self.push_bin(HirBinaryOp::Mul, w2, c, HirTy::Scalar);
            let m3 = self.push_bin(HirBinaryOp::Mul, w3, d, HirTy::Scalar);
            let s01 = self.push_bin(HirBinaryOp::Add, m0, m1, HirTy::Scalar);
            let s012 = self.push_bin(HirBinaryOp::Add, s01, m2, HirTy::Scalar);
            lanes.push(self.push_bin(HirBinaryOp::Add, s012, m3, HirTy::Scalar));
        }
        Ok(self.pack_lanes(lanes, p_ty))
    }

    fn lower_curve_catmull_rom(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("curve::catmull_rom", args, 5)?;
        let p_ty = self.expect_curve_point_ty("curve::catmull_rom", &args[..4], args[4])?;
        let p0 = self.bind_temp_expr("cr_p0", args[0]);
        let p1 = self.bind_temp_expr("cr_p1", args[1]);
        let p2 = self.bind_temp_expr("cr_p2", args[2]);
        let p3 = self.bind_temp_expr("cr_p3", args[3]);
        let t = self.bind_temp_expr("cr_t", args[4]);

        let t2_raw = self.push_bin(HirBinaryOp::Mul, t, t, HirTy::Scalar);
        let t2 = self.bind_temp_expr("cr_t2", t2_raw);
        let t3_raw = self.push_bin(HirBinaryOp::Mul, t2, t, HirTy::Scalar);
        let t3 = self.bind_temp_expr("cr_t3", t3_raw);

        // Component-wise `0.5 * ((2*p1) + (-p0+p2)*t + (2*p0 - 5*p1 + 4*p2 - p3)*t2 + (-p0 + 3*p1 - 3*p2 + p3)*t3)`
        // matching `catmull_rom_scalar` operation order bit-for-bit.
        let lane_count = p_ty.f_width() as u8;
        let mut lanes = Vec::with_capacity(lane_count as usize);
        for lane in 0..lane_count {
            let a = self.extract_lane(p0, p_ty, lane);
            let b = self.extract_lane(p1, p_ty, lane);
            let c = self.extract_lane(p2, p_ty, lane);
            let d = self.extract_lane(p3, p_ty, lane);

            let two0 = self.scalar_lit(2.0);
            let term0 = self.push_bin(HirBinaryOp::Mul, two0, b, HirTy::Scalar);

            let neg_a1 = self.push_un(HirUnaryOp::Neg, a, HirTy::Scalar);
            let c1 = self.push_bin(HirBinaryOp::Add, neg_a1, c, HirTy::Scalar);
            let term1 = self.push_bin(HirBinaryOp::Mul, c1, t, HirTy::Scalar);

            let two2 = self.scalar_lit(2.0);
            let five = self.scalar_lit(5.0);
            let four = self.scalar_lit(4.0);
            let two_a = self.push_bin(HirBinaryOp::Mul, two2, a, HirTy::Scalar);
            let five_b = self.push_bin(HirBinaryOp::Mul, five, b, HirTy::Scalar);
            let four_c = self.push_bin(HirBinaryOp::Mul, four, c, HirTy::Scalar);
            let c2_0 = self.push_bin(HirBinaryOp::Sub, two_a, five_b, HirTy::Scalar);
            let c2_1 = self.push_bin(HirBinaryOp::Add, c2_0, four_c, HirTy::Scalar);
            let c2 = self.push_bin(HirBinaryOp::Sub, c2_1, d, HirTy::Scalar);
            let term2 = self.push_bin(HirBinaryOp::Mul, c2, t2, HirTy::Scalar);

            let neg_a3 = self.push_un(HirUnaryOp::Neg, a, HirTy::Scalar);
            let three1 = self.scalar_lit(3.0);
            let three2 = self.scalar_lit(3.0);
            let three_b = self.push_bin(HirBinaryOp::Mul, three1, b, HirTy::Scalar);
            let three_c = self.push_bin(HirBinaryOp::Mul, three2, c, HirTy::Scalar);
            let c3_0 = self.push_bin(HirBinaryOp::Add, neg_a3, three_b, HirTy::Scalar);
            let c3_1 = self.push_bin(HirBinaryOp::Sub, c3_0, three_c, HirTy::Scalar);
            let c3 = self.push_bin(HirBinaryOp::Add, c3_1, d, HirTy::Scalar);
            let term3 = self.push_bin(HirBinaryOp::Mul, c3, t3, HirTy::Scalar);

            let s01 = self.push_bin(HirBinaryOp::Add, term0, term1, HirTy::Scalar);
            let s012 = self.push_bin(HirBinaryOp::Add, s01, term2, HirTy::Scalar);
            let s0123 = self.push_bin(HirBinaryOp::Add, s012, term3, HirTy::Scalar);
            let half = self.scalar_lit(0.5);
            lanes.push(self.push_bin(HirBinaryOp::Mul, half, s0123, HirTy::Scalar));
        }
        Ok(self.pack_lanes(lanes, p_ty))
    }

    fn lower_curve_smooth_pulse(&mut self, args: &[ExprId]) -> Result<ExprId, CompileError> {
        Self::expect_arity("curve::smooth_pulse", args, 4)?;
        self.expect_all_scalars("curve::smooth_pulse", args)?;
        let t0 = self.bind_temp_expr("sp_t0", args[0]);
        let t1 = self.bind_temp_expr("sp_t1", args[1]);
        let ramp = self.bind_temp_expr("sp_rmp", args[2]);
        let x = self.bind_temp_expr("sp_x", args[3]);

        let zero = self.scalar_lit(0.0);
        let non_pos_ramp = self.push_bin(HirBinaryOp::Lte, ramp, zero, HirTy::Bool);
        let ge_t0 = self.push_bin(HirBinaryOp::Gte, x, t0, HirTy::Bool);
        let le_t1 = self.push_bin(HirBinaryOp::Lte, x, t1, HirTy::Bool);
        let in_box = self.push_bin(HirBinaryOp::And, ge_t0, le_t1, HirTy::Bool);
        let one = self.scalar_lit(1.0);
        let z_hard = self.scalar_lit(0.0);
        let hard = self.push_sel(in_box, one, z_hard, HirTy::Scalar);

        let t0_hi = self.push_bin(HirBinaryOp::Add, t0, ramp, HirTy::Scalar);
        let t1_lo = self.push_bin(HirBinaryOp::Sub, t1, ramp, HirTy::Scalar);
        let rise = self.module.push_expr(
            HirExpr::Ternary {
                op: HirTernaryOp::Scalar(ScalarOp::Smoothstep),
                a: t0,
                b: t0_hi,
                c: x,
            },
            HirTy::Scalar,
        );
        let fall = self.module.push_expr(
            HirExpr::Ternary {
                op: HirTernaryOp::Scalar(ScalarOp::Smoothstep),
                a: t1_lo,
                b: t1,
                c: x,
            },
            HirTy::Scalar,
        );
        let diff = self.push_bin(HirBinaryOp::Sub, rise, fall, HirTy::Scalar);
        let c_lo = self.scalar_lit(0.0);
        let c_hi = self.scalar_lit(1.0);
        let soft = self.module.push_expr(
            HirExpr::Ternary {
                op: HirTernaryOp::Clamp,
                a: diff,
                b: c_lo,
                c: c_hi,
            },
            HirTy::Scalar,
        );
        Ok(self.push_sel(non_pos_ramp, hard, soft, HirTy::Scalar))
    }
}
