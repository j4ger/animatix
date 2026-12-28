use super::*;
use crate::visit::{AstFolder, walk_fold_inline_item, walk_fold_stmt};

/// Rewriter for module-scoped identifiers and bindings using [`AstFolder`].
struct ModuleRewriter<'a> {
    prefix: &'a str,
    root_label: Option<&'a str>,
    known_labels: &'a HashSet<String>,
    bindings: &'a HashMap<String, Expr>,
}

impl ModuleRewriter<'_> {
    fn fold_evolve(
        &mut self,
        modifiers: Vec<crate::ast::Modifier>,
        body: Vec<Stmt>,
        span: Option<crate::ast::Span>,
    ) -> Stmt {
        let modifiers = modifiers.into_iter().map(|m| self.fold_modifier(m)).collect();
        let mut inner_bindings = self.bindings.clone();
        let mut new_body = Vec::with_capacity(body.len());
        for stmt in body {
            match stmt {
                Stmt::StateDecl {
                    is_pub,
                    name,
                    value,
                    span,
                } => {
                    let folded_value = rewrite_expr(
                        &value,
                        self.prefix,
                        self.root_label,
                        self.known_labels,
                        &inner_bindings,
                    );
                    let rewritten_name = if is_pub {
                        match inner_bindings.get(&name) {
                            Some(Expr::Ident(hygienic)) => hygienic.clone(),
                            _ => name,
                        }
                    } else {
                        inner_bindings.remove(&name);
                        name
                    };
                    new_body.push(Stmt::StateDecl {
                        is_pub,
                        name: rewritten_name,
                        value: folded_value,
                        span,
                    });
                },
                other => {
                    let mut inner = ModuleRewriter {
                        prefix: self.prefix,
                        root_label: self.root_label,
                        known_labels: self.known_labels,
                        bindings: &inner_bindings,
                    };
                    new_body.push(inner.fold_stmt(other));
                },
            }
        }
        Stmt::Evolve {
            modifiers,
            body: new_body,
            span,
        }
    }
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
                } else if target.is_empty()
                    && let Some(Expr::Ident(rewritten)) = self.bindings.get(&property)
                {
                    (Vec::new(), rewritten.clone())
                } else {
                    (
                        rewrite_label_path(
                            &target,
                            self.prefix,
                            self.root_label,
                            self.known_labels,
                            self.bindings,
                        ),
                        property,
                    )
                };
                let value = if !target.is_empty()
                    && !matches!(&value, Expr::Ident(name) if self.bindings.contains_key(name))
                    && crate::occurrence::is_builtin_enum_property_value(&property, &value)
                {
                    value
                } else {
                    self.fold_expr(value)
                };
                Stmt::Assignment {
                    target,
                    property,
                    op,
                    value,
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
            } => {
                let value = if !target.is_empty()
                    && !matches!(&value, Expr::Ident(name) if self.bindings.contains_key(name))
                    && crate::occurrence::is_builtin_enum_property_value(&property, &value)
                {
                    value
                } else {
                    self.fold_expr(value)
                };
                Stmt::ReactiveBinding {
                    target: rewrite_label_path(
                        &target,
                        self.prefix,
                        self.root_label,
                        self.known_labels,
                        self.bindings,
                    ),
                    property,
                    value,
                    value_span,
                    span,
                }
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
                    self.bindings,
                ),
                property,
                alias,
                owner: if owner.is_empty() {
                    owner
                } else {
                    rewrite_label_path(
                        &owner,
                        self.prefix,
                        self.root_label,
                        self.known_labels,
                        self.bindings,
                    )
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
            Stmt::StateDecl {
                is_pub,
                name,
                value,
                span,
            } => {
                let rewritten_name = if is_pub {
                    match self.bindings.get(&name) {
                        Some(Expr::Ident(hygienic)) => hygienic.clone(),
                        _ => name,
                    }
                } else {
                    name
                };
                Stmt::StateDecl {
                    is_pub,
                    name: rewritten_name,
                    value: self.fold_expr(value),
                    span,
                }
            },
            Stmt::Evolve {
                modifiers,
                body,
                span,
            } => self.fold_evolve(modifiers, body, span),
            Stmt::PoseDecl {
                name,
                initial,
                variants,
                span,
            } => {
                let rewritten_name = match self.bindings.get(&name) {
                    Some(Expr::Ident(hygienic)) => hygienic.clone(),
                    _ => rewrite_label(&name, self.prefix, self.root_label, self.known_labels),
                };
                Stmt::PoseDecl {
                    name: rewritten_name,
                    initial,
                    variants: variants
                        .into_iter()
                        .map(|mut v| {
                            v.body = v.body.into_iter().map(|s| self.fold_stmt(s)).collect();
                            v
                        })
                        .collect(),
                    span,
                }
            },
            Stmt::OnEvent {
                event,
                target,
                body,
                span,
            } => Stmt::OnEvent {
                event,
                target: rewrite_label_path(
                    &target,
                    self.prefix,
                    self.root_label,
                    self.known_labels,
                    self.bindings,
                ),
                body: body.into_iter().map(|s| self.fold_stmt(s)).collect(),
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
