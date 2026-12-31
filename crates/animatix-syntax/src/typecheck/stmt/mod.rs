//! Statement walking, function return inference, and call binding.

mod call;
mod evolve;
mod integrate;
mod return_infer;

use crate::ast::{
    ComponentDef, Expr, InlineItem, LoopPattern, MatchPattern, ParamDef, Property, Stmt,
};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typing::{self, Type as TypedType};

use super::TypeEnv;

pub(super) use return_infer::infer_function_result;

impl<'a> TypeEnv<'a> {
    pub(super) fn check_stmt(&mut self, stmt: &Stmt, diagnostics: &mut Vec<Diagnostic>) {
        if self.function_depth > 0
            && let Some((kind, span)) = ordinary_fn_statement_violation(stmt)
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidFunctionBodyStatement,
                    DiagnosticPhase::Build,
                    format!(
                        "{kind} is a timeline statement; put it inside `#{{ ... }}` and return the plan from this function"
                    ),
                )
                .with_ast_span(span)
                .with_subject(kind),
            );
            return;
        }
        match stmt {
            Stmt::ActorDecl {
                label,
                array_index,
                ty,
                positional_args,
                props,
                children,
                span,
                ..
            } => {
                self.check_actor_decl(
                    label,
                    array_index.is_some(),
                    ty,
                    positional_args,
                    props,
                    children,
                    *span,
                    diagnostics,
                );
            },
            Stmt::LetDecl {
                name, value, span, ..
            } => self.check_let_decl(name, value, *span, diagnostics),
            Stmt::StateDecl {
                name, value, span, ..
            } => self.check_state_decl_outside_evolve(name, value, *span, diagnostics),
            Stmt::Evolve {
                modifiers,
                body,
                span,
            } => self.check_evolve_stmt(modifiers, body, *span, diagnostics),
            Stmt::Integrate { kind, span, .. } => {
                self.check_integrate_outside_evolve(*kind, *span, diagnostics);
            },
            Stmt::Keyframe {
                time,
                modifiers,
                body,
                ..
            } => self.check_keyframe_stmt(Some(time), modifiers, body, diagnostics),
            Stmt::RelativeKeyframe {
                offset,
                modifiers,
                body,
                ..
            } => self.check_keyframe_stmt(Some(offset), modifiers, body, diagnostics),
            Stmt::RelativeEndKeyframe {
                offset,
                modifiers,
                body,
                ..
            } => self.check_keyframe_stmt(offset.as_ref(), modifiers, body, diagnostics),
            Stmt::Sequence { body, .. } | Stmt::Stagger { body, .. } | Stmt::Scene { body, .. } => {
                self.check_stmt_body(body, diagnostics);
            },
            Stmt::Always { body, .. } => {
                self.check_always_broadcast_targets(body, diagnostics);
                self.check_stmt_body(body, diagnostics);
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.check_expr_calls(condition, diagnostics);
                self.check_stmt_body(then_branch, diagnostics);
                if let Some(else_body) = else_branch {
                    self.check_stmt_body(else_body, diagnostics);
                }
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                self.check_expr_calls(scrutinee, diagnostics);
                self.check_match(arms, diagnostics);
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                ..
            } => {
                self.check_expr_calls(iterable, diagnostics);
                self.check_for_loop(var, index_var, iterable, body, diagnostics);
            },
            Stmt::Expr {
                expr,
                modifiers,
                span,
            } => self.check_expr_stmt(expr, modifiers, *span, diagnostics),
            Stmt::Return {
                value: Some(expr),
                span,
            } => {
                self.check_spanned_expr(expr, *span, None, diagnostics);
            },
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                value_span,
                span,
                ..
            } => self.check_assignment_stmt(
                target,
                property,
                *op,
                value,
                *value_span,
                *span,
                diagnostics,
            ),
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                value_span,
                span,
                ..
            } => {
                self.check_spanned_expr(value, *span, *value_span, diagnostics);
                self.check_slice_bounds(target, diagnostics);
                if !target.is_empty() {
                    self.check_color_assignment(target, property, value, *value_span, diagnostics);
                    self.check_enum_assignment(target, property, value, *value_span, diagnostics);
                }
            },
            Stmt::ComponentDef(def, _span) => {
                self.check_component_def(def, diagnostics);
            },
            Stmt::FnDecl {
                is_pub,
                name,
                params,
                return_type,
                body,
                span,
            } => {
                self.check_fn_decl(*is_pub, name, params, return_type, body, *span, diagnostics);
            },
            Stmt::Config { settings, .. } => {
                for setting in settings {
                    if setting.name == "inputs" {
                        let mut ignored = Vec::new();
                        for decl in crate::work_inputs::parse_work_input_decls(
                            &setting.value,
                            true,
                            "inputs",
                            &mut ignored,
                        ) {
                            let ty = decl.static_type();
                            self.typed.bind(&decl.name, ty.clone());
                            self.record_symbol_type(&decl.name, ty);
                            self.work_input_names.insert(decl.name.clone());
                            self.mark_local(decl.name);
                        }
                    }
                }
            },
            _ => {},
        }
    }

    fn check_let_decl(
        &mut self,
        name: &str,
        value: &Expr,
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let ty = self.check_spanned_expr(value, span, None, diagnostics);
        self.typed.bind(name, ty.clone());
        self.record_symbol_type(name, ty);
        self.mark_local(name.to_string());
        if let Some(source_name) = value.callable_name()
            && matches!(value, Expr::Ident(_) | Expr::Path(_) | Expr::QualifiedPath(_))
        {
            let source_name =
                self.function_aliases.get(&source_name).cloned().unwrap_or(source_name);
            if self.lookup_fn_template(&source_name).is_some()
                || self.callables.contains_key(&source_name)
                || super::standard_callable_signature(&source_name).is_some()
            {
                self.insert_alias(name.to_string(), source_name);
                self.remove_callable(name);
            } else {
                self.remove_callable(name);
                self.remove_alias(name);
            }
        } else {
            self.remove_callable(name);
            self.remove_alias(name);
        }
    }

    fn check_expr_stmt(
        &mut self,
        expr: &Expr,
        modifiers: &[crate::ast::Modifier],
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let merged = crate::call_modifiers::merge_call_modifiers(expr, modifiers, span);
        diagnostics.extend(merged.diagnostics);
        self.check_expr_calls(&merged.expr, diagnostics);
        if self.function_depth > 0
            && typing::infer_expr_type(&merged.expr, &self.typed) == TypedType::Timeline
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::DiscardedTimelineValue,
                    DiagnosticPhase::Build,
                    "Timeline value is discarded in a function; put the statement inside `#{ ... }` or return the value",
                )
                .with_ast_span(span),
            );
        }
    }

    /// Check the statements of a body-bearing variant in source order.
    pub(in crate::typecheck) fn check_stmt_body(
        &mut self,
        body: &[Stmt],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        self.begin_scope();
        for stmt in body {
            self.check_stmt(stmt, diagnostics);
        }
        self.end_scope();
    }

    fn check_work_input_actor_collision(
        &mut self,
        label: &str,
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        if self.function_depth > 0 || !self.work_input_names.contains(label) {
            return false;
        }
        self.has_errors = true;
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!(
                    "Actor label '{label}' conflicts with work input '{label}' declared in `config {{ inputs }}`; rename the actor (for example `{label}_text` or `{label}_label`)."
                ),
            )
            .with_ast_span(span)
            .with_subject(label),
        );
        true
    }

    /// Check an actor declaration: label/type bookkeeping, component props, children.
    fn check_actor_decl(
        &mut self,
        label: &str,
        has_array_index: bool,
        ty: &str,
        positional_args: &[crate::ast::PositionalArg],
        props: &[Property],
        children: &[InlineItem],
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if !self.check_work_input_actor_collision(label, span, diagnostics) {
            // Track label → type for actor method lookup and direct assignment checks.
            self.labels.insert(label.to_string(), ty.to_string());
            self.unmark_local(label);
            if has_array_index {
                let elem = TypedType::Actor(ty.to_string());
                self.typed.declare_array(label, elem.clone());
                self.record_symbol_type(label, TypedType::List(Box::new(elem)));
            } else if self.components.contains_key(ty) {
                self.typed.declare_component_instance(label, ty);
                self.record_symbol_type(label, TypedType::Component(ty.to_string()));
            } else {
                self.typed.declare_actor(label, ty);
                self.record_symbol_type(label, TypedType::Actor(ty.to_string()));
            }
        }
        self.check_actor_args_and_props(label, ty, positional_args, props, span, diagnostics);
        // Recurse into children
        for child in children {
            self.check_inline_item(child, diagnostics);
        }
    }

    /// Check a `match` block: require the wildcard arm, then walk every arm body.
    fn check_match(
        &mut self,
        arms: &[(MatchPattern, Vec<Stmt>)],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        // Enforce `_` wildcard arm (required by spec — Amendment 1)
        let has_wildcard = arms.iter().any(|(pat, _)| matches!(pat, MatchPattern::Wildcard));
        if !has_wildcard {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::MissingWildcardArm,
                DiagnosticPhase::Parse,
                "match must have a `_` wildcard arm (required for exhaustive matching)",
            ));
        }
        for (_, body) in arms {
            self.check_stmt_body(body, diagnostics);
        }
    }

    /// Check a `for` loop: bind the loop variables in a scope, then walk the body.
    fn check_for_loop(
        &mut self,
        var: &LoopPattern,
        index_var: &Option<String>,
        iterable: &Expr,
        body: &[Stmt],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let iterable_ty = typing::infer_expr_type(iterable, &self.typed);
        let element_ty = match iterable_ty {
            TypedType::List(inner) => *inner,
            _ => TypedType::Any,
        };
        self.typed.push_scope();
        self.begin_scope();
        match var {
            LoopPattern::Single(name) => {
                self.typed.bind(name, element_ty.clone());
                self.mark_local(name.clone());
            },
            LoopPattern::Tuple(names) => {
                for (index, name) in names.iter().enumerate() {
                    let item_ty = match &element_ty {
                        TypedType::Tuple(types) => {
                            types.get(index).cloned().unwrap_or(TypedType::Any)
                        },
                        _ => TypedType::Any,
                    };
                    self.typed.bind(name, item_ty);
                    self.mark_local(name.clone());
                }
            },
        }
        if let Some(index_var) = index_var {
            self.typed.bind(index_var, TypedType::Num);
            self.mark_local(index_var.clone());
        }
        for stmt in body {
            self.check_stmt(stmt, diagnostics);
        }
        self.end_scope();
        self.typed.pop_scope();
    }

    /// Check a component definition: parameters, then the body in a fresh scope.
    fn check_component_def(&mut self, def: &ComponentDef, diagnostics: &mut Vec<Diagnostic>) {
        self.check_param_type_aliases(&def.name, "component", &def.params, diagnostics);
        for param in &def.params {
            let is_shadowed_model_prop =
                matches!(param.name.as_str(), "rotate" | "offset" | "orient")
                    || (param.name == "at"
                        && matches!(param.param_type, Some(crate::ast::TypeAnnotation::Vec3)));
            if is_shadowed_model_prop {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Component parameter '{}' shadows its forwarded model placement property; choose a distinct parameter name",
                            param.name
                        ),
                    )
                    .with_subject(format!("{}.{}", def.name, param.name)),
                );
            }
        }
        self.check_component_public_props(def, diagnostics);
        self.typed.push_scope();
        self.typed.bind("self", TypedType::Component(def.name.clone()));
        let previous_labels = self.labels.clone();
        let previous_work_inputs = std::mem::take(&mut self.work_input_names);
        self.begin_scope();
        for param in &def.params {
            let ty = param
                .param_type
                .as_ref()
                .map(|annotation| self.typed.resolve_annotation(annotation))
                .or_else(|| {
                    param.default.as_ref().map(|value| typing::infer_expr_type(value, &self.typed))
                })
                .unwrap_or(TypedType::Any);
            self.typed.bind(&param.name, ty);
            self.mark_local(param.name.clone());
        }
        for stmt in &def.body {
            self.check_stmt(stmt, diagnostics);
        }
        self.typed.pop_scope();
        self.end_scope();
        self.labels = previous_labels;
        self.work_input_names = previous_work_inputs;
    }

    /// Check a function declaration: parameters, body and declared result.
    #[allow(clippy::too_many_arguments)]
    fn check_fn_decl(
        &mut self,
        is_pub: bool,
        name: &str,
        params: &[ParamDef],
        return_type: &Option<crate::ast::TypeAnnotation>,
        body: &[Stmt],
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if is_pub {
            self.check_pub_fn_param_annotations(name, params, span, diagnostics);
        }
        self.check_param_type_aliases(name, "function", params, diagnostics);
        self.typed.push_scope();
        self.begin_scope();
        for param in params {
            let ty = param
                .param_type
                .as_ref()
                .map(|annotation| self.typed.resolve_annotation(annotation))
                .or_else(|| {
                    param.default.as_ref().map(|value| typing::infer_expr_type(value, &self.typed))
                })
                .unwrap_or(TypedType::Any);
            self.typed.bind(&param.name, ty);
            self.mark_local(param.name.clone());
        }
        self.function_depth += 1;
        for stmt in body {
            // Full type-checking with the parameter scope active, so
            // body expressions resolve parameter types.
            self.check_stmt(stmt, diagnostics);
        }
        if let Some(annotation) = return_type {
            self.check_fn_result(name, annotation, body, diagnostics);
        } else {
            self.check_fn_result_union_annotation(name, body, diagnostics);
        }
        self.function_depth = self.function_depth.saturating_sub(1);
        self.typed.pop_scope();
        self.end_scope();
    }

    /// Validate the inferred reachable result against the declared annotation.
    fn check_fn_result(
        &mut self,
        name: &str,
        annotation: &crate::ast::TypeAnnotation,
        body: &[Stmt],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let expected = self.typed.resolve_annotation(annotation);
        let (actual, span) = infer_function_result(body, &self.typed);
        if !typing::is_subtype(&actual, &expected) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::TypeMismatch,
                    DiagnosticPhase::Build,
                    format!(
                        "Function '{}' declares return type {}, but returns {}",
                        name, expected, actual
                    ),
                )
                .with_ast_span(span)
                .with_subject(name.to_string()),
            );
        }
    }

    /// Require a declared union when reachable returns cannot share one inferred type.
    fn check_fn_result_union_annotation(
        &self,
        name: &str,
        body: &[Stmt],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let (actual, span) = infer_function_result(body, &self.typed);
        if !return_infer::requires_explicit_return_union(&actual) {
            return;
        }

        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::TypeMismatch,
                DiagnosticPhase::Build,
                format!(
                    "Function '{name}' has incompatible inferred return types {actual}; declare an explicit union return type"
                ),
            )
            .with_ast_span(span)
            .with_subject(name.to_string()),
        );
    }

    fn check_inline_item(&mut self, item: &InlineItem, diagnostics: &mut Vec<Diagnostic>) {
        match item {
            InlineItem::Anonymous {
                ty,
                positional_args,
                props,
                children,
                ..
            } => {
                self.check_actor_args_and_props(ty, ty, positional_args, props, None, diagnostics);
                for child in children {
                    self.check_inline_item(child, diagnostics);
                }
            },
            InlineItem::Labeled {
                span,
                label,
                array_index,
                ty,
                positional_args,
                props,
                children,
                ..
            } => {
                if !self.check_work_input_actor_collision(label, *span, diagnostics) {
                    self.labels.insert(label.clone(), ty.clone());
                    self.unmark_local(label);
                    if array_index.is_some() {
                        let elem = TypedType::Actor(ty.clone());
                        self.typed.declare_array(label, elem.clone());
                        self.record_symbol_type(label, TypedType::List(Box::new(elem)));
                    } else if self.components.contains_key(ty) {
                        self.typed.declare_component_instance(label, ty);
                        self.record_symbol_type(label, TypedType::Component(ty.clone()));
                    } else {
                        self.typed.declare_actor(label, ty);
                        self.record_symbol_type(label, TypedType::Actor(ty.clone()));
                    }
                }
                self.check_actor_args_and_props(
                    label,
                    ty,
                    positional_args,
                    props,
                    *span,
                    diagnostics,
                );
                for child in children {
                    self.check_inline_item(child, diagnostics);
                }
            },
            InlineItem::SlotFill { items, .. } => {
                for item in items {
                    self.check_inline_item(item, diagnostics);
                }
            },
            InlineItem::Expr(expr, _) => {
                self.check_expr_calls(expr, diagnostics);
            },
            InlineItem::LetDecl { name, value, span } => {
                self.check_let_decl(name, value, *span, diagnostics);
            },
            InlineItem::ForLoop {
                var,
                index_var,
                iterable,
                body,
                span: _,
            } => {
                self.check_expr_calls(iterable, diagnostics);
                let iterable_ty = typing::infer_expr_type(iterable, &self.typed);
                let element_ty = match iterable_ty {
                    TypedType::List(inner) => *inner,
                    _ => TypedType::Any,
                };
                self.typed.push_scope();
                self.begin_scope();
                match var {
                    LoopPattern::Single(name) => {
                        self.typed.bind(name, element_ty.clone());
                        self.mark_local(name.clone());
                    },
                    LoopPattern::Tuple(names) => {
                        for (index, name) in names.iter().enumerate() {
                            let item_ty = match &element_ty {
                                TypedType::Tuple(types) => {
                                    types.get(index).cloned().unwrap_or(TypedType::Any)
                                },
                                _ => TypedType::Any,
                            };
                            self.typed.bind(name, item_ty);
                            self.mark_local(name.clone());
                        }
                    },
                }
                if let Some(index_var) = index_var {
                    self.typed.bind(index_var, TypedType::Num);
                    self.mark_local(index_var.clone());
                }
                for child in body {
                    self.check_inline_item(child, diagnostics);
                }
                self.end_scope();
                self.typed.pop_scope();
            },
            _ => {},
        }
    }

    fn check_keyframe_stmt(
        &mut self,
        time: Option<&crate::ast::Time>,
        modifiers: &[crate::ast::Modifier],
        body: &[Stmt],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Some(crate::ast::Time::Expression(expr)) = time {
            self.check_expr_calls(expr, diagnostics);
        }
        for modifier in modifiers {
            self.check_expr_calls(&modifier.value, diagnostics);
        }
        self.check_stmt_body(body, diagnostics);
    }
}

fn ordinary_fn_statement_violation(
    stmt: &Stmt,
) -> Option<(&'static str, Option<crate::ast::Span>)> {
    match stmt {
        Stmt::ActorDecl { span, .. } => Some(("Actor declaration", *span)),
        Stmt::Keyframe { span, .. } => Some(("Keyframe", *span)),
        Stmt::RelativeKeyframe { span, .. } => Some(("Relative keyframe", *span)),
        Stmt::RelativeEndKeyframe { span, .. } => Some(("Relative-end keyframe", *span)),
        Stmt::Assignment { span, .. } => Some(("Property assignment", *span)),
        Stmt::ReactiveBinding { span, .. } => Some(("Reactive binding", *span)),
        Stmt::PublicProp { span, .. } => Some(("Public property export", *span)),
        Stmt::Sequence { span, .. } => Some(("Sequence block", *span)),
        Stmt::Stagger { span, .. } => Some(("Stagger block", *span)),
        Stmt::Always { span, .. } => Some(("Always block", *span)),
        Stmt::Evolve { span, .. } => Some(("Evolve block", *span)),
        Stmt::Integrate { span, .. } => Some(("Integrator block", *span)),
        Stmt::StateDecl { span, .. } => Some(("State declaration", *span)),
        Stmt::ForLoop {
            modifiers, span, ..
        } if modifiers.iter().any(|modifier| modifier.name.as_deref() == Some("step")) => {
            Some(("Timed for loop", *span))
        },
        Stmt::Scene { span, .. } => Some(("Scene declaration", *span)),
        Stmt::Config { span, .. } => Some(("Config block", *span)),
        Stmt::Step { span, .. } => Some(("Step marker", *span)),
        _ => None,
    }
}
