//! Mount inert timeline plans into the host timeline's existing ECS stores.
//!
//! Plan values are expanded at build time. This module owns their placement
//! clock, private actor identity remapping, and conversion to the existing
//! property/action writers; it adds no runtime clock or timeline entity.
//!
//! It also owns actor-list auto-lifting for user timeline functions: a function
//! taking one `Actor` runs once per list element and composes the returned plans
//! in parallel at the caller's cursor.

use std::collections::HashMap;

use animatix_syntax::AstFolder;
use animatix_syntax::ast::{BinaryOp, Expr, InlineItem, Modifier, Span, Stmt, TargetSegment, Time};
use animatix_syntax::visit::{walk_fold_expr, walk_fold_stmt};

use super::super::*;
use crate::timeline::plan_value::{ActorRef, BoundBuiltinCall, PlanDuration, PlanOp, TimelinePlan};
use crate::timeline::utils::seconds_to_millis;

mod baseline;
mod depth;
mod extent;
mod helpers;
mod statements;
pub(crate) use depth::{MAX_PLAN_EXPANSION_DEPTH, PlanExpansionGuard};
use extent::statement_span_ms_with_defaults;
pub(crate) use extent::{
    estimate_block_end_ms, estimate_statements_extent_ms, scale_modifiers, statement_span_ms,
};
use helpers::{
    builtin_extent_ms, builtin_invocation, collect_plan_actor_roots, contains_private_actor,
    localize_always_body, plan_contains_audio, plan_timing_error, remap_builtin_call,
    remap_capture_values, remap_instance_methods, remap_statements, remap_value,
    restore_plan_scope,
};

static NEXT_MOUNT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Build-only placement context; actor storage stays in the host World.
struct PlanPlacement<'a> {
    plan: &'a TimelinePlan,
    mount_id: u64,
    qualified_labels: &'a HashMap<String, String>,
    origin_ms: f64,
    parent_label: Option<&'a str>,
    inherited_rate: f64,
    span: Option<Span>,
}

impl Timeline {
    /// Evaluate an expression in the build environment and mount a plan result.
    pub(crate) fn mount_plan_expression(
        &mut self,
        expr: &Expr,
        modifiers: &[Modifier],
        span: Option<Span>,
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let merged = animatix_syntax::call_modifiers::merge_call_modifiers(expr, modifiers, span);
        diagnostics.extend(merged.diagnostics);
        if self.mount_direct_builtin_expression(&merged.expr, time_ms, span, diagnostics) {
            return;
        }
        let env = self.build_eval_env(time_ms.max(0.0) as u64);
        match evaluate_expr(&merged.expr, &env) {
            Ok(Value::TimelinePlan(plan)) => {
                self.mount_plan(
                    &plan,
                    time_ms,
                    parent_label,
                    self.plan_clock_rate,
                    span,
                    diagnostics,
                );
            },
            Ok(Value::Unit) => {},
            Ok(value) => diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("timeline position expects a plan or Unit, got {value:?}"),
                )
                .with_ast_span(span),
            ),
            Err(EvalError::InvalidActorIndex(index)) => diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::CallableEvaluationError,
                    DiagnosticPhase::Build,
                    format!("actor array index must be a non-negative integer, got {index}"),
                )
                .with_ast_span(span),
            ),
            Err(error) => diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::CallableEvaluationError,
                    DiagnosticPhase::Build,
                    format!("failed to evaluate timeline expression: {error}"),
                )
                .with_ast_span(span),
            ),
        }
    }

    /// Lower a direct, unshadowed timeline action without materializing an
    /// intermediate `TimelinePlan` or rebuilding the sampled build environment.
    ///
    /// Only argument expressions already resolvable from the live build
    /// environment take this path. Actor properties, calls, dynamic plans, and
    /// stretched clocks retain the full plan evaluation path below.
    fn mount_direct_builtin_expression(
        &mut self,
        expr: &Expr,
        time_ms: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        if (self.plan_clock_rate - 1.0).abs() > f64::EPSILON || self.compiling_particle_clip {
            return false;
        }
        let Expr::Call(callee, args) = expr else {
            return false;
        };
        let Some(written_name) = callee.callable_name() else {
            return false;
        };
        let name = written_name.strip_prefix("std::").unwrap_or(&written_name);
        if self.env.get(&written_name).is_some() || self.env.get(name).is_some() {
            return false;
        }
        let Some(kind) = animatix_core::builtins::callable::TimelineBuiltin::from_name(name) else {
            return false;
        };
        let Some(descriptor) = self.env.callable_descriptor(name) else {
            return false;
        };
        let mut positional_index = 0usize;
        let expected_types: Vec<Option<&animatix_core::callable::CallableType>> = args
            .iter()
            .map(|arg| {
                let param_index = if let Some(param_name) = &arg.name {
                    descriptor.params.iter().position(|param| param.name == *param_name)
                } else {
                    let index =
                        (positional_index < descriptor.params.len()).then_some(positional_index);
                    if index.is_some() && !descriptor.params[positional_index].variadic {
                        positional_index += 1;
                    }
                    index
                };
                param_index
                    .and_then(|index| descriptor.params.get(index))
                    .map(|param| &param.ty)
            })
            .collect();
        if !args
            .iter()
            .zip(&expected_types)
            .all(|(arg, expected)| self.builtin_argument_is_direct(&arg.value, *expected))
        {
            return false;
        }
        let mut evaluated = Vec::with_capacity(args.len());
        for (arg, expected) in args.iter().zip(&expected_types) {
            let Ok(value) =
                crate::timeline::utils::evaluate_argument(&arg.value, *expected, &self.env, None)
            else {
                return false;
            };
            evaluated.push((arg.name.clone(), value));
        }
        // `persist` releasing a plan-local actor is rejected during mount with
        // a plan-scoped diagnostic; keep that escaping case on the full path
        // rather than reporting it as a generic action error here.
        if kind.descriptor().name == "persist"
            && evaluated.iter().any(|(_, value)| {
                contains_private_actor(value)
                    || matches!(value, Value::ActorRef(actor)
                    if self.world.get_id(actor.label()).is_some_and(|entity| {
                        self.world.plan_ownership(entity).is_some()
                    }))
            })
        {
            return false;
        }
        let Ok((values, authored)) =
            crate::timeline::callable::bind_descriptor_arguments_with_authored(
                name,
                &descriptor.params,
                evaluated,
            )
        else {
            return false;
        };
        let duration_authored = descriptor
            .params
            .iter()
            .zip(&authored)
            .any(|(param, authored)| param.name == "duration" && *authored);
        let delay_authored = descriptor
            .params
            .iter()
            .zip(&authored)
            .any(|(param, authored)| param.name == "delay" && *authored);
        let call = BoundBuiltinCall {
            name: kind.descriptor().name.clone(),
            args: descriptor
                .params
                .iter()
                .zip(values)
                .map(|(param, value)| (param.name.clone(), value))
                .collect(),
            duration_authored,
            delay_authored,
            byte_span: None,
        };
        let end_ms = self.lower_builtin_call(&call, time_ms, 1.0, span, diagnostics);
        if end_ms.is_finite() && end_ms > 0.0 {
            let global_end = time_ms + end_ms;
            self.local_time_scope_end_ms =
                self.local_time_scope_end_ms.max(global_end.ceil() as u64);
        }
        true
    }

    /// Whether an action argument can be evaluated without sampling the build
    /// lookup environment. Track-backed identifiers and property reads need
    /// the full environment and deliberately fall back.
    fn builtin_argument_is_direct(
        &self,
        expr: &Expr,
        expected: Option<&animatix_core::callable::CallableType>,
    ) -> bool {
        match expr {
            Expr::Num(_)
            | Expr::Duration(_)
            | Expr::Unit
            | Expr::Percent(_)
            | Expr::Angle(_)
            | Expr::Str(_)
            | Expr::Color(_)
            | Expr::Bool(_)
            | Expr::Null => true,
            Expr::Ident(name) => {
                crate::timeline::utils::matches_enum_variant(expected, name)
                    || (!self.variable_tracks.contains_key(name) && self.env.get(name).is_some())
            },
            Expr::QualifiedPath(parts) => {
                let name = parts.join("::");
                !self.variable_tracks.contains_key(&name) && self.env.get(&name).is_some()
            },
            Expr::Tuple(items) | Expr::List(items) => {
                items.iter().all(|item| self.builtin_argument_is_direct(item, None))
            },
            Expr::Construct(_, properties) => properties
                .iter()
                .all(|property| self.builtin_argument_is_direct(&property.value, None)),
            Expr::Unary(op, operand) => {
                matches!(op, crate::ast::UnaryOp::Neg | crate::ast::UnaryOp::Not)
                    && self.builtin_argument_is_direct(operand, None)
            },
            Expr::Binary(left, _, right) => {
                self.builtin_argument_is_direct(left, None)
                    && self.builtin_argument_is_direct(right, None)
            },
            Expr::Conditional(condition, then_expr, else_expr) => {
                self.builtin_argument_is_direct(condition, None)
                    && self.builtin_argument_is_direct(then_expr, expected)
                    && self.builtin_argument_is_direct(else_expr, expected)
            },
            _ => false,
        }
    }

    /// Record the resolved time of an authored host keyframe marker.
    pub(crate) fn record_resolved_marker(&mut self, span: Option<Span>, time_ms: f64) {
        if let Some(span) = span
            && time_ms.is_finite()
        {
            self.resolved_markers.push((span, time_ms));
        }
    }

    /// Look up a marker time retained during the build walk.
    /// Resolve a marker from the build's recorded source spans, in milliseconds.
    pub fn marker_time(&self, span: Span) -> Option<f64> {
        self.resolved_markers.iter().rev().find_map(|(candidate, time_ms)| {
            candidate.matches_source_range(span).then_some(*time_ms)
        })
    }

    /// Mount one plan value at a concrete scene time. Local actor references
    /// receive a fresh label map for this placement; caller references survive.
    pub(crate) fn mount_plan(
        &mut self,
        plan: &TimelinePlan,
        origin_ms: f64,
        parent_label: Option<&str>,
        inherited_rate: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<f64> {
        let Some(_depth) = PlanExpansionGuard::enter() else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::CallableEvaluationError,
                    DiagnosticPhase::Build,
                    format!(
                        "timeline plan expansion exceeded the maximum nesting depth of {MAX_PLAN_EXPANSION_DEPTH}"
                    ),
                )
                .with_ast_span(span),
            );
            return None;
        };
        if !origin_ms.is_finite() || !inherited_rate.is_finite() || inherited_rate <= 0.0 {
            diagnostics.push(plan_timing_error(
                "plan placement requires finite time and a positive scale",
                span,
            ));
            return None;
        }
        if (inherited_rate - 1.0).abs() > f64::EPSILON && plan_contains_audio(plan) {
            diagnostics.push(plan_timing_error(
                "audio segments cannot be stretched or fitted to a different clock rate",
                span,
            ));
            return None;
        }

        let mount_id = NEXT_MOUNT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let roots = collect_plan_actor_roots(plan);
        let labels = roots
            .iter()
            .map(|root| (root.clone(), self.fresh_plan_actor_label(mount_id, root, parent_label)))
            .collect::<HashMap<_, _>>();
        let qualified_labels = labels
            .iter()
            .map(|(source, target)| {
                let target = parent_label
                    .map(|parent| format!("{parent}.{target}"))
                    .unwrap_or_else(|| target.clone());
                (source.clone(), target)
            })
            .collect::<HashMap<_, _>>();
        let captures =
            remap_capture_values(plan.captures(), plan.id(), mount_id, &qualified_labels);
        for label in qualified_labels.values() {
            self.env.set(label, Value::ActorRef(ActorRef::mounted(mount_id, label.clone())));
        }
        let previous_component_methods = self.env.component_methods_snapshot();
        if !plan.instance_methods().is_empty() {
            let methods = remap_instance_methods(
                plan.instance_methods(),
                &qualified_labels,
                &qualified_labels,
            );
            crate::timeline::build::extend_input_methods(
                &mut self.env,
                &methods,
                plan.function_context().map(AsRef::as_ref),
            );
        }
        let previous_rate = self.plan_clock_rate;
        let previous_authored_t = self.env.has_authored_t_binding();
        let previous_source_path = self.env.source_path.clone();
        let previous_document_dir =
            self.asset_cache.document_dir().map(std::path::Path::to_path_buf);
        self.plan_clock_rate = inherited_rate;
        self.env.set_authored_t_binding(plan.has_authored_t_capture());
        if let Some(source_path) = &plan.source_id {
            self.env.set_source_path(Some(std::sync::Arc::clone(source_path)));
            std::sync::Arc::make_mut(&mut self.asset_cache).set_document_dir(source_path.parent());
        }
        self.block_scope.push(HashMap::new());
        for (name, value) in &captures {
            if let Some(scope) = self.block_scope.last_mut() {
                scope
                    .entry(name.clone())
                    .or_insert_with(|| self.env.overrides.get(name).cloned());
            }
            self.env.set(name, value.clone());
        }

        let ownership = crate::timeline::world::PlanOwnership::new(mount_id);
        self.build_plan_ownership.push(ownership);
        let local_end = self.mount_plan_operations(
            PlanPlacement {
                plan,
                mount_id,
                qualified_labels: &qualified_labels,
                origin_ms,
                parent_label,
                inherited_rate,
                span,
            },
            diagnostics,
        );
        let previous_owner = self.build_plan_ownership.pop();
        debug_assert_eq!(previous_owner, Some(ownership));

        restore_plan_scope(self);
        self.env.restore_component_methods(previous_component_methods);
        self.plan_clock_rate = previous_rate;
        self.env.set_authored_t_binding(previous_authored_t);
        self.env.set_source_path(previous_source_path);
        if plan.source_id.is_some() {
            std::sync::Arc::make_mut(&mut self.asset_cache)
                .set_document_dir(previous_document_dir.as_deref());
        }
        let mounted_extent = local_end.map(|end| end * inherited_rate);
        if let Some(end) = mounted_extent
            .map(|extent| origin_ms + extent)
            .filter(|end| end.is_finite() && *end > 0.0)
        {
            self.local_time_scope_end_ms = self.local_time_scope_end_ms.max(end.ceil() as u64);
            self.record_block_end_ms(end);
        }
        mounted_extent
    }

    /// Mark entities spawned while lowering one statement as owned by the
    /// active plan. Nested mounts set their own component first, so the outer
    /// plan only claims remaining unowned entities.
    pub(super) fn mark_new_plan_actors(&mut self, first_new_entity_index: usize) {
        let Some(owner) = self.build_plan_ownership.last().copied() else {
            return;
        };
        let end = self.world.len();
        for index in first_new_entity_index..end {
            let id = crate::timeline::EntityId(index as u32);
            if self.world.plan_ownership(id).is_some() {
                continue;
            }
            if let Some(mut entity) = self.entity_by_id_mut(id) {
                entity.set_plan_ownership(owner);
            }
        }
    }

    /// Allocate a private label in a namespace that source identifiers cannot
    /// spell, checking the final parent-qualified identity against the World.
    fn fresh_plan_actor_label(
        &self,
        mount_id: u64,
        root: &str,
        parent_label: Option<&str>,
    ) -> String {
        let mut label = format!("@animatix:plan:{mount_id}:{root}");
        let mut collision = 0u64;
        loop {
            let qualified = parent_label
                .map(|parent| format!("{parent}.{label}"))
                .unwrap_or_else(|| label.clone());
            if self.world.get_id(&qualified).is_none() {
                return label;
            }
            collision = collision.saturating_add(1);
            label = format!("@animatix:plan:{mount_id}:{collision}:{root}");
        }
    }

    /// Lower operations while the placement's captures and methods are installed.
    fn mount_plan_operations(
        &mut self,
        placement: PlanPlacement<'_>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<f64> {
        let PlanPlacement {
            plan,
            mount_id,
            qualified_labels,
            origin_ms,
            parent_label,
            inherited_rate,
            span,
        } = placement;
        let mut local_end = plan.extent().map(PlanDuration::milliseconds);
        for op in plan.ops() {
            if self.compiling_particle_clip
                && let Err(msg) = super::super::particles::validate_op(op, self)
            {
                diagnostics.push(plan_timing_error(&msg, span));
                return None;
            }
            let end = match op {
                PlanOp::Builtin(call) => {
                    let remapped = remap_builtin_call(call, plan.id(), mount_id, qualified_labels);
                    if remapped.name == "persist"
                        && remapped.args.iter().any(|(_, value)| {
                            matches!(value, Value::ActorRef(actor)
                            if !actor.is_caller()
                                || self.world.get_id(actor.label()).is_some_and(|entity| {
                                    self.world.plan_ownership(entity).is_some()
                                }))
                        })
                    {
                        diagnostics.push(plan_timing_error(
                            "persist cannot target a plan-local actor owned by a reusable plan",
                            span,
                        ));
                        continue;
                    }
                    let mounted_ms = self.lower_builtin_call(
                        &remapped,
                        origin_ms,
                        inherited_rate,
                        span,
                        diagnostics,
                    );
                    let fallback_ms = builtin_extent_ms(call);
                    let local_ms = if inherited_rate > 0.0 {
                        (mounted_ms / inherited_rate).max(fallback_ms)
                    } else {
                        fallback_ms
                    };
                    Some(local_ms)
                },
                PlanOp::Property {
                    actor,
                    property,
                    value,
                    start,
                    duration,
                    easing,
                } => {
                    let actor = remap_value(
                        &Value::ActorRef(actor.clone()),
                        plan.id(),
                        mount_id,
                        qualified_labels,
                    );
                    let Value::ActorRef(actor) = actor else {
                        diagnostics.push(plan_timing_error(
                            "property plan lost its actor reference while mounting",
                            span,
                        ));
                        continue;
                    };
                    self.lower_property_op(
                        &actor,
                        property,
                        value,
                        *start,
                        *duration,
                        *easing,
                        origin_ms,
                        inherited_rate,
                        span,
                        diagnostics,
                    );
                    Some(start.milliseconds() + duration.milliseconds())
                },
                PlanOp::Statements(body) => {
                    let remapped = remap_statements(body, qualified_labels, qualified_labels);
                    self.merge_plan_references(&remapped);
                    baseline::anchor_external_property_writes(
                        self,
                        &remapped,
                        origin_ms,
                        qualified_labels,
                        span,
                        diagnostics,
                    );
                    self.mount_statements(
                        &remapped,
                        origin_ms,
                        inherited_rate,
                        local_end,
                        parent_label,
                        diagnostics,
                    )
                },
                PlanOp::Sequence(children) => {
                    let mut local_cursor = 0.0;
                    let mut complete = true;
                    for child in children.iter() {
                        let extent = child.extent().map(PlanDuration::milliseconds);
                        self.mount_plan(
                            child,
                            origin_ms + local_cursor * inherited_rate,
                            parent_label,
                            inherited_rate,
                            span,
                            diagnostics,
                        );
                        if let Some(extent) = extent {
                            local_cursor += extent;
                        } else {
                            complete = false;
                            diagnostics.push(plan_timing_error(
                                "sequence child has no finite build-time extent",
                                span,
                            ));
                        }
                    }
                    complete.then_some(local_cursor)
                },
                PlanOp::Stagger { interval, children } => {
                    let mut end = 0.0f64;
                    for (index, child) in children.iter().enumerate() {
                        let offset = interval.milliseconds() * index as f64;
                        self.mount_plan(
                            child,
                            origin_ms + offset * inherited_rate,
                            parent_label,
                            inherited_rate,
                            span,
                            diagnostics,
                        );
                        if let Some(extent) = child.extent() {
                            end = end.max(offset + extent.milliseconds());
                        }
                    }
                    Some(end)
                },
                PlanOp::Retimed {
                    plan: child,
                    factor,
                    fit_duration,
                } => {
                    let factor = if let Some(requested) = fit_duration {
                        match child.extent() {
                            Some(extent) if extent.seconds() > 0.0 => {
                                requested.seconds() / extent.seconds()
                            },
                            _ => {
                                diagnostics.push(plan_timing_error(
                                    "fit_duration needs a child plan with a positive finite extent",
                                    span,
                                ));
                                continue;
                            },
                        }
                    } else {
                        *factor
                    };
                    self.mount_plan(
                        child,
                        origin_ms,
                        parent_label,
                        inherited_rate * factor,
                        span,
                        diagnostics,
                    );
                    child.extent().map(|extent| extent.milliseconds() * factor)
                },
            };
            if let Some(end) = end {
                local_end = Some(local_end.unwrap_or(0.0).max(end));
            }
        }

        local_end
    }

    fn mount_statements(
        &mut self,
        body: &[Stmt],
        origin_ms: f64,
        rate: f64,
        local_extent_ms: Option<f64>,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<f64> {
        self.mount_statements_from(
            body,
            origin_ms,
            rate,
            local_extent_ms,
            parent_label,
            0.0,
            diagnostics,
        )
    }

    fn merge_plan_references(&mut self, body: &[Stmt]) {
        let scan = crate::timeline::build::referenced_roots::scan_references(body);
        self.merge_reference_scan(scan);
    }

    pub(crate) fn resolve_marker_time(
        &self,
        time: &Time,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<f64> {
        let value = match time {
            Time::Expression(expr) => match evaluate_expr(expr, &self.env) {
                Ok(Value::Duration(seconds)) if seconds.is_finite() && seconds >= 0.0 => {
                    seconds_to_millis(seconds)
                },
                Ok(value) => {
                    diagnostics.push(plan_timing_error(
                        &format!("computed marker expects a non-negative Duration, got {value:?}"),
                        span,
                    ));
                    return None;
                },
                Err(error) => {
                    diagnostics
                        .push(plan_timing_error(&format!("computed marker failed: {error}"), span));
                    return None;
                },
            },
            Time::SpeechMarker { .. } | Time::SpeechWord { .. } => {
                diagnostics.push(plan_timing_error(
                    "speech markers inside reusable plans must be lowered before mounting",
                    span,
                ));
                return None;
            },
            _ => match crate::timeline::time_to_ms_at_beat(time, self.beat_duration_ms()) {
                Ok(value) => value,
                Err(error) => {
                    diagnostics.push(plan_timing_error(&error.to_string(), span));
                    return None;
                },
            },
        };
        if value.is_finite() && value >= 0.0 {
            Some(value)
        } else {
            diagnostics
                .push(plan_timing_error("plan marker must be finite and non-negative", span));
            None
        }
    }

    fn lower_property_op(
        &mut self,
        actor: &ActorRef,
        property: &str,
        value: &Value,
        start: PlanDuration,
        duration: PlanDuration,
        easing: Option<crate::easing::Easing>,
        origin_ms: f64,
        rate: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(value) = crate::timeline::value_parser::value_to_expr(value) else {
            diagnostics.push(plan_timing_error(
                &format!(
                    "property plan value for '{property}' cannot be lowered to the property backend"
                ),
                span,
            ));
            return;
        };
        let target = [TargetSegment::Static(actor.label().to_string())];
        self.process_assignment_statement(
            &target,
            property,
            crate::ast::AssignOp::Set,
            &value,
            &[
                Modifier {
                    name: Some("delay".into()),
                    value: Expr::Duration(start.seconds() * rate),
                },
                Modifier {
                    name: None,
                    value: Expr::Duration(duration.seconds() * rate),
                },
            ],
            easing,
            origin_ms,
            span,
            diagnostics,
        );
    }

    fn lower_builtin_call(
        &mut self,
        call: &BoundBuiltinCall,
        time_ms: f64,
        rate: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> f64 {
        let Some(mut action) = builtin_invocation(call, rate, diagnostics, span) else {
            return 0.0;
        };
        if self.compiling_particle_clip
            && action.targets.iter().any(|target| self.world.get_id(target).is_none())
        {
            diagnostics.push(plan_timing_error(
                "particle_animation actions require component-local targets",
                span,
            ));
            return 0.0;
        }
        let targets_plan_owned = action.targets.iter().any(|label| {
            self.world
                .get_id(label)
                .is_some_and(|entity| self.world.plan_ownership(entity).is_some())
        });
        if action.verb == "persist"
            && (targets_plan_owned
                || call.args.iter().any(|(_, value)| contains_private_actor(value)))
        {
            diagnostics
                .push(plan_timing_error("plan-local actors cannot escape through `persist`", span));
            return 0.0;
        }
        let descriptor = animatix_core::builtins::callable::callable(&action.verb);
        if let Some(signature) = descriptor {
            crate::timeline::actions::apply_action_timing_defaults(self, &mut action, signature);
        }
        let timing = parse_timing_modifiers(
            &action.modifiers,
            ModifierHost::Action,
            Some(&action.verb),
            diagnostics,
        );
        let duration_ms = timing.duration_ms as u64;
        let category = match descriptor.map(|entry| entry.category.as_str()) {
            Some("Entrance") => ActionCategory::Entrance,
            Some("Exit") => ActionCategory::Exit,
            Some("Effects") => ActionCategory::Effect,
            Some("Reorder") => ActionCategory::Reorder,
            Some("Reveal") => ActionCategory::Reveal,
            _ => ActionCategory::Motion,
        };
        for target in &action.targets {
            self.action_events.push(ActionEvent {
                verb: action.verb.clone(),
                targets: vec![target.clone()],
                start_time_ms: time_ms.max(0.0) as u64,
                duration_ms,
                easing: timing.easing,
                category,
            });
        }
        crate::timeline::actions::process_action(&action, time_ms, self, diagnostics, span);
        timing.delay_ms + timing.duration_ms
    }
}

/// Auto-lift a user-defined timeline function over a list bound to its first
/// `Actor` parameter.
///
/// A timeline function (no return annotation, or `-> Timeline`) whose first
/// parameter is a single `Actor` runs once per list element when it receives a
/// list. Declaring the parameter as `List<Actor>` opts out and passes the list
/// through unchanged; so does any non-timeline function.
///
/// Returns `None` when the call is not a lift, so the ordinary call path keeps
/// its semantics.
pub(crate) fn auto_lift_timeline_fn(
    name: &str,
    params: &[crate::ast::ParamDef],
    return_type: Option<&crate::ast::TypeAnnotation>,
    body: &[Stmt],
    bound: &[Option<Value>],
    caller_env: &Environment,
    function_context: Option<&std::sync::Arc<crate::module::FunctionContext>>,
    definition_path: Option<&std::path::Path>,
    component_scope: Option<&std::sync::Arc<crate::timeline::env::ComponentMethodScope>>,
    points: Option<crate::timeline::modifiers::GeometryLookup<'_>>,
) -> Result<Option<Value>, EvalError> {
    let Some(targets) = actor_lift_targets(name, params, return_type, bound)? else {
        return Ok(None);
    };
    if targets.is_empty() {
        return Ok(Some(Value::TimelinePlan(std::sync::Arc::new(TimelinePlan::from_ops(
            Vec::new(),
        )))));
    }
    let mut children = Vec::with_capacity(targets.len());
    for target in &targets {
        let mut per_target = bound.to_vec();
        per_target[0] = Some(Value::ActorRef(target.clone()));
        let value = crate::timeline::fn_eval::evaluate_user_fn_body(
            name,
            params,
            body,
            per_target,
            caller_env,
            function_context,
            definition_path,
            component_scope,
            points,
        )?;
        let Value::TimelinePlan(plan) = value else {
            return Err(EvalError::TypeMismatch(format!(
                "auto-lifted timeline function '{name}' must return a timeline, got {value:?}"
            )));
        };
        children.push(plan);
    }
    // Parallel composition reuses the stagger primitive with a zero interval:
    // every child mounts at the same local offset and `infer_ops_extent` /
    // `mount_plan_operations` report the maximum child extent.
    let plan = TimelinePlan::from_ops(vec![PlanOp::Stagger {
        interval: PlanDuration::default(),
        children: children.into(),
    }]);
    Ok(Some(Value::TimelinePlan(std::sync::Arc::new(plan))))
}

/// Whether this call lifts, and the actor targets it would run for.
fn actor_lift_targets(
    name: &str,
    params: &[crate::ast::ParamDef],
    return_type: Option<&crate::ast::TypeAnnotation>,
    bound: &[Option<Value>],
) -> Result<Option<Vec<ActorRef>>, EvalError> {
    let Some(first) = params.first() else {
        return Ok(None);
    };
    let returns_timeline = match return_type {
        None => true,
        Some(annotation) => {
            crate::timeline::callable::type_annotation_to_callable(annotation)
                == animatix_core::callable::CallableType::Timeline
        },
    };
    if !returns_timeline {
        return Ok(None);
    }
    let Some(declared) = &first.param_type else {
        return Ok(None);
    };
    if crate::timeline::callable::type_annotation_to_callable(declared)
        != animatix_core::callable::CallableType::Actor
    {
        return Ok(None);
    }
    let Some(Some(Value::List(items))) = bound.first() else {
        return Ok(None);
    };
    let subject = format!("auto-lifted target of '{name}'");
    let mut targets = Vec::with_capacity(items.len());
    for item in items.iter() {
        let value = crate::timeline::callable::coerce_value(
            &animatix_core::callable::CallableType::Actor,
            item.clone(),
            &subject,
        )?;
        let Value::ActorRef(actor) = value else {
            return Err(EvalError::TypeMismatch(format!(
                "{subject} expects an actor reference, got {value:?}"
            )));
        };
        targets.push(actor);
    }
    Ok(Some(targets))
}

#[cfg(test)]
mod ownership_tests;
