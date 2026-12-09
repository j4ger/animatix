//! P2 syntax, formatting, module expansion, and typecheck tests:
//! - R4.1: Unified trailing `[...]` timing modifiers on action & method call statements.
//! - R4.2: Compound property sub-field tweening (`Space3D.view.{pitch_deg, azimuth_deg, distance}`).
//! - R5.2: Declarative relative layout (`above`, `below`, `left_of`, `right_of`, `gap`).
//! - R6: Bracket-list `[...]` parse recovery & fix-it diagnostic.

mod common;

use std::collections::HashMap;
use std::path::Path;

use animatix_core::property::PROPERTY_DESCRIPTORS;
use animatix_syntax::ast::{Expr, Stmt};
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, ParsePresentation};
use animatix_syntax::easing::Easing;
use animatix_syntax::format_core::format_stmts_raw;
use animatix_syntax::formatter::Formatter;
use animatix_syntax::module::ModuleGraph;
use animatix_syntax::parser::parse_source;
use animatix_syntax::semantic_diagnostics::collect_semantic_diagnostics;
use animatix_syntax::symbol_table::SymbolTable;
use animatix_syntax::token::tokenize;
use animatix_syntax::typecheck::TypeEnv;
use animatix_syntax::typing::{Type, TypeEnv as ExprTypeEnv, infer_expr_type};
use common::parse;

fn typecheck_stmts(stmts: &[Stmt]) -> Vec<Diagnostic> {
    let comps = HashMap::new();
    let fns = HashMap::new();
    TypeEnv::new(&comps, &fns).check_statements(stmts)
}

fn assert_format_roundtrip(source: &str) {
    let original = parse(source);
    let formatted = format_stmts_raw(&original, 0, 2);
    let reparsed = parse(&formatted);
    let formatted_twice = format_stmts_raw(&reparsed, 0, 2);
    assert_eq!(
        formatted, formatted_twice,
        "format_stmts_raw is not idempotent.\nsource:\n{source}\nfirst:\n{formatted}\nsecond:\n{formatted_twice}"
    );

    let formatter = Formatter::default();
    let with_comments = formatter.format_source(source, &original);
    let reparsed_comments = parse(&with_comments);
    let with_comments_twice = formatter.format_source(&with_comments, &reparsed_comments);
    assert_eq!(
        with_comments, with_comments_twice,
        "format_source is not idempotent.\nsource:\n{source}\nfirst:\n{with_comments}\nsecond:\n{with_comments_twice}"
    );
}

#[test]
fn r4_1_action_call_trailing_modifiers_parse_format_and_typecheck() {
    let source = r#"
title: Text("Hello")
box1: Rect((80, 40)), at: (100, 100)
line: Line, from: (0, 0), to: (100, 0)

#0s
  fade_in(title) [1s, out]
  title.fade_in() [1s, out]
  draw_in(line) [0.8s, delay: 0.2s, in_out]
  shift(box1, (100, 0)) [0.6s, out]
  move(box1, (320, 180)) [1s]
  fade_in(title) [out]
  fade_in(target: title, duration: 1s, ease: ease_out)
"#;
    let stmts = parse(source);
    let diags = typecheck_stmts(&stmts);
    assert!(diags.is_empty(), "expected zero typecheck diagnostics, got: {diags:?}");

    let formatted = format_stmts_raw(&stmts, 0, 2);
    assert!(
        formatted.contains("fade_in(title) [1s, out]"),
        "formatter should preserve trailing modifier syntax:\n{formatted}"
    );
    assert!(
        formatted.contains("title.fade_in() [1s, out]"),
        "formatter should preserve UFCS trailing modifier syntax:\n{formatted}"
    );
    assert!(
        formatted.contains("fade_in(title) [out]"),
        "formatter should preserve bare easing trailing modifier syntax:\n{formatted}"
    );
    assert_format_roundtrip(source);
}

#[test]
fn r4_1_assignment_rhs_call_does_not_steal_assignment_modifiers() {
    let source = r#"
#0s
  coil: Space3D, anchor: center, view: ortho(0, 0)
#1s
  coil.view = ortho(30, 45) [0.95s, in_out]
"#;
    let stmts = parse(source);
    let Stmt::Keyframe { body, .. } = &stmts[1] else {
        panic!("expected second keyframe");
    };
    assert!(
        matches!(
            &body[0],
            Stmt::Assignment {
                modifiers,
                easing: Some(Easing::EaseInOut),
                ..
            } if modifiers.len() == 1
        ),
        "expected [0.95s, in_out] attached to Assignment, got: {:?}",
        body[0]
    );
    let diags = typecheck_stmts(&stmts);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
}

#[test]
fn r4_1_rejects_non_call_statement_modifiers_and_duplicate_arg_conflicts() {
    for src in [
        "#0s\n  foo [1s]\n",
        "#0s\n  a.b [1s]\n",
        "#0s\n  ns::clip [1s]\n",
    ] {
        let (_, non_call_errs) = parse_source(src);
        assert!(
            non_call_errs.iter().any(|e| e.message.contains("require a call")),
            "expected non-call trailing modifier parse error for `{src}`, got: {non_call_errs:?}"
        );
    }

    let conflict_source = r#"
title: Text("Hi")
#0s
  fade_in(title, duration: 2s) [1s]
  fade_in(title, ease: linear) [out]
  fade_in(title, delay: 0.5s) [delay: 0.2s]
"#;
    let stmts = parse(conflict_source);
    let diags = typecheck_stmts(&stmts);
    assert!(
        diags.len() >= 3,
        "expected diagnostics for all 3 duplicate modifier/arg conflicts, got: {diags:?}"
    );
}

#[test]
fn r4_2_space3d_view_subfields_parse_typecheck_and_validate() {
    let source = r#"
config { canvas: (640, 360), bg: #202c39, ease: in_out }
let pitch = 90
let helix = (u) => (83*cos(u), 83*sin(u), 15*u - 70)

#0s
  coil: Space3D, anchor: center, view: ortho(0, 0) {
    wire: Tube(helix, (0, 3*tau/2)), radius: 5, color: #f9b980
  }
  angle: Text("View elevation  {pitch}°"), at: (50%, 85%), font_size: 22, color: #c4d2df, opacity: 0

#>0.7s
  coil.view.pitch_deg = pitch * 0.36 [0.85s]
  coil.view.azimuth_deg = 45 [0.85s]
  coil.view.distance = 600 [0.85s]
#>0.6s
  coil.view.pitch_deg = pitch [0.95s]
#>
  angle.opacity = 1 [0.3s]
"#;
    let stmts = parse(source);
    let diags = typecheck_stmts(&stmts);
    assert!(diags.is_empty(), "PRD Example A should typecheck cleanly, got: {diags:?}");
    assert_format_roundtrip(source);

    // Reading `coil.view.{pitch_deg, azimuth_deg, distance}` infers `Type::Num`.
    let mut expr_env = ExprTypeEnv::new();
    expr_env.declare_actor("coil", "Space3D");
    for field in ["pitch_deg", "azimuth_deg", "distance"] {
        let probe = parse(&format!("let v = coil.view.{field}\n"));
        let Stmt::LetDecl { value, .. } = &probe[0] else {
            panic!("expected let decl");
        };
        assert_eq!(infer_expr_type(value, &expr_env), Type::Num, "field {field}");
    }

    // Invalid sub-field and wrong value type are flagged.
    let bad_src = r#"
#0s
  coil: Space3D, anchor: center, view: ortho(0, 0)
#1s
  coil.view.roll_deg = 15 [0.5s]
  coil.view.pitch_deg = "steep" [0.5s]
"#;
    let bad = parse(bad_src);
    let symbols = SymbolTable::build_from_ast(&bad);
    let bad_tokens = tokenize(bad_src);
    let bad_diags = collect_semantic_diagnostics(&bad, &symbols, &bad_tokens, bad_src);
    assert!(
        bad_diags.iter().any(|d| d.code == DiagnosticCode::UnknownProperty),
        "expected UnknownProperty on coil.view.roll_deg, got: {bad_diags:?}"
    );
    assert!(
        bad_diags.iter().any(|d| d.code == DiagnosticCode::TypeMismatch),
        "expected TypeMismatch on coil.view.pitch_deg = \"steep\", got: {bad_diags:?}"
    );
}

#[test]
fn r5_2_relative_layout_descriptors_typecheck_and_component_forwarding() {
    // Property descriptor IDs 219..=222 are pinned in order.
    assert_eq!(PROPERTY_DESCRIPTORS[219].name, "above");
    assert_eq!(PROPERTY_DESCRIPTORS[220].name, "below");
    assert_eq!(PROPERTY_DESCRIPTORS[221].name, "left_of");
    assert_eq!(PROPERTY_DESCRIPTORS[222].name, "right_of");

    // `Text` with `above: row, gap: 40` does NOT trigger UnknownProperty on `gap`.
    let source = r#"
#0s
  row: Row, at: center, gap: 16 {
    a: Rect((60, 40))
    b: Rect((60, 40))
  }
  caption: Text("Above row"), above: row, gap: 40
  side: Rect((24, 24)), right_of: row, gap: 24, offset: (0, 4)
#1s
  caption.below = row [0.5s]
  caption.gap = 32 [0.5s]
"#;
    let stmts = parse(source);
    let diags = typecheck_stmts(&stmts);
    assert!(diags.is_empty(), "expected clean relative layout typecheck, got: {diags:?}");
    let rel_symbols = SymbolTable::build_from_ast(&stmts);
    let rel_tokens = tokenize(source);
    let rel_sem = collect_semantic_diagnostics(&stmts, &rel_symbols, &rel_tokens, source);
    assert!(
        rel_sem
            .iter()
            .all(|d| !d.is_error() && d.code != DiagnosticCode::UnknownProperty),
        "expected no errors or UnknownProperty on relative layout, got: {rel_sem:?}"
    );
    assert_format_roundtrip(source);

    // Component instances forward `above` and `gap` onto the expanded wrapper group.
    let comp_source = r#"
pub component SceneCaption(text: Str = "caption") {
  pub default self.label.text
  label: Text(text)
}

#0s
  row: Row, at: center {
    Rect((60, 40))
  }
  cap: SceneCaption("Hello"), above: row, gap: 40
"#;
    let mut graph = ModuleGraph::new();
    let program = graph
        .load_program_with_source(Path::new("virtual:///r52_comp.amx"), Some(comp_source))
        .expect("load module");
    let expanded = program.expand_components().expect("expand components");
    let Stmt::Keyframe { body, .. } = &expanded.statements[0] else {
        panic!("expected keyframe");
    };
    let cap_decl = body
        .iter()
        .find(|s| matches!(s, Stmt::ActorDecl { label, .. } if label == "cap"))
        .expect("expanded cap group");
    let Stmt::ActorDecl { props, .. } = cap_decl else {
        unreachable!();
    };
    assert!(props.iter().any(|p| p.name == "above"), "expected forwarded above: {props:?}");
    assert!(props.iter().any(|p| p.name == "gap"), "expected forwarded gap: {props:?}");
}

#[test]
fn r6_bracket_list_emits_diagnostic_recovers_list_and_avoids_false_positives() {
    for (label, src) in [
        ("let list", "let x = [1, 2, 3]\n"),
        ("empty list", "let e = []\n"),
        ("for iterable", "#0s\nfor i in [1, 2] {\n  Rect((10, 10))\n}\n"),
        ("property value", "#0s\np: Path, points: [(0, 0), (10, 10)]\n"),
    ] {
        let (stmts, errors) = parse_source(src);
        assert!(
            errors.iter().any(|e| matches!(
                &e.presentation,
                Some(ParsePresentation::Rule { id, .. }) if id == "diagnostic-parse-bracket-list"
            )),
            "{label}: expected diagnostic-parse-bracket-list parse error, got: {errors:?}"
        );
        let stmts = stmts.expect("recovery should still produce AST statements");
        if label == "let list" {
            assert!(
                matches!(&stmts[0], Stmt::LetDecl { value: Expr::List(items), .. } if items.len() == 3),
                "expected recovered Expr::List(3), got: {:?}",
                stmts[0]
            );
        }
    }

    // Valid uses of `[...]` must never trigger `bracket-list-literal`.
    let valid = r#"
let items = {10, 20, 30}
let first = items[0]
#0s [0.5s, out]
  box1: Rect((40, 40)), at: (100, 100)
  box1.x = first [0.5s, in_out]
  fade_in(box1) [1s, out]
  stagger [0.1s] {
    shift(box1, (10, 0)) [0.4s]
  }
"#;
    let (_, valid_errors) = parse_source(valid);
    assert!(
        valid_errors.is_empty(),
        "valid bracket constructs must not trigger parse errors: {valid_errors:?}"
    );
}
