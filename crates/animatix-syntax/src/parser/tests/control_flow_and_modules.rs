use super::helpers::*;

#[test]
fn test_callout_block_props_parse_as_actor_props() {
    let stmt =
        parse_single_stmt("note: Callout { target: bar[2], place: right, label: \"Look here\" }");
    if let Stmt::ActorDecl {
        ty,
        props,
        children,
        ..
    } = stmt
    {
        assert_eq!(ty, "Callout");
        assert_eq!(props.len(), 3);
        let target = props.iter().find(|p| p.name == "target").expect("target prop");
        assert!(matches!(target.value, Expr::Index(_, _)));
        assert!(props.iter().any(|p| p.name == "place"));
        assert!(children.is_empty());
    } else {
        panic!("expected Callout actor declaration, got {:?}", stmt);
    }
}

#[test]
fn test_actor_decl_nested_and_anonymous() {
    let stmt = parse_single_stmt("group: Group { a: Ellipse, size: 10, b: Rect, size: 20 }");
    let (label, ty, children) = actor_parts(stmt);
    assert_eq!(label, "group");
    assert_eq!(ty, "Group");
    assert_eq!(children.len(), 2);
    assert_eq!(labeled_item(&children[0]), ("a", "Ellipse"));
    assert_eq!(labeled_item(&children[1]), ("b", "Rect"));

    let stmt = parse_single_stmt("group: Group { Ellipse, size: 10, Rect, size: 20 }");
    let (_, _, children) = actor_parts(stmt);
    assert_eq!(children.len(), 2);
    assert!(matches!(&children[0], InlineItem::Anonymous { ty, .. } if ty == "Ellipse"));
    assert!(matches!(&children[1], InlineItem::Anonymous { ty, .. } if ty == "Rect"));

    let stmt = parse_single_stmt(
        "group: Group { a: Ellipse, size: 10 { child: Text, text: \"hi\" }, b: Rect, size: 20 }",
    );
    let (_, _, children) = actor_parts(stmt);
    assert_eq!(children.len(), 2);
    if let InlineItem::Labeled {
        children: subchildren,
        ..
    } = &children[0]
    {
        assert_eq!(subchildren.len(), 1);
        assert_eq!(labeled_item(&subchildren[0]), ("child", "Text"));
    } else {
        panic!("expected Labeled inline item with children");
    }
}

#[test]
fn test_compound_property_expressions() {
    let stmt = parse_single_stmt("axis: Line, from: (-40, 0), to: (40, 0), stroke_width: 3");
    if let Stmt::ActorDecl { props, .. } = stmt {
        assert_eq!(props.len(), 3);
        assert!(
            matches!(props[0].value, Expr::Tuple(ref v) if matches!(v[0], Expr::Unary(UnaryOp::Neg, _)))
        );
    } else {
        panic!("expected Line ActorDecl");
    }

    let stmt = parse_single_stmt(
        "badge: Polygon, points: {(-80, 0), (0, -70), (90, 0), (0, 80)}, color: cyan",
    );
    if let Stmt::ActorDecl { props, .. } = stmt {
        assert!(matches!(props[0].value, Expr::List(ref v) if v.len() == 4));
    } else {
        panic!("expected Polygon ActorDecl");
    }

    let stmt = parse_single_stmt(
        "guide: Path, commands: {move_to(-120, 0), line_to(-40, -80), close()}, stroke: white",
    );
    if let Stmt::ActorDecl { props, .. } = stmt {
        if let Expr::List(calls) = &props[0].value {
            assert_eq!(calls.len(), 3);
            assert!(
                matches!(&calls[0], Expr::Call(callee, _) if callee.callable_name().as_deref() == Some("move_to"))
            );
        } else {
            panic!("expected List of calls");
        }
    } else {
        panic!("expected Path ActorDecl");
    }
}

#[test]
fn test_keyframes() {
    let src = "#500ms\nlet x = 1\n#2.5s\nlet y = 2";
    let ast = parse_ok(src);
    assert_eq!(ast.len(), 2);
    if let Stmt::Keyframe { time, body, .. } = &ast[0] {
        assert_eq!(time, &Time::Milliseconds(500));
        assert_eq!(body.len(), 1);
    } else {
        panic!("expected Keyframe");
    }
    if let Stmt::Keyframe { time, body, .. } = &ast[1] {
        assert_eq!(time, &Time::Seconds(2.5));
        assert_eq!(body.len(), 1);
    } else {
        panic!("expected Keyframe");
    }
}

#[test]
fn test_relative_keyframes() {
    let src = "#0s\nlet x = 1\n#+500ms\nlet y = 2\n#+1.5s\nlet z = 3";
    let ast = parse_ok(src);
    assert_eq!(ast.len(), 3);
    assert!(matches!(&ast[0], Stmt::Keyframe { time: Time::Seconds(s), .. } if *s == 0.0));
    assert!(matches!(
        &ast[1],
        Stmt::RelativeKeyframe {
            offset: Time::Milliseconds(500),
            ..
        }
    ));
    assert!(
        matches!(&ast[2], Stmt::RelativeKeyframe { offset: Time::Seconds(s), .. } if (*s - 1.5).abs() < 1e-6)
    );
}

#[test]
fn function_returns_a_reusable_timeline_expression() {
    let ast = parse_ok(
        r#"
fn ticker(dot, lane_y: Num) -> Timeline {
  #{
    #0ms
    dot.at = (140, lane_y)
    #+250ms
    dot.at = (380, lane_y)
    #500ms
    dot.at = (620, lane_y)
  }
}
"#,
    );
    let Stmt::FnDecl {
        return_type: Some(TypeAnnotation::Timeline),
        body,
        ..
    } = &ast[0]
    else {
        panic!("expected a typed timeline function, got {:?}", ast[0]);
    };
    let [
        Stmt::Return {
            value: Some(Expr::Timeline(plan)),
            ..
        },
    ] = body.as_slice()
    else {
        panic!("expected final timeline expression to be the return value: {body:?}");
    };
    assert!(matches!(
        plan.statements.as_slice(),
        [
            Stmt::Keyframe {
                time: Time::Milliseconds(0),
                ..
            },
            Stmt::RelativeKeyframe {
                offset: Time::Milliseconds(250),
                ..
            },
            Stmt::Keyframe {
                time: Time::Milliseconds(500),
                ..
            },
        ]
    ));
}

#[test]
fn local_keyframes_parse_in_the_real_ticker_example() {
    let source = include_str!("../../../tests/fixtures/amx/animation/local_tickers.amx");
    let ast = parse_ok(source);
    let Stmt::FnDecl { body, .. } = ast
        .iter()
        .find(|stmt| matches!(stmt, Stmt::FnDecl { name, .. } if name == "ticker"))
        .expect("example declares ticker")
    else {
        panic!("expected ticker function")
    };
    assert!(matches!(
        body.as_slice(),
        [Stmt::Return {
            value: Some(Expr::Timeline(_)),
            ..
        }]
    ));
}

#[test]
fn pure_function_tail_expression_and_component_keyframe_restriction_remain() {
    let ast = parse_ok("fn twice(x: Num) -> Num { x * 2 }");
    assert!(matches!(
        &ast[0],
        Stmt::FnDecl {
            return_type: Some(_),
            body,
            ..
        } if matches!(body.as_slice(), [Stmt::Return { value: Some(Expr::Binary(_, BinaryOp::Mul, _)), .. }])
    ));

    assert!(parse_err("fn invalid() -> Num { #0ms\n return 1 }"));
    assert!(parse_err("component Lane { #0ms\n dot: Ellipse, at: (0, 0) }"));
}

#[test]
fn test_negative_relative_keyframes_rejected() {
    assert!(parse_err("#-1s\nlet x = 1"));
    assert!(parse_err("#+-1s\nlet x = 1"));
}

#[test]
fn test_conditionals() {
    let stmt = parse_single_stmt("if active { fade_in(target: btn, duration: 300ms) }");
    if let Stmt::Conditional {
        condition,
        then_branch,
        else_branch,
        ..
    } = stmt
    {
        assert_eq!(condition, Expr::Ident("active".to_string()));
        assert_eq!(then_branch.len(), 1);
        assert!(else_branch.is_none());
    } else {
        panic!("expected Conditional");
    }

    let stmt = parse_single_stmt(
        "if active { fade_in(target: btn, duration: 300ms) } else { fade_out(target: btn, duration: 300ms) }",
    );
    if let Stmt::Conditional { else_branch, .. } = stmt {
        assert!(else_branch.is_some());
    } else {
        panic!("expected Conditional with else");
    }

    let stmt = parse_single_stmt("pulse.size = if active { (120, 120) } else { (180, 180) }");
    if let Stmt::Assignment { value, .. } = stmt {
        assert!(matches!(value, Expr::Conditional(..)));
    } else {
        panic!("expected Assignment with Conditional Expr");
    }
}

#[test]
fn test_for_loops() {
    let stmt = parse_single_stmt("for (x, y) in points { fade_in(target: dot, duration: 300ms) }");
    if let Stmt::ForLoop {
        var,
        index_var,
        iterable,
        body,
        ..
    } = stmt
    {
        assert_eq!(var, LoopPattern::Tuple(vec!["x".to_string(), "y".to_string()]));
        assert!(index_var.is_none());
        assert_eq!(iterable, Expr::Ident("points".to_string()));
        assert_eq!(body.len(), 1);
    } else {
        panic!("expected ForLoop");
    }

    let stmt =
        parse_single_stmt("for (a, b), i in items { fade_in(target: dot, duration: 300ms) }");
    if let Stmt::ForLoop { var, index_var, .. } = stmt {
        assert_eq!(var, LoopPattern::Tuple(vec!["a".to_string(), "b".to_string()]));
        assert_eq!(index_var.as_deref(), Some("i"));
    } else {
        panic!("expected ForLoop");
    }

    let stmt =
        parse_single_stmt("group: Group { for (x, y), i in pts { dot[i]: Rect, at: (x, y) } }");
    let (_, _, children) = actor_parts(stmt);
    assert_eq!(children.len(), 1);
    match &children[0] {
        InlineItem::ForLoop {
            var,
            index_var,
            body,
            ..
        } => {
            assert_eq!(var, &LoopPattern::Tuple(vec!["x".to_string(), "y".to_string()]));
            assert_eq!(index_var.as_deref(), Some("i"));
            assert_eq!(body.len(), 1);
        },
        other => panic!("expected InlineItem::ForLoop, got {other:?}"),
    }
}

#[test]
fn test_imports() {
    let stmt = parse_single_stmt(r#"import "theme.amx" as theme"#);
    assert_eq!(
        stmt,
        Stmt::Import {
            path: "theme.amx".to_string(),
            alias: Some("theme".to_string()),
            span: None,
        }
    );

    let stmt = parse_single_stmt(r#"import "shared.amx""#);
    assert_eq!(
        stmt,
        Stmt::Import {
            path: "shared.amx".to_string(),
            alias: None,
            span: None,
        }
    );
}

#[test]
fn std_namespace_alias_is_reserved_for_standard_callables() {
    let (_, errors) = parse_source(r#"import "local.amx" as std"#);
    assert!(
        !errors.is_empty(),
        "the canonical `std::` namespace must not be shadowed: {errors:?}"
    );

    let (_, errors) = parse_source("#0s\n  let value = std::sin(0)");
    assert!(errors.is_empty(), "explicit standard calls should parse: {errors:?}");
}

#[test]
fn test_slot_marker_and_fill() {
    let stmt = parse_single_stmt("header: Col { @slot }");
    let (_, _, children) = actor_parts(stmt);
    assert_eq!(children.len(), 1);
    assert!(matches!(children[0], InlineItem::SlotMarker { .. }));

    let stmt = parse_single_stmt("footer: Col { @slot \n Text, text: \"Default\" }");
    let (_, _, children) = actor_parts(stmt);
    assert_eq!(children.len(), 2);
    assert!(matches!(children[0], InlineItem::SlotMarker { .. }));
    assert!(matches!(children[1], InlineItem::Anonymous { .. }));

    let stmt = parse_single_stmt(
        "slide: SlideLayout { @header { title: Text, text: \"Hello\" } @body { badge: Ellipse } }",
    );
    let (_, _, children) = actor_parts(stmt);
    assert_eq!(children.len(), 2);
    let (slot0, items0) = slot_fill(&children[0]);
    assert_eq!(slot0, "header");
    assert_eq!(items0.len(), 1);
    let (slot1, items1) = slot_fill(&children[1]);
    assert_eq!(slot1, "body");
    assert_eq!(items1.len(), 1);

    let stmt = parse_single_stmt("modal: Dialog { @content { } }");
    let (_, _, children) = actor_parts(stmt);
    let (slot, items) = slot_fill(&children[0]);
    assert_eq!(slot, "content");
    assert!(items.is_empty());

    let stmt = parse_single_stmt("modal: Dialog { @ slot { } }");
    let (_, _, children) = actor_parts(stmt);
    let (slot, items) = slot_fill(&children[0]);
    assert_eq!(slot, "slot");
    assert!(items.is_empty());
}

#[test]
fn test_match_stmt_and_expr() {
    let stmts = parse_ok(
        r#"
#0s
match floor(t) % 3 {
  0 => { fade_in(target: a, duration: 300ms) },
  1 => { fade_in(target: b, duration: 300ms) },
  _ => {}
}
"#,
    );
    let body = match &stmts[0] {
        Stmt::Keyframe { body, .. } => body,
        other => panic!("expected Keyframe, got {other:?}"),
    };
    if let Stmt::Match { arms, .. } = &body[0] {
        assert_eq!(arms.len(), 3);
    } else {
        panic!("expected Stmt::Match, got {:?}", body[0]);
    }

    let stmts = parse_ok(
        r#"
#0s
match floor(t) % 2 {
  0 => { box.color = red }
  _ => { box.color = blue }
}
"#,
    );
    let body = match &stmts[0] {
        Stmt::Keyframe { body, .. } => body,
        _other => panic!("expected Keyframe"),
    };
    assert!(matches!(&body[0], Stmt::Match { .. }));

    let stmts = parse_ok(
        r#"
always {
  r.color = match floor(t) % 2 { 0 => red, _ => blue }
}
"#,
    );
    if let Stmt::Always { body, .. } = &stmts[0] {
        if let Stmt::Assignment { value, .. } = &body[0] {
            if let Expr::Match(_, arms) = value {
                assert_eq!(arms.len(), 2);
            } else {
                panic!("expected Expr::Match, got {:?}", value);
            }
        } else {
            panic!("expected Assignment");
        }
    } else {
        panic!("expected Always");
    }

    assert!(parse_err("always { r.color = match floor(t) % 2 { 0 => red \n _ => blue } }"));
}

#[test]
fn inline_all_caps_constants_and_expr_continuations_parse_as_props() {
    let stmt = parse_single_stmt(
        r#"crank: Group {
            journal: Cylinder,
                radius: CRANK_R * 2,
                color: MAT_CRANK_STEEL,
                tint: mat::STEEL_GRAY,
                first: ITEMS[0],
                offset: Radius + 1
            b: Rect [opacity: 0.5]
            ui: UI { child: Text }
            panel: UI(gap: 8)
            badge: ns::Rect, size: 20
        }"#,
    );
    let (_, _, children) = actor_parts(stmt);
    assert_eq!(children.len(), 5, "expected 5 child actors, got {children:#?}");
    assert_eq!(labeled_item(&children[0]), ("journal", "Cylinder"));
    assert_eq!(labeled_item(&children[1]), ("b", "Rect"));
    assert_eq!(labeled_item(&children[2]), ("ui", "UI"));
    assert_eq!(labeled_item(&children[3]), ("panel", "UI"));
    assert_eq!(labeled_item(&children[4]), ("badge", "ns::Rect"));
    if let InlineItem::Labeled { props, .. } = &children[0] {
        let names: Vec<&str> = props.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["radius", "color", "tint", "first", "offset"]);
    } else {
        panic!("expected Labeled journal");
    }
    if let InlineItem::Labeled { modifiers, .. } = &children[1] {
        assert_eq!(modifiers.len(), 1, "expected modifier on `b: Rect [opacity: 0.5]`");
    } else {
        panic!("expected Labeled b");
    }
}
