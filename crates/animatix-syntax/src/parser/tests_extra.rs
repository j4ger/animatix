use super::*;

fn parse_ok(source: &str) -> Vec<Stmt> {
    let (stmts, errors) = parse_source(source);
    assert!(errors.is_empty(), "Expected no errors, got: {:?}", errors);
    stmts.expect("Expected AST")
}

fn parse_err(source: &str) -> bool {
    let (_stmts, errors) = parse_source(source);
    !errors.is_empty()
}

#[test]
fn test_rejected_syntax() {
    assert!(parse_err("on appear { fade_in(target: btn, duration: 1s) }"));
    assert!(parse_err("on disappear { fade_out(target: btn, duration: 1s) }"));
    assert!(parse_err("loop { move(target: btn, to: (10, 20), duration: 1s) }"));
    assert!(parse_err("loop 5s { fade(target: btn, duration: 1s) }"));
    assert!(parse_err("yield"));
    assert!(parse_err("stop job"));
    assert!(parse_err("pause job"));
    assert!(parse_err("resume job"));
}

#[test]
fn parser_recovers_each_invalid_run_and_keeps_following_declarations() {
    let source = "title: Text, text: \"before\"\n\n@@@ total garbage @@@\n\nsubtitle: Text, text: \"after\"\n#0s\nfade_in(target: title, duration: 1s)\n";
    let parsed = parse_source_complete(source);
    let error_positions: Vec<(usize, usize)> =
        parsed.errors.iter().map(|error| (error.line - 1, error.column - 1)).collect();
    assert_eq!(error_positions, vec![(2, 0), (2, 18)]);

    let statements = parsed.ast.expect("recovery should retain later statements");
    assert!(statements.iter().any(|statement| matches!(
        statement,
        Stmt::ActorDecl { label, .. } if label == "subtitle"
    )));
}

#[test]
fn test_parse_public_prop_exports() {
    let source = "pub component Meter {\n    pub self.legend.text\n    pub self.digits.value as reading\n    legend: Text, text: \"0\"\n    digits: Counter, value: 0\n}\n";
    let stmts = parse_ok(source);
    let Stmt::ComponentDef(def, _) = &stmts[0] else {
        panic!("expected ComponentDef");
    };
    let span_of = |stmt: &Stmt| match stmt {
        Stmt::PublicProp { span, .. } => *span,
        _ => None,
    };
    let expected =
        |child: &str, property: &str, alias: Option<&str>, stmt: &Stmt| Stmt::PublicProp {
            is_default: false,
            target: vec![
                TargetSegment::Static("self".into()),
                TargetSegment::Static(child.into()),
            ],
            property: property.into(),
            alias: alias.map(str::to_string),
            owner: vec![],
            span: span_of(stmt),
        };
    assert_eq!(def.body[0], expected("legend", "text", None, &def.body[0]));
    assert_eq!(def.body[1], expected("digits", "value", Some("reading"), &def.body[1]));
    let formatted = crate::format_core::format_stmt_raw(&stmts[0], 0, 4);
    assert!(formatted.contains("pub self.legend.text"));
    assert!(formatted.contains("pub self.digits.value as reading"));
}
