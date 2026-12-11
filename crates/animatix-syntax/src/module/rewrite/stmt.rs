use super::*;
use crate::visit::{AstFolder, walk_fold_inline_item, walk_fold_stmt};

/// Rewriter for module-scoped identifiers and bindings using [`AstFolder`].
struct ModuleRewriter<'a> {
    prefix: &'a str,
    root_label: Option<&'a str>,
    known_labels: &'a HashSet<String>,
    bindings: &'a HashMap<String, Expr>,
}

impl AstFolder for ModuleRewriter<'_> {
    fn fold_expr(&mut self, expr: Expr) -> Expr {
        rewrite_expr(&expr, self.prefix, self.root_label, self.known_labels, self.bindings)
    }

    fn fold_property(&mut self, mut prop: Property) -> Property {
        prop.value = rewrite_property_value(
            &prop,
            self.prefix,
            self.root_label,
            self.known_labels,
            self.bindings,
        );
        prop
    }

    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        match stmt {
            Stmt::ActorDecl {
                is_pub,
                is_anonymous,
                label,
                array_index,
                ty,
                positional_args,
                props,
                modifiers,
                children,
                span,
            } => Stmt::ActorDecl {
                is_pub,
                is_anonymous,
                label: rewrite_label(&label, self.prefix, self.root_label, self.known_labels),
                array_index: array_index.map(|idx| self.fold_expr(idx)),
                ty,
                positional_args: positional_args
                    .into_iter()
                    .map(|a| self.fold_positional_arg(a))
                    .collect(),
                props: props.into_iter().map(|p| self.fold_property(p)).collect(),
                modifiers: modifiers.into_iter().map(|m| self.fold_modifier(m)).collect(),
                children: children.into_iter().map(|c| self.fold_inline_item(c)).collect(),
                span,
            },
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                modifiers,
                easing,
                value_span,
                span,
            } => {
                let (target, property) = if target.is_empty()
                    && (property == "self"
                        || self.known_labels.contains(&property)
                        || crate::ast::is_array_member_label(&property)
                            .is_some_and(|base| self.known_labels.contains(base)))
                {
                    let rewritten = rewrite_label_ref(
                        &property,
                        self.prefix,
                        self.root_label,
                        self.known_labels,
                    );
                    (
                        split_rewritten_label(&rewritten)
                            .into_iter()
                            .map(TargetSegment::Static)
                            .collect(),
                        String::new(),
                    )
                } else {
                    (
                        rewrite_label_path(
                            &target,
                            self.prefix,
                            self.root_label,
                            self.known_labels,
                        ),
                        property,
                    )
                };
                Stmt::Assignment {
                    target,
                    property,
                    op,
                    value: self.fold_expr(value),
                    modifiers: modifiers.into_iter().map(|m| self.fold_modifier(m)).collect(),
                    easing,
                    value_span,
                    span,
                }
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                value_span,
                span,
            } => Stmt::ReactiveBinding {
                target: rewrite_label_path(
                    &target,
                    self.prefix,
                    self.root_label,
                    self.known_labels,
                ),
                property,
                value: self.fold_expr(value),
                value_span,
                span,
            },
            Stmt::PublicProp {
                is_default,
                target,
                property,
                alias,
                owner,
                span,
            } => Stmt::PublicProp {
                is_default,
                target: rewrite_label_path(
                    &target,
                    self.prefix,
                    self.root_label,
                    self.known_labels,
                ),
                property,
                alias,
                owner: if owner.is_empty() {
                    owner
                } else {
                    rewrite_label_path(&owner, self.prefix, self.root_label, self.known_labels)
                },
                span,
            },
            Stmt::LetDecl {
                is_pub,
                name,
                value,
                span,
            } => Stmt::LetDecl {
                is_pub,
                name: rewrite_label(&name, self.prefix, self.root_label, self.known_labels),
                value: self.fold_expr(value),
                span,
            },
            other => walk_fold_stmt(self, other),
        }
    }

    fn fold_inline_item(&mut self, item: InlineItem) -> InlineItem {
        match item {
            InlineItem::Labeled {
                span,
                label,
                array_index,
                ty,
                positional_args,
                props,
                modifiers,
                children,
            } => InlineItem::Labeled {
                span,
                label: rewrite_label(&label, self.prefix, self.root_label, self.known_labels),
                array_index: array_index.map(|idx| self.fold_expr(idx)),
                ty,
                positional_args: positional_args
                    .into_iter()
                    .map(|a| self.fold_positional_arg(a))
                    .collect(),
                props: props.into_iter().map(|p| self.fold_property(p)).collect(),
                modifiers: modifiers.into_iter().map(|m| self.fold_modifier(m)).collect(),
                children: children.into_iter().map(|c| self.fold_inline_item(c)).collect(),
            },
            other => walk_fold_inline_item(self, other),
        }
    }
}

pub(crate) fn rewrite_stmt(
    stmt: &Stmt,
    prefix: &str,
    root_label: Option<&str>,
    known_labels: &HashSet<String>,
    bindings: &HashMap<String, Expr>,
) -> Stmt {
    let mut rewriter = ModuleRewriter {
        prefix,
        root_label,
        known_labels,
        bindings,
    };
    rewriter.fold_stmt(stmt.clone())
}
