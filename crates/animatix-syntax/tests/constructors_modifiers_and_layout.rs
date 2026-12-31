//! Syntax, formatting, module expansion, and typecheck tests for:
//! - Positional actor constructors, schema aliases, `pub default`, and direct assignments.
//! - Mixed `%` coordinates, `anchor: center`, `at: center`, and `w`/`h`/`center` builtins.
//! - Trailing `[...]` timing modifiers on action & method calls.
//! - `Space3D.view` sub-field tweening, declarative relative layout, and bracket-list recovery.

use std::collections::HashMap;
use std::path::Path;

use crate::common::{assert_format_roundtrip, parse};
use animatix_core::property::PROPERTY_DESCRIPTORS;
use animatix_syntax::ast::{Expr, InlineItem, Stmt, TargetSegment};
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, ParsePresentation};
use animatix_syntax::easing::Easing;
use animatix_syntax::format_core::format_stmts_raw;
use animatix_syntax::module::ModuleGraph;
use animatix_syntax::parser::{parse_source, parse_source_complete};
use animatix_syntax::semantic_diagnostics::collect_semantic_diagnostics;
use animatix_syntax::symbol_table::SymbolTable;
use animatix_syntax::token::tokenize;
use animatix_syntax::typecheck::TypeEnv;
use animatix_syntax::typing::{Type, TypeEnv as ExprTypeEnv, infer_expr_type};

fn typecheck_stmts(stmts: &[Stmt]) -> Vec<Diagnostic> {
    let comps = HashMap::new();
    let fns = HashMap::new();
    TypeEnv::new(&comps, &fns).check_statements(stmts)
}

#[test]
fn positional_constructors_parse_and_roundtrip_all_forms() {
    let source = r#"
title: Text("Hello"), at: (50%, 100)
eq: Math($$ E = mc^2 $$)
dot: Circle(18), color: #ff6b6b
empty_box: Rect()
mixed: Rect((100, 40), color: #ffffff)
wire: Tube(helix, (0, 3 * tau / 2)), radius: 5, color: #f9b980
row: Row, gap: 12 {
  Text("inline")
  badge: Circle(10), color: #00ff88
}
"#;
    let stmts = parse(source);
    assert!(matches!(
        &stmts[0],
        Stmt::ActorDecl { positional_args, props, .. }
            if positional_args.len() == 1
                && props.len() == 1
                && props[0].name == "at"
    ));
    assert!(matches!(
        &stmts[3],
        Stmt::ActorDecl { positional_args, props, .. }
            if positional_args.is_empty() && props.is_empty()
    ));
    assert!(matches!(
        &stmts[4],
        Stmt::ActorDecl { positional_args, props, .. }
            if positional_args.len() == 1
                && props.len() == 1
                && props[0].name == "color"
    ));
    assert!(matches!(
        &stmts[5],
        Stmt::ActorDecl { positional_args, props, .. }
            if positional_args.len() == 2 && props.len() == 2
    ));
    if let Stmt::ActorDecl { children, .. } = &stmts[6] {
        assert!(
            matches!(&children[0], InlineItem::Anonymous { positional_args, .. } if positional_args.len() == 1)
        );
        assert!(
            matches!(&children[1], InlineItem::Labeled { positional_args, props, .. } if positional_args.len() == 1 && props.len() == 1)
        );
    } else {
        panic!("expected container declaration");
    }

    assert_format_roundtrip(source);
}

#[test]
fn positional_argument_after_named_emits_exact_parse_error() {
    let (_, errors) = parse_source("bad: Rect(color: #fff, (100, 40))");
    assert!(
        errors
            .iter()
            .any(|e| e.message.contains("positional arguments must appear before named arguments")),
        "expected positional-after-named error, got: {errors:?}"
    );

    let (_, inline_errors) = parse_source("row: Row {\n  Text(color: #fff, \"oops\")\n}");
    assert!(
        inline_errors
            .iter()
            .any(|e| e.message.contains("positional arguments must appear before named arguments")),
        "expected inline positional-after-named error, got: {inline_errors:?}"
    );
}

#[test]
fn positional_arity_and_duplicate_binding_checks() {
    for source in [
        "t: Text(\"a\", \"b\")",
        "g: Group(1)",
        "r: Rect((10, 20), (30, 40))",
    ] {
        let stmts = parse(source);
        let diags = typecheck_stmts(&stmts);
        assert!(
            diags.iter().any(|d| d.is_error()),
            "expected arity error for `{source}`, got: {diags:?}"
        );
    }

    // Duplicate positional + named binding (including canonicalized aliases).
    for source in [
        "img: Image(\"a.png\"), source: \"b.png\"",
        "img: Image(\"a.png\", src: \"b.png\")",
        "r: Rect((100, 40)), size: (10, 10)",
        "r: Rect((100, 40), extent: (10, 10))",
        "t: Text(\"a\", text: \"b\")",
    ] {
        let stmts = parse(source);
        let diags = typecheck_stmts(&stmts);
        assert!(
            diags
                .iter()
                .any(|d| d.is_error() && d.message.contains("both positionally and by")),
            "expected duplicate binding error for `{source}`, got: {diags:?}"
        );
    }
}

#[test]
fn pub_default_parses_expands_and_stays_contextual() {
    let source = r#"
pub component Cell(value: Str = "0") {
  pub default self.digit.text
  digit: Text(value), font_size: 20
}

pub component AliasedCell(value: Str = "0") {
  pub default self.digit.text as label
  digit: Text(value), font_size: 20
}

let default = 42
c: Cell("7")
a: AliasedCell("3")
c = "9"
a = "8"
a.label = "5"
"#;
    assert_format_roundtrip(source);

    let mut graph = ModuleGraph::new();
    let loaded = graph
        .load_program_with_source(Path::new("virtual:///pub_default.amx"), Some(source))
        .expect("pub default should load cleanly");
    let expanded = loaded.expand_components().expect("pub default should expand cleanly");
    let default_props: Vec<_> = expanded
        .statements
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::PublicProp {
                is_default,
                property,
                alias,
                ..
            } if *is_default => Some((property.as_str(), alias.as_deref())),
            _ => None,
        })
        .collect();
    assert_eq!(default_props, vec![("text", None), ("text", Some("label"))]);

    let diags =
        TypeEnv::new(&loaded.components, &loaded.module_fns).check_statements(&parse(source));
    assert!(
        diags.iter().all(|d| !d.is_error()),
        "expected no type errors for valid pub default usage, got: {diags:?}"
    );
}

#[test]
fn duplicate_pub_default_errors_and_no_implicit_single_pub_inference() {
    let dup_source = r#"
pub component Bad(value: Str = "0") {
  pub default self.a.text
  pub default self.b.text
  a: Text(value)
  b: Text(value)
}
b: Bad("1")
"#;
    let mut graph = ModuleGraph::new();
    let loaded = graph
        .load_program_with_source(Path::new("virtual:///dup_default.amx"), Some(dup_source))
        .expect("parses");
    let expanded_err = loaded
        .expand_components()
        .expect_err("duplicate pub default must fail expansion");
    assert!(
        expanded_err.to_string().contains("pub default"),
        "expected pub default error message, got: {expanded_err}"
    );

    let dup_diags = typecheck_stmts(&parse(dup_source));
    assert!(
        dup_diags.iter().any(|d| d.is_error()),
        "duplicate pub default should error in typecheck even uninstantiated, got: {dup_diags:?}"
    );

    // Single `pub self...` without `default` MUST NOT implicitly enable direct assignment.
    let single_pub = r#"
pub component Cell(value: Str = "0") {
  pub self.digit.text
  digit: Text(value)
}
c: Cell("7")
#1s
c = "9"
"#;
    let mut single_graph = ModuleGraph::new();
    let single_loaded = single_graph
        .load_program_with_source(Path::new("virtual:///single_pub.amx"), Some(single_pub))
        .expect("parses");
    let tc_diags = TypeEnv::new(&single_loaded.components, &single_loaded.module_fns)
        .check_statements(&parse(single_pub));
    assert!(
        tc_diags.iter().any(|d| {
            d.code == DiagnosticCode::InvalidAssignmentTarget && d.message.contains("pub default")
        }),
        "single `pub` must NOT infer `pub default`, expected PRD message, got: {tc_diags:?}"
    );
}

#[test]
fn direct_assignments_parse_format_and_validate_prd_errors() {
    let valid = r#"
caption: Text("Old")
formula: Math("x")
counter: Counter(0)
img: Image("a.png")
sorted: Row {
  sorted[0]: Text("0")
}
let i = 0
#0.5s
caption = "New"
formula = $$ E = mc^2 $$
counter = 100 [0.8s, out]
img = "b.png"
sorted[0] = "9"
always {
  sorted[i] = "9"
}
"#;
    assert_format_roundtrip(valid);

    let stmts = parse(valid);
    assert!(stmts.iter().any(|stmt| {
        matches!(stmt, Stmt::Keyframe { body, .. } if body.iter().any(|s| {
            matches!(s, Stmt::Assignment { target, property, .. } if target.is_empty() && property == "caption")
        }))
    }));
    assert!(stmts.iter().any(|stmt| {
        matches!(stmt, Stmt::Keyframe { body, .. } if body.iter().any(|s| {
            matches!(s, Stmt::Assignment { target, property, .. }
                if matches!(target.as_slice(), [TargetSegment::Static(s)] if s == "sorted__0")
                    && property.is_empty())
        }))
    }));

    let tc_diags = typecheck_stmts(&stmts);
    assert!(
        tc_diags.iter().all(|d| !d.is_error()),
        "valid direct assignments must typecheck cleanly, got: {tc_diags:?}"
    );

    // Actors with `value_prop: None` produce exact PRD R3.3 diagnostic wording.
    for (source, label) in [
        ("box: Rect((100, 40))\n#1s\nbox = \"x\"", "box"),
        ("dot: Circle(18)\n#1s\ndot = 20", "dot"),
        ("seg: Line((0, 0), (10, 10))\n#1s\nseg = (1, 1)", "seg"),
        ("grp: Group { Text(\"hi\") }\n#1s\ngrp = \"x\"", "grp"),
    ] {
        let diags = typecheck_stmts(&parse(source));
        let expected = format!(
            "{label} does not support direct assignment; specify a property like {label}.at or {label}.size"
        );
        assert!(
            diags.iter().any(|d| d.code == DiagnosticCode::InvalidAssignmentTarget && d.message == expected),
            "expected `{expected}` for `{source}`, got: {diags:?}"
        );
    }
}

#[test]
fn canvas_builtins_percent_coords_and_shadowing_in_typecheck() {
    let source = r#"
let helix = (t) => (cos(t), sin(t), t)
let pitch = 15

scene_3d: Space3D, anchor: center, view: ortho(0, 0) {
  wire: Tube(helix, (0, 3 * tau / 2)), radius: 5, color: #f9b980
}

angle: Text("View elevation  {pitch}°"), at: (50%, 85%), font_size: 22, color: #c4d2df, opacity: 0
left_dot: Circle(10), at: (120, 85%)
top_dot: Circle(10), at: (50%, 100)
center_dot: Circle(10), at: center
offset_dot: Circle(10), at: (50% + 20, 85% - 10)
let span = (w * 0.5, h * 0.25)
let mid = center
img: Image, src: "a.png", at: (center.x, center.y)
card: Rect, extent: (200, 100), at: scene.center
"#;
    let complete = parse_source_complete(source);
    assert!(complete.errors.is_empty(), "parse errors: {:?}", complete.errors);
    assert_format_roundtrip(source);

    let diags = typecheck_stmts(&complete.ast.unwrap());
    assert!(
        diags.iter().all(|d| !d.is_error()),
        "expected no type errors for R5.1/PRD Example A, got: {diags:?}"
    );

    let mut expr_env = ExprTypeEnv::with_stdlib();
    let span_expr = &parse("let x = (w * 0.5, h * 0.25)")[0];
    if let Stmt::LetDecl { value, .. } = span_expr {
        assert_eq!(infer_expr_type(value, &expr_env), Type::Vec2);
    }
    if let Stmt::LetDecl { value, .. } = &parse("let mid = center")[0] {
        assert_eq!(infer_expr_type(value, &expr_env), Type::Vec2);
    }

    // Shadowing `w`, `h`, `center` changes their inferred types cleanly.
    let shadowed = r#"
let w = "wide"
let h = 42
let center = (10, 20)
let s = w
"#;
    let s_diags = typecheck_stmts(&parse(shadowed));
    assert!(s_diags.iter().all(|d| !d.is_error()), "got: {s_diags:?}");
    expr_env.bind("w", Type::Str);
    if let Stmt::LetDecl { value, .. } = &parse("let s = w")[0] {
        assert_eq!(infer_expr_type(value, &expr_env), Type::Str);
    }
}

#[test]
fn action_call_trailing_modifiers_parse_format_and_typecheck() {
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
fn assignment_rhs_call_does_not_steal_assignment_modifiers() {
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
fn rejects_non_call_statement_modifiers_and_duplicate_arg_conflicts() {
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
fn space3d_view_subfields_parse_typecheck_and_validate() {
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
  coil.view.pitch = pitch * 0.36 [0.85s]
  coil.view.azimuth = 45deg [0.85s]
  coil.view.distance = 600 [0.85s]
#>0.6s
  coil.view.pitch = pitch [0.95s]
#>
  angle.opacity = 1 [0.3s]
"#;
    let stmts = parse(source);
    let diags = typecheck_stmts(&stmts);
    assert!(diags.is_empty(), "PRD Example A should typecheck cleanly, got: {diags:?}");
    assert_format_roundtrip(source);

    // Reading `coil.view.{pitch, azimuth, distance}` infers `Type::Num`.
    let mut expr_env = ExprTypeEnv::new();
    expr_env.declare_actor("coil", "Space3D");
    for field in ["pitch", "azimuth", "distance"] {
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
  coil.view.pitch = "steep" [0.5s]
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
        "expected TypeMismatch on coil.view.pitch = \"steep\", got: {bad_diags:?}"
    );
}

#[test]
fn relative_layout_descriptors_typecheck_and_component_forwarding() {
    for name in ["above", "below", "left_of", "right_of"] {
        assert!(
            !PROPERTY_DESCRIPTORS.iter().any(|d| d.name == name),
            "removed relative layout descriptor `{name}` should not exist"
        );
    }

    let source = r#"
#0s
  row: Row, at: center, gap: 16 {
    a: Rect((60, 40))
    b: Rect((60, 40))
  }
  caption: Text("Above row"), at: row.top, anchor: bottom, offset: (0, -40)
  side: Rect((24, 24)), at: row.right, anchor: left, offset: (24, 4)
#1s
  caption.at = row.bottom [0.5s]
  caption.anchor = top [0.5s]
"#;
    let stmts = parse(source);
    let diags = typecheck_stmts(&stmts);
    assert!(diags.is_empty(), "expected clean unified placement typecheck, got: {diags:?}");
    let rel_symbols = SymbolTable::build_from_ast(&stmts);
    let rel_tokens = tokenize(source);
    let rel_sem = collect_semantic_diagnostics(&stmts, &rel_symbols, &rel_tokens, source);
    assert!(
        rel_sem
            .iter()
            .all(|d| !d.is_error() && d.code != DiagnosticCode::UnknownProperty),
        "expected no errors or UnknownProperty on unified placement, got: {rel_sem:?}"
    );
    assert_format_roundtrip(source);

    // Component instances forward `at`, `anchor`, and `offset` onto the expanded wrapper group.
    let comp_source = r#"
pub component SceneCaption(text: Str = "caption") {
  pub default self.label.text
  label: Text(text)
}

#0s
  row: Row, at: center {
    Rect((60, 40))
  }
  cap: SceneCaption("Hello"), at: row.top, anchor: bottom, offset: (0, -40)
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
    assert!(props.iter().any(|p| p.name == "at"), "expected forwarded at: {props:?}");
    assert!(props.iter().any(|p| p.name == "anchor"), "expected forwarded anchor: {props:?}");
    assert!(props.iter().any(|p| p.name == "offset"), "expected forwarded offset: {props:?}");
}

#[test]
fn bracket_list_emits_diagnostic_recovers_list_and_avoids_false_positives() {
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
