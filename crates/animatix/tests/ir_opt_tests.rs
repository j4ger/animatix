//! Compiler HIR optimization and Dual-Rail VM execution tests.

use animatix::ast::{AssignOp, BinaryOp, Expr, MatchPattern, Stmt, TargetSegment, UnaryOp};
use animatix::timeline::compiler::{
    CompileContext, HirConst, HirExpr, HirTy, Lowerer, compile_expr, compile_modifier_block,
    eval_const_if_pure, opt::optimize_module,
};
use animatix::timeline::modifiers::{ModifierBlock, ModifierOverrides, execute_modifier_block};
use animatix::timeline::vm::{NoopHost, ObjVal};
use animatix::timeline::{Environment, Value, evaluate_expr};
use smallvec::SmallVec;

fn assignment(target: Vec<TargetSegment>, property: &str, value: Expr) -> Stmt {
    Stmt::Assignment {
        target,
        property: property.to_string(),
        op: AssignOp::Set,
        easing: None,
        value,
        modifiers: vec![],
        span: None,
        value_span: None,
    }
}

fn eval_vm_scalar_0(expr: &Expr) -> f64 {
    let ctx = CompileContext::default();
    let prog = compile_expr(expr, &ctx).expect("compile_expr");
    let mut f_regs = vec![0.0; prog.f_reg_count as usize];
    let mut o_regs = vec![ObjVal::Empty; prog.o_reg_count as usize];
    prog.exec_full(&mut f_regs, &mut o_regs, &mut NoopHost);
    f_regs[prog.output_slot.expect("output_slot") as usize]
}

#[test]
fn constant_unary_folding_parity() {
    let expr_neg = Expr::Unary(UnaryOp::Neg, Box::new(Expr::Num(5.0)));
    assert_eq!(
        eval_const_if_pure(&expr_neg, &CompileContext::default()),
        Some(HirConst::Scalar(-5.0))
    );
    assert_eq!(eval_vm_scalar_0(&expr_neg), -5.0);

    let expr_not_zero = Expr::Unary(UnaryOp::Not, Box::new(Expr::Bool(false)));
    assert_eq!(
        eval_const_if_pure(&expr_not_zero, &CompileContext::default()),
        Some(HirConst::Bool(true))
    );

    let expr_not_true = Expr::Unary(UnaryOp::Not, Box::new(Expr::Bool(true)));
    assert_eq!(
        eval_const_if_pure(&expr_not_true, &CompileContext::default()),
        Some(HirConst::Bool(false))
    );
}

#[test]
fn constant_binary_arithmetic_parity() {
    let cases = [
        (BinaryOp::Add, 10.0, 20.0, 30.0),
        (BinaryOp::Sub, 50.0, 15.0, 35.0),
        (BinaryOp::Mul, 6.0, 7.0, 42.0),
        (BinaryOp::Div, 20.0, 4.0, 5.0),
        (BinaryOp::Mod, 10.0, 3.0, 1.0),
    ];
    let ctx = CompileContext::default();
    for (op, a, b, expected) in cases {
        let expr = Expr::Binary(Box::new(Expr::Num(a)), op, Box::new(Expr::Num(b)));
        assert_eq!(eval_const_if_pure(&expr, &ctx), Some(HirConst::Scalar(expected)));
        assert_eq!(eval_vm_scalar_0(&expr), expected);
    }
}

#[test]
fn constant_binary_div_by_zero_parity() {
    let expr = Expr::Binary(Box::new(Expr::Num(10.0)), BinaryOp::Div, Box::new(Expr::Num(0.0)));
    let env = Environment::new();
    let ast_val = evaluate_expr(&expr, &env).unwrap().as_num();
    let vm_val = eval_vm_scalar_0(&expr);
    assert_eq!(ast_val.is_finite(), vm_val.is_finite());
}

#[test]
fn constant_select_folding_eliminates_dead_branch() {
    let expr_true = Expr::Conditional(
        Box::new(Expr::Bool(true)),
        Box::new(Expr::Num(100.0)),
        Box::new(Expr::Binary(
            Box::new(Expr::Ident("t".into())),
            BinaryOp::Mul,
            Box::new(Expr::Num(200.0)),
        )),
    );
    let ctx = CompileContext::default().with_param("t", HirTy::Scalar);
    assert_eq!(eval_const_if_pure(&expr_true, &ctx), Some(HirConst::Scalar(100.0)));

    let expr_false = Expr::Conditional(
        Box::new(Expr::Bool(false)),
        Box::new(Expr::Ident("t".into())),
        Box::new(Expr::Num(200.0)),
    );
    assert_eq!(eval_const_if_pure(&expr_false, &ctx), Some(HirConst::Scalar(200.0)));
}

#[test]
fn optimize_module_folds_algebraic_peepholes_and_builtins() {
    let ctx = CompileContext::default().with_param("x", HirTy::Scalar);

    // (2 + 3) * 4 -> 20
    let arith = Expr::Binary(
        Box::new(Expr::Binary(Box::new(Expr::Num(2.0)), BinaryOp::Add, Box::new(Expr::Num(3.0)))),
        BinaryOp::Mul,
        Box::new(Expr::Num(4.0)),
    );
    assert_eq!(eval_const_if_pure(&arith, &ctx), Some(HirConst::Scalar(20.0)));

    // sqrt(9) + abs(-4) + floor(2.9) -> 3 + 4 + 2 = 9
    let builtins = Expr::Binary(
        Box::new(Expr::Binary(
            Box::new(Expr::call("sqrt", vec![Expr::Num(9.0)])),
            BinaryOp::Add,
            Box::new(Expr::call("abs", vec![Expr::Num(-4.0)])),
        )),
        BinaryOp::Add,
        Box::new(Expr::call("floor", vec![Expr::Num(2.9)])),
    );
    assert_eq!(eval_const_if_pure(&builtins, &ctx), Some(HirConst::Scalar(9.0)));

    // pow(4, 2) + (3, 9).y -> 25
    let tuple_proj = Expr::Binary(
        Box::new(Expr::call("pow", vec![Expr::Num(4.0), Expr::Num(2.0)])),
        BinaryOp::Add,
        Box::new(Expr::Field(
            Box::new(Expr::Tuple(vec![Expr::Num(3.0), Expr::Num(9.0)])),
            "y".into(),
        )),
    );
    assert_eq!(eval_const_if_pure(&tuple_proj, &ctx), Some(HirConst::Scalar(25.0)));

    // pow(x, 2) compiles and evaluates accurately
    let sq = Expr::call("pow", vec![Expr::Ident("x".into()), Expr::Num(2.0)]);
    let prog = compile_expr(&sq, &ctx).expect("compile pow(x, 2)");
    let mut scratch = SmallVec::<[f64; 32]>::new();
    assert!((prog.eval_scalar_1(7.0, &mut scratch) - 49.0).abs() < 1e-12);
}

#[test]
fn optimize_module_propagates_constants_through_let_chain() {
    let body = vec![
        Stmt::LetDecl {
            is_pub: false,
            name: "a".to_string(),
            value: Expr::Num(10.0),
            span: None,
        },
        Stmt::LetDecl {
            is_pub: false,
            name: "b".to_string(),
            value: Expr::Binary(
                Box::new(Expr::Ident("a".into())),
                BinaryOp::Mul,
                Box::new(Expr::Num(3.0)),
            ),
            span: None,
        },
        assignment(
            vec![TargetSegment::Static("box".to_string())],
            "opacity",
            Expr::Binary(
                Box::new(Expr::Ident("b".into())),
                BinaryOp::Add,
                Box::new(Expr::Num(5.0)),
            ),
        ),
    ];
    let ctx = CompileContext::default();
    let mut module = Lowerer::new(&ctx).lower_block_root(&body, None).expect("lower");
    optimize_module(&mut module);

    // The final host write value should fold down to Const(35.0).
    let has_folded_35 = module.exprs.iter().any(
        |node| matches!(node.expr, HirExpr::Const(HirConst::Scalar(v)) if (v - 35.0).abs() < 1e-12),
    );
    assert!(has_folded_35, "expected constant-propagated 35.0 in HIR");

    // And the whole block should compile to a VM program cleanly.
    let prog = compile_modifier_block(&body, &ctx).expect("compile_modifier_block");
    assert_eq!(prog.host_writes.len(), 1);
    assert_eq!(prog.host_writes[0].target, "box");
    assert_eq!(prog.host_writes[0].property, "opacity");
}

#[test]
fn optimize_module_eliminates_dead_if_branches() {
    let body = vec![Stmt::Conditional {
        condition: Expr::Binary(Box::new(Expr::Num(2.0)), BinaryOp::Lt, Box::new(Expr::Num(5.0))),
        then_branch: vec![assignment(
            vec![TargetSegment::Static("dot".to_string())],
            "opacity",
            Expr::Num(1.0),
        )],
        else_branch: Some(vec![assignment(
            vec![TargetSegment::Static("dot".to_string())],
            "opacity",
            Expr::Num(0.0),
        )]),
        span: None,
    }];
    let ctx = CompileContext::default();
    let mut module = Lowerer::new(&ctx).lower_block_root(&body, None).expect("lower");
    optimize_module(&mut module);

    // Dead else branch should be pruned so no If statement remains.
    assert!(
        !module.body.iter().any(|&id| matches!(
            module.stmt(id),
            animatix::timeline::compiler::hir::HirStmt::If { .. }
        )),
        "constant-true If should be simplified to its then-branch"
    );
}

#[test]
fn match_compound_scrutinee_evaluated_once_in_modifier_block() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let counter = Arc::new(AtomicUsize::new(0));
    let counter_clone = Arc::clone(&counter);

    let mut env = Environment::new();
    env.set(
        "tick",
        Value::NativeFn(Arc::new(move |_args, _env| {
            let n = counter_clone.fetch_add(1, Ordering::SeqCst) + 1;
            Ok(Value::Num(n as f64))
        })),
    );

    let match_stmt = Stmt::Match {
        scrutinee: Expr::call("tick", vec![]),
        arms: vec![
            (
                MatchPattern::Num(99.0),
                vec![assignment(
                    vec![TargetSegment::Static("a".into())],
                    "opacity",
                    Expr::Num(0.1),
                )],
            ),
            (
                MatchPattern::Num(1.0),
                vec![assignment(
                    vec![TargetSegment::Static("a".into())],
                    "opacity",
                    Expr::Num(0.9),
                )],
            ),
            (
                MatchPattern::Wildcard,
                vec![assignment(
                    vec![TargetSegment::Static("a".into())],
                    "opacity",
                    Expr::Num(0.0),
                )],
            ),
        ],
        span: None,
    };

    let block = ModifierBlock::from_body(&[match_stmt]).expect("valid match block");
    let mut overrides = ModifierOverrides::default();
    execute_modifier_block(&block, &mut env, &mut overrides).expect("execute match");

    assert_eq!(
        counter.load(Ordering::SeqCst),
        1,
        "compound match scrutinee must be evaluated exactly once"
    );
    assert_eq!(overrides["a"]["opacity"], Value::Num(0.9));
}
