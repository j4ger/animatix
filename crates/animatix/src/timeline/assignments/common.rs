//! Shared sampling helpers for compound property assignments.

use crate::easing::Easing;
use crate::timeline::property_track::{PropertyTrack, TrackAccessor};
use crate::timeline::utils::yoyo_schedule;

/// Write a `yoyo` round trip onto a property track.
///
/// Base at `t_start_ms`, target at the peak, an optional plateau at the target,
/// then base again at `t_end_ms` with the mirrored easing. `duration_ms` is the
/// full round-trip total, so the cursor advances by `t_end_ms - t_start_ms`.
pub(super) fn write_yoyo_track<T: crate::timeline::Interpolate>(
    track: &mut Option<PropertyTrack<T>>,
    default: T,
    base: T,
    target: T,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    hold_ms: Option<u64>,
) {
    let duration_ms = t_end_ms.saturating_sub(t_start_ms);
    let (peak_start, peak_end, end) = yoyo_schedule(t_start_ms, duration_ms, hold_ms);
    track
        .ensure(default.clone())
        .add_keyframe(t_start_ms, base.clone(), Easing::Linear);
    track.ensure(default.clone()).add_keyframe(peak_start, target.clone(), easing);
    if peak_end > peak_start {
        track.ensure(default.clone()).add_keyframe(peak_end, target, Easing::Linear);
    }
    track.ensure(default).add_keyframe(end, base, easing.mirror());
}

/// Sample a property track at `time_ms` without reading a future keyframe.
///
/// `PropertyTrack::evaluate` returns the first keyframe when queried before it.
/// A compound assignment must instead start from the authored default (or the
/// value already in force) so `+=` never silently jumps to a later keyframe.
pub(super) fn track_value_at_or_before<T: crate::timeline::Interpolate>(
    track: Option<&crate::timeline::PropertyTrack<T>>,
    time_ms: u64,
    default: T,
) -> T {
    match track {
        Some(track)
            if track.keyframes().first_keyframe_time().is_some_and(|first| first <= time_ms) =>
        {
            track.evaluate(time_ms)
        },
        _ => default,
    }
}

/// Read a standard property's current value without consulting a future
/// keyframe. Before the first authored keyframe, the schema default is the value
/// in force, matching declaration semantics.
pub(super) fn property_value_at_or_before(
    world: &crate::timeline::World,
    id: crate::timeline::EntityId,
    schema: &crate::timeline::PropertySchema,
    time_ms: u64,
) -> crate::timeline::PropertyValue {
    let field = schema.field_for_actor(&world.caps(id), world.actor_type(id));
    let has_before = world.property_keyframe_times(id, field).iter().any(|&time| time <= time_ms);
    if has_before {
        world.read_property_value_or_default(id, schema, time_ms)
    } else {
        (schema.default_value)(&world.caps(id))
    }
}
