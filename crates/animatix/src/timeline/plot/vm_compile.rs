//! Unified compiler bridge for plot, field, and 3D projection samplers.
//!
//! Translates `FuncSource` bodies (`CompiledExpr`) + `Environment` / `CapturedEnv`
//! bindings into [`CompileContext`] + AST [`Expr`] and compiles them through
//! [`crate::timeline::compiler::compile_scalar_fn`] into an 8-byte Dual-Rail
//! [`CompiledProgram`].

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use animatix_syntax::ast::{BinaryOp, CallArgument, Expr, Stmt, TypeAnnotation};
use smallvec::SmallVec;

use crate::timeline::builtins::is_standard_binding;
use crate::timeline::compiler::{
    CompileContext, HirConst, HirTy, TypedList, UserFnDef, compile_scalar_fn,
};
use crate::timeline::env::{CapturedEnv, Environment, FRAME_TIME_IDENT, Value};
use crate::timeline::evolve::{BakedSeries, BakedTrackState};
use crate::timeline::modifier_runtime::ir::{BuiltinFn, CompiledExpr};
use crate::timeline::vm::{CompiledProgram, ObjVal, Opcode};

const MAX_CALL_DEPTH: usize = 8;

/// Compile a 1-parameter numeric closure `(arg_name) -> expected_ty` to a [`CompiledProgram`].
pub(crate) fn compile_plot_program_1(
    body: &CompiledExpr,
    arg_name: &str,
    expected_ty: HirTy,
    env: &Environment,
    captures: Option<&CapturedEnv>,
) -> Option<Arc<CompiledProgram>> {
    let prog = compile_plot_program_inner(body, &[(arg_name, HirTy::Scalar)], env, captures)?;
    if prog.output_ty == expected_ty {
        Some(prog)
    } else {
        None
    }
}

/// Compile a 2-parameter numeric closure `(x_name, y_name) -> expected_ty` to a [`CompiledProgram`].
pub(crate) fn compile_plot_program_2(
    body: &CompiledExpr,
    x_name: &str,
    y_name: &str,
    expected_ty: HirTy,
    env: &Environment,
    captures: Option<&CapturedEnv>,
) -> Option<Arc<CompiledProgram>> {
    let prog = compile_plot_program_inner(
        body,
        &[(x_name, HirTy::Scalar), (y_name, HirTy::Scalar)],
        env,
        captures,
    )?;
    if prog.output_ty == expected_ty {
        Some(prog)
    } else {
        None
    }
}

/// Compile a 2-parameter surface closure `(x_name, y_name) -> Scalar | Vec3` to a [`CompiledProgram`].
pub(crate) fn compile_plot_program_2_scalar_or_vec3(
    body: &CompiledExpr,
    x_name: &str,
    y_name: &str,
    env: &Environment,
    captures: Option<&CapturedEnv>,
) -> Option<Arc<CompiledProgram>> {
    let prog = compile_plot_program_inner(
        body,
        &[(x_name, HirTy::Scalar), (y_name, HirTy::Scalar)],
        env,
        captures,
    )?;
    if matches!(prog.output_ty, HirTy::Scalar | HirTy::Vec3) {
        Some(prog)
    } else {
        None
    }
}

/// Compile a frame-reusable slotted [`CompiledProgram`] for `EvalCaches::fast_plot_programs`.
///
/// Free scalar identifiers (not in `fixed_params` and not built-in constants) become
/// trailing `HirTy::Scalar` parameter slots returned in `slot_names`. User functions
/// and baked series are intentionally excluded so the cached program remains
/// environment-independent across frames (and falls back to [`compile_plot_program_1`] /
/// [`compile_plot_program_2`] when needed).
pub(crate) fn compile_slotted_program(
    body: &CompiledExpr,
    fixed_params: &[&str],
    expected_ty: HirTy,
    env: &Environment,
) -> Option<(Arc<CompiledProgram>, Vec<String>)> {
    let mut slot_names = Vec::with_capacity(8);
    let mut bound: HashSet<String> = fixed_params.iter().map(|s| (*s).to_string()).collect();
    let ast = convert_slotted_expr(body, &mut bound, env, &mut slot_names)?;

    let mut params: Vec<(&str, HirTy)> = fixed_params.iter().map(|&p| (p, HirTy::Scalar)).collect();
    for slot in &slot_names {
        params.push((slot.as_str(), HirTy::Scalar));
    }

    let ctx = CompileContext::default();
    let prog = compile_scalar_fn(&params, &[], Some(&ast), &ctx).ok()?;
    if !is_f_rail_executable(&prog) || prog.output_ty != expected_ty {
        return None;
    }
    Some((Arc::new(prog), slot_names))
}

/// Resolve cached slot names from `env` and `captures` into `out`.
pub(crate) fn resolve_plot_slots(
    slot_names: &[String],
    env: &Environment,
    captures: &CapturedEnv,
    out: &mut Vec<f64>,
) -> bool {
    out.clear();
    out.reserve(slot_names.len());
    for name in slot_names {
        let Some(val) = resolve_scalar_slot(name, env, captures) else {
            return false;
        };
        out.push(val);
    }
    true
}

/// Evaluate a slotted scalar program with fixed params followed by resolved `slot_vals`.
#[inline]
pub(crate) fn eval_slotted_scalar(
    prog: &CompiledProgram,
    fixed_args: &[f64],
    slot_vals: &[f64],
    scratch: &mut SmallVec<[f64; 32]>,
) -> f64 {
    let regs = prepare_scratch(prog.f_reg_count as usize, scratch);
    for (idx, &val) in fixed_args.iter().chain(slot_vals.iter()).enumerate() {
        if let Some(p) = prog.param_slots.get(idx) {
            regs[p.reg as usize] = val;
        }
    }
    prog.exec_slots(regs);
    prog.output_slot.map_or(0.0, |r| regs[r as usize])
}

/// Evaluate a slotted `Vec2` program with fixed params followed by resolved `slot_vals`.
#[inline]
pub(crate) fn eval_slotted_vec2(
    prog: &CompiledProgram,
    fixed_args: &[f64],
    slot_vals: &[f64],
    scratch: &mut SmallVec<[f64; 32]>,
) -> [f64; 2] {
    let regs = prepare_scratch(prog.f_reg_count as usize, scratch);
    for (idx, &val) in fixed_args.iter().chain(slot_vals.iter()).enumerate() {
        if let Some(p) = prog.param_slots.get(idx) {
            regs[p.reg as usize] = val;
        }
    }
    prog.exec_slots(regs);
    match prog.output_slot {
        Some(r) => [regs[r as usize], regs[r as usize + 1]],
        None => [0.0, 0.0],
    }
}

/// Append a deterministic content fingerprint of `prog` into `out` and pin all
/// referenced [`BakedSeries`] into `pinned` to prevent pointer-identity ABA reuse.
pub(crate) fn append_program_fingerprint(
    prog: &CompiledProgram,
    out: &mut Vec<u64>,
    pinned: &mut Vec<Arc<BakedSeries>>,
) {
    out.push(0x564D_5052_4F47_0001);
    out.push(prog.code.len() as u64);
    for instr in &prog.code {
        let packed = ((instr.op as u64) << 56)
            | ((instr.flags as u64) << 48)
            | ((instr.dst as u64) << 32)
            | ((instr.a as u64) << 16)
            | (instr.b as u64);
        out.push(packed);
    }
    out.push(prog.f_consts.len() as u64);
    for &c in &prog.f_consts {
        out.push(c.to_bits());
    }
    out.push(prog.o_consts.len() as u64);
    for obj in &prog.o_consts {
        match obj {
            ObjVal::List(TypedList::Scalar(vals)) => {
                out.push(1);
                out.push(vals.len() as u64);
                for &v in vals.iter() {
                    out.push(v.to_bits());
                }
            },
            ObjVal::List(TypedList::Vec2(vals)) => {
                out.push(2);
                out.push(vals.len() as u64);
                for &[x, y] in vals.iter() {
                    out.push(x.to_bits());
                    out.push(y.to_bits());
                }
            },
            ObjVal::List(TypedList::Vec3(vals)) => {
                out.push(3);
                out.push(vals.len() as u64);
                for &[x, y, z] in vals.iter() {
                    out.push(x.to_bits());
                    out.push(y.to_bits());
                    out.push(z.to_bits());
                }
            },
            ObjVal::List(TypedList::Vec4(vals)) => {
                out.push(4);
                out.push(vals.len() as u64);
                for &[a, b, c, d] in vals.iter() {
                    out.push(a.to_bits());
                    out.push(b.to_bits());
                    out.push(c.to_bits());
                    out.push(d.to_bits());
                }
            },
            _ => out.push(0),
        }
    }
    out.push(prog.param_slots.len() as u64);
    for slot in &prog.param_slots {
        out.push(((slot.ty as u64) << 16) | (slot.reg as u64));
    }
    out.push(prog.output_slot.map_or(u64::MAX, u64::from));
    out.push(prog.output_ty as u64);
    out.push(prog.series.len() as u64);
    for series in &prog.series {
        let (ptr, len, start_b, end_b, rate_b) = series.content_identity();
        out.push(ptr as u64);
        out.push(len as u64);
        out.push(start_b);
        out.push(end_b);
        out.push(rate_b);
        pinned.push(Arc::clone(series));
    }
}

#[inline(always)]
fn prepare_scratch(needed: usize, scratch: &mut SmallVec<[f64; 32]>) -> &mut [f64] {
    if scratch.len() < needed {
        scratch.resize(needed, 0.0);
    }
    &mut scratch[..needed]
}

fn is_f_rail_executable(prog: &CompiledProgram) -> bool {
    if prog.o_reg_count > 0
        || !prog.host_reads.is_empty()
        || !prog.host_writes.is_empty()
        || !prog.host_calls.is_empty()
        || prog.output_slot.is_none()
    {
        return false;
    }
    prog.code.iter().all(|instr| match instr.op {
        Opcode::LoadOConst
        | Opcode::MovO
        | Opcode::MakeListF
        | Opcode::MakeListO
        | Opcode::IndexListF
        | Opcode::IndexListO
        | Opcode::ListLen
        | Opcode::SumList
        | Opcode::StrConcat
        | Opcode::StrEq
        | Opcode::StrNeq
        | Opcode::FormatStr
        | Opcode::HostReadF
        | Opcode::HostReadO
        | Opcode::HostWriteF
        | Opcode::HostWriteO
        | Opcode::HostCall => false,
        Opcode::CurveAt | Opcode::CurveSmooth => instr.flags == 1,
        _ => true,
    })
}

fn compile_plot_program_inner(
    body: &CompiledExpr,
    params: &[(&str, HirTy)],
    env: &Environment,
    captures: Option<&CapturedEnv>,
) -> Option<Arc<CompiledProgram>> {
    let mut builder = PlotCompileBuilder::new(env);
    let mut bound: HashSet<String> = params.iter().map(|&(p, _)| p.to_string()).collect();
    let ast = builder.convert_expr(body, captures, &mut bound, 0)?;
    let prog = compile_scalar_fn(params, &[], Some(&ast), &builder.ctx).ok()?;
    if !is_f_rail_executable(&prog) {
        return None;
    }
    Some(Arc::new(prog))
}

struct PlotCompileBuilder<'e> {
    env: &'e Environment,
    ctx: CompileContext<'static>,
    next_synth: usize,
    lowering_fns: HashSet<String>,
    captures_win: bool,
}

impl<'e> PlotCompileBuilder<'e> {
    fn new(env: &'e Environment) -> Self {
        let mut ctx = CompileContext::default();
        if let Some(signals) = &env.baked_signals {
            for (name, track) in signals.iter() {
                if let BakedTrackState::Baked(series) = track {
                    ctx.series.insert(name.clone(), Arc::new(series.clone()));
                }
            }
        }
        Self {
            env,
            ctx,
            next_synth: 0,
            lowering_fns: HashSet::new(),
            captures_win: false,
        }
    }

    fn fresh_name(&mut self, prefix: &str) -> String {
        let id = self.next_synth;
        self.next_synth += 1;
        format!("__plot_{prefix}_{id}")
    }

    fn lookup_effective<'b>(
        &self,
        name: &str,
        captures: Option<&'b CapturedEnv>,
    ) -> Option<Cow<'b, Value>>
    where
        'e: 'b,
    {
        if self.captures_win {
            captures
                .and_then(|c| c.0.get(name).map(Cow::Borrowed))
                .or_else(|| self.env.get_excluding_canvas(name).map(Cow::Owned))
                .or_else(|| self.env.get(name).map(Cow::Owned))
        } else {
            lookup_env_or_capture(name, self.env, captures)
        }
    }

    fn convert_expr(
        &mut self,
        expr: &CompiledExpr,
        captures: Option<&CapturedEnv>,
        bound: &mut HashSet<String>,
        depth: usize,
    ) -> Option<Expr> {
        if depth > MAX_CALL_DEPTH {
            return None;
        }
        match expr {
            CompiledExpr::Const(val) => self.value_to_expr(val),
            CompiledExpr::LoadEnv(name) | CompiledExpr::ModifierLocal(_, name) => {
                self.convert_ident(name, captures, bound)
            },
            CompiledExpr::Field(base, field) => {
                let b = self.convert_expr(base, captures, bound, depth)?;
                Some(Expr::Field(Box::new(b), field.clone()))
            },
            CompiledExpr::MakeVec(items) => {
                let elems = items
                    .iter()
                    .map(|it| self.convert_expr(it, captures, bound, depth))
                    .collect::<Option<Vec<_>>>()?;
                Some(Expr::Tuple(elems))
            },
            CompiledExpr::MakeList(items) => {
                let elems = items
                    .iter()
                    .map(|it| self.convert_expr(it, captures, bound, depth))
                    .collect::<Option<Vec<_>>>()?;
                Some(Expr::List(elems))
            },
            CompiledExpr::Unary(op, inner) => {
                let inner_ast = self.convert_expr(inner, captures, bound, depth)?;
                Some(Expr::Unary(op.clone(), Box::new(inner_ast)))
            },
            CompiledExpr::Binary(l, op, r) => {
                let lhs = self.convert_expr(l, captures, bound, depth)?;
                let rhs = self.convert_expr(r, captures, bound, depth)?;
                Some(Expr::Binary(Box::new(lhs), op.clone(), Box::new(rhs)))
            },
            CompiledExpr::Select(c, y, n) => {
                let cond = self.convert_expr(c, captures, bound, depth)?;
                let yes = self.convert_expr(y, captures, bound, depth)?;
                let no = self.convert_expr(n, captures, bound, depth)?;
                Some(Expr::Conditional(Box::new(cond), Box::new(yes), Box::new(no)))
            },
            CompiledExpr::CallBuiltin(builtin, args) => {
                self.convert_builtin_call(builtin, args, captures, bound, depth)
            },
            CompiledExpr::CallNamed(name, args) => {
                self.convert_named_call(name, args, captures, bound, depth)
            },
            CompiledExpr::Index(container, index) => {
                let c = self.convert_expr(container, captures, bound, depth)?;
                let i = self.convert_expr(index, captures, bound, depth)?;
                Some(Expr::Index(Box::new(c), Box::new(i)))
            },
            CompiledExpr::LetChain(bindings, tail) => {
                let mut ast_bindings = Vec::with_capacity(bindings.len());
                let mut added = Vec::with_capacity(bindings.len());
                for (name, val_expr) in bindings {
                    let val_ast = self.convert_expr(val_expr, captures, bound, depth)?;
                    ast_bindings.push((name.clone(), val_ast));
                    if bound.insert(name.clone()) {
                        added.push(name.clone());
                    }
                }
                let tail_ast = self.convert_expr(tail, captures, bound, depth);
                for name in added {
                    bound.remove(&name);
                }
                Some(Expr::LetChain(ast_bindings, Box::new(tail_ast?)))
            },
            _ => None,
        }
    }

    fn convert_ident(
        &mut self,
        name: &str,
        captures: Option<&CapturedEnv>,
        bound: &HashSet<String>,
    ) -> Option<Expr> {
        if bound.contains(name) {
            return Some(Expr::Ident(name.to_string()));
        }
        if name == FRAME_TIME_IDENT {
            return self.env.frame_time_seconds.map(Expr::Num);
        }
        if name.contains('.') {
            let root = name.split('.').next().unwrap_or(name);
            if bound.contains(root) {
                return Some(Expr::Path(name.split('.').map(str::to_string).collect()));
            }
            if (self.captures_win || self.env.get_excluding_canvas(root).is_none())
                && captures.is_some_and(|c| c.0.contains_key(root))
            {
                return None;
            }
            let val = self.env.get_path(name)?;
            return self.value_to_expr(&val);
        }
        if let Some(val) = self.lookup_effective(name, captures) {
            return self.value_to_expr(val.as_ref());
        }
        if self.ctx.series.contains_key(name) {
            return Some(Expr::Ident(name.to_string()));
        }
        if matches!(name, "pi" | "tau" | "e") {
            return Some(Expr::Ident(name.to_string()));
        }
        None
    }

    fn convert_builtin_call(
        &mut self,
        builtin: &BuiltinFn,
        args: &[CompiledExpr],
        captures: Option<&CapturedEnv>,
        bound: &mut HashSet<String>,
        depth: usize,
    ) -> Option<Expr> {
        let name = builtin_to_compiler_name(builtin)?;
        if bound.contains(name) {
            return None;
        }
        let effective = self.lookup_effective(name, captures);
        if !is_standard_binding(name, effective.as_deref()) {
            return None;
        }
        let ast_args = args
            .iter()
            .map(|a| self.convert_expr(a, captures, bound, depth))
            .collect::<Option<Vec<_>>>()?;
        if matches!(builtin, BuiltinFn::Rem) {
            if ast_args.len() != 2 {
                return None;
            }
            let mut it = ast_args.into_iter();
            return Some(Expr::Binary(Box::new(it.next()?), BinaryOp::Mod, Box::new(it.next()?)));
        }
        let call_args = ast_args.into_iter().map(CallArgument::positional).collect();
        Some(Expr::Call(Box::new(Expr::Ident(name.to_string())), call_args))
    }

    fn convert_named_call(
        &mut self,
        name: &str,
        args: &[(Option<String>, CompiledExpr)],
        captures: Option<&CapturedEnv>,
        bound: &mut HashSet<String>,
        depth: usize,
    ) -> Option<Expr> {
        if args.iter().any(|(kw, _)| kw.is_some()) || bound.contains(name) {
            return None;
        }
        let ast_args = args
            .iter()
            .map(|(_, a)| self.convert_expr(a, captures, bound, depth))
            .collect::<Option<Vec<_>>>()?;
        let call_args: Vec<CallArgument> =
            ast_args.into_iter().map(CallArgument::positional).collect();

        let effective = self.lookup_effective(name, captures);
        if effective.is_none() && self.ctx.series.contains_key(name) {
            return Some(Expr::Call(Box::new(Expr::Ident(name.to_string())), call_args));
        }
        if is_compiler_builtin_name(name) && is_standard_binding(name, effective.as_deref()) {
            return Some(Expr::Call(Box::new(Expr::Ident(name.to_string())), call_args));
        }

        let val = effective?.clone();
        match val.into_owned() {
            Value::UserFn {
                name: fn_name,
                params,
                return_type,
                body,
                function_context,
                component_scope,
                ..
            } => {
                if component_scope.is_some() || function_context.is_some() {
                    return None;
                }
                self.register_user_fn(&fn_name, &params, return_type.as_ref(), &body, depth + 1)?;
                Some(Expr::Call(Box::new(Expr::Ident(fn_name)), call_args))
            },
            Value::Closure(c_args, c_body, c_caps) => {
                if c_args.len() != call_args.len() {
                    return None;
                }
                let synth_name = self.fresh_name("closure");
                let mut c_bound: HashSet<String> = c_args.iter().cloned().collect();
                let prev_captures_win = self.captures_win;
                self.captures_win = true;
                let c_ast = self.convert_expr(&c_body, Some(&c_caps), &mut c_bound, depth + 1);
                self.captures_win = prev_captures_win;
                let c_ast = c_ast?;
                let param_specs: Vec<(String, HirTy)> =
                    c_args.into_iter().map(|p| (p, HirTy::Scalar)).collect();
                let param_refs: Vec<(&str, HirTy)> =
                    param_specs.iter().map(|(n, ty)| (n.as_str(), *ty)).collect();
                let probe = compile_scalar_fn(&param_refs, &[], Some(&c_ast), &self.ctx).ok()?;
                if !is_f_rail_executable(&probe) {
                    return None;
                }
                self.ctx.functions.insert(
                    synth_name.clone(),
                    UserFnDef {
                        name: synth_name.clone(),
                        params: param_specs,
                        ret_ty: probe.output_ty,
                        body: Vec::new(),
                        tail: Some(c_ast),
                    },
                );
                Some(Expr::Call(Box::new(Expr::Ident(synth_name)), call_args))
            },
            _ => None,
        }
    }

    fn register_user_fn(
        &mut self,
        fn_name: &str,
        params: &[animatix_syntax::ast::ParamDef],
        return_type: Option<&TypeAnnotation>,
        body: &[Stmt],
        depth: usize,
    ) -> Option<()> {
        if self.ctx.functions.contains_key(fn_name) {
            return Some(());
        }
        if depth > MAX_CALL_DEPTH || !self.lowering_fns.insert(fn_name.to_string()) {
            return None;
        }

        let mut param_specs = Vec::with_capacity(params.len());
        let mut local_names = HashSet::with_capacity(params.len());
        for p in params {
            let ty =
                p.param_type.as_ref().and_then(type_annotation_to_hir).unwrap_or(HirTy::Scalar);
            local_names.insert(p.name.clone());
            param_specs.push((p.name.clone(), ty));
        }

        self.populate_env_deps_for_stmts(body, &local_names, depth)?;

        let (stmts_part, tail_part) = split_fn_body_tail(body);
        let ret_ty = if let Some(ann) = return_type {
            type_annotation_to_hir(ann)?
        } else {
            let param_refs: Vec<(&str, HirTy)> =
                param_specs.iter().map(|(n, ty)| (n.as_str(), *ty)).collect();
            let probe =
                compile_scalar_fn(&param_refs, stmts_part, tail_part.as_ref(), &self.ctx).ok()?;
            if !is_f_rail_executable(&probe) {
                self.lowering_fns.remove(fn_name);
                return None;
            }
            probe.output_ty
        };

        self.ctx.functions.insert(
            fn_name.to_string(),
            UserFnDef {
                name: fn_name.to_string(),
                params: param_specs,
                ret_ty,
                body: stmts_part.to_vec(),
                tail: tail_part,
            },
        );
        self.lowering_fns.remove(fn_name);
        Some(())
    }

    fn populate_env_deps_for_stmts(
        &mut self,
        stmts: &[Stmt],
        bound: &HashSet<String>,
        depth: usize,
    ) -> Option<()> {
        let mut refs = HashSet::new();
        let mut locals = bound.clone();
        collect_stmt_idents(stmts, &mut locals, &mut refs);
        for name in refs {
            if self.ctx.consts.contains_key(&name)
                || self.ctx.series.contains_key(&name)
                || self.ctx.functions.contains_key(&name)
                || is_compiler_builtin_name(&name)
                || matches!(name.as_str(), "pi" | "tau" | "e")
            {
                continue;
            }
            let Some(val) = lookup_env_or_capture(&name, self.env, None).map(Cow::into_owned)
            else {
                continue;
            };
            match val {
                Value::UserFn {
                    name: callee_name,
                    params,
                    return_type,
                    body,
                    function_context,
                    component_scope,
                    ..
                } => {
                    if component_scope.is_some() || function_context.is_some() {
                        return None;
                    }
                    self.register_user_fn(
                        &callee_name,
                        &params,
                        return_type.as_ref(),
                        &body,
                        depth + 1,
                    )?;
                },
                other => {
                    if let Some(hc) = value_to_hir_const(&other) {
                        self.ctx.consts.insert(name, hc);
                    }
                },
            }
        }
        Some(())
    }

    fn value_to_expr(&mut self, val: &Value) -> Option<Expr> {
        match val {
            Value::Num(n) | Value::Duration(n) => Some(Expr::Num(*n)),
            Value::Bool(b) => Some(Expr::Bool(*b)),
            Value::Vec2([x, y]) => Some(Expr::Tuple(vec![Expr::Num(*x), Expr::Num(*y)])),
            Value::Vec3([x, y, z]) => {
                Some(Expr::Tuple(vec![Expr::Num(*x), Expr::Num(*y), Expr::Num(*z)]))
            },
            Value::Vec4([a, b, c, d]) | Value::Color([a, b, c, d]) => {
                Some(Expr::Tuple(vec![Expr::Num(*a), Expr::Num(*b), Expr::Num(*c), Expr::Num(*d)]))
            },
            Value::List(_) => {
                let hc = value_to_hir_const(val)?;
                let synth = self.fresh_name("const");
                self.ctx.consts.insert(synth.clone(), hc);
                Some(Expr::Ident(synth))
            },
            _ => None,
        }
    }
}

fn convert_slotted_expr(
    expr: &CompiledExpr,
    bound: &mut HashSet<String>,
    env: &Environment,
    slot_names: &mut Vec<String>,
) -> Option<Expr> {
    match expr {
        CompiledExpr::Const(Value::Num(n)) | CompiledExpr::Const(Value::Duration(n)) => {
            Some(Expr::Num(*n))
        },
        CompiledExpr::Const(Value::Bool(b)) => Some(Expr::Bool(*b)),
        CompiledExpr::Const(Value::Vec2([x, y])) => {
            Some(Expr::Tuple(vec![Expr::Num(*x), Expr::Num(*y)]))
        },
        CompiledExpr::Const(Value::Vec3([x, y, z])) => {
            Some(Expr::Tuple(vec![Expr::Num(*x), Expr::Num(*y), Expr::Num(*z)]))
        },
        CompiledExpr::LoadEnv(name) | CompiledExpr::ModifierLocal(_, name) => {
            if bound.contains(name) || matches!(name.as_str(), "pi" | "tau" | "e") {
                return Some(Expr::Ident(name.clone()));
            }
            if name.contains('.') {
                return None;
            }
            if env.baked_signals.as_ref().is_some_and(|s| s.contains_key(name)) {
                return None;
            }
            if !slot_names.iter().any(|s| s == name) {
                slot_names.push(name.clone());
            }
            Some(Expr::Ident(name.clone()))
        },
        CompiledExpr::Field(base, field) => {
            let b = convert_slotted_expr(base, bound, env, slot_names)?;
            Some(Expr::Field(Box::new(b), field.clone()))
        },
        CompiledExpr::MakeVec(items) => {
            let elems = items
                .iter()
                .map(|it| convert_slotted_expr(it, bound, env, slot_names))
                .collect::<Option<Vec<_>>>()?;
            Some(Expr::Tuple(elems))
        },
        CompiledExpr::Unary(op, inner) => {
            let inner_ast = convert_slotted_expr(inner, bound, env, slot_names)?;
            Some(Expr::Unary(op.clone(), Box::new(inner_ast)))
        },
        CompiledExpr::Binary(l, op, r) => {
            let lhs = convert_slotted_expr(l, bound, env, slot_names)?;
            let rhs = convert_slotted_expr(r, bound, env, slot_names)?;
            Some(Expr::Binary(Box::new(lhs), op.clone(), Box::new(rhs)))
        },
        CompiledExpr::Select(c, y, n) => {
            let cond = convert_slotted_expr(c, bound, env, slot_names)?;
            let yes = convert_slotted_expr(y, bound, env, slot_names)?;
            let no = convert_slotted_expr(n, bound, env, slot_names)?;
            Some(Expr::Conditional(Box::new(cond), Box::new(yes), Box::new(no)))
        },
        CompiledExpr::CallBuiltin(builtin, args) => {
            let name = builtin_to_compiler_name(builtin)?;
            if bound.contains(name)
                || !is_standard_binding(name, env.get_excluding_canvas(name).as_ref())
            {
                return None;
            }
            let ast_args = args
                .iter()
                .map(|a| convert_slotted_expr(a, bound, env, slot_names))
                .collect::<Option<Vec<_>>>()?;
            if matches!(builtin, BuiltinFn::Rem) {
                if ast_args.len() != 2 {
                    return None;
                }
                let mut it = ast_args.into_iter();
                return Some(Expr::Binary(
                    Box::new(it.next()?),
                    BinaryOp::Mod,
                    Box::new(it.next()?),
                ));
            }
            let call_args = ast_args.into_iter().map(CallArgument::positional).collect();
            Some(Expr::Call(Box::new(Expr::Ident(name.to_string())), call_args))
        },
        CompiledExpr::CallNamed(name, args) => {
            if args.iter().any(|(kw, _)| kw.is_some())
                || bound.contains(name)
                || !is_compiler_builtin_name(name)
                || !is_standard_binding(name, env.get_excluding_canvas(name).as_ref())
            {
                return None;
            }
            let call_args = args
                .iter()
                .map(|(_, a)| {
                    convert_slotted_expr(a, bound, env, slot_names).map(CallArgument::positional)
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Expr::Call(Box::new(Expr::Ident(name.clone())), call_args))
        },
        CompiledExpr::LetChain(bindings, tail) => {
            let mut ast_bindings = Vec::with_capacity(bindings.len());
            let mut added = Vec::with_capacity(bindings.len());
            for (name, val_expr) in bindings {
                let val_ast = convert_slotted_expr(val_expr, bound, env, slot_names)?;
                ast_bindings.push((name.clone(), val_ast));
                if bound.insert(name.clone()) {
                    added.push(name.clone());
                }
            }
            let tail_ast = convert_slotted_expr(tail, bound, env, slot_names);
            for name in added {
                bound.remove(&name);
            }
            Some(Expr::LetChain(ast_bindings, Box::new(tail_ast?)))
        },
        _ => None,
    }
}

fn lookup_env_or_capture<'a>(
    name: &str,
    env: &'a Environment,
    captures: Option<&'a CapturedEnv>,
) -> Option<Cow<'a, Value>> {
    env.get_excluding_canvas(name)
        .map(Cow::Owned)
        .or_else(|| captures.and_then(|c| c.0.get(name).map(Cow::Borrowed)))
        .or_else(|| env.get(name).map(Cow::Owned))
}

fn resolve_scalar_slot(name: &str, env: &Environment, captures: &CapturedEnv) -> Option<f64> {
    if name == FRAME_TIME_IDENT {
        return env.frame_time_seconds;
    }
    if let Some(val) = lookup_env_or_capture(name, env, Some(captures)) {
        return match val.as_ref() {
            Value::Num(n) | Value::Duration(n) => Some(*n),
            _ => None,
        };
    }
    if name.contains('.') {
        return match env.get_path(name)? {
            Value::Num(n) | Value::Duration(n) => Some(n),
            _ => None,
        };
    }
    None
}

fn value_to_hir_const(val: &Value) -> Option<HirConst> {
    match val {
        Value::Num(n) | Value::Duration(n) => Some(HirConst::Scalar(*n)),
        Value::Bool(b) => Some(HirConst::Bool(*b)),
        Value::Vec2(v) => Some(HirConst::Vec2(*v)),
        Value::Vec3(v) => Some(HirConst::Vec3(*v)),
        Value::Vec4(v) | Value::Color(v) => Some(HirConst::Vec4(*v)),
        Value::List(items) => {
            if items.is_empty() {
                return Some(HirConst::List(TypedList::Scalar(Arc::from([]))));
            }
            match &items[0] {
                Value::Num(_) => {
                    let nums: Vec<f64> = items
                        .iter()
                        .map(|v| match v {
                            Value::Num(n) => Some(*n),
                            _ => None,
                        })
                        .collect::<Option<_>>()?;
                    Some(HirConst::List(TypedList::Scalar(Arc::from(nums))))
                },
                Value::Vec2(_) => {
                    let vecs: Vec<[f64; 2]> = items
                        .iter()
                        .map(|v| match v {
                            Value::Vec2(p) => Some(*p),
                            _ => None,
                        })
                        .collect::<Option<_>>()?;
                    Some(HirConst::List(TypedList::Vec2(Arc::from(vecs))))
                },
                Value::Vec3(_) => {
                    let vecs: Vec<[f64; 3]> = items
                        .iter()
                        .map(|v| match v {
                            Value::Vec3(p) => Some(*p),
                            _ => None,
                        })
                        .collect::<Option<_>>()?;
                    Some(HirConst::List(TypedList::Vec3(Arc::from(vecs))))
                },
                Value::Vec4(_) | Value::Color(_) => {
                    let vecs: Vec<[f64; 4]> = items
                        .iter()
                        .map(|v| match v {
                            Value::Vec4(p) | Value::Color(p) => Some(*p),
                            _ => None,
                        })
                        .collect::<Option<_>>()?;
                    Some(HirConst::List(TypedList::Vec4(Arc::from(vecs))))
                },
                _ => None,
            }
        },
        _ => None,
    }
}

fn split_fn_body_tail(body: &[Stmt]) -> (&[Stmt], Option<Expr>) {
    if let Some((Stmt::Expr { expr, .. }, rest)) = body.split_last() {
        (rest, Some(expr.clone()))
    } else {
        (body, None)
    }
}

fn type_annotation_to_hir(ann: &TypeAnnotation) -> Option<HirTy> {
    match ann {
        TypeAnnotation::Num | TypeAnnotation::Duration => Some(HirTy::Scalar),
        TypeAnnotation::Bool => Some(HirTy::Bool),
        TypeAnnotation::Vec2 => Some(HirTy::Vec2),
        TypeAnnotation::Vec3 => Some(HirTy::Vec3),
        TypeAnnotation::Vec4 | TypeAnnotation::Color => Some(HirTy::Vec4),
        _ => None,
    }
}

fn collect_stmt_idents(stmts: &[Stmt], locals: &mut HashSet<String>, out: &mut HashSet<String>) {
    for stmt in stmts {
        match stmt {
            Stmt::LetDecl { name, value, .. } | Stmt::StateDecl { name, value, .. } => {
                collect_expr_idents(value, locals, out);
                locals.insert(name.clone());
            },
            Stmt::Assignment { value, .. } | Stmt::ReactiveBinding { value, .. } => {
                collect_expr_idents(value, locals, out);
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                collect_expr_idents(condition, locals, out);
                collect_stmt_idents(then_branch, &mut locals.clone(), out);
                if let Some(eb) = else_branch {
                    collect_stmt_idents(eb, &mut locals.clone(), out);
                }
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                ..
            } => {
                collect_expr_idents(iterable, locals, out);
                let mut loop_locals = locals.clone();
                if let animatix_syntax::ast::LoopPattern::Single(name) = var {
                    loop_locals.insert(name.clone());
                }
                if let Some(idx) = index_var {
                    loop_locals.insert(idx.clone());
                }
                collect_stmt_idents(body, &mut loop_locals, out);
            },
            Stmt::Return { value, .. } => {
                if let Some(expr) = value {
                    collect_expr_idents(expr, locals, out);
                }
            },
            Stmt::Block { body, .. } => collect_stmt_idents(body, &mut locals.clone(), out),
            Stmt::Expr { expr, .. } => collect_expr_idents(expr, locals, out),
            _ => {},
        }
    }
}

fn collect_expr_idents(expr: &Expr, locals: &HashSet<String>, out: &mut HashSet<String>) {
    match expr {
        Expr::Ident(name) => {
            if !locals.contains(name) {
                out.insert(name.clone());
            }
        },
        Expr::Path(parts) => {
            if let Some(first) = parts.first()
                && !locals.contains(first)
            {
                out.insert(first.clone());
            }
        },
        Expr::Field(base, _) => collect_expr_idents(base, locals, out),
        Expr::Tuple(items) | Expr::List(items) => {
            for it in items {
                collect_expr_idents(it, locals, out);
            }
        },
        Expr::Index(c, i) => {
            collect_expr_idents(c, locals, out);
            collect_expr_idents(i, locals, out);
        },
        Expr::Unary(_, inner) => collect_expr_idents(inner, locals, out),
        Expr::Binary(l, _, r) => {
            collect_expr_idents(l, locals, out);
            collect_expr_idents(r, locals, out);
        },
        Expr::Conditional(c, y, n) => {
            collect_expr_idents(c, locals, out);
            collect_expr_idents(y, locals, out);
            collect_expr_idents(n, locals, out);
        },
        Expr::Call(callee, args) => {
            collect_expr_idents(callee, locals, out);
            for arg in args {
                collect_expr_idents(&arg.value, locals, out);
            }
        },
        Expr::LetChain(bindings, tail) => {
            let mut inner_locals = locals.clone();
            for (name, val) in bindings {
                collect_expr_idents(val, &inner_locals, out);
                inner_locals.insert(name.clone());
            }
            collect_expr_idents(tail, &inner_locals, out);
        },
        _ => {},
    }
}

fn builtin_to_compiler_name(builtin: &BuiltinFn) -> Option<&'static str> {
    Some(match builtin {
        BuiltinFn::Sin => "sin",
        BuiltinFn::Cos => "cos",
        BuiltinFn::Lerp => "lerp",
        BuiltinFn::Tan => "tan",
        BuiltinFn::Sqrt => "sqrt",
        BuiltinFn::Exp => "exp",
        BuiltinFn::Log => "log",
        BuiltinFn::Atan2 => "atan2",
        BuiltinFn::Clamp => "clamp",
        BuiltinFn::Abs => "abs",
        BuiltinFn::Min => "min",
        BuiltinFn::Max => "max",
        BuiltinFn::Floor => "floor",
        BuiltinFn::Ceil => "ceil",
        BuiltinFn::Deg => "deg",
        BuiltinFn::Rad => "rad",
        BuiltinFn::Signum => "signum",
        BuiltinFn::Fract => "fract",
        BuiltinFn::Hypot => "hypot",
        BuiltinFn::Pow => "pow",
        BuiltinFn::Rem => "rem",
        BuiltinFn::Step => "step",
        BuiltinFn::Round => "round",
        BuiltinFn::Factorial => "factorial",
        BuiltinFn::SumList => "sum",
        BuiltinFn::CurveAt => "curve_at",
        BuiltinFn::CurveSmooth => "curve_smooth",
        BuiltinFn::SeededRand => "seeded_rand",
        BuiltinFn::Atan => "atan",
        BuiltinFn::SeededNoise => "seeded_noise",
        BuiltinFn::Format | BuiltinFn::ListSwap | BuiltinFn::ListSet => return None,
    })
}

fn is_compiler_builtin_name(name: &str) -> bool {
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "sqrt"
            | "cbrt"
            | "exp"
            | "ln"
            | "log"
            | "log2"
            | "log10"
            | "abs"
            | "floor"
            | "ceil"
            | "round"
            | "signum"
            | "sign"
            | "fract"
            | "deg"
            | "rad"
            | "seeded_rand"
            | "factorial"
            | "length"
            | "normalize"
            | "min"
            | "max"
            | "pow"
            | "hypot"
            | "step"
            | "atan2"
            | "seeded_noise"
            | "dot"
            | "cross"
            | "distance"
            | "clamp"
            | "lerp"
            | "mix"
            | "smoothstep"
            | "vec2"
            | "vec3"
            | "vec4"
            | "rgb"
            | "rgba"
            | "curve_at"
            | "curve_smooth"
    )
}
