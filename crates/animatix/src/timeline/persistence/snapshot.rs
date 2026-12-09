//! Per-tier snapshot/collapse helpers for `CarryBag` entries.

use super::*;

// snapshot_track_at

/// Snapshot a primitive payload at `time_ms` (plot params collapsed, live
/// transitions dropped), mirroring the per-tier collapse helpers.
pub fn snapshot_payload_at(
    payload: &crate::primitives::PrimitivePayload,
    time_ms: u64,
) -> crate::primitives::PrimitivePayload {
    let mut snapshot = payload.clone();
    if let crate::primitives::PrimitivePayload::Plot(plot) = &mut snapshot {
        for pt in plot.plot_param_tracks.values_mut() {
            collapse_property_track_inner(pt, time_ms);
        }
        plot.func_transitions.clear();
        if !plot.bar_data_transitions.is_empty() {
            plot.bar_data = crate::timeline::plot::bar_data_at(
                &plot.bar_data,
                &plot.bar_data_transitions,
                time_ms,
            );
            plot.bar_data_transitions.clear();
        }
        plot.bar_captions = None;
    }
    snapshot
}

/// Snapshot the highlight tier at `time_ms` (single keyframe per track).
pub fn snapshot_highlight_at(
    highlight: &crate::timeline::animation_track::HighlightTracks,
    time_ms: u64,
) -> crate::timeline::animation_track::HighlightTracks {
    let mut snapshot = highlight.clone();
    collapse_highlight_tracks(&mut snapshot, time_ms);
    snapshot
}

pub(super) fn snapshot_effects(chain: &EffectChainTrack, time_ms: u64) -> EffectChainTrack {
    let mut snapshot = chain.clone();
    for stage in snapshot.stages.iter_mut() {
        for param in stage.params.values_mut() {
            collapse_dyn_track(param, time_ms);
        }
        collapse_dyn_track(&mut stage.enabled, time_ms);
    }
    snapshot
}

fn collapse_dyn_track(track: &mut crate::timeline::DynTrack, time_ms: u64) {
    match track {
        crate::timeline::DynTrack::F32(t) => collapse_optional_track(t, time_ms),
        crate::timeline::DynTrack::U32(t) => collapse_optional_track(t, time_ms),
        crate::timeline::DynTrack::Bool(t) => collapse_optional_track(t, time_ms),
        crate::timeline::DynTrack::Vec2(t) => collapse_optional_track(t, time_ms),
        crate::timeline::DynTrack::Vec4(t) => collapse_optional_track(t, time_ms),
        crate::timeline::DynTrack::String(t) => collapse_optional_track(t, time_ms),
        crate::timeline::DynTrack::PointList(t) => collapse_optional_track(t, time_ms),
        crate::timeline::DynTrack::Generic(t) => collapse_optional_track(t, time_ms),
    }
}

// Per-tier collapse helpers

// Every animated geometry field must be collapsed here; a later visitor/macro
// task will replace this hand-maintained list.
fn collapse_geometry_tracks(tracks: &mut GeometryTracks, time_ms: u64) {
    collapse_optional_track(&mut tracks.position, time_ms);
    collapse_optional_track(&mut tracks.motion_offset, time_ms);
    collapse_optional_track(&mut tracks.rotation, time_ms);
    collapse_optional_track(&mut tracks.scale, time_ms);
    collapse_optional_track(&mut tracks.transform, time_ms);
    collapse_optional_track(&mut tracks.placement_mode, time_ms);
    collapse_optional_track(&mut tracks.position_binding, time_ms);
    collapse_optional_track(&mut tracks.size, time_ms);
    collapse_optional_track(&mut tracks.layout_size, time_ms);
    collapse_optional_track(&mut tracks.min_width, time_ms);
    collapse_optional_track(&mut tracks.min_height, time_ms);
    collapse_optional_track(&mut tracks.max_item_width, time_ms);
    collapse_optional_track(&mut tracks.max_height, time_ms);
    collapse_optional_track(&mut tracks.label_at, time_ms);
    collapse_optional_track(&mut tracks.callout_target, time_ms);
    collapse_optional_track(&mut tracks.callout_place, time_ms);
    collapse_optional_track(&mut tracks.callout_standoff, time_ms);
    collapse_optional_track(&mut tracks.callout_to_offset, time_ms);
    collapse_optional_track(&mut tracks.connector_from, time_ms);
    collapse_optional_track(&mut tracks.connector_to, time_ms);
    collapse_optional_track(&mut tracks.connector_routing, time_ms);
    collapse_optional_track(&mut tracks.connector_arrow, time_ms);
    collapse_optional_track(&mut tracks.volume, time_ms);
    // size_spec is non-animated configuration, keep as-is
    // projection is frozen separately in snapshot_geometry_at
}

// Every animated style field must be collapsed here; a later visitor/macro
// task will replace this hand-maintained list.
fn collapse_style_tracks(tracks: &mut StyleTracks, time_ms: u64) {
    collapse_optional_track(&mut tracks.color, time_ms);
    collapse_optional_track(&mut tracks.opacity, time_ms);
    collapse_optional_track(&mut tracks.stroke_width, time_ms);
    collapse_optional_track(&mut tracks.stroke_color, time_ms);
    collapse_optional_track(&mut tracks.hidden_stroke, time_ms);
    collapse_optional_track(&mut tracks.stroke_progress, time_ms);
    collapse_optional_track(&mut tracks.fill_opacity, time_ms);
    collapse_optional_track(&mut tracks.line_cap, time_ms);
    collapse_optional_track(&mut tracks.line_join, time_ms);
    collapse_optional_track(&mut tracks.dash_pattern, time_ms);
    collapse_optional_track(&mut tracks.dash_offset, time_ms);
    collapse_optional_track(&mut tracks.blend, time_ms);
    collapse_optional_track(&mut tracks.fill_gradient, time_ms);
    collapse_optional_track(&mut tracks.stroke_gradient, time_ms);
    collapse_optional_track(&mut tracks.gradient_extend, time_ms);
    collapse_optional_track(&mut tracks.gradient_space, time_ms);
    collapse_optional_track(&mut tracks.morph_options, time_ms);
}

// Every animated shape field must be collapsed here; a later visitor/macro
// task will replace this hand-maintained list.
fn collapse_shape_tracks(tracks: &mut ShapeTracks, time_ms: u64) {
    collapse_optional_track(&mut tracks.shape_type, time_ms);
    collapse_optional_track(&mut tracks.line_from, time_ms);
    collapse_optional_track(&mut tracks.line_to, time_ms);
    collapse_boxed_track(&mut tracks.from_anchor, time_ms);
    collapse_boxed_track(&mut tracks.to_anchor, time_ms);
    collapse_optional_track(&mut tracks.head_size, time_ms);
    collapse_optional_track(&mut tracks.arc_angles, time_ms);
    collapse_optional_track(&mut tracks.corner_radius, time_ms);
    collapse_optional_track(&mut tracks.points, time_ms);
    collapse_optional_track(&mut tracks.commands, time_ms);
    // vector_paths is preserved unchanged per spec
}

// Every animated text field must be collapsed here; a later visitor/macro
// task will replace this hand-maintained list.
fn collapse_text_tracks(tracks: &mut TextTracks, time_ms: u64) {
    collapse_optional_track(&mut tracks.text_content, time_ms);
    collapse_optional_track(&mut tracks.font_family, time_ms);
    collapse_optional_track(&mut tracks.font_size, time_ms);
    collapse_optional_track(&mut tracks.font_weight, time_ms);
    collapse_optional_track(&mut tracks.font_style, time_ms);
    collapse_optional_track(&mut tracks.line_height, time_ms);
    collapse_optional_track(&mut tracks.letter_spacing, time_ms);
    collapse_optional_track(&mut tracks.word_spacing, time_ms);
    collapse_optional_track(&mut tracks.text_max_width, time_ms);
    collapse_optional_track(&mut tracks.text_align, time_ms);
    collapse_optional_track(&mut tracks.text_anchor, time_ms);
    collapse_optional_track(&mut tracks.overflow, time_ms);
    collapse_optional_track(&mut tracks.language, time_ms);
    collapse_optional_track(&mut tracks.split_by, time_ms);
    collapse_optional_track(&mut tracks.split_stagger, time_ms);
    collapse_optional_track(&mut tracks.split_offset_y, time_ms);
    collapse_optional_track(&mut tracks.split_mask, time_ms);
    // Preserve text_paths and the associated reveal tracks (char_progress,
    // wipe_reveal, wipe_direction, split_reverse) on the same time axis.
    collapse_optional_track(&mut tracks.ascent, time_ms);
    collapse_optional_track(&mut tracks.descent, time_ms);
    collapse_optional_track(&mut tracks.baseline, time_ms);
}

// Every animated highlight field must be collapsed here; a later visitor/macro
// task will replace this hand-maintained list.
fn collapse_highlight_tracks(tracks: &mut HighlightTracks, time_ms: u64) {
    collapse_optional_track(&mut tracks.highlight_color, time_ms);
    collapse_optional_track(&mut tracks.highlight_opacity, time_ms);
    collapse_optional_track(&mut tracks.highlight_padding, time_ms);
    collapse_optional_track(&mut tracks.highlight_radius, time_ms);
    if !tracks.outlines.is_empty() {
        let width = tracks.outline_at(time_ms);
        tracks.outlines = [(0, width)].into();
    }
    for term in tracks.terms.values_mut() {
        term.collapse_at(time_ms);
    }
    // highlight_blend is non-animated configuration, keep as-is
}

// Generic collapse helper

/// Collapse an `Option<PropertyTrack<T>>` to a single keyframe at t=0
/// holding the sampled value at `time_ms`.
fn collapse_optional_track<T: crate::timeline::property_track::Interpolate>(
    track: &mut Option<PropertyTrack<T>>,
    time_ms: u64,
) {
    if let Some(pt) = track.as_mut() {
        collapse_property_track_inner(pt, time_ms);
    }
}

/// Collapse a boxed `Option<Box<PropertyTrack<T>>>` to a single keyframe at
/// t=0 holding the sampled value at `time_ms`.
fn collapse_boxed_track<T: crate::timeline::property_track::Interpolate>(
    track: &mut Option<Box<PropertyTrack<T>>>,
    time_ms: u64,
) {
    if let Some(pt) = track.as_deref_mut() {
        collapse_property_track_inner(pt, time_ms);
    }
}

/// Collapse a `PropertyTrack<T>` to a single keyframe at t=0.
fn collapse_property_track_inner<T: crate::timeline::property_track::Interpolate>(
    pt: &mut PropertyTrack<T>,
    time_ms: u64,
) {
    let value = pt.evaluate(time_ms);
    pt.keyframes.clear();
    pt.keyframes.insert(0, (value, Easing::Linear));
}

/// Snapshot a property plan at `time_ms`, collapsing each slot track.
pub fn snapshot_property_plan_at(
    plan: &crate::timeline::plan::PropertyPlan,
    time_ms: u64,
) -> crate::timeline::plan::PropertyPlan {
    let mut snapshot = plan.clone();
    for slot in snapshot.iter_mut() {
        collapse_dyn_track(&mut slot.track, time_ms);
    }
    snapshot
}

/// Snapshot the tagged-union tier at `time_ms` (single keyframe per track).
pub fn snapshot_tagged_at(
    tagged: &crate::timeline::world::TaggedTracksComponent,
    time_ms: u64,
) -> crate::timeline::world::TaggedTracksComponent {
    let mut snapshot = tagged.clone();
    for track in snapshot.0.values_mut().flatten() {
        collapse_property_track_inner(track, time_ms);
    }
    snapshot
}

/// Snapshot the shape tier at `time_ms` (single keyframe per track).
pub fn snapshot_shape_at(
    shape: &crate::timeline::animation_track::ShapeTracks,
    time_ms: u64,
) -> crate::timeline::animation_track::ShapeTracks {
    let mut snapshot = shape.clone();
    collapse_shape_tracks(&mut snapshot, time_ms);
    snapshot
}

/// Snapshot the text tier at `time_ms` (single keyframe per track).
pub fn snapshot_text_at(
    text: &crate::timeline::animation_track::TextTracks,
    time_ms: u64,
) -> crate::timeline::animation_track::TextTracks {
    let mut snapshot = text.clone();
    collapse_text_tracks(&mut snapshot, time_ms);
    snapshot
}

/// Snapshot the geometry tier at `time_ms` (single keyframe per track).
pub fn snapshot_geometry_at(
    geometry: &crate::timeline::animation_track::GeometryTracks,
    time_ms: u64,
) -> crate::timeline::animation_track::GeometryTracks {
    let mut snapshot = geometry.clone();
    collapse_geometry_tracks(&mut snapshot, time_ms);
    if let Some(g) = &mut snapshot.projection {
        g.freeze(time_ms);
    }
    snapshot
}

/// Snapshot the style tier at `time_ms` (single keyframe per track).
pub fn snapshot_style_at(
    style: &crate::timeline::animation_track::StyleTracks,
    time_ms: u64,
) -> crate::timeline::animation_track::StyleTracks {
    let mut snapshot = style.clone();
    collapse_style_tracks(&mut snapshot, time_ms);
    snapshot
}

/// Snapshot the local bounds for an entity.
pub fn snapshot_local_bounds(
    world: &crate::timeline::World,
    id: crate::timeline::EntityId,
) -> Option<kurbo::Rect> {
    world.local_bounds(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::types::GradientStop;
    use crate::timeline::actor_points::track::PointValue;
    use crate::timeline::animation_track::CalloutPlace;
    use crate::timeline::property_track::Interpolate;
    use crate::timeline::{
        ConnectorEndpoint, ConnectorRouting, GradientExtend, GradientShape, GradientSpace,
        GradientSpec, SceneAnchor,
    };

    const SAMPLE_MS: u64 = 500;

    fn two_keyframe<T: Interpolate>(start: T, end: T) -> PropertyTrack<T> {
        let mut track = PropertyTrack::new(start.clone());
        track.add_keyframe(0, start, Easing::Linear);
        track.add_keyframe(1000, end, Easing::Linear);
        track
    }

    /// Install a two-keyframe track and return its value at `SAMPLE_MS`, which
    /// is what the collapse must preserve at t=0.
    macro_rules! tracked {
        ($field:expr, $start:expr, $end:expr) => {{
            let track = two_keyframe($start, $end);
            let expected = track.evaluate(SAMPLE_MS);
            $field = Some(track);
            expected
        }};
    }

    macro_rules! tracked_boxed {
        ($field:expr, $start:expr, $end:expr) => {{
            let track = two_keyframe($start, $end);
            let expected = track.evaluate(SAMPLE_MS);
            $field = Some(Box::new(track));
            expected
        }};
    }

    macro_rules! assert_collapsed {
        ($field:expr, $expected:expr) => {{
            let track = $field.as_ref().expect("track must survive the collapse");
            assert_eq!(track.keyframes.len(), 1, "track must collapse to one keyframe");
            let (time, (value, _)) = track.keyframes.iter().next().expect("collapsed keyframe");
            assert_eq!(*time, 0, "collapsed keyframe must sit at t=0");
            assert_eq!(*value, $expected, "collapsed keyframe must hold the sampled value");
        }};
    }

    fn gradient(angle: f32) -> GradientSpec {
        GradientSpec {
            shape: GradientShape::Linear { angle },
            stops: vec![
                GradientStop {
                    offset: 0.0,
                    color: [1.0, 0.0, 0.0, 1.0],
                },
                GradientStop {
                    offset: 1.0,
                    color: [0.0, 0.0, 1.0, 1.0],
                },
            ],
            extend: GradientExtend::Pad,
            space: GradientSpace::Oklab,
        }
    }

    #[test]
    fn collapse_geometry_tracks_covers_every_animated_field() {
        let mut tracks = GeometryTracks::default();
        let max_item_width = tracked!(tracks.max_item_width, 10.0_f32, 30.0_f32);
        let callout_target = tracked!(tracks.callout_target, "a".to_string(), "b".to_string());
        let callout_place = tracked!(tracks.callout_place, CalloutPlace::Right, CalloutPlace::Auto);
        let callout_standoff = tracked!(tracks.callout_standoff, 4.0_f32, 12.0_f32);
        let callout_to_offset = tracked!(tracks.callout_to_offset, [0.0_f32, 0.0], [8.0, 16.0]);
        let connector_from = tracked!(
            tracks.connector_from,
            ConnectorEndpoint::Point([0.0, 0.0]),
            ConnectorEndpoint::Point([10.0, 20.0])
        );
        let connector_to = tracked!(
            tracks.connector_to,
            ConnectorEndpoint::Point([0.0, 0.0]),
            ConnectorEndpoint::Point([-10.0, -20.0])
        );
        let connector_routing =
            tracked!(tracks.connector_routing, ConnectorRouting::Elbow, ConnectorRouting::Straight);
        let connector_arrow = tracked!(tracks.connector_arrow, true, false);
        let volume = tracked!(tracks.volume, 0.0_f32, 1.0_f32);

        collapse_geometry_tracks(&mut tracks, SAMPLE_MS);

        assert_collapsed!(tracks.max_item_width, max_item_width);
        assert_collapsed!(tracks.callout_target, callout_target);
        assert_collapsed!(tracks.callout_place, callout_place);
        assert_collapsed!(tracks.callout_standoff, callout_standoff);
        assert_collapsed!(tracks.callout_to_offset, callout_to_offset);
        assert_collapsed!(tracks.connector_from, connector_from);
        assert_collapsed!(tracks.connector_to, connector_to);
        assert_collapsed!(tracks.connector_routing, connector_routing);
        assert_collapsed!(tracks.connector_arrow, connector_arrow);
        assert_collapsed!(tracks.volume, volume);
    }

    #[test]
    fn collapse_style_tracks_covers_every_animated_field() {
        let mut tracks = StyleTracks::default();
        let hidden_stroke = tracked!(tracks.hidden_stroke, [0.0_f32; 4], [1.0_f32, 0.5, 0.25, 1.0]);
        let dash_pattern = tracked!(tracks.dash_pattern, vec![4.0_f32, 2.0], vec![8.0_f32, 6.0]);
        let dash_offset = tracked!(tracks.dash_offset, 0.0_f32, 10.0_f32);
        let blend = tracked!(tracks.blend, "normal".to_string(), "multiply".to_string());
        let fill_gradient = tracked!(tracks.fill_gradient, gradient(0.0), gradient(180.0));
        let stroke_gradient = tracked!(tracks.stroke_gradient, gradient(90.0), gradient(270.0));
        let gradient_extend =
            tracked!(tracks.gradient_extend, "pad".to_string(), "repeat".to_string());
        let gradient_space =
            tracked!(tracks.gradient_space, "oklab".to_string(), "srgb".to_string());

        collapse_style_tracks(&mut tracks, SAMPLE_MS);

        assert_collapsed!(tracks.hidden_stroke, hidden_stroke);
        assert_collapsed!(tracks.dash_pattern, dash_pattern);
        assert_collapsed!(tracks.dash_offset, dash_offset);
        assert_collapsed!(tracks.blend, blend);
        assert_collapsed!(tracks.fill_gradient, fill_gradient);
        assert_collapsed!(tracks.stroke_gradient, stroke_gradient);
        assert_collapsed!(tracks.gradient_extend, gradient_extend);
        assert_collapsed!(tracks.gradient_space, gradient_space);
    }

    #[test]
    fn collapse_shape_tracks_covers_anchor_fields() {
        let mut tracks = ShapeTracks::default();
        let from_anchor = tracked_boxed!(
            tracks.from_anchor,
            PointValue::Literal([0.0, 0.0]),
            PointValue::Literal([10.0, 20.0])
        );
        let to_anchor = tracked_boxed!(
            tracks.to_anchor,
            PointValue::Scene(SceneAnchor::Center),
            PointValue::Scene(SceneAnchor::BottomRight)
        );

        collapse_shape_tracks(&mut tracks, SAMPLE_MS);

        assert_collapsed!(tracks.from_anchor, from_anchor);
        assert_collapsed!(tracks.to_anchor, to_anchor);
    }

    #[test]
    fn collapse_text_tracks_covers_split_fields() {
        let mut tracks = TextTracks::default();
        let split_by = tracked!(tracks.split_by, "char".to_string(), "word".to_string());
        let split_stagger = tracked!(tracks.split_stagger, 0.05_f32, 0.25_f32);
        let split_offset_y = tracked!(tracks.split_offset_y, 0.0_f32, 32.0_f32);
        let split_mask = tracked!(tracks.split_mask, false, true);

        collapse_text_tracks(&mut tracks, SAMPLE_MS);

        assert_collapsed!(tracks.split_by, split_by);
        assert_collapsed!(tracks.split_stagger, split_stagger);
        assert_collapsed!(tracks.split_offset_y, split_offset_y);
        assert_collapsed!(tracks.split_mask, split_mask);
    }
}
