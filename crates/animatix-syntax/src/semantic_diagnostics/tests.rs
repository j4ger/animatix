use super::*;

use crate::ast::Expr;
use crate::test_support::{actor, actor_with_props, parse};

fn diagnostics(stmts: &[Stmt], source: &str) -> Vec<Diagnostic> {
    let symbols = SymbolTable::build_from_ast(stmts);
    collect_semantic_diagnostics(stmts, &symbols, &[], source)
}

fn unused_labels(stmts: &[Stmt]) -> Vec<String> {
    diagnostics(stmts, "")
        .into_iter()
        .filter(|d| d.code == DiagnosticCode::UnusedLabel)
        .map(|d| d.message.clone())
        .collect()
}

fn unused_label_severity(stmts: &[Stmt], name: &str) -> Option<DiagnosticSeverity> {
    diagnostics(stmts, "")
        .into_iter()
        .find(|d| d.code == DiagnosticCode::UnusedLabel && d.message.contains(name))
        .map(|d| d.severity)
}

#[test]
fn an_unreferenced_but_visible_actor_is_a_hint_not_a_warning() {
    let stmts = vec![actor_with_props(
        "col_cap",
        "Text",
        vec![
            crate::ast::Property::new("text", Expr::Str("column space".into())),
            crate::ast::Property::new("opacity", Expr::Num(1.0)),
        ],
    )];
    assert_eq!(
        unused_label_severity(&stmts, "'col_cap'"),
        Some(DiagnosticSeverity::Hint),
        "a static caption must not be reported as a warning"
    );
}

#[test]
fn an_unread_binding_is_still_a_warning() {
    let stmts = vec![Stmt::LetDecl {
        is_pub: false,
        name: "leftover".to_string(),
        value: Expr::Num(3.0),
        span: None,
    }];
    assert_eq!(
        unused_label_severity(&stmts, "'leftover'"),
        Some(DiagnosticSeverity::Warning),
        "demoting actors must not have demoted the case that means something"
    );
}

#[test]
fn container_and_non_container_with_children_unused_behavior() {
    for (label, ty, expected_unused) in [("cards", "Row", false), ("wrapper", "Rect", true)] {
        let stmts = vec![Stmt::ActorDecl {
            is_pub: false,
            is_anonymous: false,
            label: label.to_string(),
            array_index: None,
            ty: ty.to_string(),
            positional_args: vec![],
            props: vec![],
            modifiers: vec![],
            children: vec![InlineItem::Labeled {
                span: None,
                label: "child".to_string(),
                array_index: None,
                ty: "Rect".to_string(),
                positional_args: vec![],
                props: vec![],
                modifiers: vec![],
                children: vec![],
            }],
            span: None,
        }];
        let labels = unused_labels(&stmts);
        if expected_unused {
            assert!(
                labels.iter().any(|m| m.contains(label)),
                "expected {label} to be flagged as unused, got: {labels:?}"
            );
        } else {
            assert!(
                !labels.iter().any(|m| m.contains(label)),
                "structural container label should be exempt: {labels:?}"
            );
        }
    }
}

#[test]
fn empty_container_is_still_unused() {
    let stmts = vec![actor("holder", "Group")];
    let labels = unused_labels(&stmts);
    assert!(labels.iter().any(|m| m.contains("holder")));
}

#[test]
fn seeded_scene_properties_are_not_reported_as_undefined_actor_labels() {
    let stmts = parse("scene.background_color = white\n");
    let diagnostics = diagnostics(&stmts, "");
    assert!(
        !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::UndefinedLabel),
        "scene.background_color is a seeded runtime target: {diagnostics:?}"
    );
}

#[test]
fn graph_grid_and_ticks_share_the_runtime_boolean_contract() {
    let check = |source: &str| diagnostics(&parse(source), source);

    let valid = check(
        r#"
let enabled = true
g: Graph, grid: enabled, ticks: enabled
pub component GraphCard(draw: Bool) {
  hosted: Graph, grid: draw, ticks: draw
}

instance: GraphCard, draw: true
"#,
    );
    assert!(
        !valid.iter().any(|diagnostic| diagnostic.code == DiagnosticCode::TypeMismatch),
        "boolean variables and typed component parameters should be accepted: {valid:?}"
    );

    let invalid = check(r#"g: Graph, grid: "true", ticks: "false""#);
    let mismatches: Vec<_> = invalid
        .iter()
        .filter(|diagnostic| diagnostic.code == DiagnosticCode::TypeMismatch)
        .collect();
    assert_eq!(mismatches.len(), 2, "strings must be rejected for boolean flags: {invalid:?}");
}

#[test]
fn inline_actors_get_property_diagnostics_at_their_own_values() {
    let source = concat!(
        "row: Row {\n",
        "  nested: Col {\n",
        "    labeled: Rect, opacity: \"late\", bogus_property: 1\n",
        "    Rect, opacity: \"late\"\n",
        "  }\n",
        "}\n",
        "top: Rect, opacity: \"late\"\n",
    );
    let diagnostics = diagnostics(&parse(source), source);
    let locations = |code| {
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == code)
            .map(|diagnostic| diagnostic.location.line.unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(locations(DiagnosticCode::TypeMismatch), [3, 4, 7]);
    assert_eq!(locations(DiagnosticCode::UnknownProperty), [3]);
}

fn unknown_types(stmts: &[Stmt], symbols: &SymbolTable) -> Vec<String> {
    collect_semantic_diagnostics(stmts, symbols, &[], "")
        .into_iter()
        .filter(|d| d.code == DiagnosticCode::UnknownType)
        .map(|d| d.message.clone())
        .collect()
}

#[test]
fn imported_component_instance_is_not_unknown_type() {
    // Regression: a statement-position instance of an imported `pub
    // component` used to warn `unknown-type` because only builtin types
    // were consulted; Group-wrapping "fixed" it only by escaping the lint.
    let mut symbols = SymbolTable::build_from_ast(&[]);
    symbols.components.insert(
        "MetricCard".to_string(),
        crate::symbol_table::ComponentInfo {
            name: "MetricCard".to_string(),
            is_pub: true,
            params: vec![],
            public_props: vec![],
            default_prop: None,
            line: 1,
            col: 1,
            span: None,
        },
    );
    let stmts = vec![actor("instance", "MetricCard")];
    let diags = unknown_types(&stmts, &symbols);
    assert!(
        diags.is_empty(),
        "imported component instance must not warn unknown-type: {diags:?}"
    );
}

#[test]
fn namespaced_component_instance_is_not_unknown_type() {
    // `import "lib/ui.amx" as ui` + `ui::MetricCard` resolves through the
    // namespace tables, not `types`.
    let mut symbols = SymbolTable::build_from_ast(&[]);
    symbols.namespaces.insert(
        "ui".to_string(),
        SymbolTable {
            components: [(
                "MetricCard".to_string(),
                crate::symbol_table::ComponentInfo {
                    name: "MetricCard".to_string(),
                    is_pub: true,
                    params: vec![],
                    public_props: vec![],
                    default_prop: None,
                    line: 1,
                    col: 1,
                    span: None,
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        },
    );
    let stmts = vec![actor("instance", "ui::MetricCard")];
    let diags = unknown_types(&stmts, &symbols);
    assert!(
        diags.is_empty(),
        "namespaced component instance must not warn unknown-type: {diags:?}"
    );
}

#[test]
fn genuinely_unknown_type_still_warns() {
    let symbols = SymbolTable::build_from_ast(&[]);
    let stmts = vec![actor("instance", "NotAType")];
    let diags = unknown_types(&stmts, &symbols);
    assert!(
        diags.iter().any(|m| m.contains("NotAType")),
        "bogus type must still warn unknown-type: {diags:?}"
    );
}

#[test]
fn space3d_section_normal_can_be_animated() {
    let src = r#"
sp: Space3D, size: (600, 400), section_normal: (0, 1, 0), section_offset: 0 {
    Box, size: (2, 2, 2)
}
#1s
sp.section_normal = (1, 0, 0) [1s]
sp.section_offset = 0.5 [1s]
"#;
    let parsed = crate::parser::parse_source_complete(src);
    let stmts = parsed.ast.as_deref().expect("parse");
    let symbols = SymbolTable::build_from_ast(stmts);
    let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, src);
    assert!(
        diags.is_empty(),
        "animating Space3D.section_normal should not produce diagnostics: {diags:?}"
    );
}

#[test]
fn space3d_section_offset_without_section_normal_still_errors() {
    let src = r#"
sp: Space3D, size: (600, 400) {
    Box, size: (2, 2, 2)
}
#1s
sp.section_offset = 0.5 [1s]
"#;
    let parsed = crate::parser::parse_source_complete(src);
    let stmts = parsed.ast.as_deref().expect("parse");
    let symbols = SymbolTable::build_from_ast(stmts);
    let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, src);
    assert!(
        diags.iter().any(|d| d.message.contains("Declare section_normal")),
        "expected error when animating section_offset without section_normal: {diags:?}"
    );
}
