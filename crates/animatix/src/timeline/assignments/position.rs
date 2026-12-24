//! Compound `position` / `offset` assignment steps.
//!
//! Split out of the assignment entry point so it stays a phase dispatcher;
//! the execution order is unchanged.

use super::*;

impl Timeline {
    /// `position` / `at` — resolve the compound position binding and key both
    /// the position track and the binding track.
    pub(super) fn assign_position(
        &mut self,
        plan: &AssignmentPlan,
        value: &crate::timeline::Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let default_pos = [0.0, 0.0];
        let default_binding = PositionBinding::Absolute;
        if plan.op.is_compound() {
            let geometry =
                std::sync::Arc::make_mut(&mut self.world).geometry.get_mut(plan.track_id);
            let binding = geometry.position_binding.get(plan.t_start_ms, default_binding);
            if !matches!(binding, PositionBinding::Absolute) {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidCompoundAssignment,
                        DiagnosticPhase::Build,
                        format!(
                            "`at {op}` requires an absolute position, but '{}' uses a relative position binding",
                            plan.subject,
                            op = plan.op
                        ),
                    )
                    .with_subject(&plan.subject),
                );
                return;
            }
            let Some(rhs) = evaluate_expr_with_lookup_diagnostic(
                value,
                &plan.eval_env,
                diagnostics,
                &plan.subject,
            ) else {
                return;
            };
            let start_pos =
                track_value_at_or_before(geometry.position.as_ref(), plan.t_start_ms, default_pos);
            let base = Value::Vec2([f64::from(start_pos[0]), f64::from(start_pos[1])]);
            let new_pos =
                match crate::timeline::compound_assign::apply_compound_assign(plan.op, &base, &rhs)
                {
                    Ok(Value::Vec2(v)) => [v[0] as f32, v[1] as f32],
                    Ok(other) => {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::InvalidCompoundAssignment,
                                DiagnosticPhase::Build,
                                format!(
                                    "`at {op}` expects a Vec2 result, got {other:?}",
                                    op = plan.op
                                ),
                            )
                            .with_subject(&plan.subject),
                        );
                        return;
                    },
                    Err(message) => {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::InvalidCompoundAssignment,
                                DiagnosticPhase::Build,
                                message,
                            )
                            .with_subject(&plan.subject),
                        );
                        return;
                    },
                };
            mark_track_manual_position(geometry, plan.t_start_ms);
            if plan.yoyo {
                write_yoyo_track(
                    &mut geometry.position,
                    default_pos,
                    start_pos,
                    new_pos,
                    plan.t_start_ms,
                    plan.t_end_ms,
                    plan.easing,
                    plan.hold_ms,
                );
                return;
            }
            if plan.duration_ms > 0.0 {
                geometry.position.ensure(default_pos).add_keyframe(
                    plan.t_start_ms,
                    start_pos,
                    Easing::Linear,
                );
            } else if plan.instant_delayed {
                preserve_instant_delayed_value(&mut geometry.position, plan.t_start_ms);
            }
            geometry
                .position
                .ensure(default_pos)
                .add_keyframe(plan.t_end_ms, new_pos, plan.easing);
            return;
        }
        let geometry = std::sync::Arc::make_mut(&mut self.world).geometry.get_mut(plan.track_id);
        let base_pos =
            track_value_at_or_before(geometry.position.as_ref(), plan.t_start_ms, default_pos);
        let base_binding = geometry.position_binding.get(plan.t_start_ms, default_binding);
        let target_pos = if let Some((binding, position)) =
            resolve_position_binding_with_lookup_diagnostic(
                Some(value),
                None,
                None,
                &plan.eval_env,
                diagnostics,
                &plan.subject,
            ) {
            preserve_discrete_position_state_before(geometry, plan.t_start_ms);
            if plan.instant_delayed {
                preserve_instant_delayed_value(&mut geometry.position, plan.t_start_ms);
            }
            mark_track_manual_position(geometry, plan.t_start_ms);
            if plan.yoyo {
                write_yoyo_track(
                    &mut geometry.position_binding,
                    default_binding,
                    base_binding,
                    binding,
                    plan.t_start_ms,
                    plan.t_end_ms,
                    plan.easing,
                    plan.hold_ms,
                );
            } else if plan.duration_ms > 0.0 {
                let start_binding = geometry.position_binding.get(plan.t_start_ms, default_binding);
                geometry.position_binding.ensure(default_binding).add_keyframe(
                    plan.t_start_ms,
                    start_binding,
                    Easing::Linear,
                );
                geometry.position_binding.ensure(default_binding).add_keyframe(
                    plan.t_end_ms,
                    binding,
                    plan.easing,
                );
            } else {
                set_track_position_binding(geometry, plan.t_start_ms, binding);
            }
            position.unwrap_or_else(|| geometry.position.last(default_pos))
        } else {
            geometry.position.last(default_pos)
        };
        if plan.yoyo {
            write_yoyo_track(
                &mut geometry.position,
                default_pos,
                base_pos,
                target_pos,
                plan.t_start_ms,
                plan.t_end_ms,
                plan.easing,
                plan.hold_ms,
            );
            return;
        }
        if plan.duration_ms > 0.0 {
            let start_val = geometry.position.get(plan.t_start_ms, default_pos);
            geometry.position.ensure(default_pos).add_keyframe(
                plan.t_start_ms,
                start_val,
                Easing::Linear,
            );
        } else if plan.instant_delayed {
            preserve_instant_delayed_value(&mut geometry.position, plan.t_start_ms);
        }
        geometry
            .position
            .ensure(default_pos)
            .add_keyframe(plan.t_end_ms, target_pos, plan.easing);
    }

    /// `offset` — rewrite the offset component of the *current* position
    /// binding, keeping the anchor or percentage base it hangs off. An offset
    /// only exists relative to an anchor/percent base, so on an absolute or
    /// container-default binding it is ignored with the same `IgnoredOffset`
    /// warning the declaration path uses.
    pub(super) fn assign_offset(
        &mut self,
        plan: &AssignmentPlan,
        value: &crate::timeline::Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(new_offset) = parse_numeric_vec2_with_lookup_diagnostic(
            value,
            &plan.eval_env,
            diagnostics,
            &plan.subject,
        ) else {
            return;
        };
        if let Some(prev) = self
            .pending_relative_bindings
            .iter()
            .rev()
            .find(|p| p.owner_label == plan.target_key)
            .cloned()
        {
            self.pending_relative_bindings.push(
                crate::timeline::relative_layout::PendingRelativeBinding {
                    owner_label: plan.target_key.clone(),
                    target_label: prev.target_label,
                    edge: prev.edge,
                    gap: prev.gap,
                    offset: new_offset,
                    t_start_ms: plan.t_start_ms,
                    t_end_ms: plan.t_end_ms,
                    easing: plan.easing,
                    is_assignment: true,
                    subject: plan.subject.clone(),
                    span: None,
                },
            );
            return;
        }
        let default_binding = PositionBinding::Absolute;
        let geometry = std::sync::Arc::make_mut(&mut self.world).geometry.get_mut(plan.track_id);
        let current = geometry.position_binding.get(plan.t_start_ms, default_binding);
        let rebased = match current {
            PositionBinding::SceneAnchor { anchor, .. } => PositionBinding::SceneAnchor {
                anchor,
                offset: new_offset,
            },
            PositionBinding::ScenePercent { x, y, .. } => PositionBinding::ScenePercent {
                x,
                y,
                offset: new_offset,
            },
            PositionBinding::AxisPercent {
                x_pct,
                x_px,
                y_pct,
                y_px,
                ..
            } => PositionBinding::AxisPercent {
                x_pct,
                x_px,
                y_pct,
                y_px,
                offset: new_offset,
            },
            PositionBinding::RelativeTo {
                target, edge, gap, ..
            } => PositionBinding::RelativeTo {
                target,
                edge,
                gap,
                offset: new_offset,
            },
            PositionBinding::Absolute
            | PositionBinding::ContainerDefault { .. }
            | PositionBinding::ContainerPercent { .. } => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::IgnoredOffset,
                        DiagnosticPhase::Build,
                        format!(
                            "`offset` has no effect on '{}' without `at`/`anchor`; the value is ignored.",
                            plan.subject
                        ),
                    )
                    .with_subject(&plan.subject),
                );
                return;
            },
        };
        mark_track_manual_position(geometry, plan.t_start_ms);
        if plan.yoyo {
            write_yoyo_track(
                &mut geometry.position_binding,
                default_binding,
                current,
                rebased,
                plan.t_start_ms,
                plan.t_end_ms,
                plan.easing,
                plan.hold_ms,
            );
        } else if plan.duration_ms > 0.0 {
            let start_binding = geometry.position_binding.get(plan.t_start_ms, default_binding);
            geometry.position_binding.ensure(default_binding).add_keyframe(
                plan.t_start_ms,
                start_binding,
                Easing::Linear,
            );
            geometry.position_binding.ensure(default_binding).add_keyframe(
                plan.t_end_ms,
                rebased,
                plan.easing,
            );
        } else {
            preserve_discrete_position_state_before(geometry, plan.t_start_ms);
            set_track_position_binding(geometry, plan.t_start_ms, rebased);
        }
    }
}
