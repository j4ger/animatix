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
