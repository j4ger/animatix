use super::*;
use crate::symbol_table::SymbolTable;

fn diagnostics_for_source(source: &str) -> Vec<Diagnostic> {
    let parsed = animatix_syntax::parser::parse_source_complete(source);
    let statements = parsed.ast.as_deref().unwrap_or_default();
    let symbols = SymbolTable::build_from_ast(statements);
    collect_diagnostics(source, &parsed.errors, &symbols, parsed.ast.as_deref(), &parsed.tokens)
}

#[test]
fn empty_source_has_no_diagnostics() {
    let diagnostics = collect_diagnostics("", &[], &SymbolTable::default(), None, &[]);
    assert!(diagnostics.is_empty());
}

#[test]
fn unknown_callable_detected() {
    let diagnostics = diagnostics_for_source("fly(target: btn, duration: 1s)\n");
    let unknowns: Vec<_> =
        diagnostics.iter().filter(|d| d.subject.as_deref() == Some("fly")).collect();
    assert_eq!(unknowns.len(), 1);
    assert!(unknowns[0].message.contains("fly"));
}

#[test]
fn span_takes_precedence_over_stale_line_columns() {
    use animatix_syntax::diagnostics::{
        Diagnostic as SyntaxDiagnostic, DiagnosticCode, DiagnosticPhase, DiagnosticSeverity,
    };

    let source = "a: Rect\nb: Rect\nb.color = red";
    let last_line = source.lines().count();
    // Placeholder 1-based line/column pointing at the file start, with a
    // byte span on the last line: the span is the authoritative position.
    let diagnostic = SyntaxDiagnostic {
        severity: DiagnosticSeverity::Warning,
        phase: DiagnosticPhase::Build,
        code: DiagnosticCode::UndefinedLabel,
        message: "Undefined label: nope".to_string(),
        presentation: None,
        scene: None,
        previous_declaration: None,
        location: animatix_syntax::diagnostics::DiagnosticLocation {
            line: Some(1),
            column: Some(1),
            span: Some(source.len() - 3..source.len()),
            subject: Some("nope".into()),
            ..Default::default()
        },
    };
    let converted = convert_syntax_diagnostic(source, diagnostic);
    assert_eq!(converted.line, last_line - 1);
    assert_eq!(converted.subject.as_deref(), Some("nope"));
}

#[test]
fn undefined_label_detected() {
    let diagnostics = diagnostics_for_source("move(target: nonexistent, by: (1, 0))\n");

    let undefined: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("undefined-label"))
        .collect();
    assert_eq!(undefined.len(), 1);
    assert!(undefined[0].message.contains("nonexistent"));
}

#[test]
fn actor_target_can_be_a_lexically_bound_closure_parameter() {
    let diagnostics = diagnostics_for_source(
        r#"#0s
dot: Ellipse
stagger_each({dot}, 100ms, (item) => fade_in(target: item, duration: 400ms))
fade_in(target: item, duration: 400ms)
"#,
    );
    let warnings: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("undefined-label"))
        .collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].line, 3);
}

/// `camera` is a reserved target, never a declared actor — persistence
/// callables accept it while motion callables still require an Actor value.
#[test]
fn the_reserved_camera_is_a_target_only_for_persistence_callables() {
    let undefined_for = |call: &str| {
        diagnostics_for_source(call)
            .into_iter()
            .filter(|d| d.code.as_deref() == Some("undefined-label"))
            .count()
    };

    assert_eq!(undefined_for("persist(target: camera)\n"), 0);
    assert_eq!(undefined_for("remove(target: camera)\n"), 0);
    assert_eq!(undefined_for("move(target: camera, by: (1, 0))\n"), 1);
}

#[test]
fn unknown_type_detected() {
    let stmts = vec![Stmt::ActorDecl {
        is_pub: false,
        is_anonymous: false,
        label: "thing".to_string(),
        array_index: None,
        ty: "UnknownType".to_string(),
        positional_args: vec![],
        props: vec![],
        modifiers: vec![],
        children: vec![],
        span: None,
    }];
    let symbols = SymbolTable::build_from_ast(&stmts);
    let diagnostics = collect_diagnostics("", &[], &symbols, Some(&stmts), &[]);

    let unknown_types: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("unknown-type"))
        .collect();
    assert_eq!(unknown_types.len(), 1);
}

#[test]
fn lint_config_from_source_parses_disable_directives() {
    let specific = LintConfig::from_source(
        "// lint-disable: unused-label, unknown-callable\n#0s\ntitle: Text",
    );
    assert!(specific.is_disabled("unused-label"));
    assert!(specific.is_disabled("unknown-callable"));
    assert!(!specific.is_disabled("unknown-type"));

    let all_warnings = LintConfig::from_source("// lint-disable-all-warnings\n#0s\ntitle: Text");
    assert!(all_warnings.disable_all_warnings);
}

#[test]
fn lint_config_suppresses_specific_and_global_warnings() {
    let stmts = vec![Stmt::ActorDecl {
        is_pub: false,
        is_anonymous: false,
        label: "title".to_string(),
        array_index: None,
        ty: "Text".to_string(),
        positional_args: vec![],
        props: vec![],
        modifiers: vec![],
        children: vec![],
        span: None,
    }];
    let mut symbols = SymbolTable::build_from_ast(&stmts);
    // No references intentionally leaves `title` unused for both cases.
    symbols.collect_references(&[]);

    for (source, suppress_all_warnings) in [
        ("// lint-disable: unused-label\n#0s\ntitle: Text", false),
        ("// lint-disable-all-warnings\n#0s\ntitle: Text", true),
    ] {
        let config = LintConfig::from_source(source);
        let diagnostics =
            collect_diagnostics_with_config(source, &[], &symbols, Some(&stmts), &[], &config);
        if suppress_all_warnings {
            let warnings: Vec<_> = diagnostics
                .iter()
                .filter(|d| d.severity == DiagnosticSeverity::Warning)
                .collect();
            assert_eq!(warnings.len(), 0, "all warnings should be suppressed");
        } else {
            let unused: Vec<_> = diagnostics
                .iter()
                .filter(|d| d.code.as_deref() == Some("unused-label"))
                .collect();
            assert_eq!(unused.len(), 0, "unused-label should be suppressed");
        }
    }
}

#[test]
fn type_mismatch_detected() {
    use animatix_syntax::ast::{Expr, Property};

    let stmts = vec![Stmt::ActorDecl {
        is_pub: false,
        is_anonymous: false,
        label: "title".to_string(),
        array_index: None,
        ty: "Text".to_string(),
        positional_args: vec![],
        props: vec![Property::new("font_size", Expr::Str("hello".to_string()))],
        modifiers: vec![],
        children: vec![],
        span: None,
    }];
    let symbols = SymbolTable::build_from_ast(&stmts);
    let diagnostics = collect_diagnostics("", &[], &symbols, Some(&stmts), &[]);

    let type_mismatches: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("type-mismatch"))
        .collect();
    assert_eq!(type_mismatches.len(), 1);
    assert!(type_mismatches[0].message.contains("font_size"));
    assert!(type_mismatches[0].message.contains("Num"));
    assert!(type_mismatches[0].message.contains("Str"));
}

#[test]
fn type_mismatch_not_triggered_for_any() {
    use animatix_syntax::ast::{Expr, Property};

    let stmts = vec![Stmt::ActorDecl {
        is_pub: false,
        is_anonymous: false,
        label: "title".to_string(),
        array_index: None,
        ty: "Text".to_string(),
        positional_args: vec![],
        props: vec![Property::new(
            "font_size",
            Expr::Ident("my_var".to_string()),
        )],
        modifiers: vec![],
        children: vec![],
        span: None,
    }];
    let symbols = SymbolTable::build_from_ast(&stmts);
    let diagnostics = collect_diagnostics("", &[], &symbols, Some(&stmts), &[]);

    let type_mismatches: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("type-mismatch"))
        .collect();
    assert_eq!(type_mismatches.len(), 0, "Should not trigger for Any type");
}

#[test]
fn lint_config_does_not_suppress_errors() {
    let source = "// lint-disable: parse-0\n#0s\ntitle: Text";
    let parse_errors = vec![ParseError {
        source_path: None,
        message: "test error".to_string(),
        line: 1,
        column: 1,
        span: 0..10,
        expected: vec![],
        found: None,
        context: vec![],
        presentation: None,
    }];
    let symbols = SymbolTable::build_from_ast(&[]);
    let config = LintConfig::from_source(source);
    let diagnostics =
        collect_diagnostics_with_config(source, &parse_errors, &symbols, None, &[], &config);

    let errors: Vec<_> =
        diagnostics.iter().filter(|d| d.severity == DiagnosticSeverity::Error).collect();
    assert_eq!(errors.len(), 1, "errors should not be suppressed");
}

#[test]
fn analyzer_accepts_constant_let_bound_canvas_size_expressions() {
    let source = "let W = 1280\nconfig { canvas_size: (W, W * 9 / 16) }\n#0s\na: Rect\n";
    let (ast, parse_errors) = animatix_syntax::parser::parse_source(source);
    let tokens = animatix_syntax::token::tokenize(source);
    let ast = ast.expect("parses");
    let symbols = SymbolTable::build_from_ast(&ast);
    let diagnostics = collect_diagnostics(source, &parse_errors, &symbols, Some(&ast), &tokens);
    let config_errors: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("invalid-config-value"))
        .collect();
    assert!(
        config_errors.is_empty(),
        "valid let-bound canvas_size should not trigger InvalidConfigValue: {config_errors:?}"
    );

    let bad_source = "let W = 100\nconfig { canvas_size: (W, W / 3) }\n#0s\na: Rect\n";
    let (bad_ast, bad_parse_errors) = animatix_syntax::parser::parse_source(bad_source);
    let bad_tokens = animatix_syntax::token::tokenize(bad_source);
    let bad_ast = bad_ast.expect("parses");
    let bad_symbols = SymbolTable::build_from_ast(&bad_ast);
    let bad_diags = collect_diagnostics(
        bad_source,
        &bad_parse_errors,
        &bad_symbols,
        Some(&bad_ast),
        &bad_tokens,
    );
    assert!(
        bad_diags.iter().any(|d| d.severity == DiagnosticSeverity::Error
            && d.code.as_deref() == Some("invalid-config-value")),
        "invalid computed canvas_size should emit InvalidConfigValue error: {bad_diags:?}"
    );
}

#[test]
fn analyzer_reports_play_inside_keyframe_as_error() {
    use animatix_syntax::ast::{Stmt, Time};
    let source = "# A\n#2s\nplay B\n";
    let ast = vec![Stmt::Scene {
        name: "A".to_string(),
        config: vec![],
        body: vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(2.0),
            modifiers: vec![],
            body: vec![Stmt::Play {
                scene_name: "B".to_string(),
                transition: None,
                span: Some(animatix_syntax::ast::Span::new(3, 1, 3, 7)),
            }],
            span: Some(animatix_syntax::ast::Span::new(2, 1, 3, 7)),
        }],
        span: Some(animatix_syntax::ast::Span::new(1, 1, 3, 7)),
    }];
    let symbols = SymbolTable::build_from_ast(&ast);
    let diagnostics = collect_diagnostics(source, &[], &symbols, Some(&ast), &[]);
    let err = diagnostics
        .iter()
        .find(|d| {
            d.severity == DiagnosticSeverity::Error
                && d.code.as_deref() == Some("play-inside-keyframe")
        })
        .expect("PlayInsideKeyframe should be reported as an error");
    assert!(err.message.contains("#<time>") && err.message.contains("top-level `play`"));
}

#[test]
fn unknown_callable_reports_multiple_sites_and_skips_method_calls() {
    let source = "#0s\nlet a = obj.mystery(1)\nlet b = mystery(2)\nlet c = mystery(3)\n";
    let analyzer = crate::Analyzer::new(source);
    let unknown: Vec<_> = analyzer
        .diagnostics()
        .into_iter()
        .filter(|d| d.code.as_deref() == Some("unknown-callable"))
        .collect();
    let lines: Vec<usize> = unknown.iter().map(|d| d.line).collect();
    assert_eq!(
        lines,
        vec![2, 3],
        "expected unknown-callable on both free-call lines (2 and 3), skipping obj.mystery on line 1; got {unknown:?}"
    );
}

#[test]
fn lint_disable_applies_uniformly_across_all_warning_passes() {
    let source = "// lint-disable-all-warnings\n#0s\nlet x = missing_fn(1)\ntitle: Text, text: \"hi\"\ntitle: Text, text: \"dup\"\n";
    let analyzer = crate::Analyzer::new(source);
    let warnings: Vec<_> = analyzer
        .diagnostics()
        .into_iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .collect();
    assert!(
        warnings.is_empty(),
        "lint-disable-all-warnings must suppress warnings from every pass: {warnings:?}"
    );
}

#[test]
fn analyzer_diagnostic_codes_round_trip_and_are_unique() {
    let mut seen = std::collections::HashSet::new();
    for &code in AnalyzerDiagnosticCode::ALL {
        let s = code.as_str();
        assert!(seen.insert(s), "duplicate AnalyzerDiagnosticCode string: {s}");
        assert_eq!(
            AnalyzerDiagnosticCode::from_code(s),
            Some(code),
            "AnalyzerDiagnosticCode::from_code must round-trip {s}"
        );
    }
}

#[test]
fn analyzer_catalog_stays_in_sync_with_core_primitives_and_callables() {
    let symbols = SymbolTable::build_from_ast(&[]);
    let type_completions = crate::Analyzer::new("").completions_at(0, 0);
    let completion_labels: std::collections::HashSet<&str> =
        type_completions.iter().map(|item| item.label.as_str()).collect();

    for info in animatix_core::builtins::CATALOG {
        let ty = info.type_name.as_ref();
        assert!(symbols.has_type(ty), "core primitive '{ty}' missing from analyzer SymbolTable");
        let role = animatix_core::spatial::role_for_type(ty);
        if !role.model_only() && ty != "Cue" {
            assert!(
                completion_labels.contains(ty),
                "core primitive '{ty}' missing from top-level completions; types={:?}",
                type_completions
                    .iter()
                    .filter(|i| i.kind == crate::CompletionKind::Type)
                    .map(|i| i.label.as_str())
                    .collect::<Vec<_>>()
            );
        }
    }

    for callable in animatix_core::builtins::callable::callables() {
        let spell = if callable.namespace == "std" {
            callable.name.clone()
        } else {
            callable.qualified_name()
        };
        let src = format!("#0s\nlet _r = {spell}()\n");
        let analyzer = crate::Analyzer::new(&src);
        let unknown: Vec<_> = analyzer
            .diagnostics()
            .into_iter()
            .filter(|d| d.code.as_deref() == Some(AnalyzerDiagnosticCode::UnknownCallable.as_str()))
            .collect();
        assert!(
            unknown.is_empty(),
            "core callable '{}' flagged as unknown-callable: {unknown:?}",
            callable.name
        );
    }
}

#[test]
fn merge_import_symbols_with_overrides_sees_unsaved_in_memory_edits() {
    let lib_path = std::path::PathBuf::from("/virtual/live_lib.amx");
    let main_path = std::path::PathBuf::from("/virtual/live_main.amx");
    let mut analyzer = crate::Analyzer::new_with_path(
        "import \"live_lib.amx\"\n#0s\nbox: Rect, fill: brand_accent\n",
        Some(main_path),
    );
    analyzer.merge_import_symbols_with_overrides(&[(
        lib_path,
        "pub let brand_accent = rgb(1, 0, 0)\n".to_string(),
    )]);
    let unresolved: Vec<_> = analyzer
        .diagnostics()
        .into_iter()
        .filter(|d| d.code.as_deref() == Some(AnalyzerDiagnosticCode::UnresolvedVariable.as_str()))
        .collect();
    assert!(
        unresolved.is_empty(),
        "in-memory import override should resolve brand_accent without disk I/O: {unresolved:?}"
    );
}

#[test]
fn unknown_callable_suggests_domain_namespace_qualification() {
    let diagnostics = diagnostics_for_source("let x = damp(0, 10, 4, 0.016)\n");
    let unknown = diagnostics
        .iter()
        .find(|d| d.code.as_deref() == Some(AnalyzerDiagnosticCode::UnknownCallable.as_str()))
        .expect("expected unknown-callable diagnostic for bare damp");
    assert!(
        unknown.message.contains("Did you mean 'phys::damp'"),
        "expected namespace suggestion in message, got: {}",
        unknown.message
    );
}
