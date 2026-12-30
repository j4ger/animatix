//! Lower AST statements into the timeline.

use std::borrow::Cow;

use animatix_syntax::visit::{AstVisitor, walk_expr};
use tracing::instrument;

use super::*;
use crate::ast::{InlineItem, LoopPattern, MatchPattern, PositionalArg, Property, Span};

mod control_flow;
mod evolve;
use control_flow::expr_is_pure_env_only;
pub(crate) use control_flow::{bind_loop_var, parse_for_loop_step, resolve_array_index};
mod indexed_children;
mod indexed_component;
pub(super) use indexed_component::qualify_child;
mod loop_modifiers;
mod pattern;
pub(crate) use pattern::pattern_matches;
mod scoped_instance;

/// Apply a compound assignment to a variable value, reporting a diagnostic and
/// returning `None` when the operand types cannot be combined.
fn compound_variable_value(
    op: crate::ast::AssignOp,
    base: &Value,
    rhs: &Value,
    name: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Value> {
    match crate::timeline::compound_assign::apply_compound_assign(op, base, rhs) {
        Ok(value) => Some(value),
        Err(message) => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidCompoundAssignment,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_subject(name),
            );
            None
        },
    }
}

struct BodyProcessor<'a> {
    timeline: &'a mut Timeline,
    time_ms: f64,
    parent_label: Option<&'a str>,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl BodyProcessor<'_> {
    fn visit_control_flow(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                modifiers,
                span,
            } => self.timeline.process_for_loop_stmts(
                var,
                index_var,
                iterable,
                body,
                modifiers,
                *span,
                self.time_ms,
                self.parent_label,
                self.diagnostics,
            ),
            Stmt::Sequence { body, .. } => {
                self.timeline.process_sequence(
                    self.time_ms,
                    body,
                    self.parent_label,
                    self.diagnostics,
                );
            },
            Stmt::Stagger {
                modifiers, body, ..
            } => {
                self.timeline.process_stagger(
                    self.time_ms,
                    modifiers,
                    body,
                    self.parent_label,
                    self.diagnostics,
                );
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => self.timeline.process_match_stmt(
                scrutinee,
                arms,
                self.time_ms,
                self.parent_label,
                self.diagnostics,
            ),
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => self.timeline.process_conditional(
                self.time_ms,
                condition,
                then_branch,
                else_branch.as_deref(),
                self.parent_label,
                self.diagnostics,
            ),
            Stmt::Block {
                body,
                span,
                instance_scope,
            } => self.timeline.process_block_stmt(
                body,
                instance_scope.as_ref(),
                *span,
                self.time_ms,
                self.parent_label,
                self.diagnostics,
                false,
            ),
            _ => unreachable!("non-control-flow statement routed to visit_control_flow"),
        }
    }
}

impl<'ast> AstVisitor<'ast> for BodyProcessor<'_> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::ActorDecl {
                is_pub: _,
                label,
                array_index,
                ty,
                positional_args,
                props,
                modifiers,
                children,
                is_anonymous,
                span,
            } => self.timeline.process_actor_decl_stmt(
                label,
                *is_anonymous,
                array_index,
                ty,
                positional_args,
                props,
                modifiers,
                children,
                self.time_ms,
                self.parent_label,
                self.diagnostics,
                *span,
            ),
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                modifiers,
                easing,
                span,
                ..
            } => self.timeline.process_assignment_stmt(
                target,
                property,
                *op,
                value,
                modifiers,
                *easing,
                self.time_ms,
                *span,
                self.diagnostics,
            ),
            Stmt::Always { body, .. } => {
                self.timeline.collect_scoped_modifiers(body.clone(), self.diagnostics);
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                value_span,
                ..
            } => {
                self.timeline.collect_scoped_modifiers(
                    vec![Stmt::Assignment {
                        target: target.clone(),
                        property: property.clone(),
                        op: crate::ast::AssignOp::Set,
                        value: value.clone(),
                        modifiers: vec![],
                        easing: None,
                        value_span: *value_span,
                        span: None,
                    }],
                    self.diagnostics,
                );
            },
            Stmt::PublicProp {
                is_default,
                target,
                property,
                alias,
                owner,
                span,
            } => self.timeline.process_public_prop_stmt(
                *is_default,
                target,
                property,
                alias.as_deref(),
                owner,
                self.time_ms,
                *span,
                self.diagnostics,
            ),
            Stmt::ForLoop { .. }
            | Stmt::Sequence { .. }
            | Stmt::Stagger { .. }
            | Stmt::Match { .. }
            | Stmt::Conditional { .. }
            | Stmt::Block { .. } => self.visit_control_flow(stmt),
            Stmt::LetDecl { name, value, .. } => {
                self.timeline.process_let_decl_stmt(name, value, self.time_ms, self.diagnostics)
            },
            Stmt::Step { .. } => {
                let t = self.time_ms as u64;
                if !self.timeline.pause_points.contains(&t) {
                    self.timeline.pause_points.push(t);
                }
            },
            Stmt::Keyframe { .. }
            | Stmt::RelativeKeyframe { .. }
            | Stmt::RelativeEndKeyframe { .. }
            | Stmt::Comment(..)
            | Stmt::Import { .. }
            | Stmt::TypeAlias { .. }
            | Stmt::Config { .. }
            | Stmt::Scene { .. }
            | Stmt::Play { .. }
            | Stmt::ComponentDef(..)
            | Stmt::FnDecl { .. }
            | Stmt::StateDecl { .. }
            | Stmt::Integrate { .. } => {},
            Stmt::Evolve {
                modifiers,
                body,
                span,
            } => self.timeline.process_evolve_stmt(
                modifiers,
                body,
                *span,
                self.time_ms,
                self.parent_label,
            ),
            Stmt::PoseDecl {
                name,
                initial,
                variants,
                ..
            } => {
                self.timeline.register_pose_decl(name, initial, variants);
            },
            Stmt::OnEvent {
                event,
                target,
                body,
                ..
            } => {
                self.timeline.register_on_event(*event, target, body.clone());
            },
            Stmt::Return { value, span, .. } => {
                let _ = (value, span);
                self.diagnostics.push(Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    "'return' is only valid inside a pure function body".to_string(),
                ));
            },
            Stmt::Expr {
                expr,
                modifiers,
                span,
            } => self.timeline.mount_plan_expression(
                expr,
                modifiers,
                *span,
                self.time_ms,
                self.parent_label,
                self.diagnostics,
            ),
        }
    }
}

struct DirectBuildEnvChecker<'a> {
    timeline: &'a Timeline,
    direct: bool,
}

impl<'ast> AstVisitor<'ast> for DirectBuildEnvChecker<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        if !self.direct {
            return;
        }
        match expr {
            Expr::Num(_)
            | Expr::Duration(_)
            | Expr::Unit
            | Expr::Percent(_)
            | Expr::Angle(_)
            | Expr::Str(_)
            | Expr::Color(_)
            | Expr::Bool(_)
            | Expr::Null
            | Expr::QualifiedPath(_) => {},
            Expr::Ident(name) => {
                if self.timeline.variable_tracks.contains_key(name) {
                    self.direct = false;
                }
            },
            Expr::Unary(op, _)
                if !matches!(op, crate::ast::UnaryOp::Neg | crate::ast::UnaryOp::Not) =>
            {
                self.direct = false;
            },
            Expr::Tuple(_)
            | Expr::List(_)
            | Expr::Construct(..)
            | Expr::Unary(..)
            | Expr::Binary(..)
            | Expr::Conditional(..) => walk_expr(self, expr),
            _ => self.direct = false,
        }
    }
}

impl Timeline {
    #[instrument(skip(self, body, diagnostics, parent_label), fields(time_ms, statements = body.len()))]
    pub(crate) fn process_body(
        &mut self,
        time_ms: f64,
        body: &[Stmt],
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut processor = BodyProcessor {
            timeline: self,
            time_ms,
            parent_label,
            diagnostics,
        };
        for stmt in body {
            processor.visit_stmt(stmt);
        }
    }

    fn process_assignment_stmt(
        &mut self,
        target: &[crate::ast::TargetSegment],
        property: &str,
        op: crate::ast::AssignOp,
        value: &Expr,
        modifiers: &[Modifier],
        easing: Option<Easing>,
        time_ms: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let scaled =
            crate::timeline::plan_lowerer::scale_modifiers(modifiers, self.plan_clock_rate);
        if target.is_empty() {
            if self.world.get_id(property).is_some()
                || matches!(self.env.get(property), Some(Value::ActorRef(_)))
            {
                self.process_assignment_statement(
                    &[crate::ast::TargetSegment::Static(property.to_string())],
                    "",
                    op,
                    value,
                    &scaled,
                    easing,
                    time_ms,
                    span,
                    diagnostics,
                );
            } else if self.variable_tracks.contains_key(property)
                || self.env.get(property).is_some()
            {
                self.process_variable_assignment(
                    property,
                    op,
                    value,
                    &scaled,
                    easing,
                    time_ms,
                    diagnostics,
                );
            } else {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    format!("Assignment '{property} {op} ...' must include an actor label."),
                ));
            }
        } else {
            if !target.iter().any(crate::ast::TargetSegment::is_broadcast)
                && target.iter().any(|seg| {
                    matches!(seg, crate::ast::TargetSegment::Indexed { .. })
                        || seg
                            .as_static_str()
                            .is_some_and(|s| crate::ast::is_array_member_label(s).is_some())
                })
            {
                self.warn_if_inapplicable_indexed_assignment(
                    target,
                    property,
                    time_ms,
                    span,
                    diagnostics,
                );
            }
            self.process_assignment_statement(
                target,
                property,
                op,
                value,
                &scaled,
                easing,
                time_ms,
                span,
                diagnostics,
            );
        }
    }

    /// Warn when an assignment writes a known property that the concrete target
    /// actor type does not consume.
    pub(super) fn warn_if_inapplicable_property_write(
        &self,
        id: crate::timeline::EntityId,
        label: &str,
        property: &str,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if property.is_empty() {
            return;
        }
        if self
            .world
            .public_props(id)
            .is_some_and(|props| props.aliases.contains_key(property))
        {
            return;
        }
        let ty = self.world.actor_type(id);
        if animatix_core::builtins::caps_for_type(ty).is_none() {
            return;
        }
        let canonical = animatix_core::builtins::canonical_property_alias(ty, property);
        let Some(descriptor) = animatix_core::property::descriptor(canonical) else {
            return;
        };
        let caps = self.world.caps(id);
        if descriptor.applies_to(&caps, ty) {
            return;
        }
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InapplicableProperty,
                DiagnosticPhase::Build,
                format!(
                    "Actor '{label}' ({ty}) does not support property '{property}', so this write has no effect."
                ),
            )
            .with_subject(format!("{label}.{property}"))
            .with_ast_span(span),
        );
    }

    fn warn_if_inapplicable_indexed_assignment(
        &self,
        target: &[crate::ast::TargetSegment],
        property: &str,
        time_ms: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let eval_env = self.build_eval_env(time_ms as u64);
        let mut resolved = Vec::with_capacity(target.len());
        for segment in target {
            match segment {
                crate::ast::TargetSegment::Static(s) => {
                    resolved.push(crate::ast::TargetSegment::Static(s.clone()));
                },
                crate::ast::TargetSegment::Indexed { base, index } => {
                    let Ok(Value::Num(n)) = crate::timeline::utils::evaluate_expr(index, &eval_env)
                    else {
                        return;
                    };
                    if !n.is_finite() || n < 0.0 || n != n.floor() {
                        return;
                    }
                    resolved.push(crate::ast::TargetSegment::Static(
                        crate::ast::array_actor_label(base, n as usize),
                    ));
                },
                _ => return,
            }
        }
        if let Some(label) = self.resolve_hierarchical_target(&resolved)
            && let Some(id) = self.world.get_id(&label)
        {
            self.warn_if_inapplicable_property_write(id, &label, property, span, diagnostics);
        }
    }

    /// Lower a bare variable assignment (`phase = ...`, `phase += ...`).
    ///
    /// Scene variables live in `variable_tracks` and gain a tween when timed;
    /// lexical locals (block `let` / loop bindings) only update the build
    /// environment. A shadowing local wins over a same-named scene track.
    fn process_variable_assignment(
        &mut self,
        name: &str,
        op: crate::ast::AssignOp,
        value: &Expr,
        modifiers: &[Modifier],
        easing: Option<Easing>,
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let timing = self.resolve_timing_modifiers(
            modifiers,
            crate::timeline::timing::ModifierHost::Assignment,
            Some(name),
            easing,
            diagnostics,
        );
        let t_start_ms = (time_ms + timing.delay_ms) as u64;
        let t_end_ms = (time_ms + timing.delay_ms + timing.duration_ms) as u64;
        let eval_env = self.build_eval_env(time_ms as u64);
        let Some(rhs) = crate::timeline::lookup::evaluate_expr_with_lookup_diagnostic(
            value,
            &eval_env,
            diagnostics,
            name,
        ) else {
            return;
        };

        let is_local = self.block_scope.iter().any(|scope| scope.contains_key(name))
            || self.build_loop_scopes.iter().any(|scope| scope.iter().any(|n| n == name));
        if !is_local && self.variable_tracks.contains_key(name) {
            let base = self
                .variable_tracks
                .get(name)
                .and_then(|track| track.evaluate(t_start_ms))
                .or_else(|| self.env.get(name))
                .unwrap_or(Value::Null);
            let Some(new_val) = compound_variable_value(op, &base, &rhs, name, diagnostics) else {
                return;
            };
            if timing.yoyo {
                if !crate::timeline::value_is_interpolatable(&new_val) {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidModifierValue,
                            DiagnosticPhase::Build,
                            format!(
                                "`yoyo` is only supported on continuously interpolatable property assignments and variable tracks; '{name}' holds {:?}.",
                                new_val
                            ),
                        )
                        .with_subject(name),
                    );
                    return;
                }
                self.variable_tracks_monotonic_ms = None;
                std::sync::Arc::make_mut(&mut self.variable_tracks)
                    .entry(name.to_string())
                    .or_default()
                    .add_yoyo_tween(
                        t_start_ms,
                        t_end_ms,
                        base.clone(),
                        new_val,
                        timing.easing,
                        timing.hold_ms,
                    );
                // A round trip finishes where it started; the build environment
                // must reflect the returned value, not the peak.
                self.env.set(name, base);
            } else {
                self.variable_tracks_monotonic_ms = None;
                std::sync::Arc::make_mut(&mut self.variable_tracks)
                    .entry(name.to_string())
                    .or_default()
                    .add_tween(t_start_ms, t_end_ms, base, new_val.clone(), timing.easing);
                self.env.set(name, new_val);
            }
            self.record_block_end_ms(t_end_ms as f64);
        } else {
            let base = self.env.get(name).unwrap_or(Value::Null);
            let Some(new_val) = compound_variable_value(op, &base, &rhs, name, diagnostics) else {
                return;
            };
            self.env.set(name, new_val);
        }
    }

    fn process_public_prop_stmt(
        &mut self,
        is_default: bool,
        target: &[crate::ast::TargetSegment],
        property: &str,
        alias: Option<&str>,
        owner: &[crate::ast::TargetSegment],
        time_ms: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let eval_env = self.build_eval_env(time_ms as u64);
        let resolve_entity = |segments: &[crate::ast::TargetSegment],
                              diagnostics: &mut Vec<Diagnostic>| {
            let resolved = if segments
                .iter()
                .any(|s| matches!(s, crate::ast::TargetSegment::Indexed { .. }))
            {
                self.resolve_indexed_assignment_target(segments, &eval_env, span, diagnostics)
            } else {
                segments.to_vec()
            };
            self.resolve_hierarchical_target(&resolved)
                .and_then(|label| self.world.get_id(&label))
        };
        let Some(owner_id) = resolve_entity(owner, diagnostics) else {
            return;
        };
        let Some(target_id) = resolve_entity(target, diagnostics) else {
            let target_key = crate::timeline::lookup::assignment_target_key(target);
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::UnknownTargetPath,
                    DiagnosticPhase::Build,
                    format!(
                        "Public property '{}' targets unknown part '{target_key}'",
                        alias.unwrap_or(property)
                    ),
                )
                .with_ast_span(span),
            );
            return;
        };
        let export_name = alias.unwrap_or(property).to_string();
        let canonical_prop = {
            let ty = self.world.actor_type(target_id);
            animatix_core::builtins::canonical_property_alias(ty, property).to_string()
        };
        let already_has_default = is_default
            && self
                .world
                .public_props(owner_id)
                .and_then(|props| props.default_prop.as_ref())
                .is_some();
        if already_has_default {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Component '{}' already declares a `pub default` property; at most one is allowed",
                        self.world.label(owner_id).unwrap_or("component")
                    ),
                )
                .with_ast_span(span),
            );
        }
        if let Some(mut entity) = self.entity_by_id_mut(owner_id) {
            entity.set_public_prop(export_name, target_id, canonical_prop.clone());
            if is_default && !already_has_default {
                entity.set_default_public_prop(target_id, canonical_prop);
            }
        }
    }

    /// Resolve a declaration’s label and dispatch to the actor pipeline.
    pub(super) fn process_actor_decl_stmt(
        &mut self,
        label: &str,
        is_anonymous: bool,
        array_index: &Option<Expr>,
        ty: &str,
        positional_args: &[PositionalArg],
        props: &[Property],
        modifiers: &[Modifier],
        children: &[InlineItem],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
        span: Option<Span>,
    ) {
        if ty == animatix_core::builtins::FLUENT_RESOURCES_TYPE {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    "Declare FluentResources at the top level".to_owned(),
                )
                .with_subject(label),
            );
            return;
        }
        let synthetic_anon_label = if is_anonymous && (label == "_" || label.is_empty()) {
            let id = self.deferred_build.next_anon_decl_id;
            self.deferred_build.next_anon_decl_id += 1;
            Some(format!("__anon_decl_{id}"))
        } else {
            None
        };
        let label = synthetic_anon_label.as_deref().unwrap_or(label);
        let is_compiler_anon_label = self
            .deferred_build
            .component_origins
            .get(label)
            .is_some_and(|origin| origin.is_anonymous)
            || label.split_once('.').is_some_and(|(root, _)| {
                self.deferred_build
                    .component_origins
                    .get(root)
                    .is_some_and(|origin| origin.is_anonymous)
            });
        // Reserve `__` for engine labels; anonymous `__anon_*` actors must pass.
        if label.starts_with("__") && !is_anonymous && !is_compiler_anon_label {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::ReservedLabelPrefix,
                DiagnosticPhase::Build,
                format!("Actor label '{}' uses reserved prefix '__' which is reserved for internally generated labels", label),
            ));
        }
        // `camera.<prop>` always addresses the scene camera, so reserve its label.
        if label == crate::timeline::camera::CAMERA_TARGET {
            diagnostics.push(Diagnostic::warning(
                DiagnosticCode::ReservedLabelPrefix,
                DiagnosticPhase::Build,
                format!("Actor label '{label}' is reserved: `camera.at` / `camera.zoom` / `camera.rotation` address the scene camera, so this actor could be drawn but never assigned to"),
            ));
        }
        let qualified_label = parent_label
            .map(|parent| indexed_component::qualify_child(label, parent))
            .unwrap_or_else(|| label.to_string());
        let resolved_props: Cow<'_, [Property]> = if positional_args.is_empty() {
            Cow::Borrowed(props)
        } else {
            let (resolved, pos_diags) = animatix_syntax::positional::resolve_actor_positional_args(
                ty,
                positional_args,
                props,
                None,
                &qualified_label,
                span,
                DiagnosticPhase::Build,
            );
            diagnostics.extend(pos_diags);
            Cow::Owned(resolved)
        };
        let canonical_ty = animatix_core::builtins::canonical_actor_type(ty);
        let normalized_props: Cow<'_, [Property]> = if canonical_ty != ty
            || resolved_props
                .iter()
                .any(|p| animatix_core::builtins::canonical_property_alias(ty, &p.name) != p.name)
        {
            Cow::Owned(
                animatix_syntax::positional::normalize_actor_decl_type_and_props(
                    ty,
                    resolved_props.into_owned(),
                )
                .1,
            )
        } else {
            resolved_props
        };
        let qualified_props: Cow<'_, [Property]> = {
            let props = match parent_label.and_then(indexed_component::alias) {
                Some((src, dst)) => Cow::Owned(indexed_component::specialize_property_paths(
                    &normalized_props,
                    &src,
                    &dst,
                )),
                None => normalized_props,
            };
            if self.deferred_build.evolve_state_aliases.is_empty() {
                props
            } else {
                Cow::Owned(indexed_component::specialize_evolve_state_refs_props(
                    props.into_owned(),
                    &self.deferred_build.evolve_state_aliases,
                ))
            }
        };
        let resolved_label = resolve_array_index(
            &qualified_label,
            array_index,
            &self.env,
            diagnostics,
            time_ms as u64,
        );
        let scoped_children = if resolved_label != qualified_label && !children.is_empty() {
            Cow::Owned(indexed_children::scope_children(self, children, label, &resolved_label))
        } else {
            Cow::Borrowed(children)
        };
        let pushed_component = if animatix_core::spatial::role_for_type(canonical_ty)
            == animatix_core::spatial::SpatialRole::Group
            && !self.deferred_build.component_origins.is_empty()
        {
            let origin_key = qualified_label
                .split('.')
                .map(|seg| crate::ast::is_array_member_label(seg).unwrap_or(seg))
                .collect::<Vec<_>>()
                .join(".");
            if let Some(origin) = self.deferred_build.component_origins.get(&origin_key).cloned() {
                let call_site_path = span.and_then(|sp| self.resolve_span_path(sp));
                self.deferred_build.build_component_stack.push(
                    crate::timeline::world::ComponentProvenance {
                        instance_label: resolved_label.clone(),
                        component_name: origin.component_name,
                        call_site_span: span,
                        call_site_path,
                        definition_span: origin.definition_span,
                        definition_path: origin.definition_path,
                    },
                );
                true
            } else {
                false
            }
        } else {
            false
        };
        self.process_actor_decl(
            &resolved_label,
            canonical_ty,
            &qualified_props,
            modifiers,
            scoped_children.as_ref(),
            time_ms,
            parent_label,
            diagnostics,
            span,
        );
        let in_anon_component = self.deferred_build.build_component_stack.iter().any(|comp| {
            let key = comp
                .instance_label
                .split('.')
                .map(|seg| crate::ast::is_array_member_label(seg).unwrap_or(seg))
                .collect::<Vec<_>>()
                .join(".");
            self.deferred_build
                .component_origins
                .get(&key)
                .is_some_and(|origin| origin.is_anonymous)
        });
        let synthesized = if is_anonymous || in_anon_component {
            Some(crate::timeline::world::SynthesizedOrigin::AnonymousComponent)
        } else {
            None
        };
        if (!self.deferred_build.build_component_stack.is_empty()
            || !self.deferred_build.build_loop_stack.is_empty()
            || synthesized.is_some())
            && let Some(entity_id) = self.world.get_id(&resolved_label)
            && self.world.provenance(entity_id).is_none()
        {
            let prov = crate::timeline::world::ActorProvenance {
                components: self.deferred_build.build_component_stack.clone(),
                loops: self.deferred_build.build_loop_stack.clone(),
                synthesized,
            };
            std::sync::Arc::make_mut(&mut self.world).set_provenance(entity_id, prov);
        }
        if pushed_component {
            self.deferred_build.build_component_stack.pop();
        }
        // Apply camera settings before returning, including families that bypass
        // the generic property walk (`Timeline::apply_camera_follow_decl`).
        self.apply_camera_follow_decl(&resolved_label, &qualified_props, diagnostics);
    }

    /// Lower one `let` declaration: a `--set` override, then a build-time
    /// evaluated binding, either block-local or a scene variable track.
    fn process_let_decl_stmt(
        &mut self,
        name: &str,
        value: &Expr,
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        // A pre-seeded `--set` wins over the file’s matching template default.
        if self.cli_defines.contains(name) {
            tracing::debug!("`let {name}` is overridden by --set; the authored default is ignored");
            return;
        }
        // Literal/constant lets (namespace themes, palette entries) and monotonic
        // pure-env lets reference no actor properties or stale track values.
        // Evaluate those against the live build environment instead of cloning it
        // and re-sampling every track.
        let t_ms = time_ms as u64;
        let can_use_direct_env = self.let_rhs_reads_build_env_directly(value)
            || (self.variable_tracks_monotonic_ms.is_some_and(|last| t_ms >= last)
                && expr_is_pure_env_only(value, self.world.tracks.is_empty()));
        let evaluated = if can_use_direct_env {
            evaluate_expr(value, &self.env)
        } else {
            // Actor anchors need frame-time transforms/bounds, unavailable to build-time `let`.
            let eval_env = self.build_eval_env(t_ms);
            if let Some((actor, anchor)) =
                crate::timeline::lookup::actor_point_reference(value, &eval_env)
            {
                let msg = format!(
                    "'{}' references '{actor}.{}' which is a frame-time anchor-point property; \
                     cannot resolve at build time. Use in 'always' or assignment instead.",
                    name,
                    anchor.as_str()
                );
                diagnostics.push(Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    msg,
                ));
                // Still evaluate so an evaluation failure gets its own diagnostic.
            }
            evaluate_expr(value, &eval_env)
        };
        match evaluated {
            Ok(val) => {
                if let Some(locals) = self.block_scope.last_mut() {
                    // Block-local bindings restore on exit and never become scene tracks.
                    locals
                        .entry(name.to_string())
                        .or_insert_with(|| self.env.overrides.get(name).cloned());
                } else {
                    if let Some(last) = self.variable_tracks_monotonic_ms {
                        if t_ms >= last {
                            self.variable_tracks_monotonic_ms = Some(t_ms);
                        } else {
                            self.variable_tracks_monotonic_ms = None;
                        }
                    }
                    if let Some(track) =
                        std::sync::Arc::make_mut(&mut self.variable_tracks).get_mut(name)
                    {
                        track.keyframes.insert(t_ms, val.clone());
                    } else {
                        let mut track = crate::timeline::VariableTrack::default();
                        track.keyframes.insert(t_ms, val.clone());
                        std::sync::Arc::make_mut(&mut self.variable_tracks)
                            .insert(name.to_string(), track);
                    }
                    if let Some(loop_lets) = self.build_loop_let_captures.last_mut()
                        && !loop_lets.iter().any(|n| n == name)
                    {
                        loop_lets.push(name.to_string());
                    }
                    // Expose the shadowed binding to subsequent build statements.
                }
                if name == "t" {
                    self.env.set_authored_t(val);
                } else {
                    self.env.set(name, val);
                }
            },
            Err(e) => {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::ModuleExportEvalError,
                        DiagnosticPhase::Build,
                        format!("Failed to evaluate variable '{}': {}; skipping.", name, e),
                    )
                    .with_subject(name),
                );
            },
        }
    }

    /// Whether a `let` right-hand side only reads values already in `self.env`.
    ///
    /// Property reads, calls, and identifiers that name dynamic variable tracks
    /// need the sampled build environment; literals, namespace constants, and
    /// constructed values do not.
    fn let_rhs_reads_build_env_directly(&self, expr: &Expr) -> bool {
        let mut checker = DirectBuildEnvChecker {
            timeline: self,
            direct: true,
        };
        checker.visit_expr(expr);
        checker.direct
    }
}

#[cfg(test)]
mod indexed_component_label_tests {
    use super::indexed_component::qualify_child;

    #[test]
    fn component_children_receive_their_resolved_array_parent_identity() {
        assert_eq!(qualify_child("cards.frame", "cards__2"), "cards__2.frame");
        assert_eq!(qualify_child("cards.frame.icon", "cards__2.frame"), "cards__2.frame.icon");
        assert_eq!(qualify_child("cards.title", "cards__2.root"), "cards__2.title");
        assert_eq!(qualify_child("layout.cards.frame", "layout.cards__2"), "layout.cards__2.frame");
        assert_eq!(qualify_child("other.frame", "cards__2"), "other.frame");
    }
}
