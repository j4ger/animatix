//! Lower AST statements into the timeline.

use std::borrow::Cow;

use tracing::instrument;

use super::*;
use crate::ast::{InlineItem, LoopPattern, MatchPattern, PositionalArg, Property, Span};

mod indexed_children;
mod indexed_component;
pub(super) use indexed_component::qualify_child;
mod loop_modifiers;
mod pattern;
use pattern::build_eval_env_static;
pub(crate) use pattern::pattern_matches;
mod scoped_instance;

pub(crate) fn bind_loop_var(
    env: &mut Environment,
    var: &LoopPattern,
    value: Value,
    index: usize,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match var {
        LoopPattern::Single(name) => {
            env.set(name, value);
            if name == "t" {
                env.set_authored_t_binding(true);
            }
        },
        LoopPattern::Tuple(names) => {
            let components: Vec<Value> = match &value {
                Value::List(items) => items.to_vec(),
                Value::Vec2(v) => v.iter().map(|&x| Value::Num(x)).collect(),
                Value::Vec3(v) => v.iter().map(|&x| Value::Num(x)).collect(),
                Value::Vec4(v) => v.iter().map(|&x| Value::Num(x)).collect(),
                Value::Color(v) => v.iter().map(|&x| Value::Num(x)).collect(),
                other => vec![other.clone()],
            };
            let min_len = names.len().min(components.len());
            for (i, name) in names.iter().enumerate().take(min_len) {
                env.set(name, components[i].clone());
            }
            if names.iter().any(|name| name == "t") {
                env.set_authored_t_binding(true);
            }
            if names.len() != components.len() {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "For loop tuple destructuring: expected {} variables but got {} components in value at index {}",
                            names.len(), components.len(), index
                        ),
                    )
                );
            }
        },
    }
}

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

impl Timeline {
    #[instrument(skip(self, body, diagnostics, parent_label), fields(time_ms, statements = body.len()))]
    pub(crate) fn process_body(
        &mut self,
        time_ms: f64,
        body: &[Stmt],
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for stmt in body {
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
                } => self.process_actor_decl_stmt(
                    label,
                    *is_anonymous,
                    array_index,
                    ty,
                    positional_args,
                    props,
                    modifiers,
                    children,
                    time_ms,
                    parent_label,
                    diagnostics,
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
                } => self.process_assignment_stmt(
                    target,
                    property,
                    *op,
                    value,
                    modifiers,
                    *easing,
                    time_ms,
                    *span,
                    diagnostics,
                ),
                Stmt::Always { body, .. } => {
                    self.collect_scoped_modifiers(body.clone(), diagnostics);
                },
                Stmt::ReactiveBinding {
                    target,
                    property,
                    value,
                    value_span,
                    ..
                } => {
                    self.collect_scoped_modifiers(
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
                        diagnostics,
                    );
                },
                Stmt::PublicProp {
                    is_default,
                    target,
                    property,
                    alias,
                    owner,
                    span,
                } => {
                    self.process_public_prop_stmt(
                        *is_default,
                        target,
                        property,
                        alias.as_deref(),
                        owner,
                        time_ms,
                        *span,
                        diagnostics,
                    );
                },
                Stmt::ForLoop {
                    var,
                    index_var,
                    iterable,
                    body,
                    modifiers,
                    ..
                } => {
                    self.process_for_loop_stmts(
                        var,
                        index_var,
                        iterable,
                        body,
                        modifiers,
                        time_ms,
                        parent_label,
                        diagnostics,
                    );
                },
                Stmt::Sequence { body, .. } => {
                    self.process_sequence(time_ms, body, parent_label, diagnostics);
                },
                Stmt::Stagger {
                    modifiers, body, ..
                } => {
                    self.process_stagger(time_ms, modifiers, body, parent_label, diagnostics);
                },
                Stmt::LetDecl { name, value, .. } => {
                    self.process_let_decl_stmt(name, value, time_ms, diagnostics)
                },
                Stmt::Match {
                    scrutinee, arms, ..
                } => self.process_match_stmt(scrutinee, arms, time_ms, parent_label, diagnostics),
                Stmt::Conditional {
                    condition,
                    then_branch,
                    else_branch,
                    ..
                } => {
                    self.process_conditional(
                        time_ms,
                        condition,
                        then_branch,
                        else_branch.as_deref(),
                        parent_label,
                        diagnostics,
                    );
                },
                Stmt::Step { .. } => {
                    let t = time_ms as u64;
                    if !self.pause_points.contains(&t) {
                        self.pause_points.push(t);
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
                | Stmt::FnDecl { .. } => {},
                Stmt::Block {
                    body,
                    span,
                    instance_scope,
                } => self.process_block_stmt(
                    body,
                    instance_scope.as_ref(),
                    *span,
                    time_ms,
                    parent_label,
                    diagnostics,
                    false,
                ),
                Stmt::Return { value, span, .. } => {
                    let _ = (value, span);
                    diagnostics.push(Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        "'return' is only valid inside a pure function body".to_string(),
                    ));
                },
                Stmt::Expr {
                    expr,
                    modifiers,
                    span,
                } => {
                    self.mount_plan_expression(
                        expr,
                        modifiers,
                        *span,
                        time_ms,
                        parent_label,
                        diagnostics,
                    );
                },
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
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

    /// Lower a bare variable assignment (`phase = ...`, `phase += ...`).
    ///
    /// Scene variables live in `variable_tracks` and gain a tween when timed;
    /// lexical locals (block `let` / loop bindings) only update the build
    /// environment. A shadowing local wins over a same-named scene track.
    #[allow(clippy::too_many_arguments)]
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
                self.variable_tracks.entry(name.to_string()).or_default().add_yoyo_tween(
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
                self.variable_tracks.entry(name.to_string()).or_default().add_tween(
                    t_start_ms,
                    t_end_ms,
                    base,
                    new_val.clone(),
                    timing.easing,
                );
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

    #[allow(clippy::too_many_arguments)]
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
    #[allow(clippy::too_many_arguments)] // one argument per authored decl field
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
        if ty == "FluentResources" {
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
        // Reserve `__` for engine labels; anonymous `__anon_*` actors must pass.
        if label.starts_with("__") && !is_anonymous {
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
        let normalized_props: Cow<'_, [Property]> = if resolved_props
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
        let qualified_props: Cow<'_, [Property]> =
            match parent_label.and_then(indexed_component::alias) {
                Some((src, dst)) => Cow::Owned(indexed_component::specialize_property_paths(
                    &normalized_props,
                    &src,
                    &dst,
                )),
                None => normalized_props,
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
            || (self
                .variable_tracks_monotonic_ms
                .is_some_and(|last| t_ms >= last)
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
                    if let Some(track) = self.variable_tracks.get_mut(name) {
                        track.keyframes.insert(t_ms, val.clone());
                    } else {
                        let mut track = crate::timeline::VariableTrack::default();
                        track.keyframes.insert(t_ms, val.clone());
                        self.variable_tracks.insert(name.to_string(), track);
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
        fn walk(timeline: &Timeline, expr: &Expr) -> bool {
            match expr {
                Expr::Num(_)
                | Expr::Duration(_)
                | Expr::Unit
                | Expr::Percent(_)
                | Expr::Str(_)
                | Expr::Color(_)
                | Expr::Bool(_)
                | Expr::Null
                | Expr::QualifiedPath(_) => true,
                Expr::Ident(name) => !timeline.variable_tracks.contains_key(name),
                Expr::Tuple(items) | Expr::List(items) => {
                    items.iter().all(|item| walk(timeline, item))
                },
                Expr::Construct(_, properties) => {
                    properties.iter().all(|property| walk(timeline, &property.value))
                },
                Expr::Unary(op, operand) => {
                    matches!(op, crate::ast::UnaryOp::Neg | crate::ast::UnaryOp::Not)
                        && walk(timeline, operand)
                },
                Expr::Binary(left, _, right) => walk(timeline, left) && walk(timeline, right),
                Expr::Conditional(condition, then_expr, else_expr) => {
                    walk(timeline, condition)
                        && walk(timeline, then_expr)
                        && walk(timeline, else_expr)
                },
                _ => false,
            }
        }
        walk(self, expr)
    }

    /// Lower one build-time `match`: evaluate the scrutinee, then process the
    /// body of the first arm that matches.
    fn process_match_stmt(
        &mut self,
        scrutinee: &Expr,
        arms: &[(MatchPattern, Vec<Stmt>)],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let eval_env = self.build_eval_env(time_ms as u64);
        let value = match evaluate_expr(scrutinee, &eval_env) {
            Ok(v) => v,
            Err(e) => {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::ModuleExportEvalError,
                    DiagnosticPhase::Build,
                    format!("Failed to evaluate match scrutinee: {}; skipping match.", e),
                ));
                return;
            },
        };
        let mut matched = false;
        for (pat, body) in arms {
            if pattern_matches(pat, &value) {
                self.process_body(time_ms, body, parent_label, diagnostics);
                matched = true;
                break;
            }
        }
        if !matched {
            let has_wildcard = arms.iter().any(|(pat, _)| matches!(pat, MatchPattern::Wildcard));
            if !has_wildcard {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "match scrutinee evaluated to {:?} but no arm matched and no `_` wildcard arm was provided",
                            value
                        ),
                    )
                );
            }
            // Any missing wildcard was already diagnosed; do not warn twice.
        }
    }

    /// Evaluate a build-time `if` once and lower only the chosen branch.
    fn process_conditional(
        &mut self,
        time_ms: f64,
        condition: &Expr,
        then_branch: &[Stmt],
        else_branch: Option<&[Stmt]>,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let eval_env = self.build_eval_env(time_ms as u64);
        match evaluate_expr(condition, &eval_env) {
            Ok(value) if value.is_truthy() => {
                self.process_body(time_ms, then_branch, parent_label, diagnostics);
            },
            Ok(_) => {
                if let Some(else_branch) = else_branch {
                    self.process_body(time_ms, else_branch, parent_label, diagnostics);
                }
            },
            Err(e) => {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Failed to evaluate `if` condition: {e}; skipping the block."),
                ));
            },
        }
    }

    /// Lower the body per value. Clean up loop bindings after closures capture them.
    /// A `[step: 250ms]` modifier advances the clock between emitted events.
    pub(super) fn process_for_loop_stmts(
        &mut self,
        var: &LoopPattern,
        index_var: &Option<String>,
        iterable: &Expr,
        body: &[Stmt],
        modifiers: &[Modifier],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let step_ms = parse_for_loop_step(modifiers, &self.env, time_ms, diagnostics);
        let scope = crate::timeline::env::LoopScope::capture(&self.env, var, index_var.as_deref());
        self.build_loop_scopes.push(scope.names().map(str::to_string).collect());
        for (idx, value) in for_iter_values(iterable, &self.env).into_iter().enumerate() {
            bind_loop_var(&mut self.env, var, value, idx, diagnostics);
            if let Some(iv) = index_var {
                self.env.set(iv, Value::Num(idx as f64));
                if iv == "t" {
                    self.env.set_authored_t_binding(true);
                }
            }
            self.process_body(time_ms + step_ms * idx as f64, body, parent_label, diagnostics);
        }
        self.build_loop_scopes.pop();
        scope.restore(&mut self.env);
    }

    /// Same as process_for_loop_stmts but for InlineItem bodies.
    pub(super) fn process_for_loop_inline_items(
        &mut self,
        var: &LoopPattern,
        index_var: &Option<String>,
        iterable: &Expr,
        body: &[InlineItem],
        time_ms: f64,
        parent_label: &str,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let scope = crate::timeline::env::LoopScope::capture(&self.env, var, index_var.as_deref());
        self.build_loop_scopes.push(scope.names().map(str::to_string).collect());
        for (idx, value) in for_iter_values(iterable, &self.env).into_iter().enumerate() {
            bind_loop_var(&mut self.env, var, value, idx, diagnostics);
            if let Some(iv) = index_var {
                self.env.set(iv, Value::Num(idx as f64));
                if iv == "t" {
                    self.env.set_authored_t_binding(true);
                }
            }
            self.process_inline_items(time_ms, body, parent_label, diagnostics);
        }
        self.build_loop_scopes.pop();
        scope.restore(&mut self.env);
    }
}

/// Resolve a loop’s `step` once at entry (e.g. `for i in {0, 1, 2} [step: 250ms]`).
/// Missing steps default to 0ms; invalid or negative values warn and use 0ms.
pub(crate) fn parse_for_loop_step(
    modifiers: &[Modifier],
    env: &Environment,
    time_ms: f64,
    diagnostics: &mut Vec<Diagnostic>,
) -> f64 {
    for modifier in modifiers {
        if modifier.name.as_deref() == Some("step") {
            let eval_env = build_eval_env_static(env, time_ms.max(0.0) as u64);
            let parsed =
                crate::timeline::timing::duration_expr_to_ms(&modifier.value).or_else(|| {
                    match &modifier.value {
                        Expr::Str(raw) => parse_duration_literal(raw),
                        _ => match evaluate_expr(&modifier.value, &eval_env).ok()? {
                            Value::Duration(seconds) if seconds.is_finite() => {
                                let milliseconds = seconds * 1000.0;
                                milliseconds.is_finite().then_some(milliseconds)
                            },
                            _ => None,
                        },
                    }
                });
            return match parsed {
                Some(ms) if ms >= 0.0 => ms,
                Some(ms) => {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::InvalidModifierValue,
                        DiagnosticPhase::Build,
                        format!("For-loop 'step' must be non-negative, got {ms}ms; ignoring."),
                    ));
                    0.0
                },
                None => {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::InvalidModifierValue,
                        DiagnosticPhase::Build,
                        "For-loop 'step' expects a time literal such as 250ms or 1s; ignoring."
                            .to_string(),
                    ));
                    0.0
                },
            };
        }
    }
    0.0
}

/// Resolve an optional actor-array index; plain labels pass through.
/// Example: `bars` with `array_index: Some(Num(0))` → `"bars__0"`.
pub(crate) fn resolve_array_index(
    label: &str,
    array_index: &Option<Expr>,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    time_ms: u64,
) -> String {
    match array_index {
        Some(index_expr) => {
            let eval_env = build_eval_env_static(env, time_ms);
            match evaluate_expr(index_expr, &eval_env) {
                Ok(Value::Num(n)) if n >= 0.0 && n == n.floor() => {
                    crate::ast::array_actor_label(label, n as usize)
                },
                Ok(Value::Num(n)) => {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Array index for '{}' must be a non-negative integer, got {}",
                            label, n
                        ),
                    ));
                    label.to_string()
                },
                _ => {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("Array index for '{}' must evaluate to a number", label),
                    ));
                    label.to_string()
                },
            }
        },
        None => label.to_string(),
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

/// Returns true if `expr` only depends on lexical/environment bindings and pure
/// built-in functions (never on actor properties or `scene.*` lookups).
fn expr_is_pure_env_only(expr: &Expr, no_actors: bool) -> bool {
    match expr {
        Expr::Num(_)
        | Expr::Percent(_)
        | Expr::Duration(_)
        | Expr::Str(_)
        | Expr::Color(_)
        | Expr::Bool(_)
        | Expr::Null => true,
        Expr::Ident(name) => name != "scene",
        Expr::Tuple(items) | Expr::List(items) => {
            items.iter().all(|e| expr_is_pure_env_only(e, no_actors))
        },
        Expr::Unary(op, inner) => {
            *op != crate::ast::UnaryOp::Ref && expr_is_pure_env_only(inner, no_actors)
        },
        Expr::Binary(l, _, r) => {
            expr_is_pure_env_only(l, no_actors) && expr_is_pure_env_only(r, no_actors)
        },
        Expr::Index(base, idx) => {
            expr_is_pure_env_only(base, no_actors) && expr_is_pure_env_only(idx, no_actors)
        },
        Expr::Call(callee, args) => {
            let args_ok = args.iter().all(|a| expr_is_pure_env_only(&a.value, no_actors));
            if !args_ok {
                return false;
            }
            if no_actors {
                return expr_is_pure_env_only(callee, no_actors);
            }
            matches!(
                callee.as_ref(),
                Expr::Ident(name) if matches!(
                    name.as_str(),
                    "abs" | "acos" | "asin" | "atan" | "atan2" | "ceil" | "clamp" | "cos"
                        | "cross" | "deg" | "deg_to_rad" | "distance" | "dot" | "exp"
                        | "floor" | "fract" | "hypot" | "length" | "lerp" | "lerp_vec2"
                        | "lerp_color" | "lerp_color_oklab" | "list_concat" | "list_push"
                        | "list_reverse" | "list_slice" | "ln" | "log" | "log10" | "max"
                        | "min" | "normalize" | "pow" | "rad" | "rad_to_deg" | "range"
                        | "rem" | "round" | "signum" | "sin" | "smoothstep" | "sqrt"
                        | "step" | "tan" | "arc_lengths" | "linspace" | "repeat"
                )
            )
        },
        _ => false,
    }
}
