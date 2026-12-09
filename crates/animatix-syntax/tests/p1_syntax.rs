//! P1 syntax, formatting, module expansion, and typecheck tests:
//! - R3.1: General actor positional constructors & positional-after-named error.
//! - R3.2: Actor schema positional_keys/value_prop, Circle alias, src/extent aliases.
//! - R3.3: Direct primary-property assignment & exact PRD R3.3 diagnostics.
//! - R3.4: Contextual `pub default` (single, aliased, duplicate error, no implicit inference).
//! - R5.1: Mixed `%` coordinates, `anchor: center`, `at: center`, and `w`/`h`/`center`.

mod common;

use std::collections::HashMap;
use std::path::Path;

use animatix_syntax::ast::{InlineItem, Stmt, TargetSegment};
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode};
use animatix_syntax::format_core::format_stmts_raw;
use animatix_syntax::formatter::Formatter;
use animatix_syntax::module::ModuleGraph;
use animatix_syntax::parser::{parse_source, parse_source_complete};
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
        "img: Image(\"a.png\"), url: \"b.png\"",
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
