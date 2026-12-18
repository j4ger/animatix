#[test]
fn closure_capture_pruning_shares_empty_and_keeps_only_referenced_vars() {
    use crate::ast::{BinaryOp, Expr};
    use crate::timeline::env::CapturedEnv;
    use crate::timeline::modifier_runtime::ir::{compile_expr, evaluate_compiled_expr};
    use crate::timeline::{Environment, Value};
    use std::sync::Arc;

    let mut env = Environment::new();
    env.set("offset", Value::Num(7.0));
    env.set("unused_big_list", Value::List(vec![Value::Num(1.0); 16].into()));

    // 0-free-var closure shares the global empty snapshot Arc.
    let pure_closure = compile_expr(&Expr::Closure(
        vec!["x".into()],
        Box::new(Expr::Binary(
            Box::new(Expr::Ident("x".into())),
            BinaryOp::Add,
            Box::new(Expr::Num(1.0)),
        )),
    ))
    .unwrap();
    let Value::Closure(_, _, pure_cap) = evaluate_compiled_expr(&pure_closure, &env).unwrap()
    else {
        panic!("expected closure");
    };
    assert!(pure_cap.0.is_empty());
    assert!(Arc::ptr_eq(&pure_cap.0, &CapturedEnv::empty().0));

    // Free-var closure captures `offset` + dotted properties under `box`, omits `unused_big_list`.
    env.set("box.x", Value::Num(25.0));
    let capturing_closure = compile_expr(&Expr::Closure(
        vec!["x".into()],
        Box::new(Expr::Binary(
            Box::new(Expr::Binary(
                Box::new(Expr::Ident("x".into())),
                BinaryOp::Add,
                Box::new(Expr::Ident("offset".into())),
            )),
            BinaryOp::Add,
            Box::new(Expr::Field(Box::new(Expr::Ident("box".into())), "x".into())),
        )),
    ))
    .unwrap();
    let Value::Closure(_, _, pruned_cap) =
        evaluate_compiled_expr(&capturing_closure, &env).unwrap()
    else {
        panic!("expected closure");
    };
    assert_eq!(pruned_cap.0.get("offset"), Some(&Value::Num(7.0)));
    assert_eq!(pruned_cap.0.get("box.x"), Some(&Value::Num(25.0)));
    assert!(!pruned_cap.0.contains_key("unused_big_list"));
}
