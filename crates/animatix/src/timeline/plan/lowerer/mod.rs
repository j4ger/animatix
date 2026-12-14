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
mod direct;
mod extent;
mod helpers;
mod lift;
mod ops;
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
pub(crate) use lift::auto_lift_timeline_fn;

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
}

#[cfg(test)]
mod ownership_tests;
