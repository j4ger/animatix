//! Tolerant AST recovery that backs `examples/dump_ast.rs --force`.

use animatix_syntax::module::{ModuleError, ModuleGraph};
use animatix_syntax::parser::parse_source_complete;

#[test]
fn module_graph_loads_a_valid_entry() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("scene.amx");
    std::fs::write(&path, "#0s\nbox: Rect\n#1s\ncircle: Ellipse\n").expect("write source");
    let statements = ModuleGraph::new().load_entry(&path).expect("valid entry loads");
    assert_eq!(statements.len(), 2);
}

#[test]
fn a_parse_error_is_fatal_without_the_force_fallback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("broken.amx");
    std::fs::write(&path, "#0s\nbox: Rect\n#1s\nbox.color = \n#2s\ncircle: Ellipse\n")
        .expect("write source");
    assert!(matches!(ModuleGraph::new().load_entry(&path), Err(ModuleError::ParseErrors(_))));
}

#[test]
fn tolerant_parsing_recovers_statements_on_both_sides_of_an_error() {
    let parsed = parse_source_complete("#0s\nbox: Rect\n#1s\nbox.color = \n#2s\ncircle: Ellipse\n");
    assert!(!parsed.errors.is_empty());
    let ast = parsed.ast.expect("partial AST is recovered");
    let pretty = ast.iter().map(|stmt| format!("{stmt:#?}")).collect::<Vec<_>>().join("\n");
    assert!(pretty.contains("box") && pretty.contains("Ellipse"), "{pretty}");
}
