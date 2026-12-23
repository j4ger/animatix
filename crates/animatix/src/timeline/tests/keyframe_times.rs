use super::*;

fn keyframe_times_s_timeline() -> Timeline {
    let mut timeline = Timeline::new();
    // Remove the default background_color keyframe at 0 so it doesn't pollute results
    timeline.background_color.keyframes_mut().clear();
    timeline
}

#[test]
fn test_keyframe_times_s_collects_all_fields() {
    let mut timeline = keyframe_times_s_timeline();

    // Add keyframes to various fields
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("test", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .style_mut(id)
        .opacity
        .ensure(1.0)
        .add_keyframe(1000, 0.5, Easing::Linear);
    std::sync::Arc::make_mut(&mut timeline.world)
        .geometry_mut(id)
        .position
        .ensure([0.0, 0.0])
        .add_keyframe(2000, [100.0, 0.0], Easing::Linear);
    std::sync::Arc::make_mut(&mut timeline.world)
        .geometry_mut(id)
        .transform
        .ensure([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
        .add_keyframe(3000, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0], Easing::Linear);
    let times = timeline.keyframe_times_s();
    // Times in seconds: 1.0 (opacity), 2.0 (position), 3.0 (transform)
    assert_eq!(times.len(), 3, "Got: {:?}", times);
    assert!(times.contains(&1.0));
    assert!(times.contains(&2.0));
    assert!(times.contains(&3.0));
}

#[test]
fn test_keyframe_times_s_includes_highlight_fields() {
    let mut timeline = keyframe_times_s_timeline();
    // Highlight fields apply to Math actors

    let id = timeline.world_mut().spawn("test", "Math");
    timeline
        .world_mut()
        .ensure_highlight(id)
        .highlight_color
        .ensure([0.3, 0.5, 1.0, 1.0])
        .add_keyframe(500, [1.0, 0.0, 0.0, 1.0], Easing::Linear);
    timeline
        .world_mut()
        .ensure_highlight(id)
        .highlight_opacity
        .ensure(0.0)
        .add_keyframe(2500, 0.8, Easing::Linear);
    let term = timeline.world_mut().ensure_highlight(id).terms.entry("x".into()).or_default();
    term.fade_to(1700, 2300, 1.0, Easing::Linear);
    term.fade_to(2000, 2100, 0.0, Easing::Linear);
    let times = timeline.keyframe_times_s();
    assert!(times.contains(&1.7) && times.contains(&2.0) && times.contains(&2.1));
    assert!(!times.contains(&2.3), "an interrupted fade stops at the next cue");
    assert!(times.contains(&0.5), "Got: {:?}", times);
    assert!(times.contains(&2.5), "Got: {:?}", times);
}

#[test]
fn test_keyframe_times_s_returns_unique_times() {
    let mut timeline = keyframe_times_s_timeline();

    let id_a = std::sync::Arc::make_mut(&mut timeline.world).spawn("a", "Rect");
    let id_b = std::sync::Arc::make_mut(&mut timeline.world).spawn("b", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .style_mut(id_a)
        .opacity
        .ensure(1.0)
        .add_keyframe(1000, 0.5, Easing::Linear);
    std::sync::Arc::make_mut(&mut timeline.world)
        .style_mut(id_b)
        .opacity
        .ensure(1.0)
        .add_keyframe(1000, 0.0, Easing::Linear);
    let times = timeline.keyframe_times_s();
    // Both tracks have the same keyframe time (1000ms = 1.0s)
    assert_eq!(times.len(), 1, "Should have unique times, got: {:?}", times);
    assert!((times[0] - 1.0).abs() < 0.001);
}

#[test]
fn test_keyframe_times_s_returns_seconds_not_milliseconds() {
    let mut timeline = keyframe_times_s_timeline();
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("test", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .style_mut(id)
        .opacity
        .ensure(1.0)
        .add_keyframe(5000, 0.5, Easing::Linear);
    let times = timeline.keyframe_times_s();
    assert!(!times.contains(&5000.0), "Should be in seconds, not milliseconds");
    assert!(times.contains(&5.0), "5000ms should be 5.0s, got: {:?}", times);
}

#[test]
fn test_keyframe_times_s_includes_background_color() {
    let mut timeline = keyframe_times_s_timeline();
    timeline
        .background_color
        .add_keyframe(3000, [1.0, 0.0, 0.0, 1.0], Easing::Linear);
    let times = timeline.keyframe_times_s();
    assert!(times.contains(&3.0), "Got: {:?}", times);
}

#[test]
fn test_keyframe_times_s_includes_effect_params() {
    let mut timeline = keyframe_times_s_timeline();
    let mut stage = crate::timeline::effects::EffectStage::new(
        "soft".to_string(),
        crate::timeline::effects::EffectId::new("Blur"),
    );
    stage
        .param_track_mut("radius", crate::timeline::effects::EffectParamKind::F32)
        .add_keyframe(500, crate::timeline::property_engine::PropertyValue::F32(8.0));
    let mut effects = crate::timeline::effects::EffectChainTrack::default();
    effects.stages.push(stage);
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("test", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world).effects.insert(id, effects);
    let term = timeline.world_mut().ensure_highlight(id).terms.entry("x".into()).or_default();
    term.fade_to(1700, 2300, 1.0, Easing::Linear);
    term.fade_to(2000, 2100, 0.0, Easing::Linear);
    let times = timeline.keyframe_times_s();
    assert!(times.contains(&1.7) && times.contains(&2.0) && times.contains(&2.1));
    assert!(!times.contains(&2.3), "an interrupted fade stops at the next cue");
    assert!(times.contains(&0.5), "Got: {:?}", times);
}

#[test]
fn test_keyframe_times_s_includes_plot_param_tracks() {
    let mut timeline = keyframe_times_s_timeline();
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("test", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .ensure_plot_payload(id)
        .plot_param_tracks
        .entry("freq".to_string())
        .or_insert_with(|| PropertyTrack::new(1.0))
        .add_keyframe(2000, 2.0, Easing::Linear);
    let times = timeline.keyframe_times_s();
    assert!(times.contains(&2.0));
}

/// `max_item_width` is a geometry lane; an actor animated only through it must
/// still report a duration and count as animated.
#[test]
fn test_max_item_width_drives_keyframe_time_and_animation_scan() {
    let timeline = build_timeline(
        r#"
#0s
box: Rect, size: (100, 40)
#2s
box: Rect, max_item_width: 300
"#,
    );
    let id = timeline.world.get_id("box").expect("box");
    assert_eq!(timeline.world().max_keyframe_time(id), Some(2000));
    assert!(timeline.world().has_any_keyframes(id));
}

#[test]
fn test_keyframe_times_s_empty_when_no_keyframes() {
    let timeline = keyframe_times_s_timeline();
    let times = timeline.keyframe_times_s();
    assert!(times.is_empty());
}

/// The engine once kept its own copy of the easing name table and fell behind:
/// `custom` parsed in the editor and then silently resolved to nothing at
/// build time. Both layers must answer for the same set of names.
#[test]
fn engine_easing_names_cover_the_syntax_registry() {
    for (id, label) in crate::easing::EASING_REGISTRY {
        assert!(
            crate::timeline::parse_easing_name(id).is_some(),
            "{label:?} is offered by the registry but rejected by the engine"
        );
    }
}
