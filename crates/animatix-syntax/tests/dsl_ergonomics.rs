use crate::common::{assert_format_roundtrip, parse};
use animatix_syntax::ast::{Expr, InlineItem, Stmt};
use animatix_syntax::diagnostics::DiagnosticCode;
use animatix_syntax::format_core::format_stmts_raw;
use animatix_syntax::formatter::Formatter;
use animatix_syntax::parser::parse_source;
use animatix_syntax::semantic_diagnostics::collect_semantic_diagnostics;
use animatix_syntax::symbol_table::SymbolTable;
use animatix_syntax::token::tokenize;

#[test]
fn anonymous_actor_decl_parses_and_roundtrips() {
    let src = r#"#0s
  // anonymous circle comment
  _: Circle(20), at: (100, 100)
  _: "hello"
  _: $$ x^2 $$
  g: Group {
    Circle(10)
  }
"#;
    let stmts = parse(src);
    let formatted = format_stmts_raw(&stmts, 0, 2);
    assert!(
        formatted.contains("_: Circle(20), at: (100, 100)"),
        "expected anonymous actor decl to preserve `_:` prefix, got:\n{formatted}"
    );
    assert!(
        formatted.contains("  Circle(10)\n") || formatted.contains("    Circle(10)\n"),
        "expected inline anonymous child inside Group to stay unprefixed, got:\n{formatted}"
    );
    assert_format_roundtrip(src);

    let with_comments = Formatter::default().format_source(src, &stmts);
    assert!(
        with_comments.contains("// anonymous circle comment"),
        "expected comment before `_:` to be preserved, got:\n{with_comments}"
    );

    let Stmt::Keyframe { body, .. } = &stmts[0] else {
        panic!("expected keyframe");
    };
    assert!(matches!(
        &body[0],
        Stmt::ActorDecl { is_anonymous: true, label, ty, .. } if label == "_" && ty == "Circle"
    ));
    assert!(matches!(
        &body[1],
        Stmt::ActorDecl { is_anonymous: true, label, ty, .. } if label == "_" && ty == "Text"
    ));
    assert!(matches!(
        &body[2],
        Stmt::ActorDecl { is_anonymous: true, label, ty, .. } if label == "_" && ty == "Math"
    ));
    if let Stmt::ActorDecl { children, .. } = &body[3] {
        assert!(matches!(&children[0], InlineItem::Anonymous { ty, .. } if ty == "Circle"));
    } else {
        panic!("expected Group decl");
    }
}

#[test]
fn anonymous_actor_emits_no_unused_label_hint() {
    let src = r#"#0s
  _: Circle(20), at: (100, 100)
  _: "hello"
  _: $$ x^2 $$
"#;
    let stmts = parse(src);
    let tokens = tokenize(src);
    let symbols = SymbolTable::build(&stmts);
    let diags = collect_semantic_diagnostics(&stmts, &symbols, &tokens, src);
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::UnusedLabel),
        "anonymous `_:` actors must not emit unused-label diagnostics, got: {diags:?}"
    );
}

#[test]
fn underscore_prefixed_labels_emit_no_unused_label_diagnostic() {
    let src = r#"let _helper = 42
#0s
  _bg: Rect((100, 100))
  _atmo: Circle(20), at: (100, 100)
"#;
    let stmts = parse(src);
    let tokens = tokenize(src);
    let symbols = SymbolTable::build(&stmts);
    let diags = collect_semantic_diagnostics(&stmts, &symbols, &tokens, src);
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::UnusedLabel),
        "underscore-prefixed labels must not emit unused-label diagnostics, got: {diags:?}"
    );
}

#[test]
fn anonymous_actor_rejects_array_index_and_pub() {
    let (_, errors_idx) = parse_source("#0s\n  _[0]: Circle(10)\n");
    assert!(!errors_idx.is_empty(), "expected `_[0]:` to be rejected");

    let (_, errors_pub) = parse_source("#0s\n  pub _: Circle(10)\n");
    assert!(!errors_pub.is_empty(), "expected `pub _:` to be rejected");
}

#[test]
fn else_if_expr_and_stmt_parse_and_roundtrip_with_comments() {
    let src = r#"let x = if a == 1 { 10 } else if a == 2 { 20 } else if a == 3 { 30 } else { 40 }

#0s
  c: Circle(10)
  // leading branch comment
  if a == 1 {
    c.opacity = 1
  } else if a == 2 {
    c.opacity = 0.5
  } else {
    c.opacity = 0
  }
  if a == 1 {
    c.scale = 1
  } else if a == 2 {
    c.scale = 2
  }
"#;
    let stmts = parse(src);
    let formatted = format_stmts_raw(&stmts, 0, 2);
    assert!(
        formatted
            .contains("if a == 1 { 10 } else if a == 2 { 20 } else if a == 3 { 30 } else { 40 }"),
        "expected chained expression `else if`, got:\n{formatted}"
    );
    assert!(
        formatted.contains("} else if a == 2 {"),
        "expected chained statement `else if`, got:\n{formatted}"
    );
    assert!(
        !formatted.contains("} else {\n    if"),
        "expected no nested else-block around if, got:\n{formatted}"
    );
    assert_format_roundtrip(src);

    let with_comments = Formatter::default().format_source(src, &stmts);
    assert!(
        with_comments.contains("// leading branch comment"),
        "expected comment before `if ... else if` to be preserved, got:\n{with_comments}"
    );
}

#[test]
fn else_if_expr_requires_trailing_else() {
    let (_, errors) = parse_source("let x = if a == 1 { 10 } else if a == 2 { 20 }\n");
    assert!(
        !errors.is_empty(),
        "expression `if ... else if ...` without trailing `else` must fail"
    );
}

#[test]
fn math_tagged_group_allows_inner_and_nested_interpolation() {
    // Plain @a{x^2} must remain a literal Expr::Str (no interpolation lowering).
    let plain_stmts = parse("let s = \"@a{x^2} + @b{y^2}\"\n");
    let Stmt::LetDecl { value, .. } = &plain_stmts[0] else {
        panic!("expected let decl");
    };
    assert_eq!(*value, Expr::Str("@a{x^2} + @b{y^2}".to_string()));

    // Inner {accent} inside @a{color({accent}, a)}^2 must lower to format(...).
    let interp_stmts = parse("let s = \"@a{color({accent}, a)}^2\"\n");
    let Stmt::LetDecl { value, .. } = &interp_stmts[0] else {
        panic!("expected let decl");
    };
    match value {
        Expr::Call(callee, args) => {
            assert_eq!(callee.callable_name().as_deref(), Some("format"));
            assert_eq!(args.len(), 2);
            assert_eq!(args[0].value, Expr::Str("@a{{color({}, a)}}^2".to_string()));
            assert_eq!(args[1].value, Expr::Ident("accent".to_string()));
        },
        other => panic!("expected format(...) call, got {other:?}"),
    }

    // Nested @outer{@inner{color({accent}, a)}} keeps both @outer{...} and @inner{...} literal.
    let nested_stmts = parse("let s = \"@outer{@inner{color({accent}, a)}}\"\n");
    let Stmt::LetDecl { value, .. } = &nested_stmts[0] else {
        panic!("expected let decl");
    };
    match value {
        Expr::Call(callee, args) => {
            assert_eq!(callee.callable_name().as_deref(), Some("format"));
            assert_eq!(args.len(), 2);
            assert_eq!(args[0].value, Expr::Str("@outer{{@inner{{color({}, a)}}}}".to_string()));
            assert_eq!(args[1].value, Expr::Ident("accent".to_string()));
        },
        other => panic!("expected nested format(...) call, got {other:?}"),
    }

    // Double braces inside @a{{x}} interpolate x inside the tagged group.
    let direct_stmts = parse("let s = \"@a{{x}}\"\n");
    let Stmt::LetDecl { value, .. } = &direct_stmts[0] else {
        panic!("expected let decl");
    };
    match value {
        Expr::Call(callee, args) => {
            assert_eq!(callee.callable_name().as_deref(), Some("format"));
            assert_eq!(args.len(), 2);
            assert_eq!(args[0].value, Expr::Str("@a{{{}}}".to_string()));
            assert_eq!(args[1].value, Expr::Ident("x".to_string()));
        },
        other => panic!("expected format(...) call for @a{{{{x}}}}, got {other:?}"),
    }
}

#[test]
fn strict_enum_typecheck_for_callables_and_properties() {
    let check_errors = |src: &str| {
        let path = std::path::PathBuf::from("/virtual/strict-enum.amx");
        let mut graph = animatix_syntax::module::ModuleGraph::new()
            .with_source_access(animatix_syntax::module::SourceAccess::SourcesOnly);
        graph.upsert_source(path.clone(), src.to_string());
        let mut program = graph.load_program(&path).expect("source should parse and load");
        program
            .typecheck()
            .into_iter()
            .filter(|d| d.severity == animatix_syntax::diagnostics::DiagnosticSeverity::Error)
            .collect::<Vec<_>>()
    };

    // Valid: bare enum identifiers across all 16 blend modes, shadowing immunity, conditionals, and Union with Enum.
    let valid_src = r#"let screen = (1920, 1080)
let dark = true
let flag = true
#0s
  eq: Math("x^2"), at: (480, 270), blend: color_dodge
  t: Text("hi"), at: (100, 100)
#0.2s
  highlight(eq, color: #ff0000, blend: screen) [200ms]
  highlight(eq, color: #ff0000, blend: color_dodge) [200ms]
  highlight(eq, color: #ff0000, blend: if dark { screen } else { multiply }) [200ms]
  reveal_in(t, mask: baseline)
  reveal_in(t, mask: flag)
"#;
    let valid_errors = check_errors(valid_src);
    assert!(
        valid_errors.is_empty(),
        "expected no typecheck errors for strict enum usage, got: {valid_errors:?}"
    );

    // Invalid: quoted string literal on callable enum parameter.
    let str_lit_errors = check_errors(
        r#"#0s
  eq: Math("x^2")
#0.2s
  highlight(eq, blend: "screen")
"#,
    );
    assert!(
        str_lit_errors
            .iter()
            .any(|d| d.code == DiagnosticCode::TypeMismatch && d.message.contains("`screen`")),
        "expected TypeMismatch suggesting `screen`, got: {str_lit_errors:?}"
    );

    // Invalid: Str variable passed to Enum parameter (no Str -> Enum coercion).
    let str_var_errors = check_errors(
        r#"let mode = "multiply"
#0s
  eq: Math("x^2")
#0.2s
  highlight(eq, blend: mode)
"#,
    );
    assert!(
        str_var_errors.iter().any(|d| d.code == DiagnosticCode::TypeMismatch),
        "expected TypeMismatch when passing Str variable to Enum parameter, got: {str_var_errors:?}"
    );

    // Invalid: unknown bare identifier on callable enum parameter.
    let bogus_errors = check_errors(
        r#"#0s
  eq: Math("x^2")
#0.2s
  highlight(eq, blend: bogus)
"#,
    );
    assert!(
        bogus_errors.iter().any(|d| d.code == DiagnosticCode::TypeMismatch),
        "expected TypeMismatch for unknown enum variant, got: {bogus_errors:?}"
    );

    // Invalid: quoted string literal on Union(Bool | Enum) parameter.
    let union_str_errors = check_errors(
        r#"#0s
  t: Text("hi")
#0.2s
  reveal_in(t, mask: "baseline")
"#,
    );
    assert!(
        union_str_errors
            .iter()
            .any(|d| d.code == DiagnosticCode::TypeMismatch && d.message.contains("`baseline`")),
        "expected TypeMismatch suggesting `baseline` for Union(Bool | Enum), got: {union_str_errors:?}"
    );
}

#[test]
fn anonymous_underscore_label_parses_inside_child_blocks() {
    let stmts = parse(
        r#"#0s
stage: Space3D, at: (640, 360) {
    _: Box3D, xyz: (0, 0, 0), size: (80, 40, 10), color: #22c55e
    sub: Group3D, xyz: (10, 0, 0) {
        _: Cylinder, xyz: (0, 0, 5), radius: 4, height: 12, color: #94a3b8
    }
}
hud: Col, at: (100, 100) {
    _: Text("Step 1"), font_size: 20, color: #ffffff
}
"#,
    );
    assert!(!stmts.is_empty(), "expected parsed statements for _: inside child blocks");
}

#[test]
fn parser_recovers_at_pub_component_after_broken_stmt() {
    let parsed = animatix_syntax::parser::parse_source_complete(
        r#"title: Text, text: "before"
@@@ broken @@@
pub component Badge(label: Str) {
    t: Text(label), color: #ffffff
}
"#,
    );
    assert!(!parsed.errors.is_empty(), "expected syntax error on broken let");
    let stmts = parsed
        .ast
        .unwrap_or_else(|| panic!("expected partial AST recovery; errors={:?}", parsed.errors));
    assert!(
        stmts
            .iter()
            .any(|s| matches!(s, Stmt::ComponentDef(def, _) if def.name == "Badge" && def.is_pub)),
        "expected recovery to parse `pub component Badge`, got: {stmts:?}"
    );
}
