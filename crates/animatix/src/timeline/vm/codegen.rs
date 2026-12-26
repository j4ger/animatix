//! HIR-to-VM code generator producing 8-byte [`Instr`] streams and [`CompiledProgram`].

use std::collections::HashMap;
use std::sync::Arc;

use crate::timeline::compiler::CompileError;
use crate::timeline::compiler::hir::{
    ExprId, HirBinaryOp, HirConst, HirExpr, HirModule, HirStmt, HirTernaryOp, HirTy, HirUnaryOp,
    RangeKind, SlotId, StmtId,
};

use super::isa::{
    ArgReg, CompiledProgram, FormatCall, HostCallDesc, Instr, ObjVal, Opcode, SlotLocation,
};

/// Compile an optimized [`HirModule`] into an 8-byte Dual-Rail [`CompiledProgram`].
pub fn compile_hir_to_vm(module: &HirModule) -> Result<CompiledProgram, CompileError> {
    let mut cg = Codegen::new(module)?;
    cg.emit_stmts(&module.body)?;

    let (output_slot, output_ty) = if let Some(out_id) = module.output {
        let ty = module.expr(out_id).ty;
        if ty == HirTy::Unit {
            (None, HirTy::Unit)
        } else {
            let reg = cg.emit_expr(out_id)?;
            (Some(reg), ty)
        }
    } else if let Some(ret_reg) = cg.return_reg {
        (Some(ret_reg), cg.return_ty)
    } else {
        (None, HirTy::Unit)
    };

    let has_control_flow = cg.has_jumps || cg.has_return;
    let supports_batch4 = cg.o_next == 0 && !has_control_flow && !cg.has_side_effects;

    Ok(CompiledProgram {
        code: cg.code,
        f_consts: cg.f_consts,
        f_const_inits: cg.f_const_inits,
        o_consts: cg.o_consts,
        series: module.series.clone(),
        host_reads: module.host_reads.clone(),
        host_writes: module.host_writes.clone(),
        host_calls: cg.host_calls,
        format_specs: module.format_specs.clone(),
        format_calls: cg.format_calls,
        f_reg_count: cg.f_next,
        o_reg_count: cg.o_next,
        param_slots: cg.param_slots,
        state_slots: cg.state_slots,
        output_slot,
        output_ty,
        supports_batch4,
        has_control_flow,
    })
}

struct Codegen<'a> {
    module: &'a HirModule,
    code: Vec<Instr>,
    f_consts: Vec<f64>,
    f_const_map: HashMap<u64, u16>,
    f_const_inits: Vec<(u16, f64)>,
    f_const_reg_map: HashMap<u64, u16>,
    o_consts: Vec<ObjVal>,
    host_calls: Vec<HostCallDesc>,
    format_calls: Vec<FormatCall>,
    slot_regs: Vec<u16>,
    param_slots: Vec<SlotLocation>,
    state_slots: Vec<SlotLocation>,
    f_next: u16,
    o_next: u16,
    expr_cache: HashMap<ExprId, u16>,
    return_reg: Option<u16>,
    return_ty: HirTy,
    has_jumps: bool,
    has_return: bool,
    has_side_effects: bool,
}

impl<'a> Codegen<'a> {
    fn new(module: &'a HirModule) -> Result<Self, CompileError> {
        let mut f_next = 0u16;
        let mut o_next = 0u16;
        let mut slot_regs = Vec::with_capacity(module.slots.len());
        let mut param_slots = Vec::new();
        let mut state_slots = Vec::new();

        for info in &module.slots {
            let reg = if info.ty.is_obj() {
                let r = o_next;
                o_next = o_next
                    .checked_add(1)
                    .ok_or(CompileError::CodegenOverflow("O-rail register limit exceeded"))?;
                r
            } else {
                let r = f_next;
                f_next = f_next
                    .checked_add(info.ty.f_width())
                    .ok_or(CompileError::CodegenOverflow("F-rail register limit exceeded"))?;
                r
            };
            slot_regs.push(reg);
            if info.is_param {
                param_slots.push(SlotLocation {
                    name: info.name.clone(),
                    ty: info.ty,
                    reg,
                });
            }
            if info.is_state {
                state_slots.push(SlotLocation {
                    name: info.name.clone(),
                    ty: info.ty,
                    reg,
                });
            }
        }

        Ok(Self {
            module,
            code: Vec::new(),
            f_consts: Vec::new(),
            f_const_map: HashMap::new(),
            f_const_inits: Vec::new(),
            f_const_reg_map: HashMap::new(),
            o_consts: Vec::new(),
            host_calls: Vec::new(),
            format_calls: Vec::new(),
            slot_regs,
            param_slots,
            state_slots,
            f_next,
            o_next,
            expr_cache: HashMap::new(),
            return_reg: None,
            return_ty: HirTy::Unit,
            has_jumps: false,
            has_return: false,
            has_side_effects: false,
        })
    }

    fn alloc_f(&mut self, width: u16) -> Result<u16, CompileError> {
        let base = self.f_next;
        self.f_next = self
            .f_next
            .checked_add(width)
            .ok_or(CompileError::CodegenOverflow("F-rail register limit exceeded"))?;
        Ok(base)
    }

    fn alloc_o(&mut self) -> Result<u16, CompileError> {
        self.alloc_o_block(1)
    }

    fn alloc_o_block(&mut self, count: u16) -> Result<u16, CompileError> {
        let r = self.o_next;
        self.o_next = self
            .o_next
            .checked_add(count)
            .ok_or(CompileError::CodegenOverflow("O-rail register limit exceeded"))?;
        Ok(r)
    }

    fn cur_pc(&self) -> Result<u16, CompileError> {
        u16::try_from(self.code.len())
            .map_err(|_| CompileError::CodegenOverflow("bytecode length exceeded u16"))
    }

    fn intern_f_const(&mut self, val: f64) -> Result<u16, CompileError> {
        let bits = val.to_bits();
        if let Some(&idx) = self.f_const_map.get(&bits) {
            return Ok(idx);
        }
        let idx = u16::try_from(self.f_consts.len())
            .map_err(|_| CompileError::CodegenOverflow("f_consts table overflow"))?;
        self.f_consts.push(val);
        self.f_const_map.insert(bits, idx);
        Ok(idx)
    }

    fn intern_o_const(&mut self, val: ObjVal) -> Result<u16, CompileError> {
        if let Some(pos) = self.o_consts.iter().position(|existing| existing == &val) {
            return Ok(pos as u16);
        }
        let idx = u16::try_from(self.o_consts.len())
            .map_err(|_| CompileError::CodegenOverflow("o_consts table overflow"))?;
        self.o_consts.push(val);
        Ok(idx)
    }

    fn emit_mov(&mut self, ty: HirTy, dst: u16, src: u16) {
        if dst == src || ty == HirTy::Unit {
            return;
        }
        if ty.is_obj() {
            self.code.push(Instr::new(Opcode::MovO, 0, dst, src, 0));
        } else {
            self.code.push(Instr::new(Opcode::MovF, ty.f_width() as u8, dst, src, 0));
        }
    }

    fn emit_stmts(&mut self, stmts: &[StmtId]) -> Result<(), CompileError> {
        for &sid in stmts {
            self.emit_stmt(sid)?;
        }
        Ok(())
    }

    fn emit_stmt(&mut self, sid: StmtId) -> Result<(), CompileError> {
        match self.module.stmt(sid) {
            HirStmt::StoreSlot { slot, value } => {
                let dst = self.slot_regs[slot.0 as usize];
                let ty = self.module.slot(*slot).ty;
                if ty == HirTy::Scalar
                    && let HirExpr::Ternary {
                        op: HirTernaryOp::MulAdd,
                        a,
                        b,
                        c,
                    } = &self.module.expr(*value).expr
                    && matches!(self.module.expr(*c).expr, HirExpr::LoadSlot(s) if s == *slot)
                {
                    let ra = self.emit_expr(*a)?;
                    let rb = self.emit_expr(*b)?;
                    self.code.push(Instr::new(Opcode::MulAddF, 0, dst, ra, rb));
                    self.expr_cache.clear();
                    return Ok(());
                }
                let src = self.emit_expr(*value)?;
                self.emit_mov(ty, dst, src);
                self.expr_cache.clear();
                Ok(())
            },
            HirStmt::HostWrite { target, value } => {
                self.has_side_effects = true;
                let src = self.emit_expr(*value)?;
                let ty = self.module.expr(*value).ty;
                if ty.is_obj() {
                    self.code.push(Instr::new(Opcode::HostWriteO, 0, target.0, src, 0));
                } else {
                    self.code.push(Instr::new(
                        Opcode::HostWriteF,
                        ty.f_width() as u8,
                        target.0,
                        src,
                        0,
                    ));
                }
                Ok(())
            },
            HirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.has_jumps = true;
                let cond_reg = self.emit_expr(*cond)?;
                self.expr_cache.clear();
                let jz_idx = self.code.len();
                self.code.push(Instr::new(Opcode::JumpIfZero, 0, 0, cond_reg, 0));
                self.emit_stmts(then_body)?;
                self.expr_cache.clear();
                if else_body.is_empty() {
                    let end_pc = self.cur_pc()?;
                    self.code[jz_idx].dst = end_pc;
                } else {
                    let jmp_idx = self.code.len();
                    self.code.push(Instr::new(Opcode::Jump, 0, 0, 0, 0));
                    self.code[jz_idx].dst = self.cur_pc()?;
                    self.emit_stmts(else_body)?;
                    self.expr_cache.clear();
                    self.code[jmp_idx].dst = self.cur_pc()?;
                }
                Ok(())
            },
            HirStmt::ForRange {
                var_slot,
                index_slot,
                kind,
                body,
            } => self.emit_for_range(*var_slot, *index_slot, kind, body),
            HirStmt::ForList {
                var_slot,
                index_slot,
                list,
                body,
            } => self.emit_for_list(*var_slot, *index_slot, *list, body),
            HirStmt::Return(opt) => {
                self.has_jumps = true;
                if let Some(expr_id) = opt {
                    let ty = self.module.expr(*expr_id).ty;
                    let src = self.emit_expr(*expr_id)?;
                    let ret_reg = match self.return_reg {
                        Some(r) => r,
                        None => {
                            let r = if ty.is_obj() {
                                self.alloc_o()?
                            } else {
                                self.alloc_f(ty.f_width())?
                            };
                            self.return_reg = Some(r);
                            self.return_ty = ty;
                            r
                        },
                    };
                    self.emit_mov(ty, ret_reg, src);
                    self.code.push(Instr::new(Opcode::Return, 1, ret_reg, 0, 0));
                } else {
                    self.has_return = true;
                    self.code.push(Instr::new(Opcode::Return, 0, 0, 0, 0));
                }
                self.expr_cache.clear();
                Ok(())
            },
            HirStmt::Expr(expr_id) => {
                let _ = self.emit_expr(*expr_id)?;
                Ok(())
            },
        }
    }

    fn emit_for_range(
        &mut self,
        var_slot: SlotId,
        index_slot: Option<SlotId>,
        kind: &RangeKind,
        body: &[StmtId],
    ) -> Result<(), CompileError> {
        self.has_jumps = true;
        let var_reg = self.slot_regs[var_slot.0 as usize];
        let idx_reg = match index_slot {
            Some(s) => self.slot_regs[s.0 as usize],
            None => self.alloc_f(1)?,
        };
        let zero_c = self.intern_f_const(0.0)?;
        let one_c = self.intern_f_const(1.0)?;
        let one_reg = self.alloc_f(1)?;
        self.code.push(Instr::new(Opcode::LoadFConst, 0, idx_reg, zero_c, 0));
        self.code.push(Instr::new(Opcode::LoadFConst, 0, one_reg, one_c, 0));

        match kind {
            RangeKind::Step { start, end, step } => {
                let s_reg = self.emit_expr(*start)?;
                let e_reg = self.emit_expr(*end)?;
                let st_reg = self.emit_expr(*step)?;
                self.emit_mov(HirTy::Scalar, var_reg, s_reg);
                let zero_reg = self.alloc_f(1)?;
                self.code.push(Instr::new(Opcode::LoadFConst, 0, zero_reg, zero_c, 0));
                let pos_reg = self.alloc_f(1)?;
                let neg_reg = self.alloc_f(1)?;
                self.code.push(Instr::new(Opcode::LtF, 0, pos_reg, zero_reg, st_reg));
                self.code.push(Instr::new(Opcode::LtF, 0, neg_reg, st_reg, zero_reg));
                self.expr_cache.clear();
                let loop_pc = self.cur_pc()?;
                let cond_reg = self.alloc_f(1)?;
                let try_neg_jz = self.code.len();
                self.code.push(Instr::new(Opcode::JumpIfZero, 0, 0, pos_reg, 0));
                self.code.push(Instr::new(Opcode::LtF, 0, cond_reg, var_reg, e_reg));
                let check_cond_jmp = self.code.len();
                self.code.push(Instr::new(Opcode::Jump, 0, 0, 0, 0));
                self.code[try_neg_jz].dst = self.cur_pc()?;
                let zero_step_exit_jz = self.code.len();
                self.code.push(Instr::new(Opcode::JumpIfZero, 0, 0, neg_reg, 0));
                self.code.push(Instr::new(Opcode::LtF, 0, cond_reg, e_reg, var_reg));
                self.code[check_cond_jmp].dst = self.cur_pc()?;
                let exit_jz = self.code.len();
                self.code.push(Instr::new(Opcode::JumpIfZero, 0, 0, cond_reg, 0));
                self.emit_stmts(body)?;
                self.expr_cache.clear();
                self.code.push(Instr::new(Opcode::AddF, 0, var_reg, var_reg, st_reg));
                self.code.push(Instr::new(Opcode::AddF, 0, idx_reg, idx_reg, one_reg));
                self.code.push(Instr::new(Opcode::Jump, 0, loop_pc, 0, 0));
                let end_pc = self.cur_pc()?;
                self.code[zero_step_exit_jz].dst = end_pc;
                self.code[exit_jz].dst = end_pc;
            },
            RangeKind::Linspace { start, end, count } => {
                let s_reg = self.emit_expr(*start)?;
                let e_reg = self.emit_expr(*end)?;
                let c_reg = self.emit_expr(*count)?;
                let span_reg = self.alloc_f(1)?;
                let denom_reg = self.alloc_f(1)?;
                let frac_reg = self.alloc_f(1)?;
                let prod_reg = self.alloc_f(1)?;
                self.code.push(Instr::new(Opcode::SubF, 0, span_reg, e_reg, s_reg));
                self.code.push(Instr::new(Opcode::SubF, 0, denom_reg, c_reg, one_reg));
                self.expr_cache.clear();
                let loop_pc = self.cur_pc()?;
                let cond_reg = self.alloc_f(1)?;
                self.code.push(Instr::new(Opcode::LtF, 0, cond_reg, idx_reg, c_reg));
                let exit_jz = self.code.len();
                self.code.push(Instr::new(Opcode::JumpIfZero, 0, 0, cond_reg, 0));
                self.code.push(Instr::new(Opcode::DivF, 0, frac_reg, idx_reg, denom_reg));
                self.code.push(Instr::new(Opcode::MulF, 0, prod_reg, span_reg, frac_reg));
                self.code.push(Instr::new(Opcode::AddF, 0, var_reg, s_reg, prod_reg));
                self.emit_stmts(body)?;
                self.expr_cache.clear();
                self.code.push(Instr::new(Opcode::AddF, 0, idx_reg, idx_reg, one_reg));
                self.code.push(Instr::new(Opcode::Jump, 0, loop_pc, 0, 0));
                self.code[exit_jz].dst = self.cur_pc()?;
            },
        }
        Ok(())
    }

    fn emit_for_list(
        &mut self,
        var_slot: SlotId,
        index_slot: Option<SlotId>,
        list: ExprId,
        body: &[StmtId],
    ) -> Result<(), CompileError> {
        self.has_jumps = true;
        let list_reg = self.emit_expr(list)?;
        let elem_ty = self.module.slot(var_slot).ty;
        let var_reg = self.slot_regs[var_slot.0 as usize];
        let idx_reg = match index_slot {
            Some(s) => self.slot_regs[s.0 as usize],
            None => self.alloc_f(1)?,
        };
        let len_reg = self.alloc_f(1)?;
        let zero_c = self.intern_f_const(0.0)?;
        let one_c = self.intern_f_const(1.0)?;
        let one_reg = self.alloc_f(1)?;
        self.code.push(Instr::new(Opcode::ListLen, 0, len_reg, list_reg, 0));
        self.code.push(Instr::new(Opcode::LoadFConst, 0, idx_reg, zero_c, 0));
        self.code.push(Instr::new(Opcode::LoadFConst, 0, one_reg, one_c, 0));
        self.expr_cache.clear();

        let loop_pc = self.cur_pc()?;
        let cond_reg = self.alloc_f(1)?;
        self.code.push(Instr::new(Opcode::LtF, 0, cond_reg, idx_reg, len_reg));
        let exit_jz = self.code.len();
        self.code.push(Instr::new(Opcode::JumpIfZero, 0, 0, cond_reg, 0));
        if elem_ty.is_obj() {
            self.code.push(Instr::new(Opcode::IndexListO, 0, var_reg, list_reg, idx_reg));
        } else {
            self.code.push(Instr::new(
                Opcode::IndexListF,
                elem_ty.f_width() as u8,
                var_reg,
                list_reg,
                idx_reg,
            ));
        }
        self.emit_stmts(body)?;
        self.expr_cache.clear();
        self.code.push(Instr::new(Opcode::AddF, 0, idx_reg, idx_reg, one_reg));
        self.code.push(Instr::new(Opcode::Jump, 0, loop_pc, 0, 0));
        self.code[exit_jz].dst = self.cur_pc()?;
        Ok(())
    }

    fn emit_expr(&mut self, expr_id: ExprId) -> Result<u16, CompileError> {
        if let Some(&cached) = self.expr_cache.get(&expr_id) {
            return Ok(cached);
        }
        let node = self.module.expr(expr_id);
        let ty = node.ty;
        let reg = match &node.expr {
            HirExpr::Const(c) => self.emit_const(c)?,
            HirExpr::LoadSlot(slot) => self.slot_regs[slot.0 as usize],
            HirExpr::HostRead(hr) => {
                self.has_side_effects = true;
                if ty.is_obj() {
                    let dst = self.alloc_o()?;
                    self.code.push(Instr::new(Opcode::HostReadO, 0, dst, hr.0, 0));
                    dst
                } else {
                    let dst = self.alloc_f(ty.f_width())?;
                    self.code.push(Instr::new(Opcode::HostReadF, ty.f_width() as u8, dst, hr.0, 0));
                    dst
                }
            },
            HirExpr::Unary { op, arg } => self.emit_unary(*op, *arg, ty)?,
            HirExpr::Binary { op, lhs, rhs } => self.emit_binary(*op, *lhs, *rhs, ty)?,
            HirExpr::Ternary { op, a, b, c } => self.emit_ternary(*op, *a, *b, *c, ty)?,
            HirExpr::MakeVec(items) => {
                let dst = self.alloc_f(items.len() as u16)?;
                for (i, &it) in items.iter().enumerate() {
                    let src = self.emit_expr(it)?;
                    self.emit_mov(HirTy::Scalar, dst + i as u16, src);
                }
                dst
            },
            HirExpr::Extract { vec, lane } => {
                let base = self.emit_expr(*vec)?;
                base + (*lane as u16)
            },
            HirExpr::MakeList { elem_ty, items } => self.emit_make_list(*elem_ty, items)?,
            HirExpr::IndexList { list, index } => self.emit_index_list(*list, *index, ty)?,
            HirExpr::ListLen(list) => self.emit_list_query(*list, Opcode::ListLen)?,
            HirExpr::SumList(list) => self.emit_list_query(*list, Opcode::SumList)?,
            HirExpr::ListMin(list) => self.emit_list_query(*list, Opcode::ListMin)?,
            HirExpr::ListMax(list) => self.emit_list_query(*list, Opcode::ListMax)?,
            HirExpr::SampleSeries {
                series,
                time,
                component,
            } => {
                let t_reg = self.emit_expr(*time)?;
                let dst = self.alloc_f(ty.f_width())?;
                let flags = component.unwrap_or(0xFF);
                self.code.push(Instr::new(Opcode::SampleSeries, flags, dst, t_reg, series.0));
                dst
            },
            HirExpr::CurveAt { curve, t } => {
                let t_reg = self.emit_expr(*t)?;
                let (flags, curve_idx) = self.emit_obj_or_const(*curve)?;
                let dst = self.alloc_f(1)?;
                self.code.push(Instr::new(Opcode::CurveAt, flags, dst, curve_idx, t_reg));
                dst
            },
            HirExpr::CurveSmooth { curve, t, tau } => {
                let t_reg = self.emit_expr(*t)?;
                let tau_reg = self.emit_expr(*tau)?;
                let pair_base = self.alloc_f(2)?;
                self.emit_mov(HirTy::Scalar, pair_base, t_reg);
                self.emit_mov(HirTy::Scalar, pair_base + 1, tau_reg);
                let (flags, curve_idx) = self.emit_obj_or_const(*curve)?;
                let dst = self.alloc_f(1)?;
                self.code
                    .push(Instr::new(Opcode::CurveSmooth, flags, dst, curve_idx, pair_base));
                dst
            },
            HirExpr::Format { spec, args } => {
                let mut arg_regs = Vec::with_capacity(args.len());
                for &a in args {
                    let r = self.emit_expr(a)?;
                    arg_regs.push(ArgReg {
                        reg: r,
                        ty: self.module.expr(a).ty,
                    });
                }
                let call_idx = u16::try_from(self.format_calls.len())
                    .map_err(|_| CompileError::CodegenOverflow("format_calls overflow"))?;
                self.format_calls.push(FormatCall { args: arg_regs });
                let dst = self.alloc_o()?;
                self.code.push(Instr::new(Opcode::FormatStr, 0, dst, spec.0, call_idx));
                dst
            },
            HirExpr::HostCall { name, args } => {
                self.has_side_effects = true;
                let mut arg_regs = Vec::with_capacity(args.len());
                for &a in args {
                    let r = self.emit_expr(a)?;
                    arg_regs.push(ArgReg {
                        reg: r,
                        ty: self.module.expr(a).ty,
                    });
                }
                let call_idx = u16::try_from(self.host_calls.len())
                    .map_err(|_| CompileError::CodegenOverflow("host_calls overflow"))?;
                self.host_calls.push(HostCallDesc {
                    name: name.clone(),
                    args: arg_regs,
                    ret_ty: ty,
                });
                let dst = if ty.is_obj() {
                    self.alloc_o()?
                } else {
                    self.alloc_f(ty.f_width())?
                };
                self.code.push(Instr::new(
                    Opcode::HostCall,
                    if ty.is_obj() {
                        0xFF
                    } else {
                        ty.f_width() as u8
                    },
                    dst,
                    call_idx,
                    0,
                ));
                dst
            },
            HirExpr::CallFn { .. } => {
                return Err(CompileError::UnsupportedExpr(
                    "un-inlined CallFn reached VM codegen".to_string(),
                ));
            },
        };

        if !matches!(
            self.module.expr(expr_id).expr,
            HirExpr::HostRead(_) | HirExpr::HostCall { .. }
        ) {
            self.expr_cache.insert(expr_id, reg);
        }
        Ok(reg)
    }

    fn emit_obj_or_const(&mut self, expr_id: ExprId) -> Result<(u8, u16), CompileError> {
        if let HirExpr::Const(c) = &self.module.expr(expr_id).expr {
            let obj = match c {
                HirConst::Str(s) => ObjVal::Str(Arc::clone(s)),
                HirConst::List(l) => ObjVal::List(l.clone()),
                HirConst::Handle(h) => ObjVal::Handle(*h),
                _ => ObjVal::Empty,
            };
            let idx = self.intern_o_const(obj)?;
            return Ok((1, idx));
        }
        let reg = self.emit_expr(expr_id)?;
        Ok((0, reg))
    }

    fn emit_const(&mut self, c: &HirConst) -> Result<u16, CompileError> {
        match c {
            HirConst::Unit => Ok(0),
            HirConst::Scalar(v) => self.intern_f_const_reg(*v),
            HirConst::Bool(b) => self.intern_f_const_reg(if *b { 1.0 } else { 0.0 }),
            HirConst::Vec2(v) => self.emit_vec_const(v),
            HirConst::Vec3(v) => self.emit_vec_const(v),
            HirConst::Vec4(v) => self.emit_vec_const(v),
            HirConst::Str(s) => {
                let idx = self.intern_o_const(ObjVal::Str(Arc::clone(s)))?;
                let dst = self.alloc_o()?;
                self.code.push(Instr::new(Opcode::LoadOConst, 0, dst, idx, 0));
                Ok(dst)
            },
            HirConst::List(l) => {
                let idx = self.intern_o_const(ObjVal::List(l.clone()))?;
                let dst = self.alloc_o()?;
                self.code.push(Instr::new(Opcode::LoadOConst, 0, dst, idx, 0));
                Ok(dst)
            },
            HirConst::Handle(h) => {
                let idx = self.intern_o_const(ObjVal::Handle(*h))?;
                let dst = self.alloc_o()?;
                self.code.push(Instr::new(Opcode::LoadOConst, 0, dst, idx, 0));
                Ok(dst)
            },
        }
    }

    fn intern_f_const_reg(&mut self, v: f64) -> Result<u16, CompileError> {
        let bits = v.to_bits();
        if let Some(&reg) = self.f_const_reg_map.get(&bits) {
            return Ok(reg);
        }
        let reg = self.alloc_f(1)?;
        self.f_const_reg_map.insert(bits, reg);
        self.f_const_inits.push((reg, v));
        Ok(reg)
    }

    fn emit_vec_const(&mut self, lanes: &[f64]) -> Result<u16, CompileError> {
        let dst = self.alloc_f(lanes.len() as u16)?;
        for (i, &v) in lanes.iter().enumerate() {
            self.f_const_inits.push((dst + i as u16, v));
        }
        Ok(dst)
    }

    fn emit_unary(&mut self, op: HirUnaryOp, arg: ExprId, ty: HirTy) -> Result<u16, CompileError> {
        let arg_ty = self.module.expr(arg).ty;
        let src = self.emit_expr(arg)?;
        if arg_ty.is_vec() {
            let w = arg_ty.f_width() as u8;
            let (opcode, dst_w) = match op {
                HirUnaryOp::Neg => (Opcode::NegV, arg_ty.f_width()),
                HirUnaryOp::Abs => (Opcode::AbsV, arg_ty.f_width()),
                HirUnaryOp::VecLen => (Opcode::LenV, 1),
                HirUnaryOp::VecNorm => (Opcode::NormV, arg_ty.f_width()),
                HirUnaryOp::SumVec => (Opcode::SumV, 1),
                _ => {
                    return Err(CompileError::UnsupportedExpr(format!(
                        "unary {op:?} on vector {arg_ty:?}"
                    )));
                },
            };
            let dst = self.alloc_f(dst_w)?;
            self.code.push(Instr::new(opcode, w, dst, src, 0));
            return Ok(dst);
        }
        if let HirUnaryOp::Scalar(sop) = op {
            use animatix_core::builtins::scalar::ScalarOp;
            let dst = self.alloc_f(1)?;
            let fast_op = match sop {
                ScalarOp::Sin => Some(Opcode::SinF),
                ScalarOp::Cos => Some(Opcode::CosF),
                ScalarOp::Tan => Some(Opcode::TanF),
                ScalarOp::Sqrt => Some(Opcode::SqrtF),
                ScalarOp::Exp => Some(Opcode::ExpF),
                ScalarOp::Ln => Some(Opcode::LnF),
                ScalarOp::Floor => Some(Opcode::FloorF),
                ScalarOp::Ceil => Some(Opcode::CeilF),
                ScalarOp::Round => Some(Opcode::RoundF),
                _ => None,
            };
            if let Some(opcode) = fast_op {
                self.code.push(Instr::new(opcode, 0, dst, src, 0));
            } else {
                self.code.push(Instr::new(Opcode::CallScalar1, sop as u8, dst, src, 0));
            }
            return Ok(dst);
        }
        let opcode = match op {
            HirUnaryOp::Neg => Opcode::NegF,
            HirUnaryOp::Not => Opcode::NotB,
            HirUnaryOp::Sin => Opcode::SinF,
            HirUnaryOp::Cos => Opcode::CosF,
            HirUnaryOp::Tan => Opcode::TanF,
            HirUnaryOp::Sqrt => Opcode::SqrtF,
            HirUnaryOp::Exp => Opcode::ExpF,
            HirUnaryOp::Ln => Opcode::LnF,
            HirUnaryOp::Abs => Opcode::AbsF,
            HirUnaryOp::Floor => Opcode::FloorF,
            HirUnaryOp::Ceil => Opcode::CeilF,
            HirUnaryOp::Round => Opcode::RoundF,
            _ => {
                return Err(CompileError::UnsupportedExpr(format!("unary {op:?} on {ty:?}")));
            },
        };
        let dst = self.alloc_f(1)?;
        self.code.push(Instr::new(opcode, 0, dst, src, 0));
        Ok(dst)
    }

    fn emit_binary(
        &mut self,
        op: HirBinaryOp,
        lhs: ExprId,
        rhs: ExprId,
        ty: HirTy,
    ) -> Result<u16, CompileError> {
        let lt = self.module.expr(lhs).ty;
        let a = self.emit_expr(lhs)?;
        let b = self.emit_expr(rhs)?;

        if matches!(op, HirBinaryOp::StrConcat | HirBinaryOp::StrEq | HirBinaryOp::StrNeq) {
            return match op {
                HirBinaryOp::StrConcat => {
                    let dst = self.alloc_o()?;
                    self.code.push(Instr::new(Opcode::StrConcat, 0, dst, a, b));
                    Ok(dst)
                },
                HirBinaryOp::StrEq => {
                    let dst = self.alloc_f(1)?;
                    self.code.push(Instr::new(Opcode::StrEq, 0, dst, a, b));
                    Ok(dst)
                },
                HirBinaryOp::StrNeq => {
                    let dst = self.alloc_f(1)?;
                    self.code.push(Instr::new(Opcode::StrNeq, 0, dst, a, b));
                    Ok(dst)
                },
                _ => unreachable!(),
            };
        }

        if lt.is_vec() {
            let w = lt.f_width() as u8;
            let (opcode, dst_w) = match op {
                HirBinaryOp::Add => (Opcode::AddV, lt.f_width()),
                HirBinaryOp::Sub => (Opcode::SubV, lt.f_width()),
                HirBinaryOp::Mul => (Opcode::MulV, lt.f_width()),
                HirBinaryOp::Div => (Opcode::DivV, lt.f_width()),
                HirBinaryOp::Min => (Opcode::MinV, lt.f_width()),
                HirBinaryOp::Max => (Opcode::MaxV, lt.f_width()),
                HirBinaryOp::VecScale => (Opcode::ScaleV, lt.f_width()),
                HirBinaryOp::Dot => (Opcode::DotV, 1),
                HirBinaryOp::Cross => (Opcode::CrossV3, 3),
                HirBinaryOp::Distance => (Opcode::DistV, 1),
                _ => {
                    return Err(CompileError::UnsupportedExpr(format!(
                        "binary {op:?} on vector {lt:?}"
                    )));
                },
            };
            let dst = self.alloc_f(dst_w)?;
            self.code.push(Instr::new(opcode, w, dst, a, b));
            return Ok(dst);
        }

        if let HirBinaryOp::Scalar(sop) = op {
            use animatix_core::builtins::scalar::ScalarOp;
            let dst = self.alloc_f(1)?;
            if sop == ScalarOp::Pow {
                self.code.push(Instr::new(Opcode::PowF, 0, dst, a, b));
            } else {
                self.code.push(Instr::new(Opcode::CallScalar2, sop as u8, dst, a, b));
            }
            return Ok(dst);
        }
        let opcode = match op {
            HirBinaryOp::Add => Opcode::AddF,
            HirBinaryOp::Sub => Opcode::SubF,
            HirBinaryOp::Mul => Opcode::MulF,
            HirBinaryOp::Div => Opcode::DivF,
            HirBinaryOp::Mod => Opcode::ModF,
            HirBinaryOp::Pow => Opcode::PowF,
            HirBinaryOp::Eq => Opcode::EqF,
            HirBinaryOp::Neq => Opcode::NeqF,
            HirBinaryOp::Lt => Opcode::LtF,
            HirBinaryOp::Gt => Opcode::GtF,
            HirBinaryOp::Lte => Opcode::LteF,
            HirBinaryOp::Gte => Opcode::GteF,
            HirBinaryOp::And => Opcode::AndB,
            HirBinaryOp::Or => Opcode::OrB,
            HirBinaryOp::Min => Opcode::MinF,
            HirBinaryOp::Max => Opcode::MaxF,
            _ => {
                return Err(CompileError::UnsupportedExpr(format!("binary {op:?} on {ty:?}")));
            },
        };
        let dst = self.alloc_f(1)?;
        self.code.push(Instr::new(opcode, 0, dst, a, b));
        Ok(dst)
    }

    fn emit_ternary(
        &mut self,
        op: HirTernaryOp,
        a: ExprId,
        b: ExprId,
        c: ExprId,
        ty: HirTy,
    ) -> Result<u16, CompileError> {
        let ra = self.emit_expr(a)?;
        let rb = self.emit_expr(b)?;
        let rc = self.emit_expr(c)?;
        if op == HirTernaryOp::Select && ty.is_obj() {
            self.has_jumps = true;
            let dst = self.alloc_o()?;
            let jz_idx = self.code.len();
            self.code.push(Instr::new(Opcode::JumpIfZero, 0, 0, ra, 0));
            self.code.push(Instr::new(Opcode::MovO, 0, dst, rb, 0));
            let jmp_idx = self.code.len();
            self.code.push(Instr::new(Opcode::Jump, 0, 0, 0, 0));
            self.code[jz_idx].dst = self.cur_pc()?;
            self.code.push(Instr::new(Opcode::MovO, 0, dst, rc, 0));
            self.code[jmp_idx].dst = self.cur_pc()?;
            return Ok(dst);
        }
        if op == HirTernaryOp::MulAdd {
            if ty.is_vec() {
                let w = ty.f_width();
                let dst = self.alloc_f(w)?;
                self.emit_mov(ty, dst, rc);
                for lane in 0..w {
                    self.code.push(Instr::new(
                        Opcode::MulAddF,
                        0,
                        dst + lane,
                        ra + lane,
                        rb + lane,
                    ));
                }
                return Ok(dst);
            }
            let dst = self.alloc_f(1)?;
            self.emit_mov(HirTy::Scalar, dst, rc);
            self.code.push(Instr::new(Opcode::MulAddF, 0, dst, ra, rb));
            return Ok(dst);
        }
        if let HirTernaryOp::Scalar(sop) = op {
            let base = self.alloc_f(3)?;
            self.emit_mov(HirTy::Scalar, base, ra);
            self.emit_mov(HirTy::Scalar, base + 1, rb);
            self.emit_mov(HirTy::Scalar, base + 2, rc);
            let dst = self.alloc_f(1)?;
            self.code.push(Instr::new(Opcode::CallScalar3, sop as u8, dst, base, 0));
            return Ok(dst);
        }
        let opcode = match op {
            HirTernaryOp::MulAdd | HirTernaryOp::Scalar(_) => unreachable!(),
            HirTernaryOp::Clamp => Opcode::ClampF,
            HirTernaryOp::Lerp => Opcode::LerpF,
            HirTernaryOp::Select => Opcode::SelectF,
        };
        if ty.is_vec() {
            let w = ty.f_width();
            let dst = self.alloc_f(w)?;
            let tmp = self.alloc_f(3)?;
            for lane in 0..w {
                let la = if op == HirTernaryOp::Select {
                    ra
                } else {
                    ra + lane
                };
                let lb = rb + lane;
                let lc = if op == HirTernaryOp::Lerp {
                    rc
                } else {
                    rc + lane
                };
                self.emit_mov(HirTy::Scalar, tmp, la);
                self.emit_mov(HirTy::Scalar, tmp + 1, lb);
                self.emit_mov(HirTy::Scalar, tmp + 2, lc);
                self.code.push(Instr::new(opcode, 0, dst + lane, tmp, 0));
            }
            return Ok(dst);
        }
        let base = self.alloc_f(3)?;
        self.emit_mov(HirTy::Scalar, base, ra);
        self.emit_mov(HirTy::Scalar, base + 1, rb);
        self.emit_mov(HirTy::Scalar, base + 2, rc);
        let dst = self.alloc_f(1)?;
        self.code.push(Instr::new(opcode, 0, dst, base, 0));
        Ok(dst)
    }

    fn emit_make_list(&mut self, elem_ty: HirTy, items: &[ExprId]) -> Result<u16, CompileError> {
        let count = u16::try_from(items.len())
            .map_err(|_| CompileError::CodegenOverflow("list literal too large"))?;
        if elem_ty.is_obj() {
            let base = if count == 0 {
                0
            } else {
                self.alloc_o_block(count)?
            };
            for (i, &it) in items.iter().enumerate() {
                let r = self.emit_expr(it)?;
                self.emit_mov(elem_ty, base + i as u16, r);
            }
            let dst = self.alloc_o()?;
            let flags = if elem_ty == HirTy::Str { 0 } else { 1 };
            self.code.push(Instr::new(Opcode::MakeListO, flags, dst, base, count));
            Ok(dst)
        } else {
            let w = elem_ty.f_width();
            let total_f = count
                .checked_mul(w)
                .ok_or(CompileError::CodegenOverflow("list literal F-rail overflow"))?;
            let base = self.alloc_f(total_f)?;
            for (i, &it) in items.iter().enumerate() {
                let r = self.emit_expr(it)?;
                self.emit_mov(elem_ty, base + (i as u16) * w, r);
            }
            let dst = self.alloc_o()?;
            self.code.push(Instr::new(Opcode::MakeListF, w as u8, dst, base, count));
            Ok(dst)
        }
    }

    fn emit_index_list(
        &mut self,
        list: ExprId,
        index: ExprId,
        elem_ty: HirTy,
    ) -> Result<u16, CompileError> {
        let idx_reg = self.emit_expr(index)?;
        let (is_const, list_idx) = self.emit_obj_or_const(list)?;
        let const_flag = if is_const != 0 { 0x80 } else { 0 };
        if elem_ty.is_obj() {
            let dst = self.alloc_o()?;
            self.code
                .push(Instr::new(Opcode::IndexListO, const_flag, dst, list_idx, idx_reg));
            Ok(dst)
        } else {
            let w = elem_ty.f_width();
            let dst = self.alloc_f(w)?;
            self.code.push(Instr::new(
                Opcode::IndexListF,
                const_flag | (w as u8),
                dst,
                list_idx,
                idx_reg,
            ));
            Ok(dst)
        }
    }

    fn emit_list_query(&mut self, list: ExprId, op: Opcode) -> Result<u16, CompileError> {
        let (flags, list_idx) = self.emit_obj_or_const(list)?;
        let dst = self.alloc_f(1)?;
        self.code.push(Instr::new(op, flags, dst, list_idx, 0));
        Ok(dst)
    }
}
