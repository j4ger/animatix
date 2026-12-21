use super::*;
use crate::test_support::{actor, actor_with_props};

#[test]
fn builtin_types_populated() {
    let stmts = vec![];
    let table = SymbolTable::build_from_ast(&stmts);
    assert!(table.has_type("Text"));
    assert!(table.has_type("Ellipse"));
    assert!(table.has_type("Button"));
}

#[test]
fn extracts_actor_labels() {
    let stmts = vec![actor("btn", "Button")];
    let table = SymbolTable::build_from_ast(&stmts);
    assert!(table.labels.contains_key("btn"));
    assert_eq!(table.labels["btn"].ty.as_deref(), Some("Button"));
}

#[test]
fn extracts_let_bindings() {
    let stmts = vec![Stmt::LetDecl {
        is_pub: false,
        name: "x".to_string(),
        value: Expr::Num(42.0),
        span: None,
    }];
    let table = SymbolTable::build_from_ast(&stmts);
    assert!(table.labels.contains_key("x"));
    assert_eq!(table.labels["x"].kind, LabelKind::Let);
}

#[test]
fn extracts_component_definitions() {
    let stmts = vec![Stmt::ComponentDef(
        ComponentDef {
            is_pub: false,
            name: "MyButton".to_string(),
            params: vec![ParamDef {
                name: "text".to_string(),
                param_type: None,
                default: Some(Expr::Str("Click".to_string())),
            }],
            body: vec![],
        },
        None,
    )];
    let table = SymbolTable::build_from_ast(&stmts);
    assert!(table.components.contains_key("MyButton"));
    assert_eq!(table.components["MyButton"].params.len(), 1);
}

#[test]
fn collects_properties_from_actors() {
    let stmts = vec![actor_with_props(
        "title",
        "Text",
        vec![
            Property {
                name: "content".to_string(),
                value: Expr::Str("Hello".to_string()),
                value_span: None,
                trailing_comment: None,
            },
            Property {
                name: "font_size".to_string(),
                value: Expr::Num(24.0),
                value_span: None,
                trailing_comment: None,
            },
        ],
    )];
    let table = SymbolTable::build_from_ast(&stmts);
    assert!(table.has_property("Text", "text"));
    assert!(table.has_property("Text", "font_size"));
}

#[test]
fn theme_color_paths_infer_color() {
    let env = typing::TypeEnv::with_stdlib();
    for token in crate::builtins::THEME_COLOR_TOKENS {
        let path = Expr::Path(vec!["theme".to_string(), "color".to_string(), token.to_string()]);
        assert_eq!(
            typing::infer_expr_type(&path, &env),
            typing::Type::Color,
            "theme.color.{token} should be Color"
        );
    }
    // scene.background_color is a Color
    let scene = Expr::Path(vec!["scene".to_string(), "background_color".to_string()]);
    assert_eq!(typing::infer_expr_type(&scene, &env), typing::Type::Color);
    // legacy namespace paths stay Any
    let legacy = Expr::Path(vec!["accent".to_string(), "primary".to_string()]);
    assert_eq!(typing::infer_expr_type(&legacy, &env), typing::Type::Any);
}

#[test]
fn callout_target_references_count_as_usage() {
    let callout = actor_with_props(
        "note",
        "Callout",
        vec![Property {
            name: "target".to_string(),
            value: Expr::Ident("box1".to_string()),
            value_span: None,
            trailing_comment: None,
        }],
    );
    let assignment = Stmt::Assignment {
        target: vec![TargetSegment::Static("note".to_string())],
        property: "target".to_string(),
        op: crate::ast::AssignOp::Set,
        value: Expr::Str("box2".to_string()),
        modifiers: vec![],
        easing: None,
        value_span: None,
        span: None,
    };
    let stmts = vec![
        actor("box1", "Rect"),
        actor("box2", "Rect"),
        callout,
        assignment,
    ];
    let mut table = SymbolTable::build_from_ast(&stmts);
    table.collect_references(&stmts);
    assert!(table.referenced_labels.contains("box1"));
    assert!(table.referenced_labels.contains("box2"));
}

#[test]
fn indexed_assignment_marks_runtime_var_as_referenced() {
    // `always { let sel = 1; bars[sel].color = red }`
    // `sel` should be in `referenced_labels` after collect_references.
    let stmts = vec![
        Stmt::LetDecl {
            is_pub: false,
            name: "sel".to_string(),
            value: Expr::Num(1.0),
            span: None,
        },
        Stmt::Always {
            body: vec![Stmt::Assignment {
                target: vec![
                    TargetSegment::Indexed {
                        base: "bars".to_string(),
                        index: Box::new(Expr::Ident("sel".to_string())),
                    },
                    TargetSegment::Static("color".to_string()),
                ],
                property: "color".to_string(),
                op: crate::ast::AssignOp::Set,
                value: Expr::Path(vec!["red".to_string()]),
                modifiers: vec![],
                easing: None,
                value_span: None,
                span: None,
            }],
            span: None,
        },
    ];
    let mut table = SymbolTable::build_from_ast(&stmts);
    table.collect_references(&stmts);
    assert!(
        table.referenced_labels.contains("sel"),
        "'sel' should be referenced by bars[sel].color = red"
    );
    assert!(
        table.referenced_labels.contains("bars"),
        "'bars' should be referenced as the array base"
    );
}

/// The two-phase `build` must produce exactly what the hand-written pair did,
/// and the type environment must be reused until a mutation invalidates it.
#[test]
fn build_runs_declarations_then_references_and_caches_the_type_env() {
    let source = "bars: Rect, array: 2\n#0s\nbars[sel].color = red";
    let (ast, errors) = crate::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let stmts = ast.expect("statements");

    let table = SymbolTable::build(&stmts);
    let mut manual = SymbolTable::build_from_ast(&stmts);
    manual.collect_references(&stmts);

    assert_eq!(
        table.labels.keys().collect::<Vec<_>>(),
        manual.labels.keys().collect::<Vec<_>>()
    );
    assert_eq!(table.referenced_labels, manual.referenced_labels);
    assert!(table.referenced_labels.contains("sel"), "reference pass must run");

    let cached = table.type_env();
    let same = table.type_env();
    assert!(std::ptr::eq(cached, same), "type env must be cached for the table's lifetime");

    let mut merged = table.clone();
    merged.merge(&SymbolTable::default());
    assert!(
        !std::ptr::eq(merged.type_env(), cached),
        "merge changes labels/namespaces, so it must invalidate the cache"
    );
}

/// The declaration pass must see binding types accumulated so far; consulting
/// the memoized environment mid-collection would freeze it before `a` exists.
#[test]
fn later_let_infers_from_an_earlier_let_during_collection() {
    let (ast, errors) = crate::parser::parse_source("let a = 1\nlet b = a + 1");
    assert!(errors.is_empty(), "{errors:?}");
    let table = SymbolTable::build(&ast.expect("statements"));
    assert_eq!(
        table.labels["b"].inferred_type,
        Some(typing::Type::Num),
        "`a + 1` must infer Num from the earlier binding"
    );
}

#[test]
fn timeline_return_in_fn_registers_actor_labels() {
    let source = r#"
pub fn take_print() {
  return #{
    print: Rect, size: (100, 100)
    #100ms
      print.opacity = 1
  }
}
"#;
    let (ast, errors) = crate::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let table = SymbolTable::build(&ast.expect("statements"));
    assert!(
        table.labels.contains_key("print"),
        "actor declared in returned timeline expression must be registered"
    );
    assert!(
        table.referenced_labels.contains("print"),
        "actor referenced inside returned timeline expression must be tracked"
    );
}
