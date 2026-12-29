//! BuiltinInvocation guards and target expansion.

use super::*;

pub(super) fn push_unknown_action_diagnostic(
    action: &BuiltinInvocation,
    diagnostics: &mut Vec<Diagnostic>,
    span: Option<crate::ast::Span>,
) {
    diagnostics.push(
        Diagnostic::error(
            DiagnosticCode::UnknownAction,
            DiagnosticPhase::Build,
            format!("Unknown action '{}'; no built-in action matches this name.", action.verb),
        )
        .with_subject(&action.verb)
        .with_ast_span(span),
    );
}

pub(super) fn push_unsupported_action_target_diagnostic(
    verb: &str,
    target: &str,
    reason: &str,
    diagnostics: &mut Vec<Diagnostic>,
    span: Option<crate::ast::Span>,
) {
    diagnostics.push(
        Diagnostic::error(
            DiagnosticCode::UnsupportedActionTarget,
            DiagnosticPhase::Build,
            format!("Function '{verb}' does not support target '{target}': {reason}."),
        )
        .with_subject(format!("{verb} {target}"))
        .with_ast_span(span),
    );
}

/// Insert a guard keyframe at `guard_time` for a single property track if one doesn't already
/// exist. This preserves the pre-delay value for instant-change actions (duration == 0) with delay.
pub(crate) fn ensure_guard_keyframe<T: Interpolate, A: TrackAccessor<T> + ?Sized>(
    track: &mut A,
    guard_time: u64,
    default: T,
) {
    if !track.has_keyframe_at(guard_time) {
        let prior = track.get(guard_time, default.clone());
        track.ensure(default).add_keyframe(guard_time, prior, Easing::Linear);
    }
}

/// Lift the build-time "hidden by default" opacity seed across an entrance
/// action's window.
///
/// Actors first declared before the first keyframe are seeded `opacity = 0`
/// (docs/spec.md "Pre-Keyframe Actor Declarations"). `fade_in` animates
/// opacity itself, but the other entrances (`draw_in`, `wipe_in`,
/// `reveal_in`) only animate `stroke_progress` / `fill_opacity` /
/// `char_progress` — without this lift their target would stay fully
/// transparent forever, contradicting the documented contract that any
/// entrance reveals the actor. Consumes the track's `hidden_by_default` flag
/// so the lift happens at most once and never stomps an explicit opacity.
pub(crate) fn lift_hidden_by_default(
    style: &mut crate::timeline::animation_track::StyleTracks,
    meta: &mut crate::timeline::world::EntityMeta,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
) {
    lift_hidden_by_default_to(style, meta, t_start_ms, t_end_ms, easing, 1.0);
}

pub(crate) fn lift_hidden_by_default_to(
    style: &mut crate::timeline::animation_track::StyleTracks,
    meta: &mut crate::timeline::world::EntityMeta,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    target_opacity: f32,
) {
    if !meta.hidden_by_default {
        return;
    }
    meta.hidden_by_default = false;
    if t_end_ms == t_start_ms && t_start_ms > 0 {
        ensure_guard_keyframe(&mut style.opacity, t_start_ms - 1, 1.0);
    }
    let start_opacity = style.opacity.get(t_start_ms, 1.0);
    style
        .opacity
        .ensure(1.0)
        .add_keyframe(t_start_ms, start_opacity, Easing::Linear);
    style.opacity.ensure(1.0).add_keyframe(t_end_ms, target_opacity, easing);
}

/// The opacity an entrance action settles on.
///
/// An authored `opacity: 0` is a "start hidden" seed — an entrance action exists
/// to reveal it — while any other authored opacity is the value the target rests
/// at and must not be overridden. Reach this only for targets that are *not*
/// `hidden_by_default`: that path seeds its own 0 and lifts to 1.0.
///
/// Before this rule `fade_in` ended every target at a hardcoded 1.0, so an
/// authored `opacity: 0.25` was discarded with no diagnostic, while `wipe_in`,
/// `draw_in` and `reveal_in` never touched `opacity` at all — the same authoring
/// meant opposite things depending on which entrance action was picked.
pub(crate) fn entrance_opacity_target(
    style: &crate::timeline::animation_track::StyleTracks,
    t_start_ms: u64,
) -> f32 {
    let authored = style.opacity.get(t_start_ms, 1.0);
    if authored == 0.0 { 1.0 } else { authored }
}

/// Lift an explicitly authored `opacity: 0` for an action that reveals by other
/// means (stroke progress, fill opacity, char progress).
///
/// Such an action never writes `opacity`, so the authored 0 keeps the target
/// invisible for the whole timeline — the mirror image of `fade_in` forcing 1.0.
/// Call only after confirming the target was *not* `hidden_by_default`; that
/// path's lift already wrote this pair.
pub(crate) fn reveal_authored_zero_opacity(
    style: &mut crate::timeline::animation_track::StyleTracks,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
) {
    if style.opacity.get(t_start_ms, 1.0) != 0.0
        || (t_end_ms > t_start_ms && style.opacity.get(t_end_ms, 1.0) > 0.0)
    {
        return;
    }
    if t_end_ms == t_start_ms && t_start_ms > 0 {
        ensure_guard_keyframe(&mut style.opacity, t_start_ms - 1, 1.0);
    }
    style.opacity.ensure(1.0).add_keyframe(t_start_ms, 0.0, Easing::Linear);
    style.opacity.ensure(1.0).add_keyframe(t_end_ms, 1.0, easing);
}

/// Animate node `style.opacity` from `0.0` to the actor's resting opacity
/// across `[t_start_ms, t_end_ms]`.
///
/// For a target with at most a single static declaration keyframe at or before
/// `t_start_ms` (which covers both `Shape` actors that write a static
/// `(t_decl, opacity)` keyframe and `Text` actors whose opacity track is still
/// `None`), this holds `0.0` before `t_start_ms` so delayed or later-keyframe
/// entrances do not appear opaque and ramp down before fading in. Multi-keyframe
/// prior animations are preserved and fenced at `t_start_ms - 1`.
pub(crate) fn apply_fade_in_opacity(
    style: &mut crate::timeline::animation_track::StyleTracks,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
) {
    apply_fade_in_opacity_to(style, t_start_ms, t_end_ms, easing, None);
}

pub(crate) fn apply_fade_in_opacity_to(
    style: &mut crate::timeline::animation_track::StyleTracks,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    target_opacity: Option<f32>,
) {
    let end_opacity = target_opacity.unwrap_or_else(|| entrance_opacity_target(style, t_start_ms));
    let has_prior_animation = style.opacity.as_ref().is_some_and(|track| track.keyframes.len() > 1);

    if !has_prior_animation {
        if let Some(track) = style.opacity.as_mut()
            && track.keyframes.len() == 1
            && let Some(first_time) = track.keyframes.as_slice().first().map(|k| k.time_ms)
            && first_time <= t_start_ms
        {
            track.add_keyframe(first_time, 0.0, Easing::Linear);
        }
        if t_end_ms == t_start_ms && t_start_ms > 0 {
            style.opacity.ensure(1.0).add_keyframe(t_start_ms - 1, 0.0, Easing::Linear);
        }
    } else if t_start_ms > 0 {
        ensure_guard_keyframe(&mut style.opacity, t_start_ms - 1, 1.0);
    }

    style.opacity.ensure(1.0).add_keyframe(t_start_ms, 0.0, Easing::Linear);
    style.opacity.ensure(1.0).add_keyframe(t_end_ms, end_opacity, easing);
}

/// Lift the hidden-by-default seed for a target and its whole subtree.
///
/// A container target (e.g. a `Graph` hosting `PlotCurve` children) must
/// reveal its subtree: pre-keyframe children carry their own seeded opacity 0
/// and opacity multiplies down the scene graph, so a container-level entrance
/// without the cascade fades the container in while its children stay
/// invisible — silently (07_plots.amx shipped with an
/// invisible headline curve). Children that are not hidden-by-default are
/// untouched, so a container-level entrance never un-hides a child the author
/// hid by hand with `opacity: 0`.
///
/// That is deliberate and does not contradict [`entrance_opacity_target`]: an
/// entrance action aimed *directly* at an `opacity: 0` target treats it as a
/// seed and reveals it, while fading a *container* leaves an explicitly hidden
/// child alone. Same authoring, different intent.
pub(crate) fn lift_hidden_by_default_subtree(
    timeline: &mut Timeline,
    label: &str,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
) {
    let children: Vec<String> = timeline.child_labels(label).map(str::to_string).collect();
    if let Some(id) = timeline.world.get_id(label) {
        let world = std::sync::Arc::make_mut(&mut timeline.world);
        let style = world.style.get_mut(id);
        let meta = world.meta.get_mut(id);
        lift_hidden_by_default(style, meta, t_start_ms, t_end_ms, easing);
    }
    for child in children {
        lift_hidden_by_default_subtree(timeline, &child, t_start_ms, t_end_ms, easing);
    }
}
