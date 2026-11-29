use super::registry::{BuiltinAction, CallableDescriptor};
use crate::ast::Expr;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::actions::BuiltinInvocation;
use crate::timeline::{Easing, Timeline};

/// Swaps the layout positions of two children in their parent container.
pub struct Swap;
/// Reorders all children of a container to a specified sequence.
pub struct Reorder;

impl BuiltinAction for Swap {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::Swap.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if action.targets.len() != 2 {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidModifierValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Swap action requires exactly 2 targets, got {}.",
                        action.targets.len()
                    ),
                )
                .with_subject(format!(
                    "{} {}",
                    action.verb,
                    action.targets.join(", ")
                )),
            );
            return;
        }

        // Resolve paths such as `row.b0` and `bars.bar__0`; container actions skip group expansion.
        let resolved: Vec<String> = action
            .targets
            .iter()
            .map(|target| {
                super::resolve_action_target(timeline, target).unwrap_or_else(|| target.to_string())
            })
            .collect();
        let child_a = &resolved[0];
        let child_b = &resolved[1];

        for target in &resolved {
            if !timeline.world.tracks.contains_key(target) {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::UnsupportedActionTarget,
                        DiagnosticPhase::Build,
                        format!("Swap action target '{}' is not declared.", target),
                    )
                    .with_subject(target),
                );
                return;
            }
        }

        let parent = match timeline.find_common_parent(child_a, child_b) {
            Some(p) => p,
            None => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::UnsupportedActionTarget,
                        DiagnosticPhase::Build,
                        format!(
                            "Swap targets '{}' and '{}' do not share a common parent container.",
                            child_a, child_b
                        ),
                    )
                    .with_subject(format!("{} {}, {}", action.verb, child_a, child_b)),
                );
                return;
            },
        };

        let timing = super::ActionTiming::parse(action, time_ms, diagnostics);
        let easing = timing.easing;

        let t_start_ms = timing.t_start_ms;
        let t_end_ms = timing.t_end_ms;

        // A later existing key means a swap is still in flight. Its exact end
        // is safe, allowing back-to-back swaps in `step` loops.
        if let Some(component) = timeline.child_order(&parent)
            && let Some((&pending_time, _)) =
                component.track.keyframes.next_keyframe(t_start_ms + 1)
        {
            diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::ConflictingModifierKey,
                        DiagnosticPhase::Build,
                        format!(
                            "Swap action on '{}' overlaps with a pending swap that completes at {}ms. Swaps on the same container must not overlap in time.",
                            parent, pending_time
                        ),
                    )
                    .with_subject(format!("{} {}, {}", action.verb, child_a, child_b)),
                );
            return;
        }

        // Store entity IDs even though the authored targets are labels.
        let current_order = timeline.get_child_order_ids(&parent, t_start_ms);
        let child_a_id = timeline.get_entity_id(child_a).expect("verified above");
        let child_b_id = timeline.get_entity_id(child_b).expect("verified above");

        let idx_a = match current_order.iter().position(|id| *id == child_a_id) {
            Some(i) => i,
            None => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::UnsupportedActionTarget,
                        DiagnosticPhase::Build,
                        format!(
                            "Swap target '{}' is not a layout-managed child of container '{}'.",
                            child_a, parent
                        ),
                    )
                    .with_subject(child_a),
                );
                return;
            },
        };

        let idx_b = match current_order.iter().position(|id| *id == child_b_id) {
            Some(i) => i,
            None => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::UnsupportedActionTarget,
                        DiagnosticPhase::Build,
                        format!(
                            "Swap target '{}' is not a layout-managed child of container '{}'.",
                            child_b, parent
                        ),
                    )
                    .with_subject(child_b),
                );
                return;
            },
        };

        let mut new_order = current_order.clone();
        new_order.swap(idx_a, idx_b);

        // Hold the prior order until the swap starts.
        let mut track = timeline
            .child_order(&parent)
            .map(|component| component.track.clone())
            .unwrap_or_else(|| crate::timeline::PropertyTrack::new(current_order.clone()));
        track.add_keyframe(t_start_ms, current_order, Easing::Linear);
        track.add_keyframe(t_end_ms, new_order, easing);

        timeline.set_child_order_track(&parent, track);
    }
}

impl BuiltinAction for Reorder {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::Reorder.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if action.targets.len() != 1 {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidModifierValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Reorder action requires exactly 1 target (the container), got {}.",
                        action.targets.len()
                    ),
                )
                .with_subject(format!(
                    "{} {}",
                    action.verb,
                    action.targets.join(", ")
                )),
            );
            return;
        }

        let container = &action.targets[0];

        if !timeline.world.tracks.contains_key(container) {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::UnsupportedActionTarget,
                    DiagnosticPhase::Build,
                    format!("Reorder action target '{}' is not declared.", container),
                )
                .with_subject(container),
            );
            return;
        }

        let mut order_expr: Option<&Expr> = None;
        for modifier in &action.modifiers {
            if modifier.name.as_deref() == Some("order") {
                order_expr = Some(&modifier.value);
                break;
            }
        }

        let new_order = match order_expr {
            Some(Expr::List(items)) => {
                let mut labels = Vec::new();
                for item in items {
                    match item {
                        Expr::Ident(label) | Expr::Str(label) => labels.push(label.clone()),
                        _ => {
                            diagnostics.push(
                                Diagnostic::warning(
                                    DiagnosticCode::InvalidModifierValue,
                                    DiagnosticPhase::Build,
                                    "Reorder 'order' modifier must be a list of identifier labels (e.g. (c, b, a))."
                                        .to_string(),
                                )
                                .with_subject(format!("{} {}", action.verb, container)),
                            );
                            return;
                        },
                    }
                }
                labels
            },
            _ => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidModifierValue,
                        DiagnosticPhase::Build,
                        "Reorder action requires an 'order' modifier with a list of labels (e.g. [order: (c, b, a)])."
                            .to_string(),
                    )
                    .with_subject(format!("{} {}", action.verb, container)),
                );
                return;
            },
        };

        // Validate labels for diagnostics; store the resulting IDs.
        let current_order = timeline.get_child_order(container, time_ms as u64);
        let current_order_ids = timeline.get_child_order_ids(container, time_ms as u64);

        let current_set: std::collections::HashSet<_> = current_order.iter().collect();
        let new_set: std::collections::HashSet<_> = new_order.iter().collect();

        if current_set != new_set {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidModifierValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Reorder 'order' must contain exactly the same children as the container '{}'. Expected {:?}, got {:?}.",
                        container, current_order, new_order
                    ),
                )
                .with_subject(format!("{} {}", action.verb, container)),
            );
            return;
        }

        // The validated labels came from live IDs, so all resolve back.
        let new_order_ids: Vec<crate::timeline::EntityId> =
            new_order.iter().filter_map(|label| timeline.get_entity_id(label)).collect();

        let timing = super::ActionTiming::parse_excluding(action, &["order"], time_ms, diagnostics);
        let easing = timing.easing;

        let t_start_ms = timing.t_start_ms;
        let t_end_ms = timing.t_end_ms;

        // Use the same exact-end boundary as swap.
        if let Some(component) = timeline.child_order(container)
            && let Some((&pending_time, _)) = component.track.keyframes.next_keyframe(t_start_ms)
        {
            diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::ConflictingModifierKey,
                        DiagnosticPhase::Build,
                        format!(
                            "Reorder action on '{}' overlaps with a pending reorder that completes at {}ms. Reorders on the same container must not overlap in time.",
                            container, pending_time
                        ),
                    )
                    .with_subject(format!("{} {}", action.verb, container)),
                );
            return;
        }

        // Hold the prior order until the reorder starts.
        let mut track = timeline
            .child_order(container)
            .map(|component| component.track.clone())
            .unwrap_or_else(|| crate::timeline::PropertyTrack::new(current_order_ids.clone()));
        track.add_keyframe(t_start_ms, current_order_ids, Easing::Linear);
        track.add_keyframe(t_end_ms, new_order_ids, easing);

        timeline.set_child_order_track(container, track);
    }
}
