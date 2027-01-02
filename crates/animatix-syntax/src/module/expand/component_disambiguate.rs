use super::*;
use crate::visit::{AstFolder, walk_fold_stmt};

/// Detect local actor labels declared under more than one distinct enclosing
/// container inside a component body. Same-container re-declarations (morphs or
/// duplicate declarations in the exact same parent) and later assignments or
/// keyframes are not treated as cross-container collisions.
pub(super) fn collect_colliding_nested_labels(
    body: &[Stmt],
) -> HashMap<String, HashSet<Vec<String>>> {
    let mut parents_by_label: HashMap<String, HashSet<Vec<String>>> = HashMap::new();
    let mut chain = Vec::new();
    collect_decl_parents_in_stmts(body, &mut chain, &mut parents_by_label);
    parents_by_label.retain(|_, parents| parents.len() > 1);
    parents_by_label
}

fn collect_decl_parents_in_stmts(
    stmts: &[Stmt],
    chain: &mut Vec<String>,
    out: &mut HashMap<String, HashSet<Vec<String>>>,
) {
    for stmt in stmts {
        match stmt {
            Stmt::ActorDecl {
                is_anonymous,
                label,
                children,
                ..
            } => {
                if !is_anonymous && !label.is_empty() {
                    out.entry(label.clone()).or_default().insert(chain.clone());
                    chain.push(label.clone());
                    collect_decl_parents_in_inline_items(children, chain, out);
                    chain.pop();
                } else {
                    collect_decl_parents_in_inline_items(children, chain, out);
                }
            },
            Stmt::ForLoop { body, .. }
            | Stmt::Keyframe { body, .. }
            | Stmt::RelativeKeyframe { body, .. }
            | Stmt::RelativeEndKeyframe { body, .. }
            | Stmt::Sequence { body, .. }
            | Stmt::Stagger { body, .. }
            | Stmt::Always { body, .. }
            | Stmt::Evolve { body, .. } => collect_decl_parents_in_stmts(body, chain, out),
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                collect_decl_parents_in_stmts(then_branch, chain, out);
                if let Some(else_branch) = else_branch {
                    collect_decl_parents_in_stmts(else_branch, chain, out);
                }
            },
            Stmt::Match { arms, .. } => {
                for (_, arm_body) in arms {
                    collect_decl_parents_in_stmts(arm_body, chain, out);
                }
            },
            // Component/fn definitions own their own scopes; assignments and
            // reactive bindings are not actor declarations.
            _ => {},
        }
    }
}

fn collect_decl_parents_in_inline_items(
    items: &[InlineItem],
    chain: &mut Vec<String>,
    out: &mut HashMap<String, HashSet<Vec<String>>>,
) {
    for item in items {
        match item {
            InlineItem::Labeled {
                label, children, ..
            } => {
                if !label.is_empty() {
                    out.entry(label.clone()).or_default().insert(chain.clone());
                    chain.push(label.clone());
                    collect_decl_parents_in_inline_items(children, chain, out);
                    chain.pop();
                } else {
                    collect_decl_parents_in_inline_items(children, chain, out);
                }
            },
            InlineItem::Anonymous { children, .. } => {
                collect_decl_parents_in_inline_items(children, chain, out);
            },
            InlineItem::ForLoop { body, .. } => {
                collect_decl_parents_in_inline_items(body, chain, out);
            },
            InlineItem::ComponentBody(stmts) => {
                collect_decl_parents_in_stmts(stmts, chain, out);
            },
            InlineItem::SlotFill { items, .. } => {
                collect_decl_parents_in_inline_items(items, chain, out);
            },
            InlineItem::SlotMarker { .. } | InlineItem::Expr(..) | InlineItem::LetDecl { .. } => {},
        }
    }
}

pub(super) fn disambiguate_colliding_labels(
    statements: Vec<Stmt>,
    instance_label: &str,
    colliding_parents: &HashMap<String, HashSet<Vec<String>>>,
) -> Vec<Stmt> {
    let instance_segments: Vec<&str> = instance_label.split('.').collect();
    let mut disambiguator = CollidingLabelDisambiguator {
        instance_label,
        instance_segments,
        colliding_parents,
        parent_chain: Vec::new(),
    };
    disambiguator.fold_stmts(statements)
}

struct CollidingLabelDisambiguator<'a> {
    instance_label: &'a str,
    instance_segments: Vec<&'a str>,
    colliding_parents: &'a HashMap<String, HashSet<Vec<String>>>,
    parent_chain: Vec<String>,
}

impl CollidingLabelDisambiguator<'_> {
    fn local_label_from_rewritten<'b>(&self, rewritten: &'b str) -> Option<&'b str> {
        rewritten
            .strip_prefix(self.instance_label)
            .and_then(|rest| rest.strip_prefix('.'))
    }

    fn colliding_key<'b>(&self, local: &'b str) -> Option<&'b str> {
        if self.colliding_parents.contains_key(local) {
            Some(local)
        } else if let Some(base) = crate::ast::is_array_member_label(local)
            && self.colliding_parents.contains_key(base)
        {
            Some(base)
        } else {
            None
        }
    }

    fn resolve_scope_prefix(&self, key: &str) -> Option<&[String]> {
        let parents = self.colliding_parents.get(key)?;
        for len in (0..=self.parent_chain.len()).rev() {
            let candidate = &self.parent_chain[..len];
            if parents.contains(candidate) {
                return Some(candidate);
            }
        }
        None
    }

    fn disambiguate_rewritten_label(&self, rewritten: &str) -> String {
        let Some(local) = self.local_label_from_rewritten(rewritten) else {
            return rewritten.to_string();
        };
        let Some(key) = self.colliding_key(local) else {
            return rewritten.to_string();
        };
        let Some(prefix_chain) = self.resolve_scope_prefix(key) else {
            return rewritten.to_string();
        };
        if prefix_chain.is_empty() {
            rewritten.to_string()
        } else {
            format!("{}.{}.{}", self.instance_label, prefix_chain.join("."), local)
        }
    }

    fn disambiguate_target_path(&self, mut target: Vec<TargetSegment>) -> Vec<TargetSegment> {
        let prefix_len = self.instance_segments.len();
        if target.len() <= prefix_len {
            return target;
        }
        let matches_instance = target
            .iter()
            .take(prefix_len)
            .zip(&self.instance_segments)
            .all(|(seg, inst)| matches!(seg, TargetSegment::Static(s) if s == inst));
        if !matches_instance {
            return target;
        }
        let local = match &target[prefix_len] {
            TargetSegment::Static(s) => s.as_str(),
            _ => return target,
        };
        let Some(key) = self.colliding_key(local) else {
            return target;
        };
        let Some(prefix_chain) = self.resolve_scope_prefix(key) else {
            return target;
        };
        if prefix_chain.is_empty() {
            return target;
        }
        let insert: Vec<TargetSegment> =
            prefix_chain.iter().map(|s| TargetSegment::Static(s.clone())).collect();
        target.splice(prefix_len..prefix_len, insert);
        target
    }

    fn disambiguate_expr_path(&self, mut parts: Vec<String>) -> Vec<String> {
        let prefix_len = self.instance_segments.len();
        if parts.len() <= prefix_len {
            return parts;
        }
        let matches_instance = parts
            .iter()
            .take(prefix_len)
            .zip(&self.instance_segments)
            .all(|(seg, inst)| seg == inst);
        if !matches_instance {
            return parts;
        }
        let Some(key) = self.colliding_key(&parts[prefix_len]) else {
            return parts;
        };
        let Some(prefix_chain) = self.resolve_scope_prefix(key) else {
            return parts;
        };
        if prefix_chain.is_empty() {
            return parts;
        }
        parts.splice(prefix_len..prefix_len, prefix_chain.iter().cloned());
        parts
    }
}

impl AstFolder for CollidingLabelDisambiguator<'_> {
    fn fold_expr(&mut self, expr: Expr) -> Expr {
        match expr {
            Expr::Ident(name) => Expr::Ident(self.disambiguate_rewritten_label(&name)),
            Expr::Path(parts) => Expr::Path(self.disambiguate_expr_path(parts)),
            other => crate::visit::walk_fold_expr(self, other),
        }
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
            } => {
                let new_label = if is_anonymous {
                    label.clone()
                } else {
                    self.disambiguate_rewritten_label(&label)
                };
                let array_index = array_index.map(|idx| self.fold_expr(idx));
                let positional_args =
                    positional_args.into_iter().map(|a| self.fold_positional_arg(a)).collect();
                let props = props.into_iter().map(|p| self.fold_property(p)).collect();
                let modifiers = modifiers.into_iter().map(|m| self.fold_modifier(m)).collect();
                let pushed = if is_anonymous {
                    None
                } else {
                    self.local_label_from_rewritten(&label).map(str::to_string)
                };
                let children = if let Some(local) = pushed {
                    self.parent_chain.push(local);
                    let out = children.into_iter().map(|c| self.fold_inline_item(c)).collect();
                    self.parent_chain.pop();
                    out
                } else {
                    children.into_iter().map(|c| self.fold_inline_item(c)).collect()
                };
                Stmt::ActorDecl {
                    is_pub,
                    is_anonymous,
                    label: new_label,
                    array_index,
                    ty,
                    positional_args,
                    props,
                    modifiers,
                    children,
                    span,
                }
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
            } => Stmt::Assignment {
                target: self.disambiguate_target_path(target),
                property,
                op,
                value: self.fold_expr(value),
                modifiers: modifiers.into_iter().map(|m| self.fold_modifier(m)).collect(),
                easing,
                value_span,
                span,
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                value_span,
                span,
            } => Stmt::ReactiveBinding {
                target: self.disambiguate_target_path(target),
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
                target: self.disambiguate_target_path(target),
                property,
                alias,
                owner,
                span,
            },
            other @ (Stmt::ComponentDef(..) | Stmt::FnDecl { .. }) => other,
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
            } => {
                let new_label = self.disambiguate_rewritten_label(&label);
                let array_index = array_index.map(|idx| self.fold_expr(idx));
                let positional_args =
                    positional_args.into_iter().map(|a| self.fold_positional_arg(a)).collect();
                let props = props.into_iter().map(|p| self.fold_property(p)).collect();
                let modifiers = modifiers.into_iter().map(|m| self.fold_modifier(m)).collect();
                let pushed = self.local_label_from_rewritten(&label).map(str::to_string);
                let children = if let Some(local) = pushed {
                    self.parent_chain.push(local);
                    let out = children.into_iter().map(|c| self.fold_inline_item(c)).collect();
                    self.parent_chain.pop();
                    out
                } else {
                    children.into_iter().map(|c| self.fold_inline_item(c)).collect()
                };
                InlineItem::Labeled {
                    span,
                    label: new_label,
                    array_index,
                    ty,
                    positional_args,
                    props,
                    modifiers,
                    children,
                }
            },
            other => crate::visit::walk_fold_inline_item(self, other),
        }
    }
}
