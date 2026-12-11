//! Maps actor properties to source byte spans for diagnostics and navigation.

use std::collections::HashMap;

use crate::ast::{ByteSpan, InlineItem, Stmt, TargetSegment};

/// Read-only source spans collected in one AST walk.
#[derive(Debug, Default, Clone)]
pub struct SourceIndex {
    decl_props: HashMap<(String, String), ByteSpan>,

    assignments: HashMap<(String, String), ByteSpan>,
}

impl SourceIndex {
    /// Build the index by walking all statements (and nested inline items).
    pub fn build(stmts: &[Stmt]) -> Self {
        let mut index = SourceIndex::default();
        index.walk(stmts);
        index
    }

    /// Find the property span, falling back between `at` and `position`.
    /// For each spelling, assignments take precedence over declarations.
    pub fn find(&self, actor: &str, property: &str) -> Option<ByteSpan> {
        let key = (actor.to_string(), property.to_string());

        if let Some(span) = self.assignments.get(&key).or_else(|| self.decl_props.get(&key)) {
            return Some(*span);
        }

        let aliased = match property {
            "position" => "at",
            "at" => "position",
            _ => return None,
        };
        let aliased_key = (actor.to_string(), aliased.to_string());
        self.assignments
            .get(&aliased_key)
            .or_else(|| self.decl_props.get(&aliased_key))
            .copied()
    }

    fn walk(&mut self, stmts: &[Stmt]) {
        crate::walk::walk_stmts(stmts, &mut |stmt| {
            match stmt {
                Stmt::ActorDecl {
                    label,
                    props,
                    children,
                    ..
                } => {
                    for prop in props {
                        if let Some(span) = prop.value_span {
                            self.decl_props.insert((label.clone(), prop.name.clone()), span);
                        }
                    }
                    // The statement walker omits inline children.
                    self.walk_inline_items(children);
                },
                Stmt::Assignment {
                    target,
                    property,
                    value_span: Some(span),
                    ..
                }
                | Stmt::ReactiveBinding {
                    target,
                    property,
                    value_span: Some(span),
                    ..
                } => {
                    // Index the final static actor label, not its path.
                    if let Some(TargetSegment::Static(actor)) = target.last() {
                        self.assignments.insert((actor.clone(), property.clone()), *span);
                    }
                },
                Stmt::Config { settings, .. } => {
                    // Config properties use "at" syntax
                    for prop in settings {
                        if let Some(span) = prop.value_span {
                            self.decl_props.insert(("config".to_string(), prop.name.clone()), span);
                        }
                    }
                },
                _ => {},
            }
        });
    }

    fn walk_inline_items(&mut self, items: &[InlineItem]) {
        crate::walk::walk_inline_items(items, &mut |item| {
            match item {
                InlineItem::Labeled { label, props, .. } => {
                    for prop in props {
                        if let Some(span) = prop.value_span {
                            self.decl_props.insert((label.clone(), prop.name.clone()), span);
                        }
                    }
                },
                InlineItem::Anonymous { props, .. } => {
                    // Anonymous items don't have labels, skip for now
                    let _ = props;
                },
                _ => {},
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{Expr, Property, Time};
    use crate::test_support::actor_with_props;

    fn make_byte_span(start: usize, end: usize) -> ByteSpan {
        ByteSpan { start, end }
    }

    #[test]
    fn source_index_indexes_actor_decl_properties() {
        let stmts = vec![actor_with_props(
            "btn",
            "Button",
            vec![
                Property {
                    name: "size".to_string(),
                    value: Expr::Num(100.0),
                    trailing_comment: None,
                    value_span: Some(make_byte_span(20, 30)),
                },
                Property {
                    name: "color".to_string(),
                    value: Expr::Ident("red".to_string()),
                    trailing_comment: None,
                    value_span: Some(make_byte_span(32, 42)),
                },
            ],
        )];

        let index = SourceIndex::build(&stmts);
        assert_eq!(index.find("btn", "size"), Some(make_byte_span(20, 30)));
        assert_eq!(index.find("btn", "color"), Some(make_byte_span(32, 42)));
        assert_eq!(index.find("btn", "nonexistent"), None);
    }

    #[test]
    fn source_index_indexes_assignments() {
        let stmts = vec![Stmt::Assignment {
            target: vec![TargetSegment::Static("btn".to_string())],
            property: "color".to_string(),
            op: crate::ast::AssignOp::Set,
            value: Expr::Ident("blue".to_string()),
            modifiers: vec![],
            easing: None,
            value_span: Some(make_byte_span(50, 60)),
            span: None,
        }];

        let index = SourceIndex::build(&stmts);
        assert_eq!(index.find("btn", "color"), Some(make_byte_span(50, 60)));
    }

    #[test]
    fn source_index_handles_at_position_aliasing() {
        let stmts = vec![actor_with_props(
            "icon",
            "Image",
            vec![Property {
                name: "at".to_string(),
                value: Expr::Tuple(vec![Expr::Num(10.0), Expr::Num(20.0)]),
                trailing_comment: None,
                value_span: Some(make_byte_span(15, 35)),
            }],
        )];

        let index = SourceIndex::build(&stmts);
        // Query with "at"
        assert_eq!(index.find("icon", "at"), Some(make_byte_span(15, 35)));
        // Query with "position" should also work
        assert_eq!(index.find("icon", "position"), Some(make_byte_span(15, 35)));
    }

    #[test]
    fn source_index_handles_nested_paths() {
        // btn.inner.color = red
        let stmts = vec![Stmt::Assignment {
            target: vec![
                TargetSegment::Static("btn".to_string()),
                TargetSegment::Static("inner".to_string()),
            ],
            property: "color".to_string(),
            op: crate::ast::AssignOp::Set,
            value: Expr::Ident("red".to_string()),
            modifiers: vec![],
            easing: None,
            value_span: Some(make_byte_span(100, 110)),
            span: None,
        }];

        let index = SourceIndex::build(&stmts);
        // The actor label is the last segment of the path
        assert_eq!(index.find("inner", "color"), Some(make_byte_span(100, 110)));
        // btn.inner is the full path, not the actor
        assert_eq!(index.find("btn.inner", "color"), None);
    }

    #[test]
    fn source_index_empty_for_invalid_stmts() {
        let stmts = vec![
            Stmt::LetDecl {
                is_pub: false,
                name: "x".to_string(),
                value: Expr::Num(0.0),
                span: None,
            },
            Stmt::Expr {
                expr: crate::ast::Expr::call("move", vec![Expr::Ident("btn".to_string())]),
                modifiers: Vec::new(),
                span: None,
            },
        ];

        let index = SourceIndex::build(&stmts);
        assert_eq!(index.find("btn", "anything"), None);
    }

    #[test]
    fn source_index_skips_reactive_binding_without_value_span() {
        // Reactive bindings can be synthesized without a value span (module
        // rewrites). A missing span must be skipped, not indexed as a bogus
        // `0..0` range that points at the start of the file.
        let stmts = vec![Stmt::ReactiveBinding {
            target: vec![TargetSegment::Static("btn".to_string())],
            property: "color".to_string(),
            value: Expr::Ident("red".to_string()),
            value_span: None,
            span: None,
        }];

        let index = SourceIndex::build(&stmts);
        assert_eq!(index.find("btn", "color"), None);
        assert_eq!(index.find("btn", "anything"), None);
    }

    #[test]
    fn source_index_from_stmt_assignment_panics_on_none_value_span() {
        // Assignment with None value_span should not panic - it just won't be indexed
        let stmts = vec![Stmt::Assignment {
            target: vec![TargetSegment::Static("btn".to_string())],
            property: "color".to_string(),
            op: crate::ast::AssignOp::Set,
            value: Expr::Ident("red".to_string()),
            modifiers: vec![],
            easing: None,
            value_span: None,
            span: None,
        }];

        let index = SourceIndex::build(&stmts);
        assert_eq!(index.find("btn", "color"), None);
    }

    #[test]
    fn source_index_from_ast_rt_property_with_span() {
        // Real-world style: ast_rt creates Property without value_span via module rewrite
        // but our parser now populates it. This verifies the index works end-to-end.
        let stmts = vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            modifiers: vec![],
            body: vec![actor_with_props(
                "card",
                "Rect",
                vec![Property {
                    name: "size".to_string(),
                    value: Expr::Tuple(vec![Expr::Num(200.0), Expr::Num(100.0)]),
                    trailing_comment: None,
                    value_span: Some(make_byte_span(40, 60)),
                }],
            )],
            span: None,
        }];

        let index = SourceIndex::build(&stmts);
        assert_eq!(index.find("card", "size"), Some(make_byte_span(40, 60)));
    }
}
