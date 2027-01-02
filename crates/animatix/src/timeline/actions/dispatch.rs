//! Built-in action registry and execution.

use super::targets::lift_container_and_intermediate_containers;
use super::*;

/// Static identity of every built-in action.
///
/// Built-ins are unit structs implementing [`BuiltinAction`]. Keeping their
/// identities in an enum makes the registry a `match` over a `'static` table
/// instead of constructing a `Vec<Box<dyn BuiltinAction>>` for every lookup.
/// `ALL` preserves the historical registry order used by
/// [`super::get_action_signatures`].
use animatix_core::builtins::callable::TimelineBuiltin as BuiltinActionKind;

impl BuiltinAction for BuiltinActionKind {
    fn signature(&self) -> CallableDescriptor {
        self.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        match self {
            Self::FadeIn => FadeIn.execute(action, time_ms, timeline, diagnostics),
            Self::WipeIn => WipeIn.execute(action, time_ms, timeline, diagnostics),
            Self::Move => Move.execute(action, time_ms, timeline, diagnostics),
            Self::Shift => Shift.execute(action, time_ms, timeline, diagnostics),
            Self::Rotate => Rotate.execute(action, time_ms, timeline, diagnostics),
            Self::Scale => Scale.execute(action, time_ms, timeline, diagnostics),
            Self::DrawIn => DrawIn.execute(action, time_ms, timeline, diagnostics),
            Self::RevealIn => RevealIn.execute(action, time_ms, timeline, diagnostics),
            Self::DrawOut => DrawOut.execute(action, time_ms, timeline, diagnostics),
            Self::FadeOut => FadeOut.execute(action, time_ms, timeline, diagnostics),
            Self::Persist => Persist.execute(action, time_ms, timeline, diagnostics),
            Self::Remove => Remove.execute(action, time_ms, timeline, diagnostics),
            Self::WipeOut => WipeOut.execute(action, time_ms, timeline, diagnostics),
            Self::RevealOut => RevealOut.execute(action, time_ms, timeline, diagnostics),
            Self::Shake => Shake.execute(action, time_ms, timeline, diagnostics),
            Self::Pulse => Pulse.execute(action, time_ms, timeline, diagnostics),
            Self::Bounce => Bounce.execute(action, time_ms, timeline, diagnostics),
            Self::SettleIn => SettleIn.execute(action, time_ms, timeline, diagnostics),
            Self::PopIn => PopIn.execute(action, time_ms, timeline, diagnostics),
            Self::GrowIn => GrowIn.execute(action, time_ms, timeline, diagnostics),
            Self::ShrinkOut => ShrinkOut.execute(action, time_ms, timeline, diagnostics),
            Self::Exit => Exit.execute(action, time_ms, timeline, diagnostics),
            Self::Clear => Clear.execute(action, time_ms, timeline, diagnostics),
            Self::Highlight => Highlight.execute(action, time_ms, timeline, diagnostics),
            Self::Unhighlight => Unhighlight.execute(action, time_ms, timeline, diagnostics),
            Self::Swap => Swap.execute(action, time_ms, timeline, diagnostics),
            Self::Reorder => Reorder.execute(action, time_ms, timeline, diagnostics),
            Self::Burst | Self::EmitPulse => {
                crate::timeline::particles::emit(action, time_ms, timeline, diagnostics)
            },
            Self::Capture => {
                crate::timeline::snapshot::capture(action, time_ms, timeline, diagnostics)
            },
            Self::Handoff => handoff::queue(action, time_ms, timeline, diagnostics),
        }
    }
}

/// Merge active keyframe-block timing defaults and `config { ease }` into an
/// action invocation before validation and execution.
pub(crate) fn apply_action_timing_defaults(
    timeline: &Timeline,
    action: &mut BuiltinInvocation,
    signature: &CallableDescriptor,
) {
    if matches!(action.verb.as_str(), "persist" | "burst" | "emit_pulse" | "capture")
        || (action.verb == "remove"
            && action.targets.len() == 1
            && action.targets[0] == crate::timeline::camera::CAMERA_TARGET)
        || !signature.params.iter().any(|p| p.name == "duration")
    {
        return;
    }

    let mut has_duration = false;
    let mut has_delay = false;
    let mut has_ease = false;
    let mut authored_duration_ms = None;
    for modifier in &action.modifiers {
        match modifier.name.as_deref() {
            Some("duration") => {
                has_duration = true;
                authored_duration_ms =
                    crate::timeline::timing::duration_expr_to_ms(&modifier.value);
            },
            Some("delay") => has_delay = true,
            Some("ease") => has_ease = true,
            None => {
                if let Some(ms) = crate::timeline::timing::duration_expr_to_ms(&modifier.value) {
                    has_duration = true;
                    authored_duration_ms = Some(ms);
                } else if crate::easing::parse_easing_expr(&modifier.value).is_some() {
                    has_ease = true;
                }
            },
            _ => {},
        }
    }

    let block_defaults = timeline.active_block_timing;
    if !has_duration && let Some(dur_ms) = block_defaults.and_then(|d| d.duration_ms) {
        action.modifiers.push(crate::ast::Modifier {
            name: Some("duration".to_string()),
            value: crate::ast::Expr::Duration(dur_ms / 1000.0),
        });
    }
    if !has_delay && let Some(delay_ms) = block_defaults.and_then(|d| d.delay_ms) {
        action.modifiers.push(crate::ast::Modifier {
            name: Some("delay".to_string()),
            value: crate::ast::Expr::Duration(delay_ms / 1000.0),
        });
    }

    let effective_duration_ms = authored_duration_ms
        .or_else(|| block_defaults.and_then(|d| d.duration_ms))
        .unwrap_or(0.0);
    let explicit_scene_easing =
        timeline.style_preset.explicit_ease.then_some(timeline.default_easing).flatten();
    if !has_ease
        && effective_duration_ms > 0.0
        && let Some(easing) = block_defaults.and_then(|d| d.easing).or(explicit_scene_easing)
    {
        action.modifiers.push(crate::ast::Modifier {
            name: Some("ease".to_string()),
            value: crate::timeline::easing_to_expr(easing),
        });
    }
}

pub(super) fn execute_action<H: BuiltinAction + ?Sized>(
    action: &BuiltinInvocation,
    time_ms: f64,
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
    handler: &H,
) {
    let mut targets = action.targets.clone();
    if let Some(kind) = BuiltinActionKind::from_name(&action.verb) {
        use animatix_core::actor_query::{Operation, Restriction, Support};
        targets.retain(|target| {
            let Some(id) = super::resolve_action_target(timeline, target)
                .and_then(|label| timeline.world.get_id(&label))
            else {
                return true;
            };
            let Support::Denied(Restriction::Spatial(reason)) =
                timeline.world.supports(id, Operation::Action(kind))
            else {
                return true;
            };
            diagnostics.push(
                Diagnostic::error(
                    crate::diagnostics::DiagnosticCode::UnsupportedActionTarget,
                    crate::diagnostics::DiagnosticPhase::Build,
                    format!(
                        "Function '{}' does not support target '{}': {reason}",
                        action.verb, target
                    ),
                )
                .with_subject(format!("{} {}", action.verb, target))
                .with_byte_span(action.byte_span),
            );
            false
        });
    }

    let expanded_targets = expand_group_targets(timeline, &targets, &action.verb);
    if expanded_targets != targets {
        debug!(
            "Expanded group targets for '{}': {:?} -> {:?}",
            action.verb, targets, expanded_targets
        );
    }
    let mut expanded_action = action.clone();
    expanded_action.targets = expanded_targets;
    let signature = handler.signature();
    apply_action_timing_defaults(timeline, &mut expanded_action, &signature);
    validate_action_modifiers(&expanded_action, &signature, diagnostics);
    handler.execute(&expanded_action, time_ms, timeline, diagnostics);

    let resolved_timing = super::ActionTiming::parse(&expanded_action, time_ms, &mut Vec::new());
    if resolved_timing.duration_ms > 0.0 || resolved_timing.delay_ms > 0.0 {
        timeline
            .record_block_end_ms(time_ms + resolved_timing.delay_ms + resolved_timing.duration_ms);
    }

    if signature.category == "Entrance" {
        use crate::timeline::property_track::TrackAccessor;
        let t_start_ms = resolved_timing.t_start_ms;
        let t_end_ms = resolved_timing.t_end_ms;
        let easing = resolved_timing.easing;

        for orig_target in &targets {
            lift_container_and_intermediate_containers(
                timeline,
                orig_target,
                &expanded_action.targets,
                t_start_ms,
                t_end_ms,
                easing,
            );
        }

        // Warn when an entrance targets an actor whose opacity remains 0.0
        // after entrance (e.g. an unlifted opacity track or an ancestor holding it invisible).
        for target in &expanded_action.targets {
            let target_opacity = timeline
                .world
                .get_id(target)
                .map_or(1.0, |id| timeline.world.style(id).opacity.get(t_end_ms, 1.0));
            if target_opacity <= 0.0 {
                diagnostics.push(
                    Diagnostic::warning(
                        crate::diagnostics::DiagnosticCode::NeverRevealed,
                        crate::diagnostics::DiagnosticPhase::Build,
                        format!(
                            "Entrance action '{}' targets '{}', but its opacity remains 0.0 after entrance.",
                            action.verb, target
                        ),
                    )
                    .with_subject(target)
                    .with_byte_span(action.byte_span),
                );
            }
        }
    }
}

/// Named modifier keys must be declared by the action's signature (or be
/// universal timing vocabulary). `parse_timing_modifiers` whitelists a set of
/// effect-key names (`intensity`, `color`, ...) so actions that declare them
/// don't warn — which also let undeclared keys pass silently
/// (`highlight ball [intensity: 1.3]` on the shipped gradient_descent example
/// was a no-op). This check turns those into diagnostics.
fn validate_action_modifiers(
    action: &BuiltinInvocation,
    signature: &CallableDescriptor,
    diagnostics: &mut Vec<Diagnostic>,
) {
    const TIMING_KEYS: [&str; 2] = ["delay", "ease"];
    for modifier in &action.modifiers {
        let Some(name) = modifier.name.as_deref() else {
            continue; // positional duration shorthand
        };
        if TIMING_KEYS.contains(&name) {
            continue;
        }
        if signature.params.iter().any(|p| p.name == name) {
            continue;
        }
        let declared =
            signature.params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::UnsupportedModifierKey,
                DiagnosticPhase::Build,
                format!(
                    "Function '{}' does not declare a '{}' modifier (declared: {}). The value is ignored.",
                    signature.name, name, declared
                ),
            )
            .with_subject(action.verb.as_str()),
        );
    }
}
