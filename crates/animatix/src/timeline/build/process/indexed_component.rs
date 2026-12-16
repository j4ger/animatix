//! Specialize component descendants and property references under indexed roots.

use std::collections::HashMap;

use crate::ast::{Expr, Modifier, Property, Stmt, TargetSegment, is_array_member_label};
use animatix_syntax::visit::{AstFolder, walk_fold_expr, walk_fold_stmt};

/// Return the source-side component path and its resolved array-instance path.
/// For example, any descendant under `cards__2` maps `cards` to `cards__2`.
/// Stop at the array root: component descendants may have absolute source
/// labels such as `cards.title` even beneath a renamed wrapper child `.root`.
pub(super) fn alias(parent_label: &str) -> Option<(String, String)> {
    let segments: Vec<&str> = parent_label.split('.').collect();
    for (index, segment) in segments.iter().enumerate() {
        if let Some(base) = is_array_member_label(segment) {
            let source_prefix = segments
                .iter()
                .take(index)
                .copied()
                .chain(std::iter::once(base))
                .collect::<Vec<_>>()
                .join(".");
            let concrete_prefix = segments[..=index].join(".");
            return Some((source_prefix, concrete_prefix));
        }
    }
    None
}

/// Component expansion prefixes descendants with source instance labels such
/// as `cards.frame`; specialize them under their concrete array parent.
pub(in crate::timeline::build) fn qualify_child(label: &str, parent_label: &str) -> String {
    if let Some((source_prefix, concrete_prefix)) = alias(parent_label)
        && let Some(suffix) =
            label.strip_prefix(&source_prefix).and_then(|rest| rest.strip_prefix('.'))
    {
        return format!("{concrete_prefix}.{suffix}");
    }
    label.to_string()
}

pub(super) fn specialize_property_paths(
    props: &[Property],
    source_prefix: &str,
    concrete_prefix: &str,
) -> Vec<Property> {
    let mut folder = ComponentPropertyPathFolder {
        source_prefix,
        concrete_prefix,
    };
    props
        .iter()
        .cloned()
        .map(|mut prop| {
            prop.value = folder.fold_expr(prop.value);
            prop
        })
        .collect()
}

pub(super) fn specialize_modifier_paths(
    modifiers: &[Modifier],
    source_prefix: &str,
    concrete_prefix: &str,
) -> Vec<Modifier> {
    let mut folder = ComponentPropertyPathFolder {
        source_prefix,
        concrete_prefix,
    };
    modifiers
        .iter()
        .cloned()
        .map(|mut modifier| {
            modifier.value = folder.fold_expr(modifier.value);
            modifier
        })
        .collect()
}

pub(super) fn specialize_evolve_state_refs_stmts(
    stmts: Vec<Stmt>,
    renames: &HashMap<String, String>,
) -> Vec<Stmt> {
    let mut folder = EvolveStateRenameFolder { renames };
    folder.fold_stmts(stmts)
}

pub(super) fn specialize_evolve_state_refs_modifiers(
    modifiers: Vec<Modifier>,
    renames: &HashMap<String, String>,
) -> Vec<Modifier> {
    let mut folder = EvolveStateRenameFolder { renames };
    modifiers
        .into_iter()
        .map(|mut modifier| {
            modifier.value = folder.fold_expr(modifier.value);
            modifier
        })
        .collect()
}

pub(super) fn specialize_evolve_state_refs_props(
    props: Vec<Property>,
    renames: &HashMap<String, String>,
) -> Vec<Property> {
    let mut folder = EvolveStateRenameFolder { renames };
    props
        .into_iter()
        .map(|mut prop| {
            prop.value = folder.fold_expr(prop.value);
            prop
        })
        .collect()
}

struct ComponentPropertyPathFolder<'a> {
    source_prefix: &'a str,
    concrete_prefix: &'a str,
}

impl AstFolder for ComponentPropertyPathFolder<'_> {
    fn fold_expr(&mut self, expr: Expr) -> Expr {
        match expr {
            Expr::Ident(name) => match name.strip_prefix(self.source_prefix) {
                Some("") => Expr::Ident(self.concrete_prefix.to_string()),
                Some(suffix) if suffix.starts_with('.') => {
                    Expr::Ident(format!("{}{suffix}", self.concrete_prefix))
                },
                _ => Expr::Ident(name),
            },
            Expr::Path(parts) => {
                let path = parts.join(".");
                if path == self.source_prefix {
                    return Expr::Path(
                        self.concrete_prefix.split('.').map(str::to_string).collect(),
                    );
                }
                if let Some(suffix) =
                    path.strip_prefix(self.source_prefix).and_then(|rest| rest.strip_prefix('.'))
                {
                    let mut mapped: Vec<String> =
                        self.concrete_prefix.split('.').map(str::to_string).collect();
                    mapped.extend(suffix.split('.').map(str::to_string));
                    return Expr::Path(mapped);
                }
                walk_fold_expr(self, Expr::Path(parts))
            },
            other => walk_fold_expr(self, other),
        }
    }
}

struct EvolveStateRenameFolder<'a> {
    renames: &'a HashMap<String, String>,
}

impl AstFolder for EvolveStateRenameFolder<'_> {
    fn fold_target_segment(&mut self, segment: TargetSegment) -> TargetSegment {
        match segment {
            TargetSegment::Static(name) => {
                if let Some(renamed) = self.renames.get(&name) {
                    TargetSegment::Static(renamed.clone())
                } else {
                    TargetSegment::Static(name)
                }
            },
            TargetSegment::Indexed { base, index } => TargetSegment::Indexed {
                base,
                index: Box::new(self.fold_expr(*index)),
            },
            TargetSegment::Wildcard { base } => TargetSegment::Wildcard { base },
            TargetSegment::Slice { base, start, end } => TargetSegment::Slice {
                base,
                start: Box::new(self.fold_expr(*start)),
                end: Box::new(self.fold_expr(*end)),
            },
        }
    }

    fn fold_expr(&mut self, expr: Expr) -> Expr {
        match expr {
            Expr::Ident(name) => {
                if let Some(renamed) = self.renames.get(&name) {
                    Expr::Ident(renamed.clone())
                } else {
                    Expr::Ident(name)
                }
            },
            Expr::Path(mut parts) => {
                if let Some(first) = parts.first_mut()
                    && let Some(renamed) = self.renames.get(first.as_str())
                {
                    *first = renamed.clone();
                }
                Expr::Path(parts)
            },
            other => walk_fold_expr(self, other),
        }
    }

    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        match stmt {
            Stmt::StateDecl {
                is_pub,
                name,
                value,
                span,
            } => Stmt::StateDecl {
                is_pub,
                name: if is_pub {
                    self.renames.get(&name).cloned().unwrap_or(name)
                } else {
                    name
                },
                value: self.fold_expr(value),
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
                let property = if target.is_empty() {
                    self.renames.get(&property).cloned().unwrap_or(property)
                } else {
                    property
                };
                Stmt::Assignment {
                    target: target.into_iter().map(|s| self.fold_target_segment(s)).collect(),
                    property,
                    op,
                    value: self.fold_expr(value),
                    modifiers: modifiers.into_iter().map(|m| self.fold_modifier(m)).collect(),
                    easing,
                    value_span,
                    span,
                }
            },
            other => walk_fold_stmt(self, other),
        }
    }
}
