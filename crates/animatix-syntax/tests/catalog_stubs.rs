//! Contract test ensuring every built-in actor and alias `default_stub`
//! parses, passes spatial/semantic validation, and passes static typechecking,
//! and pinning the expanded positional constructors.

use std::collections::HashMap;

use animatix_core::builtins::{ACTOR_ALIASES, CATALOG};
use animatix_syntax::diagnostics::DiagnosticSeverity;
use animatix_syntax::parser::parse_source;
use animatix_syntax::semantic_diagnostics::collect_semantic_diagnostics;
use animatix_syntax::symbol_table::SymbolTable;
use animatix_syntax::token::tokenize;
use animatix_syntax::typecheck::TypeEnv;

fn check_snippet(label: &str, source: &str) {
    let (stmts, parse_errors) = parse_source(source);
    assert!(
        parse_errors.is_empty(),
        "parse error in stub for `{label}`:\nsource:\n{source}\nerrors: {parse_errors:?}"
    );
    let stmts = stmts.expect("parsed statements");
    let tokens = tokenize(source);
    let symbols = SymbolTable::build(&stmts);
    let semantic = collect_semantic_diagnostics(&stmts, &symbols, &tokens, source);
    let bad_semantic: Vec<_> = semantic
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error || d.message.contains("unknown"))
        .collect();
    assert!(
        bad_semantic.is_empty(),
        "semantic error in stub for `{label}`:\nsource:\n{source}\ndiagnostics: {bad_semantic:?}"
    );

    let components = HashMap::new();
    let module_fns = HashMap::new();
    let mut env = TypeEnv::new(&components, &module_fns);
    env.register_actor_placement(&symbols);
    let (type_diags, typed) = env.check_statements_typed(&stmts);
    assert!(
        type_diags.is_empty() && !typed.has_errors,
        "typecheck error in stub for `{label}`:\nsource:\n{source}\ndiagnostics: {type_diags:?}"
    );
}

#[test]
fn every_catalog_and_alias_default_stub_parses_and_typechecks() {
    let mut checked = 0usize;
    for info in CATALOG {
        let Some(stub) = info.default_stub else {
            continue;
        };
        if stub.trim().is_empty() {
            continue;
        }
        let ty = info.type_name.as_ref();
        let source = if ty == "Cue" {
            format!("captions: Captions {{\n  sample: Cue, {stub}\n}}\n")
        } else if info.spatial.model_only() {
            format!("stage: Space3D {{\n  sample: {ty}, {stub}\n}}\n")
        } else {
            format!("subject: Rect\nsample: {ty}, {stub}\n")
        };
        check_snippet(ty, &source);
        checked += 1;
    }

    for alias in ACTOR_ALIASES {
        let Some(stub) = alias.default_stub else {
            continue;
        };
        if stub.trim().is_empty() {
            continue;
        }
        let target_info = CATALOG
            .iter()
            .find(|info| info.type_name == alias.target_type)
            .expect("alias target in CATALOG");
        let ty = alias.alias_name;
        let source = if target_info.spatial.model_only() {
            format!("stage: Space3D {{\n  sample: {ty}, {stub}\n}}\n")
        } else {
            format!("subject: Rect\nsample: {ty}, {stub}\n")
        };
        check_snippet(ty, &source);
        checked += 1;
    }

    assert!(checked >= 25, "expected at least 25 non-empty stubs, checked {checked}");
}

#[test]
fn expanded_positional_constructors_and_box3d_tuple_hint_work() {
    let valid = r#"
a: Rect((80, 40)), at: (100, 100)
b: Rect((80, 40)), at: (300, 100)
conn: Connector(a.right, b.left), stroke: white
poly: Polygon({(0, 0), (80, 0), (40, 60)})
path_actor: Path("M 0 0 L 80 40")
bars: BarChart({("Q1", 25), ("Q2", 40)})
bgm: Audio("music.mp3")
clip: Video("intro.mp4")
stage: Space3D {
  cyl: Cylinder(24, 64)
  orb: Sphere(30)
  crate_box: Box3D((40, 30, 20))
}
#1s
bgm = "outro.mp3"
clip = "loop.mp4"
"#;
    check_snippet("expanded_positional_constructors", valid);

    let bad_box = "stage: Space3D {\n  b: Box3D(40, 30, 20)\n}\n";
    let (stmts, parse_errors) = parse_source(bad_box);
    assert!(parse_errors.is_empty());
    let stmts = stmts.unwrap();
    let components = HashMap::new();
    let module_fns = HashMap::new();
    let mut env = TypeEnv::new(&components, &module_fns);
    let (diags, _) = env.check_statements_typed(&stmts);
    assert!(
        diags.iter().any(|d| d
            .message
            .contains("Wrap width, depth, and height in a tuple: Box3D((w, d, h))")),
        "expected Box3D 3-arg tuple hint, got: {diags:?}"
    );
}
