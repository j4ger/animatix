//! Entrance presets that bundle the two craft moves the plain verbs leave out:
//! a scale *arrival* (`settle_in`) and an overshooting one (`pop_in`).
//!
//! Both are a `fade_in` plus a scale ramp onto the actor's authored scale, so
//! they read as an object coming to rest instead of a value being dialled up.
//! They exist because a bare opacity fade is the single most over-used
//! entrance in the corpus and, per the motion-design craft tables, an entrance
//! that only changes opacity reads as "floaty".

use super::registry::{BuiltinAction, CallableDescriptor};
use crate::diagnostics::Diagnostic;
use crate::easing::Easing;
use crate::timeline::Timeline;
use crate::timeline::actions::BuiltinInvocation;
use crate::timeline::property_track::TrackAccessor;

/// How far below its final size a `settle_in` starts.
const SETTLE_START_FACTOR: f32 = 0.94;
/// How far below its final size a `pop_in` starts.
const POP_START_FACTOR: f32 = 0.6;

/// The shared body of the two entrance presets: the per-verb shape differs only
/// in how far the scale starts and how it arrives.
struct Preset {
    /// How the ramp starts, relative to the actor's sampled scale.
    start_factor: f32,
    /// The curve the scale ramp follows when the author passes no `ease:`.
    arrival: Easing,
    /// How far *past* its final size the ramp peaks, or `None` for a ramp that
    /// only arrives. The overshoot is an explicit intermediate keyframe rather
    /// than an easing curve, because a segment curve that exceeds its own end is
    /// what the easing layer clamps.
    overshoot: Option<f32>,
}

const SETTLE: Preset = Preset {
    start_factor: SETTLE_START_FACTOR,
    arrival: Easing::EaseOut,
    overshoot: None,
};
const POP: Preset = Preset {
    start_factor: POP_START_FACTOR,
    arrival: Easing::EaseOut,
    overshoot: Some(0.08),
};

/// Where along the ramp the overshoot peak sits, as a fraction of the duration.
const OVERSHOOT_AT: f64 = 0.7;

/// Run one entrance preset over the action's targets.
fn run_preset(
    preset: &Preset,
    action: &BuiltinInvocation,
    time_ms: f64,
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let timing = super::ActionTiming::parse(action, time_ms, diagnostics);
    // An explicit `ease:` wins; otherwise the preset picks its own arrival.
    let easing = if timing.easing == Easing::Linear && !timing.ease_authored {
        preset.arrival
    } else {
        timing.easing
    };

    let t_start_ms = timing.t_start_ms;
    let t_end_ms = timing.t_end_ms;

    for target in &action.targets {
        if !super::ensure_target_exists(timeline, target, &action.verb, diagnostics, None) {
            continue;
        }
        let Some(resolved) = super::resolve_action_target(timeline, target) else {
            continue;
        };
        let Some(track_id) = timeline.world.get_id(&resolved) else {
            continue;
        };

        // Opacity: the same lift `fade_in` performs, so a hidden-by-default
        // actor is revealed through the subtree-aware path and an authored
        // `opacity: 0` seed is lifted past rather than settled on.
        let was_hidden = timeline.world.meta(track_id).hidden_by_default;
        if super::container_has_own_backdrop(timeline, track_id) {
            let children: Vec<_> = timeline.child_labels(&resolved).map(str::to_owned).collect();
            for child in children {
                super::lift_hidden_by_default_subtree(
                    timeline,
                    &child,
                    t_start_ms,
                    t_start_ms,
                    Easing::Linear,
                );
            }
            let world = std::sync::Arc::make_mut(&mut timeline.world);
            let style = world.style.get_mut(track_id);
            let meta = world.meta.get_mut(track_id);
            super::lift_hidden_by_default(style, meta, t_start_ms, t_end_ms, easing);
        } else {
            super::lift_hidden_by_default_subtree(
                timeline, &resolved, t_start_ms, t_end_ms, easing,
            );
        }
        if !was_hidden {
            let style = std::sync::Arc::make_mut(&mut timeline.world).style_mut(track_id);
            super::apply_fade_in_opacity(style, t_start_ms, t_end_ms, easing);
        }

        // Scale: ramp *relative to* the scale the actor already samples at the
        // entrance's start, so a preset never fights an authored transform.
        let authored = {
            let geometry = std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(track_id);
            let authored = geometry.scale.get(t_start_ms, 1.0);
            geometry.scale.ensure(1.0).add_keyframe(
                t_start_ms,
                authored * preset.start_factor,
                Easing::Linear,
            );
            if let Some(peak) = preset.overshoot
                && t_end_ms > t_start_ms
            {
                let peak_ms = t_start_ms + ((t_end_ms - t_start_ms) as f64 * OVERSHOOT_AT) as u64;
                geometry.scale.ensure(1.0).add_keyframe(
                    peak_ms,
                    authored * (1.0 + peak),
                    Easing::EaseIn,
                );
            }
            geometry.scale.ensure(1.0).add_keyframe(t_end_ms, authored, easing);
            authored
        };
        if authored <= 0.0 {
            tracing::warn!(
                "{}: {} was authored with scale {authored}; the entrance ramp starts at a non-positive scale",
                target,
                action.verb
            );
        }
    }
}

/// Fades in while growing a few percent into place.
pub struct SettleIn;

impl BuiltinAction for SettleIn {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::SettleIn
            .descriptor()
            .clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        run_preset(&SETTLE, action, time_ms, timeline, diagnostics);
    }
}

/// Fades in while scaling up past its final size and settling back.
pub struct PopIn;

impl BuiltinAction for PopIn {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::PopIn.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        run_preset(&POP, action, time_ms, timeline, diagnostics);
    }
}
