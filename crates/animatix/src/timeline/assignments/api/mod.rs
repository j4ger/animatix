//! Assignment statement execution: the per-property dispatch that turns a
//! resolved [`AssignmentPlan`] into component writes.

use super::*;
use crate::ast::{Expr, Modifier};

mod dispatch;
mod resolve;

impl Timeline {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::timeline) fn process_assignment_statement(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        op: crate::ast::AssignOp,
        value: &Expr,
        modifiers: &[Modifier],
        explicit_easing: Option<Easing>,
        time_ms: f64,
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if target.iter().any(TargetSegment::is_broadcast) {
            return self.process_broadcast_assignment(
                target,
                property,
                op,
                value,
                modifiers,
                explicit_easing,
                time_ms,
                span,
                diagnostics,
            );
        }
        if self.reject_unassignable_target(target, property, span, diagnostics) {
            return;
        }
        // Resolve the target, timing and the special-case dispatch
        // (effect/scene, variable/camera) that must precede track resolution.
        let Some(plan) = self.prepare_assignment(
            target,
            property,
            op,
            value,
            modifiers,
            explicit_easing,
            time_ms,
            span,
            diagnostics,
        ) else {
            return;
        };
        let property = plan.property.as_str();

        // A `yoyo` written on a discrete property cannot show a round trip.
        // Reject an explicit request; an inherited block-header `yoyo` is
        // dropped silently by the write paths so the assignment still runs.
        if plan.yoyo
            && plan.yoyo_authored
            && lookup_property(property)
                .is_some_and(|schema| !schema.value_type.is_interpolatable())
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidModifierValue,
                    DiagnosticPhase::Build,
                    format!(
                        "`yoyo` is only supported on continuously interpolatable property assignments and variable tracks; '{}' is not interpolatable.",
                        plan.subject
                    ),
                )
                .with_subject(&plan.subject)
                .with_ast_span(span),
            );
            return;
        }

        if plan.actor_type == "Snapshot" && matches!(property, "source" | "relative_to") {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Snapshot {property} is fixed at declaration"),
                )
                .with_subject(&plan.subject)
                .with_ast_span(span),
            );
            return;
        }
        if property == "hidden_stroke"
            && matches!(plan.actor_type.as_str(), "Line" | "Arrow" | "PlotCurve")
            && self.has_authored_space_ancestor(
                self.world
                    .hierarchy(plan.track_id)
                    .parent
                    .and_then(|parent| self.world.label(parent)),
            )
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    "hidden_stroke requires Space3D order:\"depth\"",
                )
                .with_subject(&plan.subject)
                .with_ast_span(span),
            );
            return;
        }

        if self.write_spatial_assignment(
            plan.track_id,
            property,
            plan.op,
            value,
            &plan.eval_env,
            plan.t_start_ms,
            plan.t_end_ms,
            plan.easing,
            plan.yoyo,
            plan.hold_ms,
            plan.func_blend_mode,
            &plan.subject,
            span,
            diagnostics,
        ) {
            return;
        }
        if plan.actor_type == "Emitter"
            && crate::timeline::particles::set_rate(
                self,
                plan.track_id,
                property,
                value,
                &plan.eval_env,
                plan.t_start_ms,
                plan.t_end_ms,
                plan.easing,
                diagnostics,
            )
        {
            return;
        }

        if plan.actor_type == "Video" && crate::timeline::video::is_clip_property(property) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::VideoClipFailure,
                    DiagnosticPhase::Build,
                    format!("Video.{property} is set at declaration time"),
                )
                .with_subject(&plan.subject)
                .with_ast_span(span),
            );
            return;
        }

        // Position/offset/relative-layout need compound-binding handling, then
        // the actor's primitive gets first refusal on the property, and the
        // registry engine handles everything else.
        if matches!(property, "position" | "at") {
            self.assign_position(&plan, value, diagnostics);
            return;
        }
        if let Some(edge) = crate::timeline::RelativeEdge::from_prop_name(property) {
            self.assign_relative_position(&plan, edge, value, span, diagnostics);
            return;
        }
        if property == "offset" {
            self.assign_offset(&plan, value, diagnostics);
            return;
        }
        if property == "gap" && self.assign_relative_gap(&plan, value, diagnostics) {
            return;
        }
        if matches!(
            plan.caps.shape,
            Some(crate::timeline::ShapeKind::Line | crate::timeline::ShapeKind::Arrow)
        ) && let Some(id) = self.world.get_id(&plan.target_key)
            && self.write_line_endpoint(
                id,
                property,
                value,
                &plan.eval_env,
                plan.t_start_ms,
                plan.t_end_ms,
                plan.easing,
                diagnostics,
                &plan.subject,
            )
        {
            return;
        }
        if self.assign_primitive(&plan, property, value, diagnostics) {
            return;
        }
        self.assign_generic(&plan, property, value, diagnostics);
    }

    /// Reject an assignment target that can never be written: an empty path or
    /// a read-only `FluentResources` bundle. `true` when the statement is
    /// already resolved (rejected) and the caller must return.
    fn reject_unassignable_target(
        &self,
        target: &[TargetSegment],
        property: &str,
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        if target.is_empty() {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidAssignmentTarget,
                DiagnosticPhase::Build,
                format!("Assignment '{property} = ...' must include an actor label.",),
            ));
            return true;
        }
        if let Some(label) = target[0].as_static_str()
            && matches!(self.env.get(label), Some(Value::FluentResources(_)))
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    format!("FluentResources '{label}' is read-only"),
                )
                .with_ast_span(span)
                .with_subject(label),
            );
            return true;
        }
        false
    }
}
