//! Modifier execution (`ModifierBlock` + Dual-Rail VM + direct-AST fallback)
//! and compiler/VM expression parity tests.

use animatix::ast::{
    AssignOp, BinaryOp, Expr, LoopPattern, MatchPattern, Property, Stmt, TargetSegment, UnaryOp,
};
use animatix::timeline::compiler::{
    CompileContext, HirConst, HirTy, compile_expr, compile_modifier_block, eval_const_if_pure,
};
use animatix::timeline::modifiers::{
    ModifierBlock, ModifierOverrides, ModifierValidateError, execute_modifier_block,
};
use animatix::timeline::{
    Environment, EvalError, SceneDimensions, Timeline, Value, evaluate_expr, load_standard_library,
};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::sync::Arc;

fn num(value: f64) -> Expr {
    Expr::Num(value)
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn bin(left: Expr, op: BinaryOp, right: Expr) -> Expr {
    Expr::Binary(Box::new(left), op, Box::new(right))
}

fn static_target(segments: &[&str]) -> Vec<TargetSegment> {
    segments.iter().map(|s| TargetSegment::Static((*s).to_string())).collect()
}

fn indexed_target(base: &str, index: Expr) -> Vec<TargetSegment> {
    vec![TargetSegment::Indexed {
        base: base.to_string(),
        index: Box::new(index),
    }]
}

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

fn let_decl(name: &str, value: Expr) -> Stmt {
    Stmt::LetDecl {
        is_pub: false,
        name: name.to_string(),
        value,
        span: None,
    }
}

fn always(body: Vec<Stmt>) -> Vec<Stmt> {
    vec![Stmt::Always { body, span: None }]
}

fn actor(label: &str, ty: &str, props: &[(&str, Expr)]) -> Stmt {
    Stmt::ActorDecl {
        is_pub: false,
        is_anonymous: false,
        label: label.to_string(),
        array_index: None,
        ty: ty.to_string(),
        positional_args: vec![],
        props: props
            .iter()
            .map(|(name, value)| Property::new((*name).to_string(), value.clone()))
            .collect(),
        modifiers: vec![],
        children: vec![],
        span: None,
    }
}

fn eval_let_in_block(expr: Expr, env: &mut Environment) -> Result<Value, EvalError> {
    let block = ModifierBlock::new(vec![let_decl("__result", expr)]);
    let mut overrides = ModifierOverrides::default();
    execute_modifier_block(&block, env, &mut overrides)?;
    Ok(env.get("__result").expect("result binding"))
}

#[test]
fn modifier_block_validates_assignments_lets_conditionals_and_comments() {
    let program = always(vec![
        Stmt::Comment("ignored".into(), None),
        let_decl("k", bin(ident("t"), BinaryOp::Mul, num(2.0))),
        Stmt::Conditional {
            condition: bin(ident("k"), BinaryOp::Gt, num(1.0)),
            then_branch: vec![assignment(static_target(&["dot"]), "opacity", num(1.0))],
            else_branch: Some(vec![assignment(static_target(&["dot"]), "opacity", num(0.2))]),
            span: None,
        },
    ]);
    let block = ModifierBlock::from_program(&program).expect("valid modifier block");
    assert_eq!(block.statements.len(), 2, "comments should be stripped");

    let mut env = Environment::new();
    env.set("t", Value::Num(1.0));
    let mut overrides = ModifierOverrides::default();
    execute_modifier_block(&block, &mut env, &mut overrides).expect("exec");
    assert_eq!(overrides["dot"]["opacity"], Value::Num(1.0));
}

#[test]
fn modifier_block_rejects_compound_assignment_and_broadcast_target() {
    let compound = Stmt::Assignment {
        target: static_target(&["dot"]),
        property: "opacity".into(),
        op: AssignOp::AddAssign,
        easing: None,
        value: num(0.1),
        modifiers: vec![],
        span: None,
        value_span: None,
    };
    assert_eq!(
        ModifierBlock::from_body(&[compound]),
        Err(ModifierValidateError::CompoundAssignment)
    );

    let broadcast = Stmt::Assignment {
        target: vec![TargetSegment::Wildcard {
            base: "dots".into(),
        }],
        property: "opacity".into(),
        op: AssignOp::Set,
        easing: None,
        value: num(0.5),
        modifiers: vec![],
        span: None,
        value_span: None,
    };
    assert_eq!(
        ModifierBlock::from_body(&[broadcast]),
        Err(ModifierValidateError::BroadcastTarget)
    );
}

#[test]
fn bare_always_assignment_writes_frame_variable() {
    let block = ModifierBlock::from_body(&[
        assignment(vec![], "freq", bin(ident("t"), BinaryOp::Mul, num(3.0))),
        assignment(static_target(&["box"]), "opacity", ident("freq")),
    ])
    .expect("bare assignment is valid");
    let mut env = Environment::new();
    env.set("t", Value::Num(0.25));
    let mut overrides = ModifierOverrides::default();
    execute_modifier_block(&block, &mut env, &mut overrides).expect("exec");
    assert_eq!(env.get("freq"), Some(Value::Num(0.75)));
    assert_eq!(overrides["box"]["opacity"], Value::Num(0.75));
}

#[test]
fn compiler_vm_matches_evaluate_expr_for_math_and_builtins() {
    let mut env = Environment::new();
    load_standard_library(&mut env);
    env.set("t", Value::Num(0.65));

    let ctx = CompileContext::default().with_param("t", HirTy::Scalar);
    let exprs = [
        bin(bin(ident("t"), BinaryOp::Mul, num(3.0)), BinaryOp::Add, num(1.5)),
        Expr::call("sin", vec![bin(ident("t"), BinaryOp::Mul, num(2.0))]),
        Expr::call("cos", vec![ident("t")]),
        Expr::call("abs", vec![Expr::Unary(UnaryOp::Neg, Box::new(ident("t")))]),
        Expr::call("sqrt", vec![bin(ident("t"), BinaryOp::Add, num(1.0))]),
        Expr::call("clamp", vec![ident("t"), num(0.0), num(0.5)]),
        Expr::call("lerp", vec![num(10.0), num(20.0), ident("t")]),
        Expr::call("min", vec![ident("t"), num(0.4)]),
        Expr::call("max", vec![ident("t"), num(0.8)]),
        Expr::call("pow", vec![bin(ident("t"), BinaryOp::Add, num(1.0)), num(3.0)]),
    ];

    let mut scratch = SmallVec::<[f64; 32]>::new();
    for expr in &exprs {
        let ast_val = evaluate_expr(expr, &env).expect("ast eval").as_num();
        let prog = compile_expr(expr, &ctx).expect("vm compile");
        let vm_val = prog.eval_scalar_1(0.65, &mut scratch);
        assert!(
            (ast_val - vm_val).abs() < 1e-12,
            "parity mismatch for {expr:?}: ast={ast_val}, vm={vm_val}"
        );
    }
}

#[test]
fn factorial_and_sum_reject_invalid_args() {
    let mut env = Environment::new();
    load_standard_library(&mut env);

    for bad in [
        Expr::call("factorial", vec![num(-1.0)]),
        Expr::call("factorial", vec![num(1.5)]),
        Expr::call("sum", vec![Expr::List(vec![num(1.0), Expr::Str("bad".into())])]),
    ] {
        assert!(evaluate_expr(&bad, &env).is_err(), "expected AST error for {bad:?}");
        assert!(
            eval_let_in_block(bad.clone(), &mut env).is_err(),
            "expected block error for {bad:?}"
        );
    }
}

#[test]
fn rgb_and_rgba_use_only_normalized_channels() {
    let mut env = Environment::new();
    load_standard_library(&mut env);

    let ok_rgb = Expr::call("rgb", vec![num(0.2), num(0.4), num(0.8)]);
    assert_eq!(eval_let_in_block(ok_rgb, &mut env).unwrap(), Value::Color([0.2, 0.4, 0.8, 1.0]));

    let bad_rgb = Expr::call("rgb", vec![num(255.0), num(0.0), num(0.0)]);
    assert!(matches!(
        eval_let_in_block(bad_rgb, &mut env),
        Err(EvalError::ColorChannelOutOfRange { .. })
    ));
}

#[test]
fn indexed_and_dotted_indexed_targets_execute() {
    let block = ModifierBlock::from_body(&[
        assignment(indexed_target("ring", num(2.0)), "opacity", num(0.5)),
        assignment(
            vec![
                TargetSegment::Indexed {
                    base: "cards".to_string(),
                    index: Box::new(num(1.0)),
                },
                TargetSegment::Static("title".to_string()),
            ],
            "opacity",
            num(0.8),
        ),
    ])
    .expect("valid indexed block");

    let mut env = Environment::new();
    let mut overrides = ModifierOverrides::default();
    execute_modifier_block(&block, &mut env, &mut overrides).expect("exec");
    assert_eq!(overrides["ring__2"]["opacity"], Value::Num(0.5));
    assert_eq!(overrides["cards__1.title"]["opacity"], Value::Num(0.8));
}

#[test]
fn runtime_object_and_nested_object_field_writes() {
    let mut inner = HashMap::new();
    inner.insert("x".to_string(), Value::Num(1.0));
    let mut outer = HashMap::new();
    outer.insert("pos".to_string(), Value::Object("Point".into(), Arc::new(inner)));

    let mut env = Environment::new();
    env.set("cfg", Value::Object("Config".into(), Arc::new(outer)));

    let block =
        ModifierBlock::from_body(&[assignment(static_target(&["cfg", "pos"]), "x", num(42.0))])
            .expect("valid");
    let mut overrides = ModifierOverrides::default();
    execute_modifier_block(&block, &mut env, &mut overrides).expect("exec");

    assert_eq!(env.get_path("cfg.pos.x"), Some(Value::Num(42.0)));
    assert!(overrides.is_empty(), "object writes should mutate env, not actor overrides");
}

#[test]
fn nested_loops_restore_shadowed_bindings_even_after_errors() {
    let mut env = Environment::new();
    env.set("i", Value::Num(99.0));
    env.set("j", Value::Num(88.0));

    let failing = ModifierBlock::new(vec![Stmt::ForLoop {
        var: LoopPattern::Single("i".into()),
        index_var: None,
        iterable: Expr::List(vec![num(1.0), num(2.0)]),
        body: vec![Stmt::ForLoop {
            var: LoopPattern::Single("j".into()),
            index_var: None,
            iterable: Expr::List(vec![num(10.0)]),
            body: vec![let_decl("boom", ident("missing_var"))],
            modifiers: vec![],
            span: None,
        }],
        modifiers: vec![],
        span: None,
    }]);

    let mut overrides = ModifierOverrides::default();
    assert!(execute_modifier_block(&failing, &mut env, &mut overrides).is_err());
    assert_eq!(env.get("i"), Some(Value::Num(99.0)));
    assert_eq!(env.get("j"), Some(Value::Num(88.0)));
}

#[test]
fn for_loop_binds_index_var_and_destructures_color() {
    let block = ModifierBlock::new(vec![
        Stmt::ForLoop {
            var: LoopPattern::Single("v".into()),
            index_var: Some("idx".into()),
            iterable: Expr::List(vec![num(10.0), num(20.0)]),
            body: vec![assignment(
                indexed_target("bar", ident("idx")),
                "opacity",
                bin(ident("v"), BinaryOp::Div, num(100.0)),
            )],
            modifiers: vec![],
            span: None,
        },
        Stmt::ForLoop {
            var: LoopPattern::Tuple(vec!["r".into(), "g".into(), "b".into(), "a".into()]),
            index_var: None,
            iterable: Expr::List(vec![Expr::Color([255, 128, 0, 255])]),
            body: vec![assignment(
                static_target(&["swatch"]),
                "opacity",
                ident("r"),
            )],
            modifiers: vec![],
            span: None,
        },
    ]);

    let mut env = Environment::new();
    let mut overrides = ModifierOverrides::default();
    execute_modifier_block(&block, &mut env, &mut overrides).expect("exec");
    assert_eq!(overrides["bar__0"]["opacity"], Value::Num(0.1));
    assert_eq!(overrides["bar__1"]["opacity"], Value::Num(0.2));
    assert_eq!(overrides["swatch"]["opacity"], Value::Num(1.0));
}

#[test]
fn reactive_timeline_compiles_and_executes_through_apply_modifier_program() {
    let program = vec![
        actor(
            "dot",
            "Circle",
            &[
                ("radius", num(10.0)),
                ("at", Expr::Tuple(vec![num(0.0), num(0.0)])),
            ],
        ),
        Stmt::Always {
            body: vec![
                let_decl(
                    "x",
                    bin(num(100.0), BinaryOp::Add, bin(ident("t"), BinaryOp::Mul, num(50.0))),
                ),
                assignment(
                    static_target(&["dot"]),
                    "at",
                    Expr::Tuple(vec![ident("x"), num(200.0)]),
                ),
            ],
            span: None,
        },
    ];
    let timeline = Timeline::build(&program);
    assert_eq!(timeline.modifier_programs.len(), 1);

    let dims = SceneDimensions::default();
    let mut overrides = animatix::timeline::FrameOverrides::default();
    let mut env = timeline.build_frame_env(500, dims, &overrides);
    for prog in &timeline.modifier_programs {
        timeline
            .apply_modifier_program(prog, 500, dims, &mut env, &mut overrides)
            .expect("apply modifier");
    }
    assert_eq!(overrides.get_value(&timeline, "dot", "at"), Some(&Value::Vec2([125.0, 200.0])));
}

#[test]
fn construct_expr_and_match_execute_in_fallback_path() {
    let mut env = Environment::new();
    env.set("k", Value::Num(2.0));

    let block = ModifierBlock::new(vec![
        let_decl(
            "pt",
            Expr::Construct(
                "Point".into(),
                vec![Property::new("x", num(3.0)), Property::new("y", num(4.0))],
            ),
        ),
        Stmt::Match {
            scrutinee: ident("k"),
            arms: vec![
                (
                    MatchPattern::Range(
                        Box::new(MatchPattern::Num(1.0)),
                        Box::new(MatchPattern::Num(3.0)),
                    ),
                    vec![assignment(
                        static_target(&["marker"]),
                        "opacity",
                        Expr::Field(Box::new(ident("pt")), "x".into()),
                    )],
                ),
                (
                    MatchPattern::Wildcard,
                    vec![assignment(static_target(&["marker"]), "opacity", num(0.0))],
                ),
            ],
            span: None,
        },
    ]);

    let mut overrides = ModifierOverrides::default();
    execute_modifier_block(&block, &mut env, &mut overrides).expect("exec");
    assert_eq!(overrides["marker"]["opacity"], Value::Num(3.0));
}

#[test]
fn color_builtins_accept_typed_colors_and_reject_strings() {
    let mut env = Environment::new();
    load_standard_library(&mut env);

    let valid = Expr::call(
        "lerp_color_oklab",
        vec![
            Expr::call("rgb", vec![num(0.0), num(0.0), num(0.0)]),
            Expr::call("rgb", vec![num(1.0), num(1.0), num(1.0)]),
            num(0.5),
        ],
    );
    match eval_let_in_block(valid, &mut env).unwrap() {
        Value::Color([r, g, b, a]) => {
            assert!((r - g).abs() < 1e-6 && (g - b).abs() < 1e-6);
            assert!(r > 0.3 && r < 0.5);
            assert!((a - 1.0).abs() < 1e-6);
        },
        other => panic!("expected Value::Color, got {other:?}"),
    }

    let invalid = Expr::call(
        "lerp_color_oklab",
        vec![
            Expr::Str("#000000".into()),
            Expr::Str("#ffffff".into()),
            num(0.5),
        ],
    );
    assert!(eval_let_in_block(invalid, &mut env).is_err());
}

#[test]
fn pure_color_and_compile_modifier_block_sanity() {
    let bytes = [0, 128, 255, 255];
    let expected = bytes.map(|c| f64::from(c) / 255.0);
    assert_eq!(
        eval_const_if_pure(&Expr::Color(bytes), &CompileContext::default()),
        Some(HirConst::Vec4(expected))
    );

    let ctx = CompileContext::default().with_param("t", HirTy::Scalar);
    let stmts = vec![assignment(
        static_target(&["dot"]),
        "opacity",
        Expr::call("clamp", vec![ident("t"), num(0.0), num(1.0)]),
    )];
    let prog = compile_modifier_block(&stmts, &ctx).expect("compile_modifier_block");
    assert_eq!(prog.host_writes.len(), 1);
    assert_eq!(prog.host_writes[0].target, "dot");
    assert_eq!(prog.host_writes[0].property, "opacity");

    // Verify Arc<ModifierBlock> static analysis methods.
    let block = Arc::new(ModifierBlock::from_body(&stmts).unwrap());
    let mut targets = std::collections::HashSet::new();
    block.collect_written_targets(&mut targets);
    assert!(targets.contains("dot"));
}
