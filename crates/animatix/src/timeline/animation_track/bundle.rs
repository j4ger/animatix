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
    let keyframes = track.keyframes_mut();
    keyframes.clear();
    keyframes.insert(0, (value, Easing::Linear));
}

/// Uniform read/write access to a tier's track slot, whether it is stored
/// inline or boxed.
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
#[inline]
pub(crate) fn slot_max_keyframe_time<T: Interpolate, S: TrackSlot<T>>(slot: &S) -> Option<u64> {
    track_max_keyframe_time(slot.track())
}

/// Core of [`slot_max_keyframe_time`] over an optional concrete track, emitted
/// once per value type rather than once per inline/boxed slot storage.
fn track_max_keyframe_time<T: Interpolate>(track: Option<&PropertyTrack<T>>) -> Option<u64> {
    track.and_then(|track| track.last_keyframe_time())
}

/// Whether a slot's track can change value over time.
#[inline]
pub(crate) fn slot_has_animated_keyframes<T: Interpolate, S: TrackSlot<T>>(slot: &S) -> bool {
    track_has_animated_keyframes(slot.track())
}

/// Core of [`slot_has_animated_keyframes`], emitted once per value type.
fn track_has_animated_keyframes<T: Interpolate>(track: Option<&PropertyTrack<T>>) -> bool {
    track.is_some_and(|track| !track.is_effectively_static())
}

/// Collapse a slot's track in place, when present.
#[inline]
pub(crate) fn collapse_slot<T: Interpolate, S: TrackSlot<T>>(slot: &mut S, time_ms: u64) {
    collapse_track_slot(slot.track_mut(), time_ms);
}

/// Core of [`collapse_slot`], emitted once per value type.
fn collapse_track_slot<T: Interpolate>(track: Option<&mut PropertyTrack<T>>, time_ms: u64) {
    if let Some(track) = track {
        collapse_property_track(track, time_ms);
    }
}

/// Keyframe timestamps in a slot, empty when the track is absent.
#[inline]
pub(crate) fn lane_times<T, S: TrackSlot<T>>(slot: &S) -> Vec<u64> {
    track_lane_times(slot.track())
}

/// Core of [`lane_times`], emitted once per value type.
fn track_lane_times<T>(track: Option<&PropertyTrack<T>>) -> Vec<u64> {
    track
        .map(|track| track.keyframes_raw().keys().copied().collect())
        .unwrap_or_default()
}

/// Generate the tier-wide track operations from one list of field names.
///
/// Input: `TierName { field, field, ... }`. Inline and boxed storage both
/// resolve through [`TrackSlot`], so every field uses one body.
macro_rules! track_bundle {
    (
        $tier:ident {
            $($field:ident),* $(,)?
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
    (
        $tier:ident {
            $($field:ident),* $(,)?
        };
        extras: $extras:ident => $extras_ty:ty
    ) => {
        impl $tier {
            /// Latest keyframe time across this tier's animated tracks (including cold extras).
            pub fn tracks_max_keyframe_time(&self) -> Option<u64> {
                [
                    $($crate::timeline::animation_track::bundle::slot_max_keyframe_time(
                        &self.$field,
                    ),)*
                    self.$extras.as_deref().and_then(|e| e.tracks_max_keyframe_time()),
                ]
                .into_iter()
                .flatten()
                .max()
            }

            /// Whether any track in this tier (including cold extras) can change value over time.
            pub fn tracks_has_any_keyframes(&self) -> bool {
                false $(|| $crate::timeline::animation_track::bundle::slot_has_animated_keyframes(
                    &self.$field,
                ))* || self.$extras.as_deref().is_some_and(|e| e.tracks_has_any_keyframes())
            }

            /// Collapse every present track (including cold extras) to a single keyframe at t=0.
            pub fn collapse_tracks_at(&mut self, time_ms: u64) {
                $($crate::timeline::animation_track::bundle::collapse_slot(
                    &mut self.$field,
                    time_ms,
                );)*
                if let Some(extras) = self.$extras.as_deref_mut() {
                    extras.collapse_tracks_at(time_ms);
                }
            }

            /// Visit every track field (including cold extras) as `(field name, keyframe times)`.
            pub fn for_each_track_lane(&self, f: &mut dyn FnMut(&'static str, &[u64])) {
                $({
                    let times =
                        $crate::timeline::animation_track::bundle::lane_times(&self.$field);
                    f(stringify!($field), &times);
                })*
                if let Some(extras) = self.$extras.as_deref() {
                    extras.for_each_track_lane(f);
                } else {
                    for &name in <$extras_ty>::LANE_NAMES {
                        f(name, &[]);
                    }
                }
            }
        }
    };
}

pub(crate) use track_bundle;

#[cfg(test)]
mod tests {
    use crate::timeline::animation_track::{GeometryTracks, ShapeTracks, StyleTracks, TextTracks};
    use crate::timeline::property_track::PropertyTrack;
    use std::collections::BTreeSet;

    macro_rules! assert_lanes {
        ($tier:expr, [$($name:literal),* $(,)?]) => {{
            let mut seen = BTreeSet::new();
            $tier.for_each_track_lane(&mut |name, _| {
                seen.insert(name);
            });
            let expected: BTreeSet<&'static str> = [$( $name ),*].into_iter().collect();
            assert_eq!(seen, expected, "track_bundle! field list drifted from the tier's track fields");
        }};
    }

    /// Each destructure is exhaustive: adding a tier field breaks compilation
    /// here, so the field has to be classified as a track (added to the macro
    /// list and the expected set) or as non-track storage.
    #[test]
    fn geometry_bundle_covers_every_track_field() {
        let GeometryTracks {
            projection: _,
            position: _,
            motion_offset: _,
            rotation: _,
            scale: _,
            transform: _,
            placement_mode: _,
            position_binding: _,
            size: _,
            layout_size: _,
            size_spec: _,
            min_width: _,
            min_height: _,
            max_item_width: _,
            max_height: _,
            extras: _,
            isolate_opacity: _,
        } = GeometryTracks::default();
        let crate::timeline::animation_track::GeometryExtras {
            pivot: _,
            label_at: _,
            callout_target: _,
            callout_place: _,
            callout_standoff: _,
            callout_to_offset: _,
            connector_from: _,
            connector_to: _,
            connector_routing: _,
            connector_arrow: _,
            volume: _,
            mask_clip: _,
            has_label_slot: _,
        } = crate::timeline::animation_track::GeometryExtras::default();
        assert_lanes!(
            GeometryTracks::default(),
            [
                "position",
                "motion_offset",
                "rotation",
                "scale",
                "transform",
                "placement_mode",
                "position_binding",
                "size",
                "layout_size",
                "min_width",
                "min_height",
                "max_item_width",
                "max_height",
                "pivot",
                "label_at",
                "callout_target",
                "callout_place",
                "callout_standoff",
                "callout_to_offset",
                "connector_from",
                "connector_to",
                "connector_routing",
                "connector_arrow",
                "volume",
            ]
        );
    }

    #[test]
    fn geometry_tracks_hot_footprint_stays_compact() {
        let geo_bytes = std::mem::size_of::<GeometryTracks>();
        let geo_extras_bytes =
            std::mem::size_of::<crate::timeline::animation_track::GeometryExtras>();
        let style_bytes = std::mem::size_of::<StyleTracks>();
        let style_extras_bytes =
            std::mem::size_of::<crate::timeline::animation_track::StyleExtras>();
        let shape_bytes = std::mem::size_of::<ShapeTracks>();
        let text_bytes = std::mem::size_of::<TextTracks>();
        let opt_pt_f32 = std::mem::size_of::<Option<PropertyTrack<f32>>>();
        let opt_pt_vec2 = std::mem::size_of::<Option<PropertyTrack<[f32; 2]>>>();
        let opt_pt_vec4 = std::mem::size_of::<Option<PropertyTrack<[f32; 4]>>>();
        eprintln!(
            "ECS sizes: GeometryTracks={geo_bytes} B (extras={geo_extras_bytes} B), StyleTracks={style_bytes} B (extras={style_extras_bytes} B), ShapeTracks={shape_bytes} B, TextTracks={text_bytes} B, Option<PT<f32>>={opt_pt_f32} B, Option<PT<[f32;2]>>={opt_pt_vec2} B, Option<PT<[f32;4]>>={opt_pt_vec4} B"
        );
        assert!(
            geo_bytes <= 200,
            "GeometryTracks grew above compact 200 B cap (old baseline 352 B): {geo_bytes} bytes"
        );
        assert!(
            style_bytes <= 112,
            "StyleTracks grew above compact 112 B cap (old baseline 232 B): {style_bytes} bytes"
        );
        assert!(opt_pt_f32 <= 16, "Option<PropertyTrack<f32>> grew to {opt_pt_f32} bytes");
        assert!(opt_pt_vec2 <= 16, "Option<PropertyTrack<[f32;2]>> grew to {opt_pt_vec2} bytes");
        assert!(opt_pt_vec4 <= 24, "Option<PropertyTrack<[f32;4]>> grew to {opt_pt_vec4} bytes");
    }

    #[test]
    fn style_bundle_covers_every_track_field() {
        let StyleTracks {
            color: _,
            opacity: _,
            stroke_width: _,
            stroke_color: _,
            stroke_progress: _,
            fill_opacity: _,
            extras: _,
        } = StyleTracks::default();
        let crate::timeline::animation_track::StyleExtras {
            hidden_stroke: _,
            line_cap: _,
            line_join: _,
            dash_pattern: _,
            dash_offset: _,
            blend: _,
            fill_gradient: _,
            stroke_gradient: _,
            gradient_extend: _,
            gradient_space: _,
            morph_options: _,
            z_index: _,
        } = crate::timeline::animation_track::StyleExtras::default();
        assert_lanes!(
            StyleTracks::default(),
            [
                "color",
                "opacity",
                "stroke_width",
                "stroke_color",
                "hidden_stroke",
                "stroke_progress",
                "fill_opacity",
                "line_cap",
                "line_join",
                "dash_pattern",
                "dash_offset",
                "blend",
                "fill_gradient",
                "stroke_gradient",
                "gradient_extend",
                "gradient_space",
                "morph_options",
                "z_index",
            ]
        );
    }

    #[test]
    fn shape_bundle_covers_every_track_field() {
        let ShapeTracks {
            shape_type: _,
            line_from: _,
            line_to: _,
            head_size: _,
            arc_angles: _,
            corner_radius: _,
            points: _,
            commands: _,
            vector_paths: _,
            morph_alignment: _,
            shape_path_memo: _,
            vector_paths_memo: _,
            polygon_centroid_memo: _,
            shape_type_switches: _,
            from_anchor: _,
            to_anchor: _,
        } = ShapeTracks::default();
        assert_lanes!(
            ShapeTracks::default(),
            [
                "shape_type",
                "line_from",
                "line_to",
                "from_anchor",
                "to_anchor",
                "head_size",
                "arc_angles",
                "corner_radius",
                "points",
                "commands",
                "vector_paths",
            ]
        );
    }

    #[test]
    fn text_bundle_covers_every_track_field() {
        let TextTracks {
            spans: _,
            code_options: _,
            text_content: _,
            font_family: _,
            font_size: _,
            font_weight: _,
            font_style: _,
            line_height: _,
            letter_spacing: _,
            word_spacing: _,
            text_max_width: _,
            text_align: _,
            text_anchor: _,
            overflow: _,
            language: _,
            text_paths: _,
            morph_alignment: _,
            char_progress: _,
            wipe_reveal: _,
            wipe_direction: _,
            split_reverse: _,
            ascent: _,
            descent: _,
            baseline: _,
            split_by: _,
            split_stagger: _,
            split_offset_y: _,
            split_mask: _,
            counter_data: _,
            static_paths: _,
            hardware_layout: _,
        } = TextTracks::default();
        assert_lanes!(
            TextTracks::default(),
            [
                "text_content",
                "font_family",
                "font_size",
                "font_weight",
                "font_style",
                "line_height",
                "letter_spacing",
                "word_spacing",
                "text_max_width",
                "text_align",
                "text_anchor",
                "overflow",
                "language",
                "text_paths",
                "char_progress",
                "wipe_reveal",
                "wipe_direction",
                "split_reverse",
                "ascent",
                "descent",
                "baseline",
                "split_by",
                "split_stagger",
                "split_offset_y",
                "split_mask",
            ]
        );
    }
}
