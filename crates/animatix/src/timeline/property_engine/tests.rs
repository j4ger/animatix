use super::*;
use crate::easing::Easing;
use crate::timeline::PlacementMode;
use crate::timeline::animation_track::CalloutPlace;
use crate::timeline::property_registry::ActorField;
use crate::timeline::{Interpolate, ShapeType, TrackAccessor};

#[test]
fn enum_boundary_shape_type_roundtrips() {
    let value = ShapeType::Arrow;
    assert_eq!(value.name(), "Arrow");
    assert_eq!(ShapeType::from_name(value.name()), Some(value));
    assert_eq!(value.to_property_value(), PropertyValue::Enum("Arrow".to_string()));
}

#[test]
fn enum_boundary_placement_mode_roundtrips() {
    let value = PlacementMode::Manual;
    assert_eq!(value.name(), "manual");
    assert_eq!(PlacementMode::from_name(value.name()), Some(value));
    assert_eq!(value.to_property_value(), PropertyValue::Enum("manual".to_string()));
}

#[test]
fn enum_boundary_callout_place_roundtrips() {
    let value = CalloutPlace::Left;
    assert_eq!(value.name(), "left");
    assert_eq!(CalloutPlace::from_name(value.name()), Some(value));
    assert_eq!(value.to_property_value(), PropertyValue::Enum("left".to_string()));
}

#[test]
fn tagged_property_routes_through_actor_plan() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let field = ActorField::Tagged("legend_title");
    timeline.world_mut().write_property_field(
        id,
        field,
        PropertyValue::String("Revenue".to_string()),
        0,
        0,
        Easing::Linear,
        &mut vec![],
    );
    assert_eq!(
        timeline.world().read_property_value(id, field, 0),
        Some(PropertyValue::String("Revenue".to_string()))
    );

    timeline.world_mut().write_property_field(
        id,
        field,
        PropertyValue::String("Costs".to_string()),
        0,
        1000,
        Easing::EaseInOut,
        &mut vec![],
    );
    assert!(timeline.world().property_has_keyframes(id, field));
    assert!(timeline.world().property_has_keyframe_at(id, field, 1000));
    assert_eq!(timeline.world().property_keyframe_times(id, field), vec![0, 1000]);
    assert_eq!(
        timeline.world().property_keyframe_easing(id, field, 1000),
        Some(Easing::EaseInOut)
    );
}
#[test]
fn property_plan_slot_writes_and_reads_without_string_lookup() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let position = crate::timeline::property_id("position").expect("position is registered");

    assert!(write_property_plan_slot(
        timeline.world_mut().property_plan_mut(id),
        position,
        crate::timeline::PropertyKind::Vec2,
        PropertyValue::Vec2([10.0, 20.0]),
        0,
        0,
        Easing::Linear,
    ));
    assert_eq!(
        read_property_plan_slot(timeline.world().property_plan(id), position, 0),
        Some(PropertyValue::Vec2([10.0, 20.0]))
    );

    assert!(write_property_plan_slot(
        timeline.world_mut().property_plan_mut(id),
        position,
        crate::timeline::PropertyKind::Vec2,
        PropertyValue::Vec2([110.0, 20.0]),
        0,
        1000,
        Easing::Linear,
    ));
    let slot = timeline.world().property_plan(id).get(position).expect("position slot");
    assert_eq!(slot.track.sample(500), Some(PropertyValue::Vec2([60.0, 20.0])));
}

/// Write and read one property through `World`, which owns the value tiers.
///
/// The track alone cannot reach component-backed fields now that the geometry,
/// style, shape, text and highlight tiers live in `World`, so round-trips go
/// through it.
fn world_write_read_roundtrip(
    timeline: &mut crate::timeline::Timeline,
    id: crate::timeline::EntityId,
    field: ActorField,
    value: PropertyValue,
    time_ms: u64,
) -> Option<PropertyValue> {
    timeline.world_mut().write_property_field(
        id,
        field,
        value,
        time_ms,
        time_ms,
        Easing::Linear,
        &mut vec![],
    );
    timeline.world().read_property_value(id, field, time_ms)
}

// write/read round-trip

#[test]
fn test_write_read_roundtrip_f32_fields() {
    let cases: &[(&str, ActorField, f32)] = &[
        ("Rect", ActorField::Opacity, 0.75),
        ("Rect", ActorField::MinWidth, 200.0),
        ("Rect", ActorField::MaxHeight, 800.0),
        ("Rect", ActorField::MinHeight, 300.0),
        ("Text", ActorField::LetterSpacing, 2.5),
    ];
    for &(ty, field, value) in cases {
        let mut timeline = crate::timeline::Timeline::new();
        let id = timeline.world_mut().spawn("test", ty);
        let result =
            world_write_read_roundtrip(&mut timeline, id, field, PropertyValue::F32(value), 500);
        assert_eq!(result, Some(PropertyValue::F32(value)), "{field:?}");
    }
}

#[test]
fn test_write_read_roundtrip_vec2() {
    // position is geometry-tier storage owned by `World`.
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let result = world_write_read_roundtrip(
        &mut timeline,
        id,
        ActorField::Position,
        PropertyValue::Vec2([100.0, 200.0]),
        500,
    );
    assert_eq!(result, Some(PropertyValue::Vec2([100.0, 200.0])));
}

#[test]
fn test_write_read_roundtrip_color() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let result = world_write_read_roundtrip(
        &mut timeline,
        id,
        ActorField::Color,
        PropertyValue::Color([1.0, 0.0, 0.0, 1.0]),
        500,
    );
    assert_eq!(result, Some(PropertyValue::Color([1.0, 0.0, 0.0, 1.0])));
}

#[test]
fn test_write_read_roundtrip_vec4() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let result = world_write_read_roundtrip(
        &mut timeline,
        id,
        ActorField::StrokeColor,
        PropertyValue::Vec4([0.0, 1.0, 0.0, 0.5]),
        500,
    );
    assert_eq!(result, Some(PropertyValue::Color([0.0, 1.0, 0.0, 0.5])));
}

#[test]
fn test_write_read_roundtrip_transform() {
    // transform is geometry-tier storage owned by `World`.
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let result = world_write_read_roundtrip(
        &mut timeline,
        id,
        ActorField::Transform,
        PropertyValue::Transform([2.0, 0.0, 0.0, 2.0, 50.0, 100.0]),
        500,
    );
    assert_eq!(result, Some(PropertyValue::Transform([2.0, 0.0, 0.0, 2.0, 50.0, 100.0])));
}

#[test]
fn test_write_read_roundtrip_string() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Text");
    let result = world_write_read_roundtrip(
        &mut timeline,
        id,
        ActorField::FontFamily,
        PropertyValue::String("Arial".to_string()),
        500,
    );
    assert_eq!(result, Some(PropertyValue::String("Arial".to_string())));
}

/// The tagged tier is still `legend`'s canonical storage (and the read-only
/// fallback for persisted files that predate typed fields), so tagged writes
/// and reads must keep round-tripping.
#[test]
fn test_write_read_roundtrip_tagged_bool() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    timeline.world_mut().write_property_field(
        id,
        ActorField::Tagged("legend"),
        PropertyValue::Bool(false),
        500,
        500,
        Easing::Linear,
        &mut vec![],
    );
    assert_eq!(
        timeline.world().read_property_value(id, ActorField::Tagged("legend"), 500),
        Some(PropertyValue::Bool(false))
    );
}

/// `callout_place` writes to the typed geometry track; it must not create
/// a duplicate untyped tagged entry that could drift.
#[test]
fn callout_place_writes_only_the_typed_geometry_track() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("callout", "Callout");
    let mut diagnostics = Vec::new();

    timeline.world_mut().write_property_field(
        id,
        ActorField::Tagged("callout_place"),
        PropertyValue::Enum("left".to_string()),
        0,
        0,
        Easing::Linear,
        &mut diagnostics,
    );

    assert!(
        timeline.world().property_plan(id).is_empty(),
        "callout_place must not create an untyped plan slot"
    );
    assert_eq!(
        timeline.world().read_property_value(id, ActorField::CalloutPlace, 0),
        Some(PropertyValue::Enum("left".to_string()))
    );
}

#[test]
fn test_property_value_interpolation_rules() {
    let a = PropertyValue::F32(0.0);
    let b = PropertyValue::F32(100.0);
    assert_eq!(a.interpolate(&b, 0.5), PropertyValue::F32(50.0));

    let hidden = PropertyValue::Bool(false);
    let shown = PropertyValue::Bool(true);
    assert_eq!(hidden.interpolate(&shown, 0.25), PropertyValue::Bool(false));
    assert_eq!(hidden.interpolate(&shown, 0.75), PropertyValue::Bool(true));

    let left = PropertyValue::String("left".to_string());
    let right = PropertyValue::String("right".to_string());
    assert_eq!(left.interpolate(&right, 0.25), left);
    assert_eq!(left.interpolate(&right, 0.75), right);

    // Cross-variant transitions snap at the midpoint.
    assert_eq!(hidden.interpolate(&right, 0.25), hidden);
    assert_eq!(hidden.interpolate(&right, 0.75), right);
}

#[test]
fn test_tagged_auto_transition_snaps_cross_variant() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let mut diag = Vec::new();
    timeline.world_mut().write_property_field(
        id,
        ActorField::Tagged("legend"),
        PropertyValue::Bool(false),
        0,
        1000,
        Easing::Linear,
        &mut diag,
    );
    timeline.world_mut().write_property_field(
        id,
        ActorField::Tagged("legend"),
        PropertyValue::String("Revenue".to_string()),
        1000,
        2000,
        Easing::Linear,
        &mut diag,
    );

    assert_eq!(
        timeline.world().read_property_value(id, ActorField::Tagged("legend"), 1250),
        Some(PropertyValue::Bool(false))
    );
    assert_eq!(
        timeline.world().read_property_value(id, ActorField::Tagged("legend"), 1750),
        Some(PropertyValue::String("Revenue".to_string()))
    );
}

#[test]
fn test_write_read_roundtrip_highlight_color() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Math");
    timeline.world_mut().write_property_field(
        id,
        ActorField::HighlightColor,
        PropertyValue::Vec4([1.0, 0.0, 0.0, 1.0]),
        500,
        500,
        Easing::Linear,
        &mut vec![],
    );
    assert_eq!(
        timeline.world().read_property_value(id, ActorField::HighlightColor, 500),
        Some(PropertyValue::Color([1.0, 0.0, 0.0, 1.0]))
    );
}

#[test]
fn test_write_read_roundtrip_highlight_opacity() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Math");
    timeline.world_mut().write_property_field(
        id,
        ActorField::HighlightOpacity,
        PropertyValue::F32(0.5),
        500,
        500,
        Easing::Linear,
        &mut vec![],
    );
    assert_eq!(
        timeline.world().read_property_value(id, ActorField::HighlightOpacity, 500),
        Some(PropertyValue::F32(0.5))
    );
}

#[test]
fn test_write_read_roundtrip_with_duration_uses_linear_easing_at_start() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let mut diag = vec![];
    timeline.world_mut().write_property_field(
        id,
        ActorField::Opacity,
        PropertyValue::F32(0.5),
        0,    // t_start
        1000, // t_end
        Easing::EaseOut,
        &mut diag,
    );
    // Should have keyframes at 0 (start snapshot) and 1000 (end value)
    let world = timeline.world();
    assert_eq!(world.property_keyframe_count(id, ActorField::Opacity), 2);
    assert_eq!(world.property_keyframe_easing(id, ActorField::Opacity, 0), Some(Easing::Linear));
    assert_eq!(
        world.property_keyframe_easing(id, ActorField::Opacity, 1000),
        Some(Easing::EaseOut)
    );
}

#[test]
fn adjacent_timed_assignments_preserve_the_first_segments_easing() {
    let source = r#"
#0s
rotor: Rect, rotation: 0
space: Space3D {
    ball: Sphere, xyz: (0, 0, 0), radius: 20
}
rotor.rotation = 1.047197551 [1s, ease: spring(2, 9)]
ball.xyz = (0, 0, 60) [1s, ease: spring(2, 9)]

#1s
rotor.rotation = 2.094395102 [1s]
ball.xyz = (0, 0, 120) [1s]
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let timeline = crate::timeline::Timeline::build(&ast.unwrap());
    let world = timeline.world();
    let read = |entity, property, tick| {
        let id = timeline.get_entity_id(entity).unwrap();
        let schema = crate::timeline::property_registry::lookup_property(property).unwrap();
        world.read_property_value_or_default(id, schema, tick)
    };
    let angle = std::f32::consts::FRAC_PI_3;
    assert_eq!(read("rotor", "rotation", 350), PropertyValue::F32(angle));
    let PropertyValue::F32(later) = read("rotor", "rotation", 700) else {
        panic!("expected a scalar rotation");
    };
    assert!((later.to_degrees() - 45.21).abs() < 0.05, "{later}");
    assert_eq!(read("rotor", "rotation", 1000), PropertyValue::F32(angle));
    assert_eq!(read("rotor", "rotation", 2000), PropertyValue::F32(2.0 * angle));
    let PropertyValue::Vec3(point) = read("ball", "xyz", 350) else {
        panic!("expected a model-space position");
    };
    assert!((point[2] - 89.79).abs() < 0.01, "{point:?}");
    assert_eq!(read("ball", "xyz", 1000), PropertyValue::Vec3([0., 0., 60.]));
}

#[test]
fn plan_slot_seed_preserves_the_eased_endpoint_and_instant_guard() {
    use crate::timeline::{PropertyKind, Timeline, property_id};
    let mut timeline = Timeline::new();
    let entity = timeline.world_mut().spawn("test", "Rect");
    let slot = property_id("position").unwrap();
    let plan = timeline.world_mut().property_plan_mut(entity);
    for (from, to, value, easing) in [
        (0, 0, 0.0, Easing::Linear),
        (0, 1000, 100.0, Easing::EaseOut),
        (1000, 2000, 200.0, Easing::EaseIn),
        (2001, 2001, 300.0, Easing::Linear),
    ] {
        assert!(write_property_plan_slot(
            plan,
            slot,
            PropertyKind::Vec2,
            PropertyValue::Vec2([value, 0.]),
            from,
            to,
            easing
        ));
    }
    assert_eq!(plan.keyframe_easing(slot, 1000), Some(Easing::EaseOut));
    assert_eq!(plan.keyframe_easing(slot, 2000), Some(Easing::EaseIn));
    for (time, x) in [
        (500, 75.),
        (1000, 100.),
        (1500, 125.),
        (2000, 200.),
        (2001, 300.),
    ] {
        assert_eq!(read_property_plan_slot(plan, slot, time), Some(PropertyValue::Vec2([x, 0.])));
    }
}

#[test]
fn test_read_property_value_or_default_falls_back() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let schema = crate::timeline::property_registry::lookup_property("opacity").unwrap();
    let val = timeline.world().read_property_value_or_default(id, schema, 0);
    assert_eq!(val, PropertyValue::F32(1.0));
}

#[test]
fn test_property_has_keyframes() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    timeline
        .world_mut()
        .style_mut(id)
        .opacity
        .ensure(1.0)
        .add_keyframe(500, 0.5, Easing::Linear);
    assert!(timeline.world().property_has_keyframes(id, ActorField::Opacity));
    assert!(!timeline.world().property_has_keyframes(id, ActorField::Rotation));
}

#[test]
fn test_property_has_keyframe_at() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    timeline
        .world_mut()
        .style_mut(id)
        .opacity
        .ensure(1.0)
        .add_keyframe(500, 0.5, Easing::Linear);
    assert!(timeline.world().property_has_keyframe_at(id, ActorField::Opacity, 500));
    assert!(!timeline.world().property_has_keyframe_at(id, ActorField::Opacity, 0));
}

#[test]
fn test_property_keyframe_times_sorted() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let style = timeline.world_mut().style_mut(id);
    style.opacity.ensure(1.0).add_keyframe(1000, 0.0, Easing::Linear);
    style.opacity.ensure(1.0).add_keyframe(0, 1.0, Easing::Linear);
    let times = timeline.world().property_keyframe_times(id, ActorField::Opacity);
    assert_eq!(times, vec![0, 1000]);
}

#[test]
fn test_property_keyframe_count() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    let style = timeline.world_mut().style_mut(id);
    style.opacity.ensure(1.0).add_keyframe(0, 1.0, Easing::Linear);
    style.opacity.ensure(1.0).add_keyframe(500, 0.5, Easing::Linear);
    assert_eq!(timeline.world().property_keyframe_count(id, ActorField::Opacity), 2);
    assert_eq!(timeline.world().property_keyframe_count(id, ActorField::Rotation), 0);
}

#[test]
fn test_property_keyframe_easing() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("test", "Rect");
    timeline
        .world_mut()
        .style_mut(id)
        .opacity
        .ensure(1.0)
        .add_keyframe(0, 1.0, Easing::EaseInOut);
    let easing = timeline.world().property_keyframe_easing(id, ActorField::Opacity, 0);
    assert_eq!(easing, Some(Easing::EaseInOut));
}

#[test]
fn instant_future_writes_preserve_semantic_defaults_for_scalar_fields() {
    // These fields share f32 storage, but their semantic defaults differ.
    // Filled Rects have no stroke; stroke-primary Lines start at width 2.
    // Keep both cases so the World dispatch must honor actor capabilities,
    // while nonzero defaults still catch an unseeded instant-write fence.
    for (ty, field, default, target) in [
        ("Group", ActorField::Scale, 1.0, 0.25),
        ("Rect", ActorField::Opacity, 1.0, 0.5),
        ("Rect", ActorField::StrokeWidth, 0.0, 8.0),
        ("Line", ActorField::StrokeWidth, 2.0, 8.0),
    ] {
        let mut timeline = crate::timeline::Timeline::new();
        let id = timeline.world_mut().spawn("test", ty);
        let mut diagnostics = Vec::new();
        timeline.world_mut().write_property_field(
            id,
            field,
            PropertyValue::F32(target),
            1000,
            1000,
            Easing::Linear,
            &mut diagnostics,
        );
        assert!(diagnostics.is_empty(), "{ty}.{field:?}: {diagnostics:?}");
        for time_ms in [0, 500, 999, 1000, 1500, 0] {
            let expected = if time_ms < 1000 { default } else { target };
            assert_eq!(
                timeline.world().read_property_value(id, field, time_ms),
                Some(PropertyValue::F32(expected)),
                "{ty}.{field:?} at {time_ms}ms"
            );
        }
    }
}

#[test]
fn instant_future_writes_preserve_vector_and_transform_defaults() {
    // All typed writers delegate to write_track, including nonzero vectors
    // and affine identity. Do not special-case just scale in the fix.
    let mut vector = None;
    declaration::write_vec2(
        &mut vector,
        PropertyValue::Vec2([10.0, 20.0]),
        1000,
        1000,
        Easing::Linear,
        [-50.0, 0.0],
        false,
        true,
    );
    let mut color: Option<crate::timeline::PropertyTrack<[f32; 4]>> = None;
    declaration::write_vec4_into(
        &mut color,
        PropertyValue::Color([1.0, 0.0, 0.0, 1.0]),
        1000,
        1000,
        Easing::Linear,
        [1.0; 4],
        false,
        true,
    );
    let mut transform: Option<crate::timeline::PropertyTrack<[f32; 6]>> = None;
    let identity = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let scaled = [0.25, 0.0, 0.0, 0.25, 0.0, 0.0];
    declaration::write_transform_into(
        &mut transform,
        PropertyValue::Transform(scaled),
        1000,
        1000,
        Easing::Linear,
        identity,
        false,
        true,
    );
    for time_ms in [0, 500, 999] {
        assert_eq!(vector.get(time_ms, [0.0; 2]), [-50.0, 0.0]);
        assert_eq!(color.get(time_ms, [0.0; 4]), [1.0; 4]);
        assert_eq!(transform.get(time_ms, [0.0; 6]), identity);
    }
    assert_eq!(vector.get(1000, [0.0; 2]), [10.0, 20.0]);
    assert_eq!(color.get(1000, [0.0; 4]), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(transform.get(1000, [0.0; 6]), scaled);
}

#[test]
fn instant_future_write_preserves_existing_track_instead_of_reseeding_default() {
    let mut scale = None;
    declaration::write_f32(
        &mut scale,
        PropertyValue::F32(2.0),
        0,
        0,
        Easing::Linear,
        1.0,
        false,
        false,
    );
    declaration::write_f32(
        &mut scale,
        PropertyValue::F32(0.25),
        1000,
        1000,
        Easing::Linear,
        1.0,
        false,
        true,
    );
    for time_ms in [0, 500, 999] {
        assert_eq!(scale.get(time_ms, 1.0), 2.0);
    }
    assert_eq!(scale.get(1000, 1.0), 0.25);
}

#[test]
fn declarations_seed_the_same_radian_rotation_as_assignments() {
    let source = r#"
#0s
tile: Rect, at: (140, 120), size: (80, 20), rotation: pi / 2
rig: Group, at: (340, 170), rotation: pi / 2 {
    mark: Rect, at: (80, 0), size: (20, 20)
}
control: Rect, at: (560, 120), size: (80, 20)
control.rotation = pi / 2 [0s]
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let timeline = crate::timeline::Timeline::build(&ast.unwrap());
    let rotation = crate::timeline::property_registry::lookup_property("rotation").unwrap();
    for label in ["control", "tile", "rig"] {
        let id = timeline.get_entity_id(label).unwrap();
        assert_eq!(
            timeline.world().read_property_value_or_default(id, rotation, 0),
            PropertyValue::F32(std::f32::consts::FRAC_PI_2),
            "{label}",
        );
    }
}

#[test]
fn tagged_callout_place_reads_and_introspects_typed_geometry_track() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("callout", "Callout");
    let mut diagnostics = Vec::new();

    timeline.world_mut().write_property_field(
        id,
        ActorField::Tagged("callout_place"),
        PropertyValue::Enum("left".to_string()),
        0,
        250,
        Easing::EaseOut,
        &mut diagnostics,
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");

    let place_schema =
        crate::timeline::property_registry::lookup_property("place").expect("place schema");
    assert_eq!(
        timeline
            .world()
            .read_property_value(id, ActorField::Tagged("callout_place"), 250),
        Some(PropertyValue::Enum("left".to_string()))
    );
    assert_eq!(
        timeline.world().read_property_value_or_default(id, place_schema, 250),
        PropertyValue::Enum("left".to_string())
    );
    assert!(timeline.world().has_keyframe_at(id, "place", 250));
    assert_eq!(timeline.world().keyframe_easing_for(id, "place", 250), Some(Easing::EaseOut));
}

#[test]
fn read_property_value_or_default_honors_plan_slot_values() {
    let mut timeline = crate::timeline::Timeline::new();
    let id = timeline.world_mut().spawn("card", "Rect");
    let opacity_schema =
        crate::timeline::property_registry::lookup_property("opacity").expect("opacity schema");
    let opacity_id =
        crate::timeline::property_registry::property_id("opacity").expect("opacity id");
    timeline
        .world_mut()
        .property_plan_mut(id)
        .ensure_slot(opacity_id, crate::timeline::plan::PropertyKind::F32)
        .track
        .add_keyframe(0, PropertyValue::F32(0.35));

    assert_eq!(
        timeline.world().read_property_value_or_default(id, opacity_schema, 0),
        PropertyValue::F32(0.35)
    );
}
