//! Surface tests for compound assignments (`+=`, `-=`, `*=`) in `.amx`.

use std::path::PathBuf;

use animatix_syntax::ast::{AssignOp, Stmt};
use animatix_syntax::diagnostics::DiagnosticCode;
use animatix_syntax::formatter::Formatter;
use animatix_syntax::module::{ModuleGraph, SourceAccess};
use animatix_syntax::parser::parse_source;
use animatix_syntax::semantic_diagnostics::collect_semantic_diagnostics;
use animatix_syntax::symbol_table::SymbolTable;
use animatix_syntax::token::tokenize;

fn parse(source: &str) -> Vec<Stmt> {
    let (ast, errors) = parse_source(source);
    assert!(errors.is_empty(), "unexpected parse errors for {source:?}: {errors:?}");
    ast.expect("parsed AST")
}

fn typecheck(source: &str) -> Vec<animatix_syntax::diagnostics::Diagnostic> {
    let path = PathBuf::from("/virtual/assignment-ops.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(path.clone(), source.to_string());
    let mut program = graph.load_program(&path).expect("source should parse and load");
    program.typecheck()
}

#[test]
fn parses_all_assignment_operators() {
    let body = parse("x = 1\nx += 2\nx -= 3\nx *= 4\n");
    let ops = body
        .into_iter()
        .filter_map(|stmt| match stmt {
            Stmt::Assignment {
                op,
                property,
                target,
                ..
            } => {
                assert_eq!(property, "x", "bare name is stored as the property");
                assert!(target.is_empty(), "bare assignment has no target path");
                Some(op)
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        ops,
        [
            AssignOp::Set,
            AssignOp::AddAssign,
            AssignOp::SubAssign,
            AssignOp::MulAssign
        ]
    );
}

#[test]
fn parses_property_compound_assignments() {
    let body = parse("box: Rect\n#0s\nbox.opacity += 0.1\nbox.size *= 2\n");
    let stmts = body
        .into_iter()
        .flat_map(|stmt| match stmt {
            Stmt::Keyframe { body, .. } => body,
            other => vec![other],
        })
        .collect::<Vec<_>>();
    let ops = stmts
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::Assignment { op, property, .. } => Some((*op, property.as_str())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        ops,
        [
            (AssignOp::AddAssign, "opacity"),
            (AssignOp::MulAssign, "size")
        ]
    );
}

#[test]
fn formatter_preserves_compound_assignment_operators() {
    let source = "x = 1\nx += 2\nx -= 3\nx *= 4\n";
    let formatter = Formatter::default();
    let output = formatter.format(&parse(source));
    for operator in ["x = 1", "x += 2", "x -= 3", "x *= 4"] {
        assert!(output.contains(operator), "formatter lost {operator:?} in:\n{output}");
    }
    let second = formatter.format(&parse(&output));
    assert_eq!(output, second, "formatting compound assignments must be idempotent");
}

#[test]
fn compound_assignment_inside_always_is_rejected() {
    let source = "let x = 0\nalways {\nx += 1\n}\n";
    let stmts = parse(source);
    let symbols = SymbolTable::build_from_ast(&stmts);
    let diagnostics = collect_semantic_diagnostics(&stmts, &symbols, &tokenize(source), source);
    let error = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == DiagnosticCode::InvalidCompoundAssignment)
        .unwrap_or_else(|| panic!("expected an always rejection, got {diagnostics:?}"));
    assert!(error.is_error(), "{error:?}");
    assert!(error.message.contains("not allowed inside `always` blocks"), "{error:?}");
}

#[test]
fn color_compound_assignment_is_rejected() {
    let diagnostics = typecheck("let ink = red\nink += 1\n");
    let error = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == DiagnosticCode::InvalidCompoundAssignment)
        .unwrap_or_else(|| panic!("expected a Color rejection, got {diagnostics:?}"));
    assert!(error.is_error(), "{error:?}");
    assert!(error.message.contains("Color"), "{error:?}");
}

#[test]
fn numeric_compound_assignments_typecheck() {
    let diagnostics = typecheck("let x = 1\nx += 2\nbox: Rect\nbox.size *= 2\n");
    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == DiagnosticCode::InvalidCompoundAssignment)
        .collect::<Vec<_>>();
    assert!(errors.is_empty(), "numeric compound assignments must pass: {errors:?}");
}

#[test]
fn multiply_requires_a_numeric_right_hand_side() {
    let diagnostics = typecheck("box: Rect\nbox.size *= (2, 2)\n");
    let error = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == DiagnosticCode::InvalidCompoundAssignment)
        .unwrap_or_else(|| panic!("expected a RHS rejection, got {diagnostics:?}"));
    assert!(error.message.contains("right-hand side"), "{error:?}");
}
