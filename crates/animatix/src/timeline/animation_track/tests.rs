use super::*;
use crate::easing::Easing;
use crate::primitives::primitive_catalog;
use crate::timeline::Timeline;
use crate::timeline::actor_caps::ShapeKind;
use crate::timeline::property_registry::ActorField;
use crate::timeline::property_track::{Interpolate, PropertyTrack, TrackAccessor};
use crate::timeline::shapes::ShapeType;

/// Every built-in primitive must appear in the metadata registry and
/// derive a complete capability projection.
#[test]
#[allow(deprecated)]
fn primitive_catalog_is_complete() {
    use crate::primitives::find_primitive;

    for meta in primitive_catalog() {
        assert!(
            find_primitive(meta.type_name.as_ref()).is_some(),
            "registry metadata for {:?} has no primitive",
            meta.type_name
        );
        let caps = animatix_core::builtins::caps_for_type(meta.type_name.as_ref())
            .unwrap_or_else(|| panic!("caps missing for {:?}", meta.type_name));
        let _ = caps; // derivation must not panic; contents are per-primitive
    }

    // Spot-check the derived projections for representative kinds.
    let rect = animatix_core::builtins::caps_for_type("Rect").unwrap();
    assert_eq!(rect.shape, Some(ShapeKind::Rect));
    assert!(rect.is_shape);
    assert!(rect.stroke_path);

    let text = animatix_core::builtins::caps_for_type("Text").unwrap();
    assert_eq!(text.text, Some(crate::timeline::TextKind::Text));
    assert!(text.text_paths);

    let filter = animatix_core::builtins::caps_for_type("Filter").unwrap();
    assert!(filter.is_effect_scope());

    let gauge_like_group = animatix_core::builtins::caps_for_type("Group").unwrap();
    assert!(gauge_like_group.is_group_like());
    assert!(!gauge_like_group.layout_container);

    let row = animatix_core::builtins::caps_for_type("Row").unwrap();
    assert!(row.layout_container);
}

/// A track built from a registry type name must derive caps from that
/// primitive, and the name must survive unchanged.
#[test]
fn track_identity_derives_caps_from_registry() {
    let mut world = crate::timeline::World::new();
    for meta in primitive_catalog().iter() {
        let label = meta.type_name.to_string();
        let id = world.spawn(&label, meta.type_name.as_ref());
        assert_eq!(world.actor_type(id), meta.type_name.as_ref());
        if let Some(expected) = animatix_core::builtins::caps_for_type(meta.type_name.as_ref()) {
            assert_eq!(world.caps(id), expected, "caps drifted for {}", meta.type_name);
        }
    }
}

#[test]
fn test_interpolation() {
    let p1: [f32; 2] = [0.0, 0.0];
    let p2: [f32; 2] = [100.0, 50.0];

    let interpolated = p1.interpolate(&p2, 0.5);
    assert_eq!(interpolated, [50.0, 25.0]);
}

#[test]
fn test_property_track_evaluation() {
    let mut track = PropertyTrack::new([0.0, 0.0]);

    track.add_keyframe(0, [0.0, 0.0], Easing::Linear);
    track.add_keyframe(1000, [100.0, 0.0], Easing::Linear);
    track.add_keyframe(2000, [100.0, 100.0], Easing::Linear);

    // Exactly at first keyframe
    assert_eq!(track.evaluate(0), [0.0, 0.0]);

    // Midway between 1st and 2nd
    assert_eq!(track.evaluate(500), [50.0, 0.0]);

    // Exactly at 2nd keyframe
    assert_eq!(track.evaluate(1000), [100.0, 0.0]);

    // Midway between 2nd and 3rd
    assert_eq!(track.evaluate(1500), [100.0, 50.0]);

    // Beyond last keyframe
    assert_eq!(track.evaluate(2500), [100.0, 100.0]);
}

// field_ref / field_mut coverage

fn timeline_with_actor(label: &str, actor_type: &str) -> (Timeline, crate::timeline::EntityId) {
    let mut timeline = Timeline::new();
    let id = timeline.world_mut().spawn(label, actor_type);
    (timeline, id)
}

/// Helper: spawn a `Rect` entity with a keyframe added to a style `Vec4` field.
fn create_world_vec4_keyframe(
    field: ActorField,
    time_ms: u64,
    value: [f32; 4],
) -> (Timeline, crate::timeline::EntityId) {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    {
        let mut fields = timeline.world_mut().fields_mut(id).expect("entity fields");
        match fields.field_mut(field).expect("vec4 property slot") {
            TrackFieldMut::Vec4(mut opt) => {
                opt.ensure(value).add_keyframe(time_ms, value, Easing::Linear);
            },
            _ => panic!("Expected Vec4 track"),
        }
    }
    (timeline, id)
}

fn create_world_vec2_keyframe(
    field: ActorField,
    time_ms: u64,
    value: [f32; 2],
) -> (Timeline, crate::timeline::EntityId) {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    {
        let mut fields = timeline.world_mut().fields_mut(id).expect("entity fields");
        match fields.field_mut(field).expect("vec2 property slot") {
            TrackFieldMut::Vec2(mut opt) => {
                opt.ensure(value).add_keyframe(time_ms, value, Easing::Linear);
            },
            _ => panic!("Expected Vec2 track"),
        }
    }
    (timeline, id)
}

/// Helper: spawn a `Text` entity and write one f32 tier field through the
/// `World` field bundle.
///
/// The text tier is a `World` component, so its typed slots are reachable only
/// through `World::fields_mut`.
fn create_world_f32_keyframe(
    field: ActorField,
    time_ms: u64,
    value: f32,
) -> (Timeline, crate::timeline::EntityId) {
    let (mut timeline, id) = timeline_with_actor("test", "Text");
    {
        let mut fields = timeline.world_mut().fields_mut(id).expect("entity fields");
        match fields.field_mut(field).expect("f32 property slot") {
            TrackFieldMut::F32(mut opt) => {
                opt.ensure(0.0).add_keyframe(time_ms, value, Easing::Linear);
            },
            _ => panic!("Expected F32 track"),
        }
    }
    (timeline, id)
}

/// String counterpart of [`create_world_f32_keyframe`].
fn create_world_string_keyframe(
    field: ActorField,
    time_ms: u64,
    value: &str,
) -> (Timeline, crate::timeline::EntityId) {
    let (mut timeline, id) = timeline_with_actor("test", "Text");
    {
        let mut fields = timeline.world_mut().fields_mut(id).expect("entity fields");
        match fields.field_mut(field).expect("string property slot") {
            TrackFieldMut::String(mut opt) => {
                opt.ensure(value.to_string()).add_keyframe(
                    time_ms,
                    value.to_string(),
                    Easing::Linear,
                );
            },
            _ => panic!("Expected String track"),
        }
    }
    (timeline, id)
}

#[test]
fn test_field_ref_f32_fields_return_f32() {
    let cases: &[(ActorField, f32, Option<f32>)] = &[
        (ActorField::Ascent, 10.0, Some(10.0)),
        (ActorField::Descent, 5.0, None),
        (ActorField::Baseline, 2.0, None),
        (ActorField::FontWeight, 700.0, None),
        (ActorField::LineHeight, 1.5, None),
        (ActorField::LetterSpacing, 0.5, None),
        (ActorField::WordSpacing, 2.0, None),
        (ActorField::MinWidth, 100.0, None),
        (ActorField::MinHeight, 200.0, None),
        (ActorField::MaxHeight, 500.0, None),
    ];
    for &(field, value, expected) in cases {
        let (timeline, id) = create_world_f32_keyframe(field, 0, value);
        let fields = timeline.world().fields(id).expect("entity fields");
        let rf = fields.field_ref(field).unwrap();
        assert!(matches!(rf, TrackFieldRef::F32(_)), "{field:?} should be an F32 ref");
        if let Some(expected) = expected {
            assert_eq!(
                rf.evaluate_value(0),
                Some(super::super::property_engine::PropertyValue::F32(expected))
            );
        }
    }
}

#[test]
fn test_field_ref_font_style_returns_string() {
    let (timeline, id) = create_world_string_keyframe(ActorField::FontStyle, 0, "italic");
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::FontStyle).unwrap();
    assert!(matches!(rf, TrackFieldRef::String(_)));
}

#[test]
fn test_field_ref_text_paths_returns_text_paths() {
    // The text tier lives in the `World.text` component, so the typed slot is
    // reachable through the world field bundle and not from a bare track.
    let (timeline, id) = timeline_with_actor("test", "Text");
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::TextPaths);
    assert!(matches!(rf.unwrap(), TrackFieldRef::TextPaths(_)));
}

#[test]
fn test_field_ref_and_mut_type_mappings() {
    let mut timeline = Timeline::new();
    let rect_id = timeline.world_mut().spawn("rect", "Rect");
    let text_id = timeline.world_mut().spawn("text", "Text");

    let rect_fields = timeline.world().fields(rect_id).expect("rect fields");
    assert!(matches!(
        rect_fields.field_ref(ActorField::PositionBinding).unwrap(),
        TrackFieldRef::PositionBinding(_)
    ));
    assert!(matches!(
        rect_fields.field_ref(ActorField::Position).unwrap(),
        TrackFieldRef::Vec2(_)
    ));
    assert!(matches!(
        rect_fields.field_ref(ActorField::Transform).unwrap(),
        TrackFieldRef::Transform(_)
    ));

    let mut text_fields = timeline.world_mut().fields_mut(text_id).expect("text fields");
    assert!(matches!(
        text_fields.field_mut(ActorField::FontWeight).unwrap(),
        TrackFieldMut::F32(_)
    ));
    assert!(matches!(
        text_fields.field_mut(ActorField::FontStyle).unwrap(),
        TrackFieldMut::String(_)
    ));
}

// max_keyframe_time / has_any_keyframes regression

#[test]
fn test_max_keyframe_time_per_tier_field() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    timeline
        .world_mut()
        .geometry_mut(id)
        .transform
        .ensure([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
        .add_keyframe(5000, [2.0, 0.0, 0.0, 2.0, 100.0, 200.0], Easing::Linear);
    assert_eq!(timeline.world().max_keyframe_time(id), Some(5000));

    timeline
        .world_mut()
        .ensure_highlight(id)
        .highlight_color
        .ensure([0.3, 0.5, 1.0, 1.0])
        .add_keyframe(7000, [1.0, 0.0, 0.0, 0.5], Easing::Linear);
    assert_eq!(timeline.world().max_keyframe_time(id), Some(7000));
}

#[test]
fn test_max_keyframe_time_returns_max_across_all_fields() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    timeline
        .world_mut()
        .style_mut(id)
        .opacity
        .ensure(1.0)
        .add_keyframe(1000, 0.5, Easing::Linear);
    timeline.world_mut().geometry_mut(id).position.ensure([0.0, 0.0]).add_keyframe(
        5000,
        [100.0, 100.0],
        Easing::Linear,
    );
    timeline
        .world_mut()
        .ensure_highlight(id)
        .highlight_opacity
        .ensure(0.0)
        .add_keyframe(3000, 0.8, Easing::Linear);
    assert_eq!(timeline.world().max_keyframe_time(id), Some(5000));
}

#[test]
fn test_max_keyframe_time_returns_none_for_empty_track() {
    let (timeline, id) = timeline_with_actor("test", "Rect");
    assert_eq!(timeline.world().max_keyframe_time(id), None);
}

#[test]
fn test_has_any_keyframes_returns_true_for_highlight_fields() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    timeline
        .world_mut()
        .ensure_highlight(id)
        .highlight_color
        .ensure([0.3, 0.5, 1.0, 1.0])
        .add_keyframe(1000, [1.0, 0.0, 0.0, 0.5], Easing::Linear);
    assert!(timeline.world().has_any_keyframes(id));
}

#[test]
fn test_font_metrics_reach_the_world_tier() {
    // Font metrics are text-tier traffic: the keyframes live on the
    // `World.text` component and are visible through the field bundle and the
    // registry-level scans alike.
    let (mut timeline, id) = timeline_with_actor("test", "Text");
    timeline
        .world_mut()
        .ensure_text(id)
        .ascent
        .ensure(0.0)
        .add_keyframe(500, 10.0, Easing::Linear);

    assert!(timeline.world().has_any_keyframes(id));
    let fields = timeline.world().fields(id).expect("entity fields");
    assert_eq!(fields.property_keyframe_times(ActorField::Ascent), vec![500]);
}

#[test]
fn test_has_any_keyframes_returns_false_for_empty_track() {
    let (timeline, id) = timeline_with_actor("test", "Rect");
    assert!(!timeline.world().has_any_keyframes(id));
}

#[test]
fn test_has_any_keyframes_returns_false_for_single_keyframe_at_time_zero() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    timeline
        .world_mut()
        .style_mut(id)
        .opacity
        .ensure(1.0)
        .add_keyframe(0, 0.5, Easing::Linear);
    assert!(!timeline.world().has_any_keyframes(id));
}

#[test]
fn test_has_any_keyframes_returns_true_for_multiple_keyframes() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    let style = timeline.world_mut().style_mut(id);
    style.opacity.ensure(1.0).add_keyframe(0, 0.5, Easing::Linear);
    style.opacity.ensure(0.5).add_keyframe(1000, 1.0, Easing::Linear);
    assert!(timeline.world().has_any_keyframes(id));
}

// is_currently_animating

#[test]
fn test_is_currently_animating_false_with_single_keyframe() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(1000, 1.0, Easing::Linear);
    // Single keyframe in the future is not animating at any time
    assert!(!track.is_currently_animating(0));
    assert!(!track.is_currently_animating(500));
    assert!(!track.is_currently_animating(1000));
    assert!(!track.is_currently_animating(2000));
}

#[test]
fn test_is_currently_animating_true_between_two_keyframes() {
    for (case, end_time, sample_time) in [
        ("between_two_keyframes", 1000, 500),
        ("linear_easing", 2000, 1000),
    ] {
        let mut track = PropertyTrack::new(0.0);
        track.add_keyframe(0, 0.0, Easing::Linear);
        track.add_keyframe(end_time, 1.0, Easing::Linear);
        assert!(track.is_currently_animating(sample_time), "{case}");
    }
}

#[test]
fn test_is_currently_animating_false_before_first_keyframe() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(500, 0.5, Easing::Linear);
    track.add_keyframe(1000, 1.0, Easing::Linear);
    assert!(!track.is_currently_animating(0));
    assert!(!track.is_currently_animating(400));
}

#[test]
fn test_is_currently_animating_false_after_last_keyframe() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(0, 0.0, Easing::Linear);
    track.add_keyframe(500, 0.5, Easing::Linear);
    assert!(!track.is_currently_animating(600));
    assert!(!track.is_currently_animating(1000));
}

#[test]
fn test_is_currently_animating_at_exact_keyframe_not_animating() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(0, 0.0, Easing::Linear);
    track.add_keyframe(1000, 1.0, Easing::Linear);
    assert!(!track.is_currently_animating(1000));
}

// interpolation_segment

#[test]
fn test_interpolation_segment_none_for_empty_track() {
    let track: PropertyTrack<f32> = PropertyTrack::new(0.0);
    assert!(track.interpolation_segment(500).is_none());
}

#[test]
fn test_interpolation_segment_none_before_first_keyframe() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(1000, 1.0, Easing::Linear);
    track.add_keyframe(2000, 2.0, Easing::Linear);
    assert!(track.interpolation_segment(500).is_none());
}

#[test]
fn test_interpolation_segment_none_after_last_keyframe() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(0, 0.0, Easing::Linear);
    track.add_keyframe(1000, 1.0, Easing::Linear);
    assert!(track.interpolation_segment(1500).is_none());
}

#[test]
fn test_interpolation_segment_returns_correct_segment() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(0, 0.0, Easing::Linear);
    track.add_keyframe(1000, 100.0, Easing::Linear);
    let result = track.interpolation_segment(500);
    let (found_time, prev_val, found_val, progress, easing) = result.unwrap();
    assert_eq!(found_time, 1000);
    assert_eq!(*prev_val, 0.0);
    assert_eq!(*found_val, 100.0);
    assert!((progress - 0.5).abs() < 0.001);
    assert_eq!(*easing, Easing::Linear);
}

#[test]
fn test_interpolation_segment_progress_at_start() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(0, 0.0, Easing::Linear);
    track.add_keyframe(2000, 200.0, Easing::EaseIn);
    let result = track.interpolation_segment(500);
    let (_, _, _, progress, easing) = result.unwrap();
    assert!((progress - 0.25).abs() < 0.001);
    assert_eq!(*easing, Easing::EaseIn);
}

#[test]
fn test_interpolation_segment_with_single_keyframe_returns_none() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(500, 1.0, Easing::Linear);
    assert!(track.interpolation_segment(0).is_none());
    assert!(track.interpolation_segment(500).is_none());
    assert!(track.interpolation_segment(1000).is_none());
}

// Registry-driven iteration

#[test]
fn test_max_keyframe_time_iterates_through_all_registry_fields() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    // Expect max_keyframe_time to iterate registry-driven fields
    // Put a keyframe on an unconventional registry field
    timeline.world_mut().geometry_mut(id).min_width.ensure(0.0).add_keyframe(
        7777,
        50.0,
        Easing::Linear,
    );
    assert_eq!(timeline.world().max_keyframe_time(id), Some(7777));
}

#[test]
fn test_has_any_keyframes_iterates_through_all_registry_fields() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    timeline
        .world_mut()
        .ensure_highlight(id)
        .highlight_padding
        .ensure(4.0)
        .add_keyframe(500, 8.0, Easing::Linear);
    assert!(timeline.world().has_any_keyframes(id));
}

#[test]
fn test_registry_driven_max_keyframe_time_finds_min_height() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    timeline.world_mut().geometry_mut(id).min_height.ensure(0.0).add_keyframe(
        4000,
        200.0,
        Easing::Linear,
    );
    assert_eq!(timeline.world().max_keyframe_time(id), Some(4000));
}

#[test]
fn test_registry_driven_max_keyframe_time_finds_letter_spacing() {
    // `letter_spacing` is text-tier storage: the World-level registry scan
    // (which used to run against the bare track and miss the tier) sees it.
    let (mut timeline, id) = timeline_with_actor("test", "Text");
    timeline.world_mut().ensure_text(id).letter_spacing.ensure(0.0).add_keyframe(
        2500,
        1.0,
        Easing::Linear,
    );

    assert_eq!(timeline.world().max_keyframe_time(id), Some(2500));

    let fields = timeline.world().fields(id).expect("entity fields");
    assert_eq!(fields.property_keyframe_times(ActorField::LetterSpacing), vec![2500]);
}

#[test]
fn test_registry_driven_has_any_keyframes_finds_word_spacing() {
    // The World-level registry scan sees text-tier keyframes.
    let (mut timeline, id) = timeline_with_actor("test", "Text");
    timeline.world_mut().ensure_text(id).word_spacing.ensure(0.0).add_keyframe(
        1000,
        5.0,
        Easing::Linear,
    );

    assert!(timeline.world().has_any_keyframes(id));

    let fields = timeline.world().fields(id).expect("entity fields");
    assert_eq!(fields.property_keyframe_times(ActorField::WordSpacing), vec![1000]);
}

// TrackFieldRef helper methods

#[test]
fn test_track_field_ref_evaluate_value_f32() {
    let (timeline, id) = create_world_f32_keyframe(ActorField::Opacity, 0, 0.5);
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::Opacity).unwrap();
    let val = rf.evaluate_value(0);
    assert_eq!(val, Some(super::super::property_engine::PropertyValue::F32(0.5)));
}

#[test]
fn test_track_field_ref_evaluate_value_vec2() {
    let (timeline, id) = create_world_vec2_keyframe(ActorField::Position, 0, [100.0, 200.0]);
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::Position).unwrap();
    let val = rf.evaluate_value(0);
    assert_eq!(val, Some(super::super::property_engine::PropertyValue::Vec2([100.0, 200.0])));
}

#[test]
fn test_track_field_ref_evaluate_value_color() {
    let (timeline, id) = create_world_vec4_keyframe(ActorField::Color, 0, [1.0, 0.0, 0.0, 1.0]);
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::Color).unwrap();
    let val = rf.evaluate_value(0);
    assert_eq!(
        val,
        Some(super::super::property_engine::PropertyValue::Color([1.0, 0.0, 0.0, 1.0]))
    );
}

#[test]
fn test_track_field_ref_has_keyframe_at() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    timeline
        .world_mut()
        .style_mut(id)
        .opacity
        .ensure(1.0)
        .add_keyframe(500, 0.5, Easing::Linear);
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::Opacity).unwrap();
    assert!(rf.has_keyframe_at(500));
    assert!(!rf.has_keyframe_at(0));
    assert!(!rf.has_keyframe_at(1000));
}

#[test]
fn test_track_field_ref_keyframe_count() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    let style = timeline.world_mut().style_mut(id);
    style.opacity.ensure(1.0).add_keyframe(0, 1.0, Easing::Linear);
    style.opacity.ensure(1.0).add_keyframe(500, 0.5, Easing::Linear);
    style.opacity.ensure(0.5).add_keyframe(1000, 0.0, Easing::Linear);
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::Opacity).unwrap();
    assert_eq!(rf.keyframe_count(), 3);
}

#[test]
fn test_track_field_ref_keyframe_times() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    let style = timeline.world_mut().style_mut(id);
    style.opacity.ensure(1.0).add_keyframe(1000, 0.0, Easing::Linear);
    style.opacity.ensure(1.0).add_keyframe(0, 1.0, Easing::Linear);
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::Opacity).unwrap();
    let mut times = rf.keyframe_times();
    times.sort();
    assert_eq!(times, vec![0, 1000]);
}

#[test]
fn test_track_field_ref_keyframe_easing() {
    let (mut timeline, id) = timeline_with_actor("test", "Rect");
    let style = timeline.world_mut().style_mut(id);
    style.opacity.ensure(1.0).add_keyframe(0, 1.0, Easing::EaseOut);
    style.opacity.ensure(0.0).add_keyframe(500, 0.0, Easing::Linear);
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::Opacity).unwrap();
    assert_eq!(rf.keyframe_easing(0), Some(Easing::EaseOut));
    assert_eq!(rf.keyframe_easing(500), Some(Easing::Linear));
    assert_eq!(rf.keyframe_easing(999), None);
}

#[test]
fn test_track_field_ref_keyframe_count_none_for_empty() {
    let (timeline, id) = timeline_with_actor("test", "Rect");
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::Opacity).unwrap();
    assert_eq!(rf.keyframe_count(), 0);
}

#[test]
fn test_track_field_ref_evaluate_value_none_for_position_binding() {
    let (timeline, id) = timeline_with_actor("test", "Rect");
    let fields = timeline.world().fields(id).expect("entity fields");
    let rf = fields.field_ref(ActorField::PositionBinding).unwrap();
    assert!(rf.evaluate_value(0).is_none());
}

// Cache invalidation

#[test]
fn test_set_default_value_invalidates_cache() {
    let mut track = PropertyTrack::new(10.0);
    track.add_keyframe(0, 10.0, Easing::Linear);
    track.add_keyframe(1000, 20.0, Easing::Linear);
    assert_eq!(track.evaluate(500), 15.0);
    track.set_default_value(0.0);
    assert_eq!(track.evaluate(500), 15.0); // Interpolation still works

    track.keyframes_mut().clear();
    assert_eq!(track.evaluate(500), 0.0);
}

#[test]
fn test_keyframes_mut_invalidates_cache() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(0, 0.0, Easing::Linear);
    track.add_keyframe(1000, 100.0, Easing::Linear);
    assert_eq!(track.evaluate(500), 50.0);
    track.keyframes_mut().insert(2000, (200.0, Easing::Linear));
    assert_eq!(track.evaluate(1500), 150.0);
}

#[test]
fn test_clone_resets_cache_to_none() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(0, 0.0, Easing::Linear);
    track.add_keyframe(1000, 100.0, Easing::Linear);
    let _ = track.evaluate(500);
    let cloned = track.clone();
    assert_eq!(cloned.evaluate(500), 50.0);
}

// Accessor methods

#[test]
fn test_default_value_returns_correct_reference() {
    let track = PropertyTrack::new(42.0);
    assert_eq!(*track.default_value(), 42.0);
}

#[test]
fn test_keyframes_returns_correct_reference() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(0, 10.0, Easing::Linear);
    track.add_keyframe(1000, 20.0, Easing::EaseOut);
    let kfs = track.keyframes();
    assert_eq!(kfs.len(), 2);
    assert_eq!(kfs.get(&0), Some(&(10.0, Easing::Linear)));
    assert_eq!(kfs.get(&1000), Some(&(20.0, Easing::EaseOut)));
}

#[test]
fn test_set_default_value_updates_value() {
    let mut track = PropertyTrack::new(10.0);
    assert_eq!(*track.default_value(), 10.0);
    track.set_default_value(99.0);
    assert_eq!(*track.default_value(), 99.0);
}

#[test]
fn test_keyframes_mut_allows_mutation() {
    let mut track = PropertyTrack::new(0.0);
    track.add_keyframe(0, 10.0, Easing::Linear);
    track.add_keyframe(1000, 20.0, Easing::Linear);
    {
        let kfs = track.keyframes_mut();
        // Insert a new keyframe
        kfs.insert(500, (15.0, Easing::EaseIn));
    }
    assert_eq!(track.keyframes().len(), 3);
    assert_eq!(track.keyframes().get(&500), Some(&(15.0, Easing::EaseIn)));
}

#[test]
fn test_missing_properties() {
    let style = crate::timeline::animation_track::StyleTracks::default();
    let geometry = crate::timeline::animation_track::GeometryTracks::default();

    assert_eq!(geometry.position.get(0, [0.0, 0.0]), [0.0, 0.0]);
    assert_eq!(
        geometry.placement_mode.get(0, PlacementMode::LayoutManaged),
        PlacementMode::LayoutManaged
    );
    assert_eq!(
        geometry.position_binding.get(0, PositionBinding::Absolute),
        PositionBinding::Absolute
    );
    assert_eq!(geometry.size.get(0, [50.0, 50.0]), [50.0, 50.0]);
    let shape = crate::timeline::animation_track::ShapeTracks::default();
    assert_eq!(shape.line_from.get(0, [-50.0, 0.0]), [-50.0, 0.0]);
    assert_eq!(shape.line_to.get(0, [50.0, 0.0]), [50.0, 0.0]);
    assert_eq!(
        shape.arc_angles.get(0, [0.0, std::f32::consts::PI]),
        [0.0, std::f32::consts::PI]
    );
    assert_eq!(style.color.get(0, [1.0, 1.0, 1.0, 1.0]), [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(shape.shape_type.get(0, ShapeType::Rect), ShapeType::Rect);
    assert_eq!(style.opacity.get(0, 1.0), 1.0);
}

#[test]
fn cold_track_boxing_keeps_tier_structs_compact() {
    use std::mem::size_of;
    let geom_size = size_of::<crate::timeline::animation_track::GeometryTracks>();
    let style_size = size_of::<crate::timeline::animation_track::StyleTracks>();
    let text_size = size_of::<crate::timeline::animation_track::TextTracks>();
    let shape_size = size_of::<crate::timeline::animation_track::ShapeTracks>();
    let meta_size = size_of::<crate::timeline::world::EntityMeta>();
    let pt_f32 = size_of::<PropertyTrack<f32>>();
    let pt_vec2 = size_of::<PropertyTrack<[f32; 2]>>();
    let tl_size = size_of::<Timeline>();
    assert!(pt_f32 <= 104, "PropertyTrack<f32> grew unexpectedly: {pt_f32}");
    assert!(pt_vec2 <= 120, "PropertyTrack<[f32;2]> grew unexpectedly: {pt_vec2}");
    assert!(tl_size <= 7232, "Timeline grew unexpectedly: {tl_size}");
    // Bounds are the measured size plus 64 bytes of alignment headroom: the
    // cold boxed tracks and the slimmer `PropertyTrack` (no `last_evaluated`,
    // no `Keyframes::Two`) must not silently regrow a tier.
    assert!(geom_size <= 496, "GeometryTracks grew unexpectedly: {geom_size}");
    assert!(style_size <= 376, "StyleTracks grew unexpectedly: {style_size}");
    assert!(text_size <= 592, "TextTracks grew unexpectedly: {text_size}");
    assert!(shape_size <= 352, "ShapeTracks grew unexpectedly: {shape_size}");
    assert_eq!(meta_size, 16, "EntityMeta must stay 16 bytes: {meta_size}");
}

#[cfg(feature = "serde")]
#[test]
fn cold_boxed_tracks_round_trip_through_serde_json() {
    let mut geometry = crate::timeline::animation_track::GeometryTracks::default();
    geometry
        .position
        .ensure([1.0, 2.0])
        .add_keyframe(100, [3.0, 4.0], Easing::Linear);
    geometry
        .motion_offset
        .ensure([0.0, 0.0])
        .add_keyframe(200, [5.0, 6.0], Easing::Linear);
    geometry.extras_mut().callout_target.ensure(String::new()).add_keyframe(
        0,
        "target_actor".to_string(),
        Easing::Linear,
    );
    geometry.extras_mut().mask_clip = Some(Box::new(crate::timeline::animation_track::MaskClip {
        label: "clip_rect".to_string(),
        id: None,
    }));

    let mut style = crate::timeline::animation_track::StyleTracks::default();
    style.opacity.ensure(1.0).add_keyframe(100, 0.5, Easing::Linear);
    style
        .extras_mut()
        .dash_offset
        .ensure(0.0)
        .add_keyframe(150, 12.0, Easing::Linear);
    style
        .extras_mut()
        .blend
        .ensure(crate::timeline::animation_track::BlendMode::Normal)
        .add_keyframe(0, crate::timeline::animation_track::BlendMode::Screen, Easing::Linear);

    let mut text = crate::timeline::animation_track::TextTracks::default();
    text.font_size.ensure(48.0).add_keyframe(0, 32.0, Easing::Linear);
    text.letter_spacing.ensure(0.0).add_keyframe(250, 2.5, Easing::Linear);

    let g_json = serde_json::to_string(&geometry).unwrap();
    let g_de: crate::timeline::animation_track::GeometryTracks =
        serde_json::from_str(&g_json).unwrap();
    assert_eq!(g_de.motion_offset.get(200, [0.0, 0.0]), [5.0, 6.0]);
    assert_eq!(g_de.extras().unwrap().callout_target.get(0, String::new()), "target_actor");
    assert_eq!(
        g_de.extras().unwrap().mask_clip.as_deref().map(|c| c.label.as_str()),
        Some("clip_rect")
    );

    let s_json = serde_json::to_string(&style).unwrap();
    let s_de: crate::timeline::animation_track::StyleTracks =
        serde_json::from_str(&s_json).unwrap();
    assert_eq!(s_de.extras().unwrap().dash_offset.get(150, 0.0), 12.0);
    assert_eq!(
        s_de.extras()
            .unwrap()
            .blend
            .get(0, crate::timeline::animation_track::BlendMode::Normal),
        crate::timeline::animation_track::BlendMode::Screen
    );

    let t_json = serde_json::to_string(&text).unwrap();
    let t_de: crate::timeline::animation_track::TextTracks = serde_json::from_str(&t_json).unwrap();
    assert_eq!(t_de.letter_spacing.get(250, 0.0), 2.5);
}

#[test]
fn blend_mode_is_one_byte_and_roundtrips_all_css_names() {
    use crate::timeline::animation_track::BlendMode;

    assert_eq!(std::mem::size_of::<BlendMode>(), 1);
    assert_eq!(BlendMode::Normal.to_peniko_mix(), None);
    assert_eq!(BlendMode::from_str_name(""), Some(BlendMode::Normal));
    assert_eq!(BlendMode::from_str_name("bogus"), None);

    let all = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Darken,
        BlendMode::Lighten,
        BlendMode::ColorDodge,
        BlendMode::ColorBurn,
        BlendMode::HardLight,
        BlendMode::SoftLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ];
    for mode in all {
        assert_eq!(BlendMode::from_str_name(mode.as_str()), Some(mode));
        if mode != BlendMode::Normal {
            assert!(mode.to_peniko_mix().is_some());
        }
    }
}
