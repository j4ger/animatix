//! Single-source track-field lists for the geometry/style/shape/text tiers.
//!
//! Each tier declares its animated track fields exactly once, in
//! [`track_bundle!`]. The macro derives the four operations every tier needs
//! over that list — last keyframe time, "has animated keyframes", collapse to a
//! single t=0 keyframe, and lane iteration for the GUI — so a newly added track
//! field cannot be missed by one of them.

use crate::timeline::Easing;
use crate::timeline::property_track::{Interpolate, PropertyTrack};

/// Collapse `track` to a single keyframe at t=0 holding the value sampled at
/// `time_ms`.
pub(crate) fn collapse_property_track<T: Interpolate>(track: &mut PropertyTrack<T>, time_ms: u64) {
    let value = track.evaluate(time_ms);
    track.keyframes_mut().clear();
    track.keyframes_mut().insert(0, (value, Easing::Linear));
}

/// Uniform read/write access to a tier's track slot, whether it is stored
/// inline or boxed. The `boxed` marker in [`track_bundle!`] documents the
/// storage shape; this trait makes both shapes work without a second code path.
pub(crate) trait TrackSlot<T> {
    fn track(&self) -> Option<&PropertyTrack<T>>;
    fn track_mut(&mut self) -> Option<&mut PropertyTrack<T>>;
}

impl<T> TrackSlot<T> for Option<PropertyTrack<T>> {
    #[inline]
    fn track(&self) -> Option<&PropertyTrack<T>> {
        self.as_ref()
    }

    #[inline]
    fn track_mut(&mut self) -> Option<&mut PropertyTrack<T>> {
        self.as_mut()
    }
}

impl<T> TrackSlot<T> for Option<Box<PropertyTrack<T>>> {
    #[inline]
    fn track(&self) -> Option<&PropertyTrack<T>> {
        self.as_deref()
    }

    #[inline]
    fn track_mut(&mut self) -> Option<&mut PropertyTrack<T>> {
        self.as_deref_mut()
    }
}

/// Timestamp of the last keyframe in a slot, if it has one.
pub(crate) fn slot_max_keyframe_time<T: Interpolate, S: TrackSlot<T>>(slot: &S) -> Option<u64> {
    slot.track().and_then(|track| track.last_keyframe_time())
}

/// Whether a slot's track can change value over time.
pub(crate) fn slot_has_animated_keyframes<T: Interpolate, S: TrackSlot<T>>(slot: &S) -> bool {
    slot.track().is_some_and(|track| !track.is_effectively_static())
}

/// Collapse a slot's track in place, when present.
pub(crate) fn collapse_slot<T: Interpolate, S: TrackSlot<T>>(slot: &mut S, time_ms: u64) {
    if let Some(track) = slot.track_mut() {
        collapse_property_track(track, time_ms);
    }
}

/// Keyframe timestamps in a slot, empty when the track is absent.
pub(crate) fn lane_times<T, S: TrackSlot<T>>(slot: &S) -> Vec<u64> {
    slot.track()
        .map(|track| track.keyframes_raw().keys().copied().collect())
        .unwrap_or_default()
}

/// Generate the tier-wide track operations from one list of field names.
///
/// Input: `TierName { field, field, boxed_field: boxed, ... }`. A `boxed` marker
/// only documents storage; both shapes resolve through [`TrackSlot`].
macro_rules! track_bundle {
    (
        $tier:ident {
            $($field:ident $( : $marker:ident )? ),* $(,)?
        }
    ) => {
        impl $tier {
            /// Latest keyframe time across this tier's animated tracks.
            pub fn tracks_max_keyframe_time(&self) -> Option<u64> {
                [
                    $($crate::timeline::animation_track::bundle::slot_max_keyframe_time(
                        &self.$field,
                    ),)*
                ]
                .into_iter()
                .flatten()
                .max()
            }

            /// Whether any track in this tier can change value over time.
            pub fn tracks_has_any_keyframes(&self) -> bool {
                false $(|| $crate::timeline::animation_track::bundle::slot_has_animated_keyframes(
                    &self.$field,
                ))*
            }

            /// Collapse every present track to a single keyframe at t=0.
            pub fn collapse_tracks_at(&mut self, time_ms: u64) {
                $($crate::timeline::animation_track::bundle::collapse_slot(
                    &mut self.$field,
                    time_ms,
                );)*
            }

            /// Visit every track field as `(field name, keyframe times)`.
            ///
            /// Absent tracks report an empty slice, so callers can distinguish
            /// "populated lane" from "no such field" by name alone.
            pub fn for_each_track_lane(&self, f: &mut dyn FnMut(&'static str, &[u64])) {
                $({
                    let times =
                        $crate::timeline::animation_track::bundle::lane_times(&self.$field);
                    f(stringify!($field), &times);
                })*
            }
        }
    };
}

pub(crate) use track_bundle;
