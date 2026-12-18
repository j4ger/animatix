//! Per-tier snapshot/collapse helpers for `CarryBag` entries.

use super::*;

use crate::timeline::animation_track::bundle::collapse_property_track;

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
            collapse_property_track(pt, time_ms);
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

// The highlight tier keeps a hand list because `outlines` and `terms` are
// maps, not track slots; its four track fields could move to `track_bundle!`
// if that mixed storage is ever split.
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
        collapse_property_track(pt, time_ms);
    }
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

/// Snapshot the shape tier at `time_ms` (single keyframe per track).
pub fn snapshot_shape_at(
    shape: &crate::timeline::animation_track::ShapeTracks,
    time_ms: u64,
) -> crate::timeline::animation_track::ShapeTracks {
    let mut snapshot = shape.clone();
    snapshot.collapse_tracks_at(time_ms);
    // Memo cells are copied by `Clone`. A destination World can coincidentally
    // share the source's shape epoch (both start at 0 after a fresh build), so
    // drop the carried memos rather than rely on the epoch key alone.
    snapshot.shape_path_memo.take();
    snapshot.vector_paths_memo.take();
    snapshot.shape_type_switches.set(None);
    snapshot.polygon_centroid_memo.set(None);
    snapshot
}

/// Snapshot the text tier at `time_ms` (single keyframe per track).
pub fn snapshot_text_at(
    text: &crate::timeline::animation_track::TextTracks,
    time_ms: u64,
) -> crate::timeline::animation_track::TextTracks {
    let mut snapshot = text.clone();
    snapshot.collapse_tracks_at(time_ms);
    snapshot
}

/// Snapshot the geometry tier at `time_ms` (single keyframe per track).
pub fn snapshot_geometry_at(
    geometry: &crate::timeline::animation_track::GeometryTracks,
    time_ms: u64,
) -> crate::timeline::animation_track::GeometryTracks {
    let mut snapshot = geometry.clone();
    snapshot.collapse_tracks_at(time_ms);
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
    snapshot.collapse_tracks_at(time_ms);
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
    use crate::timeline::animation_track::{CalloutPlace, PlacementMode, PositionBinding};
    use crate::timeline::morph::MorphOptions;
    use crate::timeline::property_track::Interpolate;
    use crate::timeline::shapes::ShapeType;
    use crate::timeline::{
        ConnectorEndpoint, ConnectorRouting, GeometryTracks, GradientExtend, GradientShape,
        GradientSpace, GradientSpec, SceneAnchor, ShapeTracks, StyleTracks, TextTracks,
    };

    const SAMPLE_MS: u64 = 500;

    fn two_keyframe<T: Interpolate>(start: T, end: T) -> PropertyTrack<T> {
        let mut track = PropertyTrack::new(start.clone());
        track.add_keyframe(0, start, Easing::Linear);
        track.add_keyframe(1000, end, Easing::Linear);
        track
    }

    /// A populated slot: two keyframes, so the track is animated and its lane
    /// reports both timestamps.
    fn t<T: Interpolate>(start: T, end: T) -> Option<PropertyTrack<T>> {
        Some(two_keyframe(start, end))
    }

    fn tb<T: Interpolate>(start: T, end: T) -> Option<Box<PropertyTrack<T>>> {
        Some(Box::new(two_keyframe(start, end)))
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

    fn populated_geometry() -> GeometryTracks {
        GeometryTracks {
            position: t([0.0, 0.0], [10.0, 20.0]),
            motion_offset: tb([0.0, 0.0], [4.0, 8.0]),
            rotation: t(0.0, 1.0),
            scale: t(1.0, 2.0),
            transform: tb([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], [2.0, 0.0, 0.0, 2.0, 1.0, 2.0]),
            placement_mode: tb(PlacementMode::LayoutManaged, PlacementMode::Manual),
            position_binding: tb(
                PositionBinding::Absolute,
                PositionBinding::ContainerDefault {
                    anchor: SceneAnchor::Center,
                },
            ),
            size: t([10.0, 10.0], [20.0, 20.0]),
            layout_size: t([10.0, 10.0], [30.0, 30.0]),
            min_width: tb(0.0, 10.0),
            min_height: tb(0.0, 12.0),
            max_item_width: tb(100.0, 200.0),
            max_height: tb(100.0, 240.0),
            extras: Some(Box::new(crate::timeline::animation_track::GeometryExtras {
                pivot: tb([0.0, 0.0], [0.5, 0.5]),
                label_at: tb([0.0, 0.0], [6.0, 12.0]),
                callout_target: tb("a".to_string(), "b".to_string()),
                callout_place: tb(CalloutPlace::Right, CalloutPlace::Auto),
                callout_standoff: tb(4.0, 12.0),
                callout_to_offset: tb([0.0, 0.0], [8.0, 16.0]),
                connector_from: tb(
                    ConnectorEndpoint::Point([0.0, 0.0]),
                    ConnectorEndpoint::Point([10.0, 20.0]),
                ),
                connector_to: tb(
                    ConnectorEndpoint::Point([0.0, 0.0]),
                    ConnectorEndpoint::Point([-10.0, -20.0]),
                ),
                connector_routing: tb(ConnectorRouting::Elbow, ConnectorRouting::Straight),
                connector_arrow: tb(true, false),
                volume: tb(0.0, 1.0),
                ..Default::default()
            })),
            ..GeometryTracks::default()
        }
    }

    fn populated_style() -> StyleTracks {
        StyleTracks {
            color: t([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]),
            opacity: t(0.0, 1.0),
            stroke_width: t(1.0, 4.0),
            stroke_color: t([0.0, 0.0, 0.0, 1.0], [1.0, 0.5, 0.0, 1.0]),
            stroke_progress: tb(0.0, 1.0),
            fill_opacity: tb(0.0, 1.0),
            extras: Some(Box::new(crate::timeline::animation_track::StyleExtras {
                hidden_stroke: tb([0.0; 4], [1.0, 0.5, 0.25, 1.0]),
                line_cap: tb(0, 2),
                line_join: tb(0, 2),
                dash_pattern: tb(vec![4.0, 2.0], vec![8.0, 6.0]),
                dash_offset: tb(0.0, 10.0),
                blend: tb(
                    crate::timeline::animation_track::BlendMode::Normal,
                    crate::timeline::animation_track::BlendMode::Multiply,
                ),
                fill_gradient: tb(gradient(0.0), gradient(180.0)),
                stroke_gradient: tb(gradient(90.0), gradient(270.0)),
                gradient_extend: tb("pad".to_string(), "repeat".to_string()),
                gradient_space: tb("oklab".to_string(), "srgb".to_string()),
                morph_options: tb(MorphOptions::default(), MorphOptions::default()),
                z_index: tb(0.0, 5.0),
            })),
        }
    }

    fn populated_shape() -> ShapeTracks {
        ShapeTracks {
            shape_type: t(ShapeType::Rect, ShapeType::Ellipse),
            line_from: tb([0.0, 0.0], [1.0, 2.0]),
            line_to: tb([5.0, 5.0], [6.0, 7.0]),
            from_anchor: Some(Box::new(two_keyframe(
                PointValue::Literal([0.0, 0.0]),
                PointValue::Literal([10.0, 20.0]),
            ))),
            to_anchor: Some(Box::new(two_keyframe(
                PointValue::Scene(SceneAnchor::Center),
                PointValue::Scene(SceneAnchor::BottomRight),
            ))),
            head_size: tb(4.0, 8.0),
            arc_angles: tb([0.0, 1.0], [0.0, 2.0]),
            corner_radius: tb(0.0, 4.0),
            points: tb(vec![[0.0, 0.0]], vec![[1.0, 1.0]]),
            commands: tb("M0 0".to_string(), "M1 1".to_string()),
            vector_paths: tb(Vec::new(), Vec::new()),
            ..ShapeTracks::default()
        }
    }

    fn populated_text() -> TextTracks {
        TextTracks {
            text_content: t("a".to_string(), "b".to_string()),
            font_family: t("sans".to_string(), "serif".to_string()),
            font_size: t(12.0, 16.0),
            font_weight: tb(400.0, 700.0),
            font_style: tb("normal".to_string(), "italic".to_string()),
            line_height: tb(1.0, 1.5),
            letter_spacing: tb(0.0, 1.0),
            word_spacing: tb(0.0, 2.0),
            text_max_width: tb(100.0, 200.0),
            text_align: tb("left".to_string(), "center".to_string()),
            text_anchor: tb("left".to_string(), "right".to_string()),
            overflow: tb("visible".to_string(), "clip".to_string()),
            language: tb("rust".to_string(), "python".to_string()),
            text_paths: t(Vec::new(), Vec::new()),
            char_progress: tb(0.0, 1.0),
            wipe_reveal: tb(false, true),
            wipe_direction: tb("left".to_string(), "top".to_string()),
            split_reverse: tb(false, true),
            ascent: tb(8.0, 10.0),
            descent: tb(2.0, 3.0),
            baseline: tb(0.0, -2.0),
            split_by: tb("char".to_string(), "word".to_string()),
            split_stagger: tb(0.05, 0.25),
            split_offset_y: tb(0.0, 32.0),
            split_mask: tb(false, true),
            ..TextTracks::default()
        }
    }

    /// Every macro-listed lane is populated by the tier fixture, reports the
    /// bundled timestamps, and collapses to exactly one keyframe at t=0.
    macro_rules! assert_tier_bundle {
        ($tier:expr) => {{
            let mut tier = $tier;
            tier.for_each_track_lane(&mut |name, times| {
                assert!(!times.is_empty(), "fixture must populate lane '{name}'");
                assert_eq!(
                    times.to_vec(),
                    vec![0u64, 1000],
                    "lane '{name}' keeps both authored keyframes"
                );
            });
            assert_eq!(tier.tracks_max_keyframe_time(), Some(1000));
            assert!(tier.tracks_has_any_keyframes());

            tier.collapse_tracks_at(SAMPLE_MS);
            tier.for_each_track_lane(&mut |name, times| {
                assert_eq!(times.len(), 1, "lane '{name}' must collapse to one keyframe");
                assert_eq!(times[0], 0, "lane '{name}' collapsed keyframe must sit at t=0");
            });
            assert_eq!(
                tier.tracks_max_keyframe_time(),
                Some(0),
                "a collapsed tier only has keyframes at t=0"
            );
            assert!(
                !tier.tracks_has_any_keyframes(),
                "a fully collapsed tier is effectively static"
            );
        }};
    }

    #[test]
    fn collapse_tracks_keep_one_keyframe_per_lane() {
        assert_tier_bundle!(populated_geometry());
        assert_tier_bundle!(populated_style());
        assert_tier_bundle!(populated_shape());
        assert_tier_bundle!(populated_text());
    }

    #[test]
    fn snapshot_shape_drops_carried_memos() {
        let shape = ShapeTracks::default();
        shape.shape_path_memo.lock().replace((
            crate::timeline::kurbo_shapes::KurboShape::Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 10.0,
                y1: 10.0,
            },
            std::sync::Arc::new(kurbo::BezPath::new()),
        ));
        shape.vector_paths_memo.lock().replace((0, std::sync::Arc::new(Vec::new())));
        shape.shape_type_switches.set(Some((0, true)));
        shape.polygon_centroid_memo.set(Some((0, None)));

        let snapshot = snapshot_shape_at(&shape, 0);

        assert!(snapshot.shape_path_memo.is_none());
        assert!(snapshot.vector_paths_memo.is_none());
        assert!(snapshot.shape_type_switches.get().is_none());
        assert!(snapshot.polygon_centroid_memo.get().is_none());
    }
}
