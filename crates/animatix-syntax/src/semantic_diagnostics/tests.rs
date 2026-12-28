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
fn labeled_children_inside_structural_containers_are_exempt_from_unused_label() {
    let src = r#"
card: Group {
  bg: Rect((300, 120))
  title: Text("Hello")
}
"#;
    let stmts = parse(src);
    let labels = unused_labels(&stmts);
    assert!(
        labels.is_empty(),
        "structural container and its labeled children should not emit unused-label hints: {labels:?}"
    );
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

#[test]
fn p1_3d_solids_pass_spatial_domain_and_type_checks() {
    let src = r#"
sp: Space3D, size: (600, 400) {
    cone: Cylinder, radius: 40, height: 60, top_radius: 0, color: #44aaee
    ring: Torus, radius: 60, tube_radius: 18, segments: 48, color: #ee8844, shade: "matte"
    plate: Extrude, depth: 40, bevel: 4, color: #55cc88 {
        outer: Rect, size: (80, 80)
        hole: Circle, radius: 16
        outline: Path, commands: { move_to(0, 0), line_to(10, 0), line_to(10, 10), close() }
    }
    vase: Lathe, sweep_deg: 180, segments: 32, color: #cc66dd {
        profile: Path, commands: { move_to(0, -20), line_to(15, 0), line_to(0, 20) }
    }
}
#1s
cone.top_radius = 20 [1s]
ring.tube_radius = 24 [1s]
plate.depth = 60 [1s]
vase.sweep_deg = 360 [1s]
"#;
    let parsed = crate::parser::parse_source_complete(src);
    assert!(parsed.errors.is_empty(), "parse errors: {:?}", parsed.errors);
    let stmts = parsed.ast.as_deref().expect("parse");
    let symbols = SymbolTable::build_from_ast(stmts);
    let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, src);
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected semantic errors: {errors:?}");
}

#[test]
fn p1_3d_solids_reject_invalid_domains_and_values() {
    let outside_space = r#"
r: Torus, radius: 40, tube_radius: 10
e: Extrude, depth: 20 { Rect, size: (10, 10) }
l: Lathe, sweep_deg: 180 { Rect, size: (10, 10) }
"#;
    let parsed = crate::parser::parse_source_complete(outside_space);
    let stmts = parsed.ast.as_deref().expect("parse");
    let symbols = SymbolTable::build_from_ast(stmts);
    let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, outside_space);
    assert!(
        diags.iter().filter(|d| d.message.contains("Space3D")).count() >= 3,
        "Torus, Extrude, Lathe outside Space3D must error: {diags:?}"
    );

    let invalid_values = r#"
sp: Space3D {
    c: Cylinder, radius: 40, height: 60, top_radius: -5
    e: Extrude, depth: 40 {
        bad: Box3D, size: (10, 10, 10)
    }
    l: Lathe, sweep_deg: 400
}
"#;
    let parsed = crate::parser::parse_source_complete(invalid_values);
    let stmts = parsed.ast.as_deref().expect("parse");
    let symbols = SymbolTable::build_from_ast(stmts);
    let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, invalid_values);
    assert!(
        diags.iter().any(|d| d.message.contains("top_radius")),
        "negative top_radius must error: {diags:?}"
    );
    assert!(
        diags.iter().any(|d| d.message.contains("Space3D")),
        "3D child inside Extrude Surface domain must error: {diags:?}"
    );
    assert!(
        diags.iter().any(|d| d.message.contains("sweep_deg")),
        "sweep_deg > 360 must error: {diags:?}"
    );
}

#[test]
fn p2_boolean_domain_adaptation_and_op_enum_validation() {
    let valid_src = r#"
#0s
shape2d: Boolean, op: subtract, at: (120, 120), color: #44aaee, stroke: #ffffff, stroke_width: 2 {
    base: Rect, size: (100, 100)
    hole: Circle, radius: 24
}
shape2d_str: Boolean, op: union, at: (260, 120), color: #ee8844 {
    a: Rect, size: (60, 60)
    b: Circle, radius: 30, at: (20, 0)
}
sp: Space3D, at: (400, 300), view: iso {
    roof: Boolean, op: subtract, color: #77bbee, metallic: 0.2, roughness: 0.5 {
        body: Cylinder, radius: 40, height: 80
        cut_a: Box3D, size: (120, 120, 80), xyz: (0, 25, 45), rotate_deg: (35, 0, 0)
        cut_b: Box3D, size: (120, 120, 80), xyz: (0, -25, 45), rotate_deg: (-35, 0, 0)
    }
    ext: Extrude, depth: 30, color: #55cc88 {
        profile: Boolean, op: intersect {
            r: Rect, size: (80, 80)
            c: Circle, radius: 48
        }
    }
}
"#;
    let parsed = crate::parser::parse_source_complete(valid_src);
    assert!(parsed.errors.is_empty(), "parse errors: {:?}", parsed.errors);
    let stmts = parsed.ast.as_deref().expect("parse");
    let symbols = SymbolTable::build_from_ast(stmts);
    let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, valid_src);
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected semantic errors: {errors:?}");

    // Invalid op bare identifier and string literal must be rejected by typecheck
    let invalid_op = r#"
#0s
a: Boolean, op: bogus { Rect, size: (40, 40) }
b: Boolean, op: "xor" { Rect, size: (40, 40) }
"#;
    let empty_components = std::collections::HashMap::new();
    let empty_fns = std::collections::HashMap::new();
    let valid_type_diags =
        crate::typecheck::TypeEnv::new(&empty_components, &empty_fns).check_statements(stmts);
    let valid_type_errors: Vec<_> = valid_type_diags.iter().filter(|d| d.is_error()).collect();
    assert!(
        valid_type_errors.is_empty(),
        "unexpected typecheck errors for valid Boolean: {valid_type_errors:?}"
    );

    let parsed = crate::parser::parse_source_complete(invalid_op);
    let stmts = parsed.ast.as_deref().expect("parse");
    let type_diags =
        crate::typecheck::TypeEnv::new(&empty_components, &empty_fns).check_statements(stmts);
    assert!(
        type_diags.iter().filter(|d| d.message.contains("op")).count() >= 2,
        "invalid Boolean.op values must produce type diagnostics: {type_diags:?}"
    );
}

#[test]
fn component_params_shadow_builtins_and_std_modules_have_no_warnings() {
    use crate::module::std_modules::{STD_MODULE_NAMES, std_module_source};

    let src = r#"
pub component BoxCard(face: Color = theme.color.surface) {
  body: Col, backdrop: true, backdrop_color: face {
    @slot
  }
}
"#;
    let parsed = crate::parser::parse_source_complete(src);
    assert!(parsed.errors.is_empty(), "parse errors: {:?}", parsed.errors);
    let stmts = parsed.ast.as_deref().expect("parse");
    let symbols = SymbolTable::build_from_ast(stmts);
    let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, src);
    let mismatches: Vec<_> =
        diags.iter().filter(|d| d.code == DiagnosticCode::TypeMismatch).collect();
    assert!(
        mismatches.is_empty(),
        "component parameter `face: Color` should shadow builtin `face`: {mismatches:?}"
    );

    for module in STD_MODULE_NAMES {
        let source = std_module_source(module).expect("std module source");
        let parsed = crate::parser::parse_source_complete(source);
        assert!(parsed.errors.is_empty(), "{module} parse errors: {:?}", parsed.errors);
        let stmts = parsed.ast.as_deref().expect("parse");
        let symbols = SymbolTable::build_from_ast(stmts);
        let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, source);
        let problems: Vec<_> = diags
            .iter()
            .filter(|d| d.is_error() || d.severity == DiagnosticSeverity::Warning)
            .collect();
        assert!(problems.is_empty(), "{module} has semantic warnings/errors: {problems:?}");
        let formatted = crate::formatter::Formatter::new(crate::formatter::FormatConfig::default())
            .format_source(source, stmts);
        assert_eq!(formatted, source, "{module} is not formatted");
    }
}

#[test]
fn self_assignment_in_component_always_is_defined_but_top_level_self_warns() {
    let inside = r#"
pub component Spinner() {
  dot: Circle, radius: 10, at: (0, 0)
  always {
    self.dot.opacity = 0.5
  }
}
"#;
    let parsed = crate::parser::parse_source_complete(inside);
    assert!(parsed.errors.is_empty(), "parse errors: {:?}", parsed.errors);
    let stmts = parsed.ast.as_deref().expect("parse");
    let symbols = SymbolTable::build_from_ast(stmts);
    let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, inside);
    let undef: Vec<_> = diags.iter().filter(|d| d.code == DiagnosticCode::UndefinedLabel).collect();
    assert!(undef.is_empty(), "self inside component should be defined: {undef:?}");

    let outside = r#"
#0s
  self.dot.opacity = 0.5
"#;
    let parsed = crate::parser::parse_source_complete(outside);
    let stmts = parsed.ast.as_deref().expect("parse");
    let symbols = SymbolTable::build_from_ast(stmts);
    let diags = collect_semantic_diagnostics(stmts, &symbols, &parsed.tokens, outside);
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::UndefinedLabel),
        "top-level self assignment should still warn: {diags:?}"
    );
}
