//! Round-trip tests for the non-layout components.

use super::support::build_output;
use animatix_text::transcript::SpeechTranscript;

use crate::timeline::Timeline;
use crate::timeline::property_track::TrackAccessor;
use crate::timeline::{ContainerMetadata, Easing, EntityId, LayoutType, PropertyTrack};

fn sample_transcript() -> SpeechTranscript {
    SpeechTranscript {
        duration: 2.0,
        markers: std::collections::HashMap::from([("intro".to_string(), 0.25)]),
        segments: Vec::new(),
        narration_takes: None,
    }
}

fn sample_container_layout() -> ContainerMetadata {
    ContainerMetadata {
        layout_type: LayoutType::Row,
        gap: [8.0, 4.0],
        padding: [1.0, 2.0, 3.0, 4.0],
        align: "center".to_string(),
        vertical_align: "center".to_string(),
        cols: None,
        child_order: vec![EntityId(0), EntityId(1)],
    }
}

#[test]
fn persistence_auto_color_transcript_components_roundtrip() {
    let mut timeline = Timeline::new();
    let id = timeline.spawn_entity("card", "Rect");
    assert_eq!(timeline.get_entity_id("card"), Some(id));

    // Spawn: an entity carries none of the optional components yet.
    let entity = timeline.entity("card").expect("card must exist");
    assert!(entity.persistence().is_none());
    assert!(entity.auto_color().is_none());
    assert!(entity.transcript().is_none());
    assert!(!timeline.persistence_flag("card"));
    assert_eq!(timeline.auto_color_slot("card"), None);
    assert!(timeline.transcript("card").is_none());

    // Set: every write goes through a Timeline entry point.
    timeline.set_persistence_flag("card", true);
    timeline.set_auto_color_slot("card", 4);
    let transcript = sample_transcript();
    assert!(timeline.set_transcript("card", transcript.clone()));

    // Read: EntityRef accessors and the Timeline helpers agree.
    let entity = timeline.entity("card").expect("card must exist");
    assert_eq!(entity.id(), id);
    assert!(entity.persistence().expect("persistence component").persistent);
    assert_eq!(entity.auto_color().expect("auto-color component").slot, 4);
    assert_eq!(&entity.transcript().expect("transcript component").0, &transcript);

    assert!(timeline.persistence_flag("card"));
    assert_eq!(timeline.auto_color_slot("card"), Some(4));
    assert_eq!(timeline.transcript("card"), Some(&transcript));

    let transcripts: Vec<_> = timeline.transcripts_iter().collect();
    assert_eq!(transcripts.len(), 1);
    assert_eq!(transcripts[0].0, id);
    assert_eq!(transcripts[0].1, &transcript);

    // EntityMut hands out the same components mutably.
    {
        let mut entity = timeline.entity_by_id_mut(id).expect("card must exist");
        entity.persistence_mut().expect("persistence component").persistent = false;
        entity.auto_color_mut().expect("auto-color component").slot = 5;
        entity.transcript_mut().expect("transcript component").0.duration = 3.0;
    }
    assert!(!timeline.persistence_flag("card"));
    assert_eq!(timeline.auto_color_slot("card"), Some(5));
    assert_eq!(timeline.transcript("card").map(|t| t.duration), Some(3.0));

    // Missing labels resolve like the old maps' absent entries.
    assert!(!timeline.persistence_flag("ghost"));
    assert_eq!(timeline.auto_color_slot("ghost"), None);
    assert!(timeline.transcript("ghost").is_none());

    // Replacement (`spawn_replacing`, the carry-injection path) clears the
    // optional components and does not inherit the previous entity's state.
    std::sync::Arc::make_mut(&mut timeline.world).spawn_replacing("card", "Rect");
    let entity = timeline.entity("card").expect("card must exist");
    assert!(entity.persistence().is_none());
    assert!(entity.auto_color().is_none());
    assert!(entity.transcript().is_none());
}

#[test]
fn container_layout_component_roundtrip() {
    let mut timeline = Timeline::new();
    let row_id = timeline.spawn_entity("row", "Row");
    let a_id = timeline.spawn_entity("a", "Rect");

    // Spawn: no optional container-layout component yet.
    let entity = timeline.entity("row").expect("row must exist");
    assert!(entity.container_layout().is_none());
    assert!(timeline.container_layout("row").is_none());
    assert_eq!(timeline.container_layouts().count(), 0);
    assert!(timeline.container_layout_ids().is_empty());

    // Insert: the Timeline setter is the only write entry point.
    let mut metadata = sample_container_layout();
    metadata.child_order = vec![a_id];
    assert!(timeline.set_container_layout("row", metadata.clone()));
    assert!(
        !timeline.set_container_layout("ghost", metadata.clone()),
        "a layout cannot attach to a missing entity"
    );

    // Read through EntityRef and the Timeline helper.
    let entity = timeline.entity("row").expect("row must exist");
    assert_eq!(entity.id(), row_id);
    assert_eq!(entity.container_layout(), Some(&metadata));
    assert_eq!(timeline.container_layout("row"), Some(&metadata));

    // Timeline mutable access invalidates the frame cache.
    let epoch = timeline.content_epoch();
    {
        let layout = timeline.container_layout_mut("row").expect("container layout component");
        layout.gap = [16.0, 16.0];
    }
    assert!(
        timeline.content_epoch() > epoch,
        "container_layout_mut must invalidate the frame cache"
    );
    assert_eq!(timeline.container_layout("row").unwrap().gap, [16.0, 16.0]);

    // EntityMut hands out the same component mutably.
    {
        let mut entity = timeline.entity_mut("row").expect("row must exist");
        entity.container_layout_mut().expect("container layout component").align = "start".into();
    }
    assert_eq!(timeline.container_layout("row").unwrap().align, "start");

    // Iterator accessors resolve the destination entity, in slot order.
    let layouts: Vec<_> = timeline.container_layouts().collect();
    assert_eq!(layouts.len(), 1);
    assert_eq!(layouts[0].0, row_id);
    assert_eq!(layouts[0].1.align, "start");
    assert_eq!(timeline.container_layout_ids(), vec![row_id]);

    // Replacement (`spawn_replacing`, the carry-injection path) clears the
    // optional component and does not inherit the previous entity's state.
    std::sync::Arc::make_mut(&mut timeline.world).spawn_replacing("row", "Rect");
    assert!(timeline.container_layout("row").is_none());
    assert!(timeline.container_layout_ids().is_empty());
}

#[test]
fn child_order_component_roundtrip() {
    let mut timeline = Timeline::new();
    let row = timeline.spawn_entity("row", "Row");
    let a = timeline.spawn_entity("a", "Rect");
    let b = timeline.spawn_entity("b", "Rect");

    // Spawn: the animated child order is an optional component.
    let entity = timeline.entity("row").expect("row must exist");
    assert!(entity.child_order().is_none());
    assert!(timeline.child_order("row").is_none());
    assert_eq!(timeline.child_orders_iter().count(), 0);
    assert!(!timeline.world.has_child_orders());

    // Insert: the Timeline setter is the only write entry point.
    let mut track = PropertyTrack::new(vec![a, b]);
    track.add_keyframe(0, vec![a, b], Easing::Linear);
    track.add_keyframe(500, vec![b, a], Easing::Linear);
    assert!(timeline.set_child_order_track("row", track));
    assert!(
        !timeline.set_child_order_track("ghost", PropertyTrack::new(Vec::new())),
        "a child-order track cannot attach to a missing entity"
    );

    // Read through EntityRef and the Timeline helper; Vec interpolation snaps
    // at the midpoint.
    let component = timeline.child_order("row").expect("child order component");
    assert_eq!(component.track.evaluate(0), vec![a, b]);
    assert_eq!(component.track.evaluate(250), vec![b, a]);
    assert_eq!(component.track.evaluate(500), vec![b, a]);
    let entity = timeline.entity("row").expect("row must exist");
    assert_eq!(entity.id(), row);
    assert_eq!(
        entity.child_order().expect("child order component").track.evaluate(500),
        vec![b, a]
    );
    assert!(timeline.world.has_child_orders());
    assert_eq!(timeline.child_orders_iter().count(), 1);

    // Every write invalidates the frame cache: Timeline's accessor and the
    // EntityMut view (the invalidating view constructor + the component write).
    let epoch = timeline.content_epoch();
    timeline
        .child_order_mut("row")
        .expect("child order component")
        .track
        .add_keyframe(1000, vec![a], Easing::Linear);
    assert!(
        timeline.content_epoch() > epoch,
        "child_order_mut must invalidate the frame cache"
    );
    let epoch = timeline.content_epoch();
    {
        let mut entity = timeline.entity_mut("row").expect("row must exist");
        entity.child_order_mut().expect("child order component").track.add_keyframe(
            1500,
            vec![b],
            Easing::Linear,
        );
    }
    assert!(timeline.content_epoch() > epoch, "entity_mut must invalidate the frame cache");
    assert_eq!(timeline.child_order("row").unwrap().track.evaluate(1500), vec![b]);

    // Replacement (`spawn_replacing`, the carry-injection path) clears the
    // optional component and does not inherit the previous entity's state.
    std::sync::Arc::make_mut(&mut timeline.world).spawn_replacing("row", "Rect");
    assert!(timeline.child_order("row").is_none());
    assert_eq!(timeline.child_orders_iter().count(), 0);
    assert!(!timeline.world.has_child_orders());
}

#[test]
fn child_order_ids_follow_labels() {
    let mut timeline = Timeline::new();
    timeline.spawn_entity("row", "Row");
    let a = timeline.spawn_entity("a", "Rect");
    let b = timeline.spawn_entity("b", "Rect");
    let c = timeline.spawn_entity("c", "Rect");

    let mut metadata = sample_container_layout();
    metadata.child_order = vec![a, b, c];
    assert!(timeline.set_container_layout("row", metadata));

    // No animated component: both accessors read the authored order.
    assert_eq!(timeline.get_child_order_ids("row", 0), vec![a, b, c]);
    assert_eq!(timeline.get_child_order("row", 0), vec!["a", "b", "c"]);

    // An animated track samples entity ids; labels are derived from the ids.
    let mut track = PropertyTrack::new(vec![a, b, c]);
    track.add_keyframe(0, vec![a, b, c], Easing::Linear);
    track.add_keyframe(1000, vec![c, a, b], Easing::Linear);
    assert!(timeline.set_child_order_track("row", track));
    assert_eq!(timeline.get_child_order_ids("row", 0), vec![a, b, c]);
    assert_eq!(timeline.get_child_order("row", 0), vec!["a", "b", "c"]);
    assert_eq!(timeline.get_child_order_ids("row", 1000), vec![c, a, b]);
    assert_eq!(timeline.get_child_order("row", 1000), vec!["c", "a", "b"]);
    // `Vec<EntityId>` snaps at the midpoint, matching `Vec<String>`.
    assert_eq!(timeline.get_child_order_ids("row", 750), vec![c, a, b]);

    // An empty animated track falls back to the authored ids.
    assert!(timeline.set_child_order_track("row", PropertyTrack::new(Vec::new())));
    assert_eq!(timeline.get_child_order_ids("row", 0), vec![a, b, c]);

    // Layout admission carries ids and drops unadmitted children.
    let b_id = timeline.world.get_id("b").expect("b must exist");
    timeline.world_mut().geometry_mut(b_id).layout_size = Some(PropertyTrack::new([10.0, 10.0]));
    let admitted = timeline.container_layout("row").unwrap().layout_children(&timeline.world);
    assert_eq!(admitted.len(), 1);
    assert_eq!(admitted[0].id, b_id);

    assert!(timeline.get_child_order("ghost", 0).is_empty());
    assert!(timeline.get_child_order_ids("ghost", 0).is_empty());
}

#[test]
fn effects_component_roundtrip() {
    use crate::timeline::effects::{EffectId, EffectParamKind, EffectStage};

    let mut timeline = Timeline::new();
    let scope = timeline.spawn_entity("scope", "Filter");
    assert!(timeline.entity("scope").expect("scope").effects().is_none());

    let mut stage = EffectStage::new("soft".to_string(), EffectId::new("Blur"));
    stage
        .param_track_mut("radius", EffectParamKind::F32)
        .add_keyframe(500, crate::timeline::property_engine::PropertyValue::F32(8.0));
    std::sync::Arc::make_mut(&mut timeline.world)
        .ensure_effects(scope)
        .stages
        .push(stage);

    let effects = timeline.entity("scope").expect("scope").effects().expect("effects");
    assert_eq!(effects.stages.len(), 1);
    assert_eq!(effects.stages[0].label, "soft");
    assert_eq!(timeline.world.effects(scope).expect("effects").stages.len(), 1);
    // The effect parameter is part of the actor's duration.
    assert_eq!(timeline.duration_seconds(), 0.5);

    // Replacement (carry injection path) clears the optional component.
    std::sync::Arc::make_mut(&mut timeline.world).spawn_replacing("scope", "Rect");
    assert!(timeline.entity("scope").expect("scope").effects().is_none());
}

// The ECS storage contract (`docs/ecs.md` §2.1, "Required means present"): an
// entity that exists has every `RequiredStore` entry. This is the rebuilt
// pin for the invariant that every spawned entity carries all required component stores.
#[test]
fn every_entity_has_required_components() {
    let mut timeline = Timeline::new();
    timeline.world_mut().spawn("a", "Rect");
    timeline.world_mut().spawn("b", "Text");
    timeline.world_mut().spawn("c", "Math");
    let world = timeline.world();

    for (label, id) in world.tracks.iter() {
        let required: Vec<(&str, bool)> = vec![
            ("hierarchy", world.hierarchy.try_get(id).is_some()),
            ("actor_types", world.actor_types.try_get(id).is_some()),
            ("caps", world.caps.try_get(id).is_some()),
            ("behavior", world.behavior.try_get(id).is_some()),
            ("meta", world.meta.try_get(id).is_some()),
            ("shape_memos", world.shape_memos.try_get(id).is_some()),
            ("is_root", world.is_root.try_get(id).is_some()),
            ("style", world.style.try_get(id).is_some()),
            ("geometry", world.geometry.try_get(id).is_some()),
        ];
        let missing: Vec<&str> =
            required.iter().filter(|(_, ok)| !ok).map(|(name, _)| *name).collect();
        assert!(
            missing.is_empty(),
            "entity '{label}' (e{}) is missing required stores: {missing:?}",
            id.index()
        );
    }

    // And replacement keeps the invariant: spawn_replacing resets components
    // but must never leave a store slot empty.
    timeline.world_mut().spawn_replacing("b", "Graph");
    let world = timeline.world();
    let b = world.get_id("b").expect("b still exists");
    assert!(world.property_plan(b).is_empty(), "sparse plan resets to the default");
    assert!(world.geometry.try_get(b).is_some());
}

// `World::spawn_replacing` must reset every authored-data required store
// (`docs/ecs.md` §2.1): `property_plan` once survived a replacement because
// it was a required store no test pinned its reset on. The memo store
// (`shape_memos`) has private fields, is covered by the presence invariant
// above, and holds no authored state.
#[test]
fn spawn_replacing_resets_every_authored_required_store() {
    use crate::timeline::DynTrack;
    use crate::timeline::plan::{PropertyKind, PropertyPlan, PropertySlot};

    let mut timeline = Timeline::new();
    let parent = timeline.spawn_entity("parent", "Rect");
    let id = timeline.spawn_entity("card", "Rect");

    // Dirty every required store that holds authored state.
    timeline.world_mut().link(parent, id);
    {
        let world = timeline.world_mut();
        world.ensure_highlight(id).highlight_color = Some({
            let mut track = PropertyTrack::new([1.0, 0.0, 0.0, 1.0]);
            track.add_keyframe(0, [1.0, 0.0, 0.0, 1.0], Easing::Linear);
            track
        });
        world.style_mut(id).color = Some(PropertyTrack::new([0.0, 0.0, 0.0, 1.0]));
        world.geometry_mut(id).position = Some(PropertyTrack::new([1.0, 2.0]));
        world.ensure_text(id).text_content = Some(PropertyTrack::new("hi".to_string()));
        world.ensure_shape(id).shape_type =
            Some(PropertyTrack::new(crate::timeline::ShapeType::Rect));
        *world.property_plan_mut(id) = PropertyPlan::new(vec![PropertySlot {
            id: animatix_core::property::PropertyId(0),
            kind: PropertyKind::F32,
            track: DynTrack::empty(PropertyKind::F32),
        }]);
        world.set_local_bounds(id, kurbo::Rect::new(-10.0, -10.0, 10.0, 10.0));
    }

    timeline.world_mut().spawn_replacing("card", "Ellipse");

    let world = timeline.world();
    assert_eq!(world.actor_type(id), "Ellipse");
    assert_eq!(world.hierarchy(parent).children, Vec::new(), "unlink ran first");
    assert!(world.hierarchy(id).parent.is_none(), "hierarchy resets");
    assert!(world.highlight(id).is_none(), "highlight(target: resets)");
    assert!(world.property_plan.get(id).is_none(), "sparse property plan reset");
    assert!(world.style.get(id).color.is_none(), "style resets");
    assert!(world.geometry.get(id).position.is_none(), "geometry resets");
    assert!(world.text(id).is_none(), "text resets");
    assert!(world.shape(id).is_none(), "shape resets");
    assert!(world.property_plan(id).is_empty(), "property plan reads the default");
    assert!(world.local_bounds(id).is_none(), "local bounds resets");
}

#[test]
fn static_actors_precompute_local_bounds() {
    let timeline = build_output(
        r#"
#0s
box: Rect, size: (100, 60), color: theme.color.accent
title: Text, text: "Hello World"
"#,
    );

    let box_id = timeline.world().get_id("box").expect("box exists");
    let box_bounds = timeline.world().local_bounds(box_id).expect("box local bounds");
    assert_eq!(box_bounds, kurbo::Rect::new(-50.0, -30.0, 50.0, 30.0));

    let title_id = timeline.world().get_id("title").expect("title exists");
    let title_bounds = timeline.world().local_bounds(title_id).expect("title local bounds");
    assert!(title_bounds.width() > 0.0);
    assert!(title_bounds.height() > 0.0);

    let timeline_anim = build_output(
        r#"
#0s
anim_box: Rect, size: (100, 60), color: theme.color.accent
#1s
anim_box.size = (200, 120) [500ms]
"#,
    );
    let anim_id = timeline_anim.world().get_id("anim_box").expect("anim_box exists");
    assert_eq!(
        timeline_anim.world().local_bounds(anim_id),
        None,
        "animated size should not have precomputed local bounds"
    );
}

#[test]
fn test_parallax_property_build() {
    let source = r#"
#0s
bg: Rect, size: (200, 200), parallax: 0.3, at: (0, 0)
fg: Rect, size: (100, 100), parallax: 1.0, at: (50, 50)
"#;
    let timeline = build_output(source);
    let bg_track = timeline.world.tracks.get_id("bg").expect("bg track");
    let fg_track = timeline.world.tracks.get_id("fg").expect("fg track");
    assert_eq!(timeline.world.meta(bg_track).parallax, 0.3);
    assert_eq!(timeline.world.meta(fg_track).parallax, 1.0);
}

#[test]
fn idle_float_synthesizes_seamless_motion_offset() {
    let source = r#"
#0s
box: Rect, size: (100, 100), at: (200, 200), idle: float
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("box").expect("box track exists");
    let geometry = timeline.world.geometry(track);

    let y0 = geometry.motion_offset.get(0, [0.0, 0.0])[1];
    assert!((y0 - 0.0).abs() < 1e-4, "y0 was {y0}");

    let y750 = geometry.motion_offset.get(750, [0.0, 0.0])[1];
    assert!((y750 - (-6.0)).abs() < 1e-4, "y750 was {y750}");

    let y1500 = geometry.motion_offset.get(1500, [0.0, 0.0])[1];
    assert!((y1500 - 0.0).abs() < 1e-4, "y1500 was {y1500}");

    let y2250 = geometry.motion_offset.get(2250, [0.0, 0.0])[1];
    assert!((y2250 - 6.0).abs() < 1e-4, "y2250 was {y2250}");

    let y3000 = geometry.motion_offset.get(3000, [0.0, 0.0])[1];
    assert!((y3000 - 0.0).abs() < 1e-4, "y3000 was {y3000}");
}

#[test]
fn idle_breath_synthesizes_seamless_scale() {
    let source = r#"
#0s
box: Rect, size: (100, 100), at: (200, 200), idle: breath
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("box").expect("box track exists");
    let geometry = timeline.world.geometry(track);

    let s0 = geometry.scale.get(0, 1.0);
    assert!((s0 - 1.0).abs() < 1e-4, "s0 was {s0}");

    let s1500 = geometry.scale.get(1500, 1.0);
    assert!((s1500 - 1.03).abs() < 1e-4, "s1500 was {s1500}");

    let s3000 = geometry.scale.get(3000, 1.0);
    assert!((s3000 - 1.0).abs() < 1e-4, "s3000 was {s3000}");
}

#[test]
fn recycle_shape_commands_ignores_non_shapes_and_uninitialized_slots() {
    let timeline = build_output(
        r#"
#0s
label: Text, text: "hello", at: (100, 100)
box: Rect, size: (80, 40), at: (200, 100)
dot: Circle, radius: 24, at: (300, 100)
"#,
    );
    let _ = timeline.evaluate(
        0.0,
        crate::timeline::SceneDimensions {
            width: 640,
            height: 360,
        },
    );
    let text_id = timeline.world().get_id("label").expect("text id");
    let rect_id = timeline.world().get_id("box").expect("rect id");
    let dot_id = timeline.world().get_id("dot").expect("circle id");

    // Non-shapes never allocate a boxed ShapeCommandMemo even if recycle is called directly.
    timeline.world().recycle_shape_commands(
        text_id,
        vec![crate::primitives::RenderCommand::Paths { paths: Vec::new() }],
    );
    assert!(
        timeline.world().shape_memos.get(text_id).lock().is_none(),
        "non-shape must not allocate or retain a shape command memo"
    );
    assert!(
        timeline.world().shape_memos.get(rect_id).lock().is_none(),
        "direct-path Rect computes bounds analytically without allocating a shape command memo"
    );
    assert!(
        timeline.world().shape_memos.get(dot_id).lock().is_some(),
        "evaluated non-Rect shape must populate its lazy command memo"
    );

    // Cloning World resets shape command memos instead of cloning cached RenderCommands.
    let cloned_world = timeline.world().clone();
    assert!(
        cloned_world.shape_memos.get(dot_id).lock().is_none(),
        "World::clone must reset shape_memos to None"
    );
}

#[test]
fn timeline_clone_resets_caches_and_pools() {
    let mut timeline = build_output(
        r#"
#0s
row: Row, at: (320, 180) {
    a: Rect, size: (40, 40)
    b: Rect, size: (40, 40)
}
always { a.opacity = 1.0 }
"#,
    );
    timeline.plot_path_cache.insert(42, Vec::new());
    let _ = timeline.evaluate(
        0.0,
        crate::timeline::SceneDimensions {
            width: 640,
            height: 360,
        },
    );
    let row_id = timeline.world().get_id("row").expect("row id");
    let _ = timeline.layout_children_for(row_id);

    assert!(!timeline.layout_children_cache.borrow().is_empty());
    assert!(timeline.env_pool.borrow().is_some());
    assert!(!timeline.plot_path_cache.is_empty());

    let cloned = timeline.clone();
    assert!(
        cloned.layout_children_cache.borrow().is_empty(),
        "Timeline::clone must reset layout_children_cache"
    );
    assert!(cloned.env_pool.borrow().is_none(), "Timeline::clone must reset env_pool");
    assert!(cloned.plot_path_cache.is_empty(), "Timeline::clone must reset plot_path_cache");
}

#[test]
fn vector_paths_memo_hits_at_t_zero() {
    let timeline = build_output(
        r#"
#0s
box: Rect, size: (80, 40), at: (100, 100)
"#,
    );
    let id = timeline.world().get_id("box").expect("box id");
    let shape = timeline.world().shape(id).expect("shape component");
    let style = timeline.world().style(id);
    let epoch = timeline.world().shape_epoch();

    let first = shape.evaluate_vector_paths(style, 0, epoch);
    let second = shape.evaluate_vector_paths(style, 0, epoch);
    assert!(
        std::sync::Arc::ptr_eq(&first, &second),
        "t == 0 (equal to last keyframe) must hit vector_paths_memo"
    );

    let empty_shape = crate::timeline::animation_track::ShapeTracks::default();
    let e1 = empty_shape.evaluate_vector_paths(style, 0, epoch);
    let e2 = empty_shape.evaluate_vector_paths(style, 0, epoch);
    assert!(
        std::sync::Arc::ptr_eq(&e1, &e2),
        "absent vector_paths must share the static empty Arc"
    );
}

#[test]
fn static_text_skips_redundant_text_paths_copy() {
    let timeline = build_output(
        r#"
#0s
title: Text, text: "Hello World", at: (320, 180)
"#,
    );
    let id = timeline.world().get_id("title").expect("title id");
    let text = timeline.world().text(id).expect("text component");
    let style = timeline.world().style(id);

    assert!(text.static_paths.is_some(), "static centered text must cache static_paths");
    assert!(
        text.text_paths.is_none(),
        "static centered text must skip redundant deep copy into text_paths"
    );
    assert!(
        !text.evaluate_paths(style, 0).is_empty(),
        "evaluate_paths must fall back cleanly to static_paths"
    );
    assert!(
        !timeline.extract_all_glyphs().is_empty(),
        "extract_all_glyphs must fall back cleanly to static_paths"
    );
}

#[test]
fn invalidate_frame_cache_resets_lazy_flags_without_eager_scan() {
    let timeline = build_output(
        r#"
#0s
card: Rect, size: (100, 60), at: (200, 180), blend: multiply, camera_follow: false
camera.zoom = 1.5
"#,
    );
    assert!(timeline.is_blend_used());
    assert!(timeline.is_camera_used());
    assert!(timeline.is_camera_exempt_present());

    timeline.invalidate_frame_cache();
    assert_eq!(
        timeline.eval_caches.capabilities.get(),
        None,
        "invalidate_frame_cache must reset capabilities bitmask lazily without scanning"
    );

    assert!(timeline.is_blend_used());
    assert!(timeline.is_camera_used());
    assert!(timeline.is_camera_exempt_present());
}

#[test]
fn world_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<crate::timeline::World>();
    assert_eq!(std::mem::size_of::<crate::timeline::world::AtomicEpochFlag>(), 8);
    assert!(std::mem::size_of::<crate::timeline::world::ShapeCommandMemoSlot>() <= 16);
    assert!(std::mem::size_of::<crate::timeline::morph::AlignmentCache>() <= 16);
}

#[test]
fn build_shape_commands_returns_commands_and_bounds() {
    let mut timeline = Timeline::new();
    let id = timeline.spawn_entity("box", "Rect");
    let world = timeline.world();
    let shape = world.shape_or_default(id);
    let state =
        crate::timeline::VectorShapeState::new(crate::timeline::ShapeType::Rect, [40.0, 20.0]);
    let style = crate::timeline::VectorShapeStyle {
        color: [1.0, 1.0, 1.0, 1.0],
        stroke_width: 0.0,
        stroke_color: [1.0, 1.0, 1.0, 1.0],
        fill_opacity: 1.0,
        line_cap: 0,
        line_join: 0,
    };
    let (commands, bounds) = world
        .build_shape_commands(
            id,
            world.shape_epoch(),
            style,
            &state,
            |_| Some(Vec::new()),
            "Rect",
            0,
            shape,
            None,
            true,
        )
        .expect("build_shape_commands succeeds");
    assert_eq!(commands.len(), 1);
    assert!(bounds.is_some(), "analytic bounds should be returned directly");
}

fn build_component_scene(source: &str) -> Timeline {
    let mut graph = animatix_syntax::module::ModuleGraph::new();
    let program = graph
        .load_program_with_source(
            std::path::Path::new("virtual:///components_test.amx"),
            Some(source),
        )
        .expect("program loads");
    let expanded = program.expand_components().expect("component expansion");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    report.output
}

#[test]
fn mid_timeline_component_does_not_poison_static_cache_at_origin() {
    let timeline = build_component_scene(
        r#"
pub component Card(label: Str) {
    bg: Rect, size: (160, 60), color: (0.2, 0.4, 0.8, 1.0), at: (0, 0)
    title: Text, text: label, font_size: 20, at: (0, 0)
}

#1s
card: Card, label: "Active", at: (320, 180)
"#,
    );

    // Evaluating at t=0s first must NOT cache a blank static subtree for card.
    let at_origin = super::support::render_paths(&timeline, 0.0);
    assert!(
        at_origin.is_empty(),
        "mid-timeline component must not emit geometry before first_seen_ms"
    );

    let at_1s = super::support::render_paths(&timeline, 1.0);
    assert!(
        !at_1s.is_empty(),
        "mid-timeline component must render its Rect path at t=1s after t=0s eval"
    );
    let mut filter_backend = None;
    let program_1s = timeline.evaluate_program_with_debug(
        1.0,
        crate::timeline::SceneDimensions {
            width: 640,
            height: 360,
        },
        crate::timeline::DebugRenderOptions::default(),
        &mut filter_backend,
    );
    assert!(
        program_1s.items.len() >= 2,
        "mid-timeline component must emit both Rect and Text items at t=1s after t=0s eval, got {} items",
        program_1s.items.len()
    );
}

#[test]
fn mid_timeline_component_unifies_shape_and_text_pre_entrance_opacity() {
    let timeline = build_component_scene(
        r#"
pub component Badge(label: Str) {
    pub bg: Rect, size: (140, 50), color: (0.3, 0.6, 0.9, 1.0), at: (0, 0)
    pub title: Text, text: label, font_size: 18, at: (0, 0)
}

#0s
badge: Badge, label: "Ready", at: (320, 180)
#1s
fade_in(target: badge.bg, duration: 500ms)
fade_in(target: badge.title, duration: 500ms)
"#,
    );

    let bg_id = timeline.world().get_id("badge.bg").expect("badge.bg id");
    let title_id = timeline.world().get_id("badge.title").expect("badge.title id");
    let bg_opacity = &timeline.world().style(bg_id).opacity;
    let title_opacity = &timeline.world().style(title_id).opacity;

    for (name, track) in [("bg", bg_opacity), ("title", title_opacity)] {
        assert_eq!(track.get(0, 1.0), 0.0, "{name} must hold 0.0 before entrance");
        assert_eq!(track.get(999, 1.0), 0.0, "{name} must hold 0.0 at t_start - 1");
        assert_eq!(track.get(1000, 1.0), 0.0, "{name} must start fade at 0.0");
        assert!(track.get(1250, 1.0) > 0.0, "{name} must rise mid-fade");
        assert_eq!(track.get(1500, 1.0), 1.0, "{name} must settle at 1.0");
    }
}

#[test]
fn component_body_and_reactive_block_seed_host_actor_references() {
    let timeline = build_component_scene(
        r#"
pub component Meter() {
    pub bar: Rect, size: (100, 20), at: (0, 0)
}

#0s
m: Meter, at: (240, 180)
always {
    m.bar.opacity = clamp(t, 0.0, 1.0)
}
"#,
    );
    assert!(
        timeline.world().get_id("m.bar").is_some(),
        "component body child must be registered"
    );
    let paths = super::support::render_paths(&timeline, 0.5);
    assert!(
        !paths.is_empty(),
        "reactive binding targeting component child must render cleanly"
    );
}
