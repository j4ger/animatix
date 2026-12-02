//! Shared support for engine unit tests.

use crate::ast::Stmt;
use crate::diagnostics::BuildReport;
use crate::timeline::Timeline;

pub(crate) fn parse(source: &str) -> Vec<Stmt> {
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "Parse errors: {errors:?}");
    ast.expect("parsed AST")
}

/// Parse and build a fixture, keeping every diagnostic.
pub(crate) fn build(source: &str) -> BuildReport<Timeline> {
    build_ast(&parse(source))
}

pub(crate) fn build_ast(ast: &[Stmt]) -> BuildReport<Timeline> {
    Timeline::build_with_diagnostics(ast, &std::collections::HashMap::new())
}

pub(crate) fn temp_dir(label: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("animatix_test_{label}_"))
        .tempdir()
        .unwrap_or_else(|error| panic!("create test directory {label}: {error}"))
}
