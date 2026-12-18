//! Unified strict static-typed compiler pipeline:
//! AST -> Typed Arena HIR (`hir`, `lower`) -> Optimization (`opt`) -> 8-byte Dual-Rail VM (`vm`).
#![allow(dead_code)] // Phase 3 will wire production consumers to this module.

use animatix_syntax::ast::{Expr, Stmt};

use crate::timeline::vm::{CompiledProgram, compile_hir_to_vm};

pub(crate) mod hir;
pub(crate) mod lower;
pub(crate) mod opt;

#[allow(unused_imports)]
pub(crate) use hir::{
    FormatPart, FormatSpec, HirConst, HirExpr, HirModule, HirTy, HostReadDesc, HostWriteDesc,
    TypedList,
};
#[allow(unused_imports)]
pub(crate) use lower::{CompileContext, CompileError, Lowerer, UserFnDef};

/// Lower, optimize, and compile a single expression to an 8-byte Dual-Rail VM program.
pub(crate) fn compile_expr(
    expr: &Expr,
    ctx: &CompileContext<'_>,
) -> Result<CompiledProgram, CompileError> {
    let mut module = Lowerer::new(ctx).lower_expr_root(expr)?;
    opt::optimize_module(&mut module);
    compile_hir_to_vm(&module)
}

/// Lower, optimize, and compile a typed function body (with optional tail expression)
/// for scalar/vector evaluation (e.g. `plot`, `Surface`, `Heatmap`, user math functions).
pub(crate) fn compile_scalar_fn(
    params: &[(&str, HirTy)],
    body: &[Stmt],
    tail: Option<&Expr>,
    base_ctx: &CompileContext<'_>,
) -> Result<CompiledProgram, CompileError> {
    let mut ctx = base_ctx.clone();
    for &(name, ty) in params {
        ctx.slots.push((name.to_string(), ty, true, false));
    }
    let mut module = Lowerer::new(&ctx).lower_block_root(body, tail)?;
    opt::optimize_module(&mut module);
    compile_hir_to_vm(&module)
}

/// Lower, optimize, and compile a stateful `evolve` step body over persistent state slots.
pub(crate) fn compile_evolve_step(
    state_slots: &[(&str, HirTy)],
    body: &[Stmt],
    base_ctx: &CompileContext<'_>,
) -> Result<CompiledProgram, CompileError> {
    let mut ctx = base_ctx.clone();
    for &(name, ty) in state_slots {
        ctx.slots.push((name.to_string(), ty, false, true));
    }
    let mut module = Lowerer::new(&ctx).lower_block_root(body, None)?;
    opt::optimize_module(&mut module);
    compile_hir_to_vm(&module)
}

/// Lower, optimize, and compile a modifier block (`always { ... }`) with host reads/writes.
pub(crate) fn compile_modifier_block(
    body: &[Stmt],
    ctx: &CompileContext<'_>,
) -> Result<CompiledProgram, CompileError> {
    let mut module = Lowerer::new(ctx).lower_block_root(body, None)?;
    opt::optimize_module(&mut module);
    compile_hir_to_vm(&module)
}

/// Evaluate an expression at compile time if it lowers and constant-folds to a pure `HirConst`.
pub(crate) fn eval_const_if_pure(expr: &Expr, ctx: &CompileContext<'_>) -> Option<HirConst> {
    let mut module = Lowerer::new(ctx).lower_expr_root(expr).ok()?;
    opt::optimize_module(&mut module);
    if !module.body.is_empty() {
        return None;
    }
    let out = module.output?;
    match &module.expr(out).expr {
        HirExpr::Const(c) => Some(c.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use animatix_syntax::ast::{BinaryOp, Expr};

    use super::*;

    #[test]
    fn eval_const_if_pure_folds_algebraic_peepholes() {
        let expr = Expr::Binary(
            Box::new(Expr::call("pow", vec![Expr::Num(4.0), Expr::Num(2.0)])),
            BinaryOp::Add,
            Box::new(Expr::Field(
                Box::new(Expr::Tuple(vec![Expr::Num(3.0), Expr::Num(9.0)])),
                "y".to_string(),
            )),
        );
        assert_eq!(
            eval_const_if_pure(&expr, &CompileContext::default()),
            Some(HirConst::Scalar(25.0))
        );
    }

    #[test]
    fn eval_const_if_pure_returns_none_for_parameter_expr() {
        let ctx = CompileContext::default().with_param("x", HirTy::Scalar);
        let expr = Expr::Binary(
            Box::new(Expr::Ident("x".into())),
            BinaryOp::Add,
            Box::new(Expr::Num(1.0)),
        );
        assert_eq!(eval_const_if_pure(&expr, &ctx), None);
    }
}
