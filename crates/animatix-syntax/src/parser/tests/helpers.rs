#![allow(unused_imports, dead_code)]

pub(super) use super::super::*;
pub(super) use crate::test_support::parse as parse_ok;

/// Parse a snippet that must succeed.
pub(super) fn snippet_stmts(snippet: &str) -> Vec<Stmt> {
    parse_snippet(snippet).expect("snippet should parse")
}

/// The snippet's statements with any implicit `#0s` keyframe body inlined.
pub(super) fn snippet_body(snippet: &str) -> Vec<Stmt> {
    snippet_stmts(snippet)
        .into_iter()
        .flat_map(|stmt| match stmt {
            Stmt::Keyframe { body, .. } => body,
            other => vec![other],
        })
        .collect()
}

pub(super) fn snippet_call(snippet: &str) -> Expr {
    snippet_body(snippet)
        .into_iter()
        .find_map(|stmt| match stmt {
            Stmt::Expr {
                expr: expr @ Expr::Call(..),
                ..
            } => Some(expr),
            _ => None,
        })
        .expect("expected a function call statement")
}

pub(super) fn snippet_assignment(snippet: &str) -> Stmt {
    snippet_body(snippet)
        .into_iter()
        .find(|stmt| matches!(stmt, Stmt::Assignment { .. }))
        .expect("expected an Assignment statement")
}

pub(super) fn fn_param_type(src: &str) -> Option<TypeAnnotation> {
    let stmts = parse_ok(src);
    match &stmts[0] {
        Stmt::FnDecl { params, .. } => params[0].param_type.clone(),
        other => panic!("expected FnDecl, got {other:?}"),
    }
}

pub(super) fn component_param_types(src: &str) -> Vec<Option<TypeAnnotation>> {
    let stmts = parse_ok(src);
    match &stmts[0] {
        Stmt::ComponentDef(def, _) => {
            def.params.iter().map(|param| param.param_type.clone()).collect()
        },
        other => panic!("expected component definition, got {other:?}"),
    }
}

pub(super) fn type_alias(stmts: &[Stmt], index: usize) -> (&str, &TypeAnnotation) {
    match &stmts[index] {
        Stmt::TypeAlias {
            name, annotation, ..
        } => (name, annotation),
        other => panic!("expected a type alias, got {other:?}"),
    }
}

pub(super) fn always_body(src: &str) -> Vec<Stmt> {
    let stmts = parse_ok(src);
    match &stmts[0] {
        Stmt::Always { body, .. } => body.clone(),
        other => panic!("expected Always, got {other:?}"),
    }
}

pub(super) fn assignment_value(stmt: &Stmt) -> &Expr {
    match stmt {
        Stmt::Assignment { value, .. } => value,
        other => panic!("expected Assignment, got {other:?}"),
    }
}

pub(super) fn parse_single_stmt(src: &str) -> Stmt {
    let stmts = parse_ok(src);
    match &stmts[0] {
        Stmt::Keyframe { body, .. } if !body.is_empty() => body[0].clone(),
        other => other.clone(),
    }
}

pub(super) fn parse_err(src: &str) -> bool {
    let (_, errors) = parse_source(src);
    !errors.is_empty()
}

pub(super) fn actor_parts(stmt: Stmt) -> (String, String, Vec<InlineItem>) {
    match stmt {
        Stmt::ActorDecl {
            label,
            ty,
            children,
            ..
        } => (label, ty, children),
        other => panic!("expected ActorDecl, got {other:?}"),
    }
}

pub(super) fn slot_fill(item: &InlineItem) -> (&str, &[InlineItem]) {
    match item {
        InlineItem::SlotFill { slot, items, .. } => (slot, items),
        other => panic!("expected SlotFill, got {other:?}"),
    }
}

pub(super) fn labeled_item(item: &InlineItem) -> (&str, &str) {
    match item {
        InlineItem::Labeled { label, ty, .. } => (label, ty),
        other => panic!("expected Labeled inline item, got {other:?}"),
    }
}

/// Assert the value span of `property` covers exactly `expected` in `input`.
pub(super) fn assert_value_span(input: &str, property: &str, expected: &str) {
    let res = parse_ok(input);
    if let Stmt::ActorDecl { props, .. } = &res[0] {
        let size_prop = props.iter().find(|p| p.name == property).unwrap();
        let span = size_prop.value_span.unwrap();

        let value_start = input.find(expected).unwrap();
        let value_end = value_start + expected.len();

        assert_eq!(span.start, value_start, "span start mismatch");
        assert_eq!(span.end, value_end, "span end mismatch");
        assert_eq!(&input[span.start..span.end], expected, "span extracts wrong text");
    } else {
        panic!("Expected ActorDecl");
    }
}
