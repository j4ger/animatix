use super::helpers::*;

#[test]
fn test_parse_error_includes_context() {
    // Trigger a parse error inside an actor declaration to verify context
    let input = r#"
            circ: Circle {
                at: (0, 0),
                radius: // missing value
            }
        "#;
    let (_ast, errors) = parse_source(input);
    assert!(!errors.is_empty(), "Expected parse errors");
    // The error should include context about being in an actor declaration
    let has_context =
        errors.iter().any(|e| e.context.iter().any(|c| c.contains("actor declaration")));
    assert!(
        has_context,
        "Expected error context to include 'actor declaration', got: {:?}",
        errors
    );
}

macro_rules! tabstop_case {
    ($name:ident, $input:expr, $expected:expr) => {
        #[test]
        fn $name() {
            assert_eq!(strip_snippet_tabstops($input), $expected);
        }
    };
}

tabstop_case!(strip_tabstops_simple, "${1:label}: ${2:Text} {}", "label: Text {}");
tabstop_case!(
    strip_tabstops_nested_braces,
    "${1:label}: ${2:Text} {\n    ${3:content}: \"${4:}\",\n}",
    "label: Text {\n    content: \"\",\n}"
);
tabstop_case!(strip_tabstops_no_default, "# ${1:0s}\n${2}", "# 0s\n");
tabstop_case!(strip_tabstops_preserves_dollar_signs, "price: \"$100\"", "price: \"$100\"");

#[test]
fn parse_snippet_actor_inline_props() {
    // AMX uses comma-separated inline properties, not braces
    let stmts = snippet_stmts("${1:label}: ${2:Text}, ${3:content}: \"${4:Hello}\"");
    assert_eq!(stmts.len(), 1);
    if let Stmt::ActorDecl {
        label, ty, props, ..
    } = &stmts[0]
    {
        assert_eq!(label, "label");
        assert_eq!(ty, "Text");
        assert_eq!(props.len(), 1);
        assert_eq!(props[0].name, "content");
    } else {
        panic!("Expected ActorDecl, got {:?}", stmts[0]);
    }
}

#[test]
fn parse_snippet_actor_with_children() {
    // AMX children (nested items) use braces
    let stmts = snippet_stmts(
        "${1:container}: ${2:Row} {\n    ${3:child}: ${4:Text}, content: \"${5:Hi}\"\n}",
    );
    assert_eq!(stmts.len(), 1);
    if let Stmt::ActorDecl {
        label,
        ty,
        children,
        ..
    } = &stmts[0]
    {
        assert_eq!(label, "container");
        assert_eq!(ty, "Row");
        assert_eq!(children.len(), 1);
    } else {
        panic!("Expected ActorDecl with children, got {:?}", stmts[0]);
    }
}

#[test]
fn parse_snippet_keyframe() {
    let stmts = snippet_stmts("# ${1:0s}\n${2}");
    assert_eq!(stmts.len(), 1);
    assert!(
        matches!(&stmts[0], Stmt::Keyframe { .. }),
        "Expected Keyframe, got {:?}",
        stmts[0]
    );
}

#[test]
fn named_cue_headers_round_trip_with_their_order() {
    let source = "#1s // overridden\n#voice@intro\n#cue:start\n#cue:also\n  card.opacity = 1\n\n#2s\n#cue:end\n";
    let parsed = parse_ok(source);
    let [
        Stmt::Keyframe {
            time,
            cue_group: Some(group),
            body,
            ..
        },
        end,
    ] = parsed.as_slice()
    else {
        panic!("expected two cue groups: {parsed:?}");
    };
    assert!(matches!(time, Time::SpeechMarker { marker, .. } if marker == "intro"));
    assert_eq!(
        group.preceding,
        vec![CueHeader::Absolute {
            time: Time::Seconds(1.0),
            modifiers: vec![],
        }]
    );
    assert_eq!(group.names, ["start", "also"]);
    assert_eq!(body.len(), 1);
    assert!(end.is_cue_only_keyframe());

    let formatter = crate::formatter::Formatter::default();
    let formatted = formatter.format_source(source, &parsed);
    assert!(
        formatted.contains("#1s  // overridden\n#voice@intro\n#cue:start\n#cue:also"),
        "{formatted}"
    );
    assert_eq!(formatted, formatter.format_source(&formatted, &parse_ok(&formatted)));
    assert!(!super::super::parse_source("#cue:orphan\n").1.is_empty());
}

#[test]
fn parse_snippet_always() {
    let stmts = snippet_stmts("always {\n    ${1:}\n}");
    assert_eq!(stmts.len(), 1);
    assert!(matches!(&stmts[0], Stmt::Always { .. }), "Expected Always, got {:?}", stmts[0]);
}

#[test]
fn parse_snippet_stagger() {
    let stmts = snippet_stmts("stagger [${1:150ms}] {\n    ${2:}\n}");
    // Parser wraps bare statements in a default keyframe (#0s)
    assert_eq!(stmts.len(), 1);
    if let Stmt::Keyframe { body, .. } = &stmts[0] {
        assert_eq!(body.len(), 1);
        assert!(
            matches!(&body[0], Stmt::Stagger { .. }),
            "Expected Stagger inside keyframe, got {:?}",
            body[0]
        );
    } else {
        // Also accept top-level stagger
        assert!(
            matches!(&stmts[0], Stmt::Stagger { .. }),
            "Expected Stagger or Keyframe, got {:?}",
            stmts[0]
        );
    }
}

#[test]
fn parse_function_call_with_dotted_actor_argument() {
    let call = snippet_call("highlight(target: decomp_eq.f1, duration: 800ms)");
    let Expr::Call(callee, args) = call else {
        panic!("expected call expression");
    };
    assert_eq!(callee.callable_name().as_deref(), Some("highlight"));
    assert_eq!(args[0].name.as_deref(), Some("target"));
    assert!(matches!(&args[0].value, Expr::Field(_, field) if field == "f1"));
    assert_eq!(args[1].name.as_deref(), Some("duration"));
    assert_eq!(args[1].value, Expr::Duration(0.8));
}

#[test]
fn call_named_arguments_accept_reserved_keyword_names() {
    let call = snippet_call(
        "draw_in(target: title, duration: 1s, by: word, offset_y: 30, mask: baseline, stagger: 0.1s)",
    );
    let Expr::Call(_, args) = call else {
        panic!("expected call expression");
    };
    assert_eq!(args.last().and_then(|argument| argument.name.as_deref()), Some("stagger"));
    assert_eq!(args.last().map(|argument| &argument.value), Some(&Expr::Duration(0.1)));
}

#[test]
fn function_call_arguments_are_parenthesized_before_next_assignment() {
    let stmts = parse_ok("#0s\npersist(target: t)\nt.opacity = 0.5 [200ms]");
    let Stmt::Keyframe { body, .. } = &stmts[0] else {
        panic!("expected keyframe");
    };
    assert_eq!(body.len(), 2);
    assert!(matches!(
        &body[0],
        Stmt::Expr {
            expr: Expr::Call(..),
            ..
        }
    ));
    assert!(matches!(&body[1], Stmt::Assignment { .. }));
}

#[test]
fn parse_function_call_with_multiple_dotted_targets() {
    let call = snippet_call("highlight(targets: {eq.f1, eq.f2}, duration: 500ms)");
    let Expr::Call(callee, args) = call else {
        panic!("expected call expression");
    };
    assert_eq!(callee.callable_name().as_deref(), Some("highlight"));
    assert_eq!(args[0].name.as_deref(), Some("targets"));
    assert!(matches!(&args[0].value, Expr::List(items) if items.len() == 2));
}

#[test]
fn parse_indexed_actor_arguments_as_normal_expressions() {
    let call = snippet_call("fade_in(target: dots[0], duration: 300ms)");
    let Expr::Call(_, args) = call else {
        panic!("expected call expression");
    };
    assert!(matches!(&args[0].value, Expr::Index(base, index)
        if matches!(base.as_ref(), Expr::Ident(name) if name == "dots")
        && matches!(index.as_ref(), Expr::Num(n) if *n == 0.0)));
}

#[test]
fn parse_indexed_actor_arguments_with_field_access() {
    let call = snippet_call("fade_in(target: cards[j].title_text, duration: 300ms)");
    let Expr::Call(_, args) = call else {
        panic!("expected call expression");
    };
    assert!(matches!(&args[0].value, Expr::Field(receiver, field)
        if field == "title_text" && matches!(receiver.as_ref(), Expr::Index(..))));
    assert_eq!(
        crate::format_core::format_expr(&Expr::Call(Box::new(Expr::Ident("fade_in".into())), args)),
        "fade_in(target: cards[j].title_text, duration: 0.3s)"
    );
}

#[test]
fn test_method_call_with_args() {
    // Parse an always block with a method call: graph.map(mx, my)
    let body = always_body("always { ball.at = descent_graph.map(mx, my) }");
    // Body should have one assignment statement
    let value = assignment_value(&body[0]);
    // The value should be a Method call: graph.map(mx, my)
    assert!(
        matches!(value, Expr::Call(callee, args)
            if callee.callable_name().as_deref() == Some("descent_graph.map") && args.len() == 2),
        "Expected Call(Field(descent_graph, map), [mx, my]), got {:?}",
        value
    );
}

#[test]
fn test_method_call_on_dot_path() {
    // Parse chained method: a.b.c(d)
    let body = always_body("always { x = a.b.c(d) }");
    let value = assignment_value(&body[0]);
    assert!(
        matches!(value, Expr::Call(callee, args)
            if callee.callable_name().as_deref() == Some("a.b.c") && args.len() == 1),
        "Expected Call(Field(Field(a,b),c), [d]), got {:?}",
        value
    );
}

#[test]
fn test_field_access_still_works() {
    // Bare member access is represented by a Field expression.
    let body = always_body("always { x = descent_graph.at }");
    let value = assignment_value(&body[0]);
    assert!(
        matches!(value, Expr::Field(receiver, field)
            if matches!(receiver.as_ref(), Expr::Ident(name) if name == "descent_graph") && field == "at"),
        "Expected Field(descent_graph, at), got {:?}",
        value
    );
}

#[test]
fn test_any_type_annotation_in_action_param() {
    // `Any` in a parameter type annotation should parse without error.
    assert_eq!(
        fn_param_type(r#"fn transform(x: Any = 0) { fade_in(target: x, duration: 300ms) }"#),
        Some(TypeAnnotation::Any)
    );
}

#[test]
fn test_union_type_annotation_in_action_param() {
    assert_eq!(
        fn_param_type(
            r#"fn transform(x: Bool | Str = "x") { fade_in(target: x, duration: 300ms) }"#
        ),
        Some(TypeAnnotation::Union(vec![TypeAnnotation::Bool, TypeAnnotation::Str]))
    );
}

#[test]
fn test_enum_type_annotation_parses_in_action_param() {
    assert_eq!(
        fn_param_type(
            r#"fn transform(x: Enum(left, right, top)) { fade_in(target: x, duration: 300ms) }"#
        ),
        Some(TypeAnnotation::Enum(vec![
            "left".to_string(),
            "right".to_string(),
            "top".to_string()
        ]))
    );
}

#[test]
fn test_type_alias_parses_union_annotation() {
    let stmts = parse_ok("pub type LegendMode = Bool | Str\n");
    match &stmts[0] {
        Stmt::TypeAlias {
            is_pub,
            name,
            annotation,
            ..
        } => {
            assert!(is_pub);
            assert_eq!(name, "LegendMode");
            assert_eq!(
                annotation,
                &TypeAnnotation::Union(vec![TypeAnnotation::Bool, TypeAnnotation::Str])
            );
        },
        other => panic!("expected TypeAlias, got {:?}", other),
    }
}

#[test]
fn test_namespaced_type_alias_reference_parses() {
    assert_eq!(
        component_param_types("pub component Card(value: types::Metric) {}\n"),
        vec![Some(TypeAnnotation::Alias("types::Metric".to_string()))]
    );
}

#[test]
fn dotted_type_alias_is_rejected() {
    assert!(parse_err("pub component Card(value: types.Metric) {}\n"));
}

#[test]
fn test_rich_type_annotations_parse() {
    let stmts = parse_ok(
        "type P3 = Vec3\ntype Pair = Tuple<Str, Num>\ntype Mapper = Fn(Num, Num) => Num\n",
    );
    assert_eq!(type_alias(&stmts, 0), ("P3", &TypeAnnotation::Vec3));
    assert_eq!(
        type_alias(&stmts, 1),
        ("Pair", &TypeAnnotation::Tuple(vec![TypeAnnotation::Str, TypeAnnotation::Num]))
    );
    assert_eq!(
        type_alias(&stmts, 2),
        (
            "Mapper",
            &TypeAnnotation::Function {
                params: vec![TypeAnnotation::Num, TypeAnnotation::Num],
                ret: Box::new(TypeAnnotation::Num),
            }
        )
    );
}

#[test]
fn test_rich_type_annotations_in_component_params() {
    assert_eq!(
        component_param_types(
            "pub component App(p: Vec3, pair: Tuple<Str, Num>, mapper: Fn(Num, Num) => Num) {}\n"
        ),
        vec![
            Some(TypeAnnotation::Vec3),
            Some(TypeAnnotation::Tuple(vec![TypeAnnotation::Str, TypeAnnotation::Num])),
            Some(TypeAnnotation::Function {
                params: vec![TypeAnnotation::Num, TypeAnnotation::Num],
                ret: Box::new(TypeAnnotation::Num),
            }),
        ]
    );
}

#[test]
fn parenthesized_param_value_stays_default_expression() {
    // `:` introduces a type and `=` introduces a default expression.
    let stmts = parse_ok("component C(x = (Num, Num)) {}\n");
    if let Stmt::ComponentDef(def, _) = &stmts[0] {
        assert_eq!(def.params[0].param_type, None);
        assert_eq!(
            def.params[0].default,
            Some(Expr::Tuple(vec![
                Expr::Ident("Num".to_string()),
                Expr::Ident("Num".to_string())
            ]))
        );
    } else {
        panic!("expected component definition");
    }
}

#[test]
fn parse_call_with_multiple_dotted_targets() {
    let call = snippet_call("highlight(targets: {eq.f1, eq.f2}, duration: 500ms)");
    let Expr::Call(callee, args) = call else {
        panic!("expected call expression");
    };
    assert_eq!(callee.callable_name().as_deref(), Some("highlight"));
    assert!(matches!(&args[0].value, Expr::List(items) if items.len() == 2));
    assert_eq!(args[1].name.as_deref(), Some("duration"));
}

// Gap 1a: subscript in value expressions

#[test]
fn parse_subscript_expr_integer() {
    // `items[0]` in value position → Expr::Index
    let body = always_body("always { x = items[0] }");
    let value = assignment_value(&body[0]);
    assert!(
        matches!(value, Expr::Index(base, idx)
            if matches!(base.as_ref(), Expr::Ident(n) if n == "items")
            && matches!(idx.as_ref(), Expr::Num(n) if *n == 0.0)
        ),
        "expected Index(Ident(items), Num(0)), got {:?}",
        value
    );
}

#[test]
fn parse_for_loop_step_modifier() {
    // `for i in {0,1,2} [step: 250ms]` records the step modifier.
    let stmts = snippet_stmts("for i in {0, 1, 2} [step: 250ms] { let x = i }");
    let for_stmt = stmts.iter().find(|s| matches!(s, Stmt::ForLoop { .. }));
    assert!(for_stmt.is_some(), "expected ForLoop stmt");
    if let Stmt::ForLoop { modifiers, .. } = for_stmt.unwrap() {
        assert_eq!(modifiers.len(), 1);
        assert_eq!(modifiers[0].name.as_deref(), Some("step"));
    }
}

#[test]
fn parse_indexed_assignment_target() {
    // `dots[0].opacity = 1` → target ["dots__0"], property "opacity"
    let stmt = snippet_assignment("dots[0].opacity = 1");
    if let Stmt::Assignment {
        target, property, ..
    } = stmt
    {
        assert_eq!(target, vec![TargetSegment::Static("dots__0".to_string())]);
        assert_eq!(property, "opacity");
    }
}

#[test]
fn parse_indexed_dotted_assignment_target() {
    // `dots[1].at.x = 5` → target ["dots__1", "at"], property "x"
    let stmt = snippet_assignment("dots[1].at.x = 5");
    if let Stmt::Assignment {
        target, property, ..
    } = stmt
    {
        assert_eq!(
            target,
            vec![
                TargetSegment::Static("dots__1".to_string()),
                TargetSegment::Static("at".to_string()),
            ]
        );
        assert_eq!(property, "x");
    }
}

#[test]
fn fn_decl_and_component_def_capture_source_spans() {
    let src = "let k = 1\npub fn scale_by(v: Num) -> Num {\n  v * 2\n}\npub component Rect() {\n  r: Ellipse(10)\n}\n";
    let stmts = parse_ok(src);
    let Stmt::FnDecl { span: fn_span, .. } = &stmts[1] else {
        panic!("expected FnDecl at index 1");
    };
    let fn_span = fn_span.expect("Stmt::FnDecl should carry a source Span");
    assert_eq!((fn_span.start_line, fn_span.start_col, fn_span.end_line), (2, 1, 4));

    let Stmt::ComponentDef(_, comp_span) = &stmts[2] else {
        panic!("expected ComponentDef at index 2");
    };
    let comp_span = comp_span.expect("Stmt::ComponentDef should carry a source Span");
    assert_eq!((comp_span.start_line, comp_span.start_col, comp_span.end_line), (5, 1, 7));

    let symbols = crate::symbol_table::SymbolTable::build(&stmts);
    let tokens = crate::token::tokenize(src);
    let diags =
        crate::semantic_diagnostics::collect_semantic_diagnostics(&stmts, &symbols, &tokens, src);
    let shadow = diags
        .iter()
        .find(|d| d.code == crate::diagnostics::DiagnosticCode::ComponentShadowsBuiltin)
        .expect("expected ComponentShadowsBuiltin diagnostic");
    assert_eq!(
        shadow.location.line,
        Some(5),
        "ComponentShadowsBuiltin should report exact declaration line instead of None: {shadow:?}"
    );
}
