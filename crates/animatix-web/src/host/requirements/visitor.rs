use animatix::timeline::{Value, evaluate_expr};
use animatix_core::builtins::catalog::catalog_lookup;
use animatix_syntax::ast::{Expr, InlineItem, Property, Span, Stmt, TargetSegment};
use animatix_syntax::module::InstanceFnRegistry;
use animatix_syntax::visit::{AstVisitor, walk_inline_item, walk_stmt};

use crate::host::prepare::error_diagnostic;

use super::Requirements;
use super::assets::{is_legend_candidate, is_text_property};

impl Requirements<'_> {
    fn visit_let_decl(&mut self, name: &str, value: &Expr) {
        if crate::host::font_expr::references_deferred(value, &self.deferred_lets) {
            tracing::debug!(
                "deferred let '{name}' in resource analysis: references deferred binding"
            );
            self.deferred_lets.insert(name.to_string(), value.clone());
        } else {
            match evaluate_expr(value, &self.env) {
                Ok(value) => {
                    self.deferred_lets.remove(name);
                    self.env.set(name, value);
                },
                Err(error) => {
                    tracing::debug!("deferred let '{name}' in resource analysis: {error}");
                    self.deferred_lets.insert(name.to_string(), value.clone());
                },
            }
        }
    }

    fn visit_assignment(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        value: &Expr,
        span: Option<Span>,
    ) {
        let before = self.analysis.diagnostics.len();
        let label = self.assignment_label(target);
        if let Err(error) = &label {
            self.analysis.diagnostics.push(error_diagnostic(
                "array-index",
                error,
                target.first().map(TargetSegment::label_str),
            ));
        }
        if let Ok(label) = label {
            if property == "url" {
                let kind = if self.actor_type(&label).is_some_and(|ty| {
                    animatix::resource_paths::resource_kind(Some(ty), "url")
                        == Some(animatix::resource_paths::ResourceKind::Svg)
                }) {
                    "svg"
                } else {
                    "image"
                };
                // Errors are recorded in analysis; no text closure for images.
                let _ = self.asset(kind, value, &label);
            } else if property == "transcript" {
                self.transcript(value, &label);
            } else if property == "source"
                && self
                    .actor_type(&label)
                    .is_some_and(|ty| {
                        animatix_core::builtins::catalog::caps_for_type(ty)
                            .is_some_and(|c| c.is_captions())
                    })
            {
                self.caption_source(value);
            } else if is_text_property(property) {
                self.text_value(&Property::new(property.to_owned(), value.clone()));
            } else if property == "legend"
                && self.actor_type(&label).is_some_and(|ty| {
                    catalog_lookup(ty).is_some_and(|info| is_legend_candidate(&info.capabilities))
                })
            {
                self.legend_value(&Property::new(property.to_owned(), value.clone()), &label);
            }
        }
        self.locate_new_diagnostics(before, span);
    }
}

impl<'ast> AstVisitor<'ast> for Requirements<'_> {
    fn visit_expr(&mut self, _expr: &'ast Expr) {
        // Expressions are evaluated at their consuming statement. An inert
        // plan stored in a let and an unused function require no resources.
    }

    fn visit_stmt(&mut self, statement: &'ast Stmt) {
        match statement {
            Stmt::Scene { name, body, .. } => {
                let saved = self.env.clone();
                let saved_deferred = self.deferred_lets.clone();
                let empty = InstanceFnRegistry::new();
                animatix::timeline::install_input_methods(
                    &mut self.env,
                    self.scene_methods.get(name).unwrap_or(&empty),
                    Some(self.function_context),
                );
                for statement in body {
                    self.visit_stmt(statement);
                }
                self.env = saved;
                self.deferred_lets = saved_deferred;
                return;
            },
            Stmt::FnDecl { .. } => return, // Definitions are inert until called.
            Stmt::Expr {
                expr: expression, ..
            } => {
                self.mounted_expression(expression);
                return;
            },
            Stmt::Config { settings, .. } => {
                for prop in settings {
                    if animatix::resource_paths::resource_kind(None, &prop.name)
                        == Some(animatix::resource_paths::ResourceKind::FontList)
                    {
                        self.asset_list("font", &prop.value, "font_files", false);
                    }
                    if animatix_syntax::config_keys::ConfigKey::from_name(&prop.name)
                        == Some(animatix_syntax::config_keys::ConfigKey::FontFilesOnly)
                        && let Expr::Bool(value) = prop.value
                    {
                        self.analysis.fonts.project_only = value;
                    }
                }
            },
            Stmt::LetDecl { name, value, .. }
                if self.plan_depth > 0 || !self.overrides.contains(name.as_str()) =>
            {
                self.visit_let_decl(name, value);
            },
            Stmt::ActorDecl {
                ty,
                label,
                array_index,
                props,
                span,
                ..
            } => {
                let before = self.analysis.diagnostics.len();
                let resolved = self.indexed_label(label, array_index.as_ref());
                match &resolved {
                    Ok(label) => self.actor(ty, label, props),
                    Err(error) => self.analysis.diagnostics.push(error_diagnostic(
                        "array-index",
                        error,
                        Some(label),
                    )),
                }
                let saved_parent = self.inline_parent.clone();
                if let Ok(label) = resolved {
                    self.inline_parent = Some(label);
                }
                walk_stmt(self, statement);
                self.inline_parent = saved_parent;
                self.locate_new_diagnostics(before, *span);
                return;
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.visit_conditional(condition, then_branch, else_branch.as_deref());
                return;
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                self.visit_match(scrutinee, arms);
                return;
            },
            Stmt::Assignment {
                target,
                property,
                value,
                span,
                ..
            } => {
                self.visit_assignment(target, property, value, *span);
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                ..
            } => {
                if let Some(values) = self.loop_values(iterable) {
                    for (index, value) in values.iter().enumerate() {
                        let saved = self.env.clone();
                        let saved_deferred = self.deferred_lets.clone();
                        self.bind_loop(var, value.clone(), index);
                        if let Some(name) = index_var {
                            self.env.set(name, Value::Num(index as f64));
                        }
                        self.clear_loop_deferred(var, index_var.as_ref());
                        for child in body {
                            self.visit_stmt(child);
                        }
                        self.env = saved;
                        self.deferred_lets = saved_deferred;
                    }
                    return;
                }
                tracing::debug!(
                    "unresolved resource-analysis loop; visiting its body conservatively"
                );
            },
            Stmt::Block { body, .. } => {
                let saved = self.env.clone();
                let saved_deferred = self.deferred_lets.clone();
                for child in body {
                    self.visit_stmt(child);
                }
                self.env = saved;
                self.deferred_lets = saved_deferred;
                return;
            },
            _ => {}, // The shared AST walker covers remaining statement bodies.
        }
        walk_stmt(self, statement);
    }

    fn visit_inline_item(&mut self, item: &'ast InlineItem) {
        if let InlineItem::Expr(expression, _) = item {
            self.mounted_expression(expression);
            return;
        }
        if let InlineItem::ForLoop {
            var,
            index_var,
            iterable,
            body,
            ..
        } = item
        {
            match self.loop_values(iterable) {
                Some(values) => {
                    for (index, value) in values.iter().enumerate() {
                        let saved = self.env.clone();
                        let saved_deferred = self.deferred_lets.clone();
                        self.bind_loop(var, value.clone(), index);
                        if let Some(name) = index_var {
                            self.env.set(name, Value::Num(index as f64));
                        }
                        self.clear_loop_deferred(var, index_var.as_ref());
                        for child in body {
                            self.visit_inline_item(child);
                        }
                        self.env = saved;
                        self.deferred_lets = saved_deferred;
                    }
                },
                None => {
                    tracing::debug!(
                        "visiting unresolved inline resource-analysis loop body conservatively"
                    );
                    for child in body {
                        self.visit_inline_item(child);
                    }
                },
            }
            return;
        }
        let saved_parent = self.inline_parent.clone();
        match item {
            InlineItem::Anonymous { ty, props, .. } => self.actor(ty, "anonymous", props),
            InlineItem::Labeled {
                label,
                array_index,
                ty,
                props,
                ..
            } => match self.indexed_label(label, array_index.as_ref()) {
                Ok(label) => {
                    self.actor(ty, &label, props);
                    self.inline_parent = Some(label);
                },
                Err(error) => self.analysis.diagnostics.push(error_diagnostic(
                    "array-index",
                    &error,
                    Some(label),
                )),
            },
            _ => {}, // Shared traversal visits nested inline containers.
        }
        walk_inline_item(self, item);
        self.inline_parent = saved_parent;
    }
}
