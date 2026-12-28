use super::*;
use crate::visit::{AstVisitor, walk_expr, walk_stmt, walk_target_segment};

struct RefCollector<'a>(&'a mut SymbolTable);

impl<'ast> AstVisitor<'ast> for RefCollector<'_> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::ActorDecl { ty, props, .. } => {
                if animatix_core::builtins::caps_for_type(ty)
                    .is_some_and(|c| c.targets_actor_label())
                {
                    for prop in props {
                        if prop.name == "target"
                            && let Expr::Str(name) = &prop.value
                        {
                            self.0.referenced_labels.insert(name.clone());
                        }
                    }
                }
                walk_stmt(self, stmt);
            },
            Stmt::Assignment {
                target,
                property,
                value,
                ..
            } => {
                if target.is_empty() && self.0.labels.contains_key(property) {
                    self.0.referenced_labels.insert(property.clone());
                }
                if property == "target"
                    && self.0.target_is_callout(target)
                    && let Expr::Str(name) = value
                {
                    self.0.referenced_labels.insert(name.clone());
                }
                walk_stmt(self, stmt);
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                ..
            } => {
                if property == "target"
                    && self.0.target_is_callout(target)
                    && let Expr::Str(name) = value
                {
                    self.0.referenced_labels.insert(name.clone());
                }
                walk_stmt(self, stmt);
            },
            Stmt::Play { scene_name, .. } => {
                self.0.referenced_labels.insert(scene_name.clone());
            },
            Stmt::Config { settings, .. } => {
                for setting in settings {
                    match setting.name.as_str() {
                        "runtime_inputs" => {
                            if let Expr::List(items) = &setting.value {
                                for item in items {
                                    match item {
                                        Expr::Str(name) | Expr::Ident(name) => {
                                            self.0.referenced_labels.insert(name.clone());
                                        },
                                        Expr::Call(callee, args) => {
                                            if let Expr::Ident(name) | Expr::Str(name) =
                                                callee.as_ref()
                                            {
                                                self.0.referenced_labels.insert(name.clone());
                                            }
                                            for arg in args {
                                                if arg.name.as_deref() == Some("default") {
                                                    self.visit_expr(&arg.value);
                                                }
                                            }
                                        },
                                        _ => self.visit_expr(item),
                                    }
                                }
                            }
                        },
                        "inputs" => {
                            if let Expr::List(items) = &setting.value {
                                for item in items {
                                    if let Expr::Call(_, args) = item {
                                        for arg in args {
                                            if arg.name.as_deref() == Some("default") {
                                                self.visit_expr(&arg.value);
                                            }
                                        }
                                    }
                                }
                            }
                        },
                        _ => self.visit_property(setting),
                    }
                }
            },
            Stmt::PublicProp { target, owner, .. } => {
                for seg in target.iter().chain(owner.iter()) {
                    if seg.label_str() != "self" {
                        self.0.referenced_labels.insert(seg.label_str().to_string());
                    }
                    walk_target_segment(self, seg);
                }
            },
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_inline_item(&mut self, item: &'ast InlineItem) {
        if let InlineItem::SlotFill { slot, items } = item
            && slot == "clip"
        {
            for child in items {
                if let InlineItem::Labeled { label, .. } = child {
                    self.0.referenced_labels.insert(label.clone());
                }
            }
        }
        crate::visit::walk_inline_item(self, item);
    }

    fn visit_target_segment(&mut self, segment: &'ast TargetSegment) {
        match segment {
            TargetSegment::Static(label) => {
                self.0.referenced_labels.insert(label.clone());
                if let Some(base) = is_array_member_label(label) {
                    self.0.referenced_labels.insert(base.to_string());
                }
            },
            TargetSegment::Indexed { base, .. }
            | TargetSegment::Wildcard { base }
            | TargetSegment::Slice { base, .. } => {
                self.0.referenced_labels.insert(base.clone());
            },
        }
        walk_target_segment(self, segment);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Ident(name) => {
                self.0.referenced_labels.insert(name.clone());
            },
            Expr::Path(parts) => {
                // First part is the receiver object (label reference).
                if let Some(first) = parts.first() {
                    self.0.referenced_labels.insert(first.clone());
                }
            },
            _ => {},
        }
        walk_expr(self, expr);
    }
}

impl SymbolTable {
    /// Collect every label reference in the AST.
    pub fn collect_references(&mut self, stmts: &[Stmt]) {
        let mut collector = RefCollector(self);
        for stmt in stmts {
            collector.visit_stmt(stmt);
        }
    }

    fn target_is_callout(&self, target: &[TargetSegment]) -> bool {
        target.first().is_some_and(|seg| {
            self.labels
                .get(seg.label_str())
                .is_some_and(|info| {
                    info.ty.as_deref().is_some_and(|ty| {
                        animatix_core::builtins::caps_for_type(ty)
                            .is_some_and(|c| c.targets_actor_label())
                    })
                })
        })
    }
}
