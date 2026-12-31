use super::helpers::*;

#[test]
fn parse_indexed_runtime_target() {
    // `bars[i].color = red` inside an `always` block should produce
    // TargetSegment::Indexed for the runtime index.
    let stmts = parse_ok("always { bars[i].color = red }");
    let always = stmts.iter().find(|s| matches!(s, Stmt::Always { .. })).unwrap();
    if let Stmt::Always { body, .. } = always {
        let assignment = body.iter().find(|s| matches!(s, Stmt::Assignment { .. })).unwrap();
        if let Stmt::Assignment {
            target, property, ..
        } = assignment
        {
            assert_eq!(target.len(), 1, "expected exactly one target segment");
            match &target[0] {
                TargetSegment::Indexed { base, .. } => {
                    assert_eq!(base, "bars");
                },
                other => panic!("expected Indexed segment, got {:?}", other),
            }
            assert_eq!(property, "color");
        } else {
            panic!("Expected Assignment");
        }
    } else {
        panic!("Expected Always");
    }
}

#[test]
fn parse_static_indexed_target() {
    // `bars[0].opacity = 0.5` should produce TargetSegment::Static("bars__0")
    let stmts = parse_ok("bars[0].opacity = 0.5");
    let stmt = stmts.iter().find(|s| matches!(s, Stmt::Assignment { .. })).unwrap();
    if let Stmt::Assignment {
        target, property, ..
    } = stmt
    {
        assert_eq!(target.len(), 1, "expected exactly one target segment");
        match &target[0] {
            TargetSegment::Static(s) => {
                assert_eq!(s, "bars__0", "static index should resolve to '__' notation");
            },
            other => panic!("expected Static segment, got {:?}", other),
        }
        assert_eq!(property, "opacity");
    } else {
        panic!("Expected Assignment");
    }
}

#[test]
fn parse_logical_operators_with_comparison_precedence() {
    let stmts = parse_ok("let x = t > 0 && t < 1 || flag");
    let Stmt::LetDecl { value, .. } = &stmts[0] else {
        panic!("expected let declaration");
    };
    let Expr::Binary(left_or, BinaryOp::Or, right) = value else {
        panic!("expected top-level ||, got: {:?}", value);
    };
    assert_eq!(right.as_ref(), &Expr::Ident("flag".to_string()));
    let Expr::Binary(left_and, BinaryOp::And, _) = left_or.as_ref() else {
        panic!("expected left side to be &&, got: {:?}", left_or);
    };
    assert!(matches!(left_and.as_ref(), Expr::Binary(_, BinaryOp::Gt, _)));
}

#[test]
fn parse_power_binds_tighter_than_multiplication() {
    let stmts = parse_ok("let x = a + b * c ^ d");
    let Stmt::LetDecl { value, .. } = &stmts[0] else {
        panic!("expected let declaration");
    };
    let Expr::Binary(_, BinaryOp::Add, right_add) = value else {
        panic!("expected top-level +, got: {:?}", value);
    };
    let Expr::Binary(_, BinaryOp::Mul, right_mul) = right_add.as_ref() else {
        panic!("expected multiplication below addition, got: {:?}", right_add);
    };
    assert!(
        matches!(right_mul.as_ref(), Expr::Binary(_, BinaryOp::Pow, _)),
        "expected power to bind tighter than multiplication, got: {:?}",
        right_mul
    );
}

#[test]
fn parse_single_parenthesized_expression_is_not_tuple() {
    let stmts = parse_ok("let x = (a + b)");
    let Stmt::LetDecl { value, .. } = &stmts[0] else {
        panic!("expected let declaration");
    };
    assert!(
        matches!(value, Expr::Binary(_, BinaryOp::Add, _)),
        "expected parenthesized binary expression, got: {:?}",
        value
    );
}

#[test]
fn parse_inline_for_loop_index_variable() {
    let stmts = parse_ok(
        "#0s\nrow: Row {\n  for item, i in {1, 2, 3} {\n    box[i]: Rect, size: (10, item)\n  }\n}\n",
    );
    let Stmt::Keyframe { body, .. } = &stmts[0] else {
        panic!("expected keyframe");
    };
    let Stmt::ActorDecl { children, .. } = &body[0] else {
        panic!("expected actor declaration");
    };
    match &children[0] {
        InlineItem::ForLoop { var, index_var, .. } => {
            assert_eq!(var, &LoopPattern::Single("item".to_string()));
            assert_eq!(index_var.as_deref(), Some("i"));
        },
        other => panic!("expected inline for loop, got: {:?}", other),
    }
}

#[test]
fn parse_unary_minus_on_dotted_path() {
    let stmts = parse_ok("let y = -geo.y_hi");
    let Stmt::LetDecl { value, .. } = &stmts[0] else {
        panic!("expected let declaration");
    };
    match value {
        Expr::Unary(UnaryOp::Neg, inner) => match inner.as_ref() {
            Expr::Field(_, field) => assert_eq!(field, "y_hi"),
            other => panic!("expected Expr::Field inside Unary(Neg), got: {:?}", other),
        },
        other => panic!("expected Expr::Unary(Neg, ...), got: {:?}", other),
    }
}

#[test]
fn parse_method_call_with_binary_expression_argument() {
    let stmts = parse_ok("let pt = g.map(1.0 + 1.0, 2.0)");
    let Stmt::LetDecl { value, .. } = &stmts[0] else {
        panic!("expected let declaration");
    };
    match value {
        Expr::Call(callee, args) => {
            assert_eq!(callee.callable_name().as_deref(), Some("g.map"));
            assert_eq!(args.len(), 2);
            assert!(matches!(&args[0].value, Expr::Binary(_, BinaryOp::Add, _)));
        },
        other => panic!("expected Expr::Call, got: {:?}", other),
    }
}

#[test]
fn test_let_decl_types() {
    for (source, name, value) in [
        ("let a = 42", "a", Expr::Num(42.0)),
        ("let b = 3.25", "b", Expr::Num(3.25)),
        ("let c = true", "c", Expr::Bool(true)),
        ("let d = false", "d", Expr::Bool(false)),
        ("let e = null", "e", Expr::Null),
        ("let f = \"string\"", "f", Expr::Str("string".to_string())),
    ] {
        let stmt = parse_single_stmt(source);
        assert_eq!(
            stmt,
            Stmt::LetDecl {
                is_pub: false,
                name: name.to_string(),
                value,
                span: Some(crate::ast::Span::new(1, 1, 1, source.len() + 1))
            },
            "let declaration for {source:?}"
        );
    }
}

#[test]
fn test_pub_let_declaration() {
    assert_eq!(
        parse_single_stmt("pub let rate = 3.25"),
        Stmt::LetDecl {
            is_pub: true,
            name: "rate".to_string(),
            value: Expr::Num(3.25),
            span: Some(crate::ast::Span::new(1, 1, 1, 20)),
        }
    );
}

#[test]
fn test_on_is_not_reserved_identifier() {
    assert_eq!(
        parse_single_stmt("let on = 1"),
        Stmt::LetDecl {
            is_pub: false,
            name: "on".to_string(),
            value: Expr::Num(1.0),
            span: Some(crate::ast::Span::new(1, 1, 1, 11)),
        }
    );
}

#[test]
fn test_collections() {
    for (source, name, value) in [
        (
            "let coords = (10, 20.5)",
            "coords",
            Expr::Tuple(vec![Expr::Num(10.0), Expr::Num(20.5)]),
        ),
        (
            "let arr = {a, b}",
            "arr",
            Expr::List(vec![Expr::Ident("a".to_string()), Expr::Ident("b".to_string())]),
        ),
        (
            "let pct = (50%, 25%)",
            "pct",
            Expr::Tuple(vec![Expr::Percent(50.0), Expr::Percent(25.0)]),
        ),
    ] {
        assert_eq!(
            parse_single_stmt(source),
            Stmt::LetDecl {
                is_pub: false,
                name: name.to_string(),
                value,
                span: Some(crate::ast::Span::new(1, 1, 1, source.len() + 1))
            },
            "collection literal for {source:?}"
        );
    }
}

#[test]
fn test_assignments_and_paths() {
    let stmt = parse_single_stmt("morpher.size = (100, 100) [2s, ease: ease_out]");
    if let Stmt::Assignment {
        target,
        property,
        value,
        modifiers,
        easing,
        ..
    } = stmt
    {
        assert_eq!(target, vec![TargetSegment::Static("morpher".to_string())]);
        assert_eq!(property, "size");
        assert_eq!(value, Expr::Tuple(vec![Expr::Num(100.0), Expr::Num(100.0)]));
        assert_eq!(modifiers.len(), 1);
        assert_eq!(modifiers[0].value, Expr::Duration(2.0));
        assert_eq!(easing, Some(crate::easing::Easing::EaseOut));
    } else {
        panic!("expected Assignment");
    }

    let stmt = parse_single_stmt("btn.at = (100, 100) [ease: linear]");
    if let Stmt::Assignment { easing, .. } = stmt {
        assert_eq!(easing, Some(crate::easing::Easing::Linear));
    } else {
        panic!("expected Assignment");
    }

    let stmt = parse_single_stmt("btn.opacity = 0.5 [ease: bounce_in]");
    if let Stmt::Assignment { easing, .. } = stmt {
        assert_eq!(easing, Some(crate::easing::Easing::Bounce));
    } else {
        panic!("expected Assignment");
    }

    let stmt = parse_single_stmt("left.badge.color = red");
    if let Stmt::Assignment {
        target,
        property,
        value,
        ..
    } = stmt
    {
        assert_eq!(
            target,
            vec![
                TargetSegment::Static("left".to_string()),
                TargetSegment::Static("badge".to_string())
            ]
        );
        assert_eq!(property, "color");
        assert_eq!(value, Expr::Ident("red".to_string()));
    } else {
        panic!("expected Assignment");
    }

    for (source, name, segments) in [
        ("let x = container.child", "x", &["container", "child"][..]),
        ("let fill = left.badge.color", "fill", &["left", "badge", "color"][..]),
        ("let center = scene.center", "center", &["scene", "center"][..]),
    ] {
        assert_eq!(
            parse_single_stmt(source),
            Stmt::LetDecl {
                is_pub: false,
                name: name.to_string(),
                value: segments
                    .iter()
                    .skip(1)
                    .fold(Expr::Ident(segments[0].to_string()), |receiver, field| {
                        Expr::Field(Box::new(receiver), (*field).to_string())
                    }),
                span: Some(crate::ast::Span::new(1, 1, 1, source.len() + 1)),
            },
            "path expression for {source:?}"
        );
    }
}

#[test]
fn test_sequence_parse() {
    let stmt = parse_single_stmt(
        "sequence { fade_in(target: badge, duration: 500ms) badge.color = red [250ms, delay: 100ms] }",
    );
    if let Stmt::Sequence { body, .. } = stmt {
        assert_eq!(body.len(), 2);
        assert!(matches!(
            &body[0],
            Stmt::Expr {
                expr: Expr::Call(..),
                ..
            }
        ));
        assert!(matches!(&body[1], Stmt::Assignment { .. }));
    } else {
        panic!("expected Sequence, got {stmt:?}");
    }
}

#[test]
fn duration_suffix_is_not_parsed_as_collection_index() {
    let assignment = parse_single_stmt("badge.opacity = 0.25[500ms]");
    match assignment {
        Stmt::Assignment {
            value, modifiers, ..
        } => {
            assert_eq!(value, Expr::Num(0.25));
            assert_eq!(modifiers.len(), 1);
            assert_eq!(modifiers[0].value, Expr::Duration(0.5));
        },
        other => panic!("expected Assignment, got {other:?}"),
    }

    let actor = parse_single_stmt("badge: Ellipse, opacity: 0.25[500ms]");
    match actor {
        Stmt::ActorDecl {
            props, modifiers, ..
        } => {
            assert_eq!(props[0].value, Expr::Num(0.25));
            assert_eq!(modifiers.len(), 1);
            assert_eq!(modifiers[0].value, Expr::Duration(0.5));
        },
        other => panic!("expected ActorDecl, got {other:?}"),
    }
}

#[test]
fn test_stagger_parse() {
    let stmt = parse_single_stmt(
        "stagger [150ms] { fade_in(target: first, duration: 200ms) second.color = red [100ms] }",
    );
    if let Stmt::Stagger {
        modifiers, body, ..
    } = stmt
    {
        assert_eq!(modifiers.len(), 1);
        assert_eq!(modifiers[0].value, Expr::Duration(0.15));
        assert_eq!(body.len(), 2);
    } else {
        panic!("expected Stagger, got {stmt:?}");
    }

    let stmt =
        parse_single_stmt("stagger [each: 150ms] { fade_in(target: first, duration: 200ms) }");
    if let Stmt::Stagger {
        modifiers, body, ..
    } = stmt
    {
        assert_eq!(modifiers.len(), 1);
        assert_eq!(modifiers[0].name.as_deref(), Some("each"));
        assert_eq!(modifiers[0].value, Expr::Duration(0.15));
        assert_eq!(body.len(), 1);
    } else {
        panic!("expected Stagger, got {stmt:?}");
    }
}

#[test]
fn test_config_parse() {
    let stmts = parse_ok("config { theme: \"studio\" }");
    if let Stmt::Config { settings, .. } = &stmts[0] {
        assert_eq!(settings.len(), 1);
        assert_eq!(settings[0].name, "theme");
        assert_eq!(settings[0].value, Expr::Str("studio".to_string()));
    } else {
        panic!("expected Config");
    }
}

#[test]
fn test_qualified_play_parse() {
    let stmts = parse_ok("play module::SceneName [fade, 300ms]");
    if let Stmt::Play { scene_name, .. } = &stmts[0] {
        assert_eq!(scene_name, "module::SceneName");
    } else {
        panic!("expected Play");
    }
}

#[test]
fn test_actor_decl_full() {
    let stmt = parse_single_stmt("circle: Ellipse, radius: 50, color: blue [2s, ease: bounce]");
    if let Stmt::ActorDecl {
        label,
        ty,
        props,
        modifiers,
        ..
    } = stmt
    {
        assert_eq!(label, "circle");
        assert_eq!(ty, "Ellipse");
        assert_eq!(props.len(), 2);
        assert_eq!(props[0].name, "radius");
        assert_eq!(props[0].value, Expr::Num(50.0));
        assert_eq!(props[1].name, "color");
        assert_eq!(props[1].value, Expr::Ident("blue".to_string()));
        assert_eq!(modifiers.len(), 2);
    } else {
        panic!("expected ActorDecl");
    }
}

#[test]
fn test_actor_decl_modifiers_and_paths() {
    let stmt = parse_single_stmt(
        "badge: Ellipse, radius: 20 [delay: 250ms, ease: ease_in, ease: bounce_in]",
    );
    if let Stmt::ActorDecl { modifiers, .. } = stmt {
        assert_eq!(modifiers.len(), 3);
        assert_eq!(modifiers[0].name.as_deref(), Some("delay"));
        assert_eq!(modifiers[1].name.as_deref(), Some("ease"));
        assert_eq!(modifiers[2].name.as_deref(), Some("ease"));
    } else {
        panic!("expected ActorDecl");
    }

    let stmt = parse_single_stmt("badge: Ellipse, color: auto, stroke: theme.color.ink");
    if let Stmt::ActorDecl { props, .. } = stmt {
        assert_eq!(props[1].name, "stroke");
        assert_eq!(
            props[1].value,
            Expr::Field(
                Box::new(Expr::Field(
                    Box::new(Expr::Ident("theme".to_string())),
                    "color".to_string()
                )),
                "ink".to_string()
            )
        );
    } else {
        panic!("expected ActorDecl");
    }

    let stmt = parse_single_stmt(
        "icon: Svg { source: \"vector.svg\", anchor: scene.top, offset: (0, 24) }",
    );
    if let Stmt::ActorDecl { ty, props, .. } = stmt {
        assert_eq!(ty, "Svg");
        assert_eq!(props.len(), 3);
        assert_eq!(props[1].name, "anchor");
        assert_eq!(
            props[1].value,
            Expr::Field(Box::new(Expr::Ident("scene".to_string())), "top".to_string())
        );
    } else {
        panic!("expected Svg ActorDecl");
    }
}

#[test]
fn parses_and_formats_bare_statement_level_anonymous_actor() {
    let src = "#0s\nRect((360, 120)), at: (50%, 50%), rotate: 45deg\n";
    let stmts = parse_ok(src);
    assert_eq!(stmts.len(), 1);
    let body = match &stmts[0] {
        Stmt::Keyframe { body, .. } => body,
        other => panic!("expected Keyframe, got {other:?}"),
    };
    assert_eq!(body.len(), 1);
    match &body[0] {
        Stmt::ActorDecl {
            is_anonymous,
            label,
            ty,
            props,
            ..
        } => {
            assert!(*is_anonymous);
            assert!(label.is_empty());
            assert_eq!(ty, "Rect");
            assert!(
                props.iter().any(|p| p.name == "rotate" && matches!(p.value, Expr::Angle(45.0)))
            );
        },
        other => panic!("expected ActorDecl, got {other:?}"),
    }
    let formatted = crate::formatter::Formatter::default().format(&stmts);
    assert!(
        formatted.contains("Rect((360, 120)), at: (50%, 50%), rotate: 45deg"),
        "formatted: {formatted}"
    );
    assert!(!formatted.contains("_: Rect"), "bare anonymous should stay bare: {formatted}");
}
