use super::helpers::*;

#[test]
fn hex_color_is_a_typed_literal_with_rgb_and_rgba_byte_order() {
    let source = r##"
let ink = hex_color("FfF1d6")
let hash_ink = hex_color("#FfF1d6")
let translucent = hex_color("00a1ff80")
let hash_translucent = hex_color("#00a1ff80")
let text = "fff1d6"
"##;
    let ast = parse_ok(source);
    for (stmt, expected) in ast.iter().zip([
        Expr::Color([255, 241, 214, 255]),
        Expr::Color([255, 241, 214, 255]),
        Expr::Color([0, 161, 255, 128]),
        Expr::Color([0, 161, 255, 128]),
        Expr::Str("fff1d6".into()),
    ]) {
        let Stmt::LetDecl { value, .. } = stmt else {
            panic!("expected a let declaration");
        };
        assert_eq!(*value, expected);
    }
    assert_eq!(ast.len(), 5);
}

#[test]
fn hex_color_rejects_invalid_literals_and_expressions_inside_always() {
    for (argument, expected) in [
        (r###""##fff1d6""###, "requires RRGGBB or RRGGBBAA"),
        (r#""fff1dg""#, "Invalid hexadecimal digit 'g'"),
        (r#""abc""#, "requires RRGGBB or RRGGBBAA"),
        (r#""+ff1d6""#, "Invalid hexadecimal digit '+'"),
        ("palette", "requires one quoted hex literal"),
        (r#""fff" + "1d6""#, "requires one quoted hex literal"),
    ] {
        let source = format!("always {{\n  box.color = hex_color({argument})\n}}");
        let (_, errors) = parse_source(&source);
        assert!(
            errors.iter().any(|error| error.message.contains(expected)
                && source.get(error.span.clone()) == Some(argument)),
            "expected an error on {argument:?}, got {errors:?}",
        );
    }
}

#[test]
fn parser_presentation_does_not_change_canonical_errors_or_locations() {
    use crate::diagnostics::{DiagnosticPresentation, ParsePresentation};

    let (_, errors) = parse_source("#0s\nitem: Rect, opacity: )");
    let error = errors.iter().find(|error| error.line == 2).expect("parse error");
    assert_eq!(error.message, "expected expression, found ')'");
    let diagnostic = error.to_diagnostic();
    assert_eq!(diagnostic.message, "expected expression, found ')'\n  in actor declaration");
    assert_eq!(diagnostic.location.line, Some(error.line));
    assert_eq!(diagnostic.location.column, Some(error.column));
    assert_eq!(diagnostic.location.span, Some(error.span.clone()));
    assert!(matches!(
        diagnostic.presentation,
        Some(DiagnosticPresentation::Parse {
            problem: ParsePresentation::Mismatch { .. },
            ..
        })
    ));

    let source = "always {\n  box.color = hex_color(\"fff1dg\")\n}";
    let (_, errors) = parse_source(source);
    let custom = errors
        .iter()
        .find(|error| error.message.starts_with("Invalid hexadecimal digit"))
        .expect("custom hex color error");
    assert_eq!(custom.message, "Invalid hexadecimal digit 'g' in hex_color");
    assert!(matches!(
        &custom.to_diagnostic().presentation,
        Some(DiagnosticPresentation::Parse {
            problem: ParsePresentation::Rule { id, argument: Some(value) }, ..
        }) if id == "diagnostic-parse-hex-digit" && value == "'g'"
    ));
}

#[test]
fn test_closure_parser() {
    let res = parse_ok("let f = (x) => x ^ 2");

    if let Stmt::LetDecl {
        is_pub,
        name,
        value,
        ..
    } = &res[0]
    {
        assert!(!(*is_pub));
        assert_eq!(name, "f");
        assert_eq!(
            *value,
            Expr::Closure(
                vec!["x".to_string()],
                Box::new(Expr::Binary(
                    Box::new(Expr::Ident("x".to_string())),
                    BinaryOp::Pow,
                    Box::new(Expr::Num(2.0))
                ))
            )
        );
    } else {
        panic!("Expected LetDecl");
    }
}

#[test]
fn closure_block_can_capture_outer_let_and_shadow_inside() {
    let stmts = parse_ok(
        "let base = 4\nlet step = (v) => { let base = base * 10 let out = base + v out }\n",
    );
    match &stmts[1] {
        Stmt::LetDecl { value, .. } => match value {
            Expr::Closure(params, body) => {
                assert_eq!(params, &["v"]);
                assert!(matches!(body.as_ref(), Expr::LetChain(bindings, tail)
                    if bindings.len() == 2 && matches!(tail.as_ref(), Expr::Ident(name) if name == "out")));
            },
            other => panic!("expected closure, got {other:?}"),
        },
        other => panic!("expected let declaration, got {other:?}"),
    }
}

#[test]
fn closure_let_chain_parses_after_a_keyframe() {
    let source = r#"
config { theme: "studio", canvas_size: (480, 270) }

label: Text, text: "init", font_size: 18, anchor: scene.center, text_max_width: 440

#0.2s
fade_in(target: label, duration: 100ms)

#0.5s
let base = 4
let step = (v) => {
  let base = base * 10
  let out = base + v
  out
}
label.text = format("step(2)={} base={}", step(2), base)
"#;
    assert!(!parse_ok(source).is_empty());
}

#[test]
fn closure_let_chain_accepts_nested_closure_tail() {
    parse_ok("let inner = (y) => y + a\n");
    parse_ok("let outer = (x) => { (y) => y + x }\n");
    let source = r#"
#0.5s
let maker = (x) => {
  let a = x * 10
  (y) => y + a
}
let add20 = maker(2)
label.text = format("add20(4) = {}", add20(4))
"#;
    let stmts = parse_ok(source);
    assert!(stmts.iter().any(|stmt| matches!(stmt, Stmt::Keyframe { body, .. }
        if body.iter().any(|stmt| matches!(stmt, Stmt::LetDecl { name, value: Expr::Closure(_, body), .. }
            if name == "maker" && matches!(body.as_ref(), Expr::LetChain(bindings, tail)
                if bindings.len() == 1 && matches!(tail.as_ref(), Expr::Closure(_, _))))))));
}

#[test]
fn closure_let_chain_accepts_parenthesized_tail_on_next_line() {
    let source = r#"
let sstep = (edge0, edge1, x) => {
  let u = clamp((x - edge0) / (edge1 - edge0), 0, 1)
  (u * u) * (3 - 2 * u)
}
"#;
    let stmts = parse_ok(source);
    assert!(matches!(
        &stmts[0],
        Stmt::LetDecl {
            name,
            value: Expr::Closure(params, body),
            ..
        } if name == "sstep"
            && params.len() == 3
            && matches!(body.as_ref(), Expr::LetChain(bindings, _) if bindings.len() == 1)
    ));
}

#[test]
fn test_shorthand_parser() {
    // Cases: (1) Text shorthand string literal, (2) Math shorthand delimiters ($$).
    for (input, expected_label, expected_ty, expected_prop, expected_val) in [
        (r#"a: "hello world""#, "a", "Text", "text", "hello world"),
        ("eq: $$ x^2 + y^2 $$", "eq", "Math", "text", "x^2 + y^2"),
    ] {
        let res = parse_ok(input);

        if let Stmt::ActorDecl {
            is_pub,
            label,
            ty,
            props,
            modifiers,
            children,
            ..
        } = &res[0]
        {
            assert!(!(*is_pub));
            assert_eq!(label, expected_label);
            assert_eq!(ty, expected_ty);
            assert_eq!(props.len(), 1);
            assert_eq!(props[0].name, expected_prop);
            assert_eq!(props[0].value, Expr::Str(expected_val.to_string()));
            assert!(modifiers.is_empty());
            assert!(children.is_empty());
        } else {
            panic!("Expected ActorDecl, got {:?}", res[0]);
        }
    }
}

#[test]
fn test_shorthand_with_modifiers() {
    // Cases: (1) Text shorthand with duration and ease, (2) Math shorthand with duration.
    for (input, expected_label, expected_ty, expected_prop, expected_val, expected_mod_count) in [
        (
            r#"title: "Slide 1" [2s, ease: ease_in_out]"#,
            "title",
            "Text",
            "text",
            "Slide 1",
            2,
        ),
        ("eq: $$ x^2 $$ [2s]", "eq", "Math", "text", "x^2", 1),
    ] {
        let res = parse_ok(input);

        if let Stmt::ActorDecl {
            label,
            ty,
            props,
            modifiers,
            ..
        } = &res[0]
        {
            assert_eq!(label, expected_label);
            assert_eq!(ty, expected_ty);
            assert_eq!(props.len(), 1);
            assert_eq!(props[0].name, expected_prop);
            assert_eq!(props[0].value, Expr::Str(expected_val.to_string()));
            assert_eq!(modifiers.len(), expected_mod_count);
        } else {
            panic!("Expected ActorDecl, got {:?}", res[0]);
        }
    }
}

#[test]
fn test_vec2_value_span_accuracy() {
    // Cases: (1) standard tuple without trailing comma, (2) tuple with trailing comma.
    for (input, expected_span) in [
        (
            r#"backdrop: Rect, size: (2494.552, 1377.7778), color: theme.color.bg"#,
            "(2494.552, 1377.7778)",
        ),
        (
            r#"backdrop: Rect, size: (2494.552, 1377.7778,), color: theme.color.bg"#,
            "(2494.552, 1377.7778,)",
        ),
    ] {
        assert_value_span(input, "size", expected_span);
    }
}

#[test]
fn expression_statement_and_inline_expression_capture_source_spans() {
    let source = "fn f() {\n  first()\n  7\n}\ngroup: Group { second() }\n";
    let statements = parse_ok(source);
    let Stmt::FnDecl { body, .. } = &statements[0] else {
        panic!("expected function declaration");
    };
    let Stmt::Expr {
        expr: Expr::Call(..),
        span: Some(call_span),
        ..
    } = &body[0]
    else {
        panic!("non-tail call should retain its source span: {:?}", body[0]);
    };
    assert_eq!((call_span.start_line, call_span.start_col), (2, 3));
    assert_eq!((call_span.end_line, call_span.end_col), (2, 10));
    let Stmt::Return {
        span: Some(tail_span),
        ..
    } = &body[1]
    else {
        panic!("tail expression should retain its source span: {:?}", body[1]);
    };
    assert_eq!((tail_span.start_line, tail_span.start_col), (3, 3));

    let Stmt::ActorDecl { children, .. } = &statements[1] else {
        panic!("expected Group declaration");
    };
    assert!(
        matches!(
            &children[0],
            InlineItem::Expr(Expr::Call(..), Some(span))
                if (span.start_line, span.start_col) == (5, 16)
        ),
        "inline expression should retain its source span: {:?}",
        children[0]
    );

    let keyframe_statements = parse_ok("#0s\n  cards[1.5].mark()\n");
    let Stmt::Keyframe {
        body,
        span: Some(keyframe_span),
        ..
    } = &keyframe_statements[0]
    else {
        panic!("expected keyframe");
    };
    assert_eq!((keyframe_span.start_line, keyframe_span.start_col), (1, 1));
    assert!(matches!(
        &body[0],
        Stmt::Expr {
            expr: Expr::Call(..),
            span: Some(span),
            ..
        }
            if (span.start_line, span.start_col) == (2, 3)
    ));

    let relative_keyframe_statements = parse_ok("#+0.5s\n  cards[1].opacity = 1\n");
    assert!(matches!(
        &relative_keyframe_statements[0],
        Stmt::RelativeKeyframe { span: Some(span), .. }
            if (span.start_line, span.start_col) == (1, 1)
    ));
}

#[test]
fn test_multiple_properties_span_independence() {
    let input = r#"backdrop: Rect, size: (100, 200), color: red, anchor: center"#;
    let res = parse_ok(input);

    if let Stmt::ActorDecl { props, .. } = &res[0] {
        let size_span = props.iter().find(|p| p.name == "size").unwrap().value_span.unwrap();
        let color_span = props.iter().find(|p| p.name == "color").unwrap().value_span.unwrap();
        let anchor_span = props.iter().find(|p| p.name == "anchor").unwrap().value_span.unwrap();

        assert!(size_span.end <= color_span.start, "size span overlaps color span");
        assert!(color_span.end <= anchor_span.start, "color span overlaps anchor span");

        assert_eq!(&input[size_span.start..size_span.end], "(100, 200)");
        assert_eq!(&input[color_span.start..color_span.end], "red");
        assert_eq!(&input[anchor_span.start..anchor_span.end], "center");
    } else {
        panic!("Expected ActorDecl");
    }
}

#[test]
fn test_reactive_binding_parser() {
    let res = parse_ok(r#"orbiter.at := tracker.at + (200 * cos(3 * t), 200 * sin(3 * t))"#);
    assert_eq!(res.len(), 1);
    // Reactive bindings are not wrapped in a default keyframe
    if let Stmt::ReactiveBinding {
        target,
        property,
        value,
        ..
    } = &res[0]
    {
        assert_eq!(target, &[TargetSegment::Static("orbiter".to_string())]);
        assert_eq!(property, "at");
        // Verify it's a binary expression (tracker.at + (...))
        if let Expr::Binary(left, BinaryOp::Add, _right) = value {
            if let Expr::Field(receiver, field) = left.as_ref() {
                assert!(matches!(receiver.as_ref(), Expr::Ident(name) if name == "tracker"));
                assert_eq!(field, "at");
            } else {
                panic!("Expected Path for left side");
            }
        } else {
            panic!("Expected Binary Add expression");
        }
    } else {
        panic!("Expected ReactiveBinding");
    }
}

#[test]
fn test_reactive_binding_rejects_single_segment() {
    let (_, errors) = parse_source(r#"at := (100, 200)"#);
    assert!(!errors.is_empty(), "Expected parse error for single-segment reactive binding");
}

#[test]
fn test_comments_inside_delimiters() {
    let ast = parse_ok(
        r#"
            circ = Circle {
                at: (0, 0), // center
                radius: 100, // size
            }
        "#,
    );
    assert_eq!(ast.len(), 1);
    if let Stmt::Assignment {
        property, value, ..
    } = &ast[0]
    {
        assert_eq!(property, "circ");
        if let Expr::Construct(name, props) = value {
            assert_eq!(name, "Circle");
            assert_eq!(props.len(), 2);
        } else {
            panic!("Expected Construct value");
        }
    } else {
        panic!("Expected Assignment, got {:?}", ast[0]);
    }
}

#[test]
fn test_comment_strip_preserves_strings() {
    let ast = parse_ok(
        r#"
            label = Text {
                text: "Visit https://example.com // not a comment",
            }
        "#,
    );
    if let Stmt::Assignment { value, .. } = &ast[0] {
        if let Expr::Construct(_, props) = value {
            if let Expr::Str(text) = &props[0].value {
                assert_eq!(text, "Visit https://example.com // not a comment");
            } else {
                panic!("Expected string value");
            }
        } else {
            panic!("Expected Construct");
        }
    } else {
        panic!("Expected Assignment");
    }
}
