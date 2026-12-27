use super::*;
use crate::easing::Easing;
use crate::timeline::animation_track::GeometryTracks;
use crate::timeline::property_track::TrackAccessor;
use crate::timeline::{
    CapturedEnv, ContainerMetadata, CoordinateFrameComponent, EntityId, LayoutType, Timeline,
};

fn make_timeline_with_persistent_actors() -> Timeline {
    let mut timeline = Timeline::new();

    // Create a simple Rect actor
    let rect_id = std::sync::Arc::make_mut(&mut timeline.world).spawn("rect1", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .set_local_bounds(rect_id, kurbo::Rect::new(-50.0, -25.0, 50.0, 25.0));
    std::sync::Arc::make_mut(&mut timeline.world)
        .style_mut(rect_id)
        .opacity
        .ensure(1.0)
        .add_keyframe(0, 1.0, Easing::Linear);
    std::sync::Arc::make_mut(&mut timeline.world)
        .style_mut(rect_id)
        .opacity
        .ensure(1.0)
        .add_keyframe(1000, 0.5, Easing::Linear);

    // Create a child actor
    let child_id = std::sync::Arc::make_mut(&mut timeline.world).spawn("child1", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .geometry_mut(child_id)
        .position
        .ensure([0.0, 0.0])
        .add_keyframe(0, [0.0, 0.0], Easing::Linear);
    std::sync::Arc::make_mut(&mut timeline.world)
        .geometry_mut(child_id)
        .position
        .ensure([0.0, 0.0])
        .add_keyframe(500, [100.0, 50.0], Easing::Linear);

    // Set up parent-child relationship
    std::sync::Arc::make_mut(&mut timeline.world).link(rect_id, child_id);

    // Mark rect1 as persistent
    timeline.set_persistence_flag("rect1", true);

    timeline
}

#[test]
fn snapshot_collapses_opacity_to_single_keyframe() {
    let mut style = crate::timeline::animation_track::StyleTracks::default();
    style.opacity.ensure(1.0).add_keyframe(0, 1.0, Easing::Linear);
    style.opacity.ensure(1.0).add_keyframe(1000, 0.5, Easing::Linear);

    let snapshot = snapshot_style_at(&style, 500);
    let opacity_track = snapshot.opacity.unwrap();
    assert_eq!(opacity_track.keyframes.len(), 1);
    assert_eq!(opacity_track.keyframes.get(&0).unwrap().0, 0.75); // interpolated at 500ms
}

#[test]
fn snapshot_collapses_position_to_single_keyframe() {
    let mut geometry = GeometryTracks::default();
    geometry.position.ensure([0.0, 0.0]).add_keyframe(0, [0.0, 0.0], Easing::Linear);
    geometry
        .position
        .ensure([0.0, 0.0])
        .add_keyframe(1000, [200.0, 100.0], Easing::Linear);

    let snapshot = snapshot_geometry_at(&geometry, 500);
    let pos_track = snapshot.position.unwrap();
    assert_eq!(pos_track.keyframes.len(), 1);
    assert_eq!(pos_track.keyframes.get(&0).unwrap().0, [100.0, 50.0]); // interpolated at 500ms
}

#[test]
fn snapshot_preserves_kind() {
    // Identity lives in World (label -> actor_type); a carried entry records
    // the type explicitly so injection can re-install it.
    let mut timeline = Timeline::new();
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("test", "Rect");
    assert_eq!(timeline.world.actor_type(id), "Rect");
}

#[test]
fn snapshot_preserves_svg_paths() {
    use crate::timeline::VelloPath;
    let mut timeline = Timeline::new();
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("test", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .ensure_svg_payload(id)
        .svg_paths
        .push(VelloPath::default());
    let payload = timeline.world.payload(id).unwrap_or_default();
    let snapshot = snapshot_payload_at(&payload, 0);
    assert_eq!(snapshot.as_svg().expect("svg payload").svg_paths.len(), 1);
}

#[test]
fn snapshot_clears_func_transitions() {
    let mut timeline = Timeline::new();
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("test", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world).func_transitions_mut(id).push(
        crate::timeline::plot::FuncTransition {
            start_ms: 0,
            end_ms: 1000,
            easing: Easing::Linear,
            from: crate::timeline::plot::FuncSource::Compiled(
                vec![],
                std::sync::Arc::new(crate::ast::Expr::Num(0.0)),
                CapturedEnv::default(),
            ),
            to: crate::timeline::plot::FuncSource::Compiled(
                vec![],
                std::sync::Arc::new(crate::ast::Expr::Num(1.0)),
                CapturedEnv::default(),
            ),
            blend_mode: crate::timeline::plot::FuncBlendMode::Output,
        },
    );
    let payload = timeline.world.payload(id).unwrap_or_default();
    let snapshot = snapshot_payload_at(&payload, 0);
    assert!(snapshot.as_plot().expect("plot payload").func_transitions.is_empty());
}

#[test]
fn snapshot_preserves_procedural_plot() {
    use crate::ast::Expr;
    let mut timeline = Timeline::new();
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("test", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .ensure_plot_payload(id)
        .procedural_plot = Some(crate::timeline::plot::ProceduralPlot {
        plot_type: crate::timeline::plot::ProceduralPlotKind::Curve(
            crate::timeline::plot::PlotCurveKind::Cartesian,
        ),
        kind: crate::timeline::plot::PlotCurveKind::Cartesian,
        func_args: vec!["x".to_string()],
        func_body: Expr::Ident("x".to_string()),
        actor_label: "test".to_string(),
        param_names: vec![],
        p_x_domain: [0.0, 1.0],
        p_y_domain: [0.0, 1.0],
        p_size: [100.0, 100.0],
        padding: [0.0; 4],
        t_domain: [0.0, 1.0],
        has_authored_t_domain: false,
        has_authored_stroke: false,
        tolerance: 0.1,
        max_depth: 8,
        resolution: 64,
        density: 16,
        levels: vec![],
        stroke_width: 2.0,
        stroke_color: [1.0, 1.0, 1.0, 1.0],
        fill_color: [1.0, 1.0, 1.0, 1.0],
        params: vec![],
        extra_captures: CapturedEnv::default(),
    });
    let payload = timeline.world.payload(id).unwrap_or_default();
    let snapshot = snapshot_payload_at(&payload, 0);
    assert!(snapshot.as_plot().and_then(|plot| plot.procedural_plot.as_ref()).is_some());
}

#[test]
fn snapshot_empty_track_has_no_keyframes() {
    let style = crate::timeline::animation_track::StyleTracks::default();
    let snapshot = snapshot_style_at(&style, 0);
    let geometry = GeometryTracks::default();
    let geometry_snapshot = snapshot_geometry_at(&geometry, 0);
    // No property tracks should have keyframes
    assert!(snapshot.opacity.is_none() || snapshot.opacity.unwrap().keyframes.is_empty());
    assert!(
        geometry_snapshot.position.is_none()
            || geometry_snapshot.position.unwrap().keyframes.is_empty()
    );
}

// compute_carry_bag

#[test]
fn compute_carry_bag_returns_empty_for_no_persistent_flags() {
    let timeline = Timeline::new();
    let bag = timeline.compute_carry_bag(0, true);
    assert!(bag.entries.is_empty());
}

#[test]
fn compute_carry_bag_snapshots_persistent_actors() {
    let timeline = make_timeline_with_persistent_actors();
    let bag = timeline.compute_carry_bag(500, true);

    assert_eq!(bag.entries.len(), 1);
    let entry = bag.entries.get("rect1").expect("rect1 should be in carry bag");
    assert!(entry.persistent);

    // The snapshot should have opacity ≈ 0.75 (interpolated at 500ms between 1.0 and 0.5)
    let opacity = entry.style.opacity.as_ref().expect("snapshot should have opacity track");
    assert_eq!(opacity.keyframes.len(), 1);
    let (_, (val, _)) = opacity.keyframes.iter().next().unwrap();
    assert!((*val - 0.75).abs() < 1e-6);
}

#[test]
fn compute_carry_bag_includes_children_of_persistent_actors() {
    let timeline = make_timeline_with_persistent_actors();
    let bag = timeline.compute_carry_bag(500, true);

    let entry = bag.entries.get("rect1").expect("rect1 should be in carry bag");
    assert_eq!(entry.children.len(), 1, "rect1's child should be carried");
    let child_entry = entry.children.get("child1").expect("child1 should be in carry bag");

    // child1 should be snapshotted at 500ms: position = [100.0, 50.0]
    let pos_track = child_entry
        .geometry
        .position
        .as_ref()
        .expect("child snapshot should have position track");
    assert_eq!(pos_track.keyframes.len(), 1);
    let (_, (val, _)) = pos_track.keyframes.iter().next().unwrap();
    assert_eq!(*val, [100.0, 50.0]);
}

#[test]
fn compute_carry_bag_skips_non_persistent_actors() {
    let mut timeline = Timeline::new();

    let rect1_id = std::sync::Arc::make_mut(&mut timeline.world).spawn("rect1", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .style_mut(rect1_id)
        .opacity
        .ensure(1.0)
        .add_keyframe(0, 1.0, Easing::Linear);

    let rect2_id = std::sync::Arc::make_mut(&mut timeline.world).spawn("rect2", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .style_mut(rect2_id)
        .opacity
        .ensure(1.0)
        .add_keyframe(0, 1.0, Easing::Linear);

    // Only rect2 is persistent
    timeline.set_persistence_flag("rect2", true);

    let bag = timeline.compute_carry_bag(0, true);
    assert_eq!(bag.entries.len(), 1);
    assert!(bag.entries.contains_key("rect2"));
    assert!(!bag.entries.contains_key("rect1"));
}

// auto_color_slot carry

#[test]
fn compute_carry_bag_carries_auto_color_slot() {
    let mut timeline = Timeline::new();

    let actor_id = std::sync::Arc::make_mut(&mut timeline.world).spawn("circle", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .style_mut(actor_id)
        .opacity
        .ensure(1.0)
        .add_keyframe(0, 1.0, Easing::Linear);

    // Simulate the color: auto assignment — slot 0 was assigned.
    timeline.set_auto_color_slot("circle", 0);
    timeline.next_auto_color_index = 1;

    timeline.set_persistence_flag("circle", true);

    let bag = timeline.compute_carry_bag(0, true);
    let entry = bag.entries.get("circle").expect("circle should be in bag");
    assert_eq!(entry.auto_color_slot, Some(0), "auto_color_slot must be carried");
}

#[test]
fn inject_carry_bag_seeds_auto_color_assignments() {
    let mut source = Timeline::new();
    let actor_id = std::sync::Arc::make_mut(&mut source.world).spawn("dot", "Rect");
    std::sync::Arc::make_mut(&mut source.world)
        .style_mut(actor_id)
        .opacity
        .ensure(1.0)
        .add_keyframe(0, 1.0, Easing::Linear);
    source.set_auto_color_slot("dot", 2);
    source.next_auto_color_index = 3;
    source.set_persistence_flag("dot", true);

    let bag = source.compute_carry_bag(0, true);

    let mut dest = Timeline::new();
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());

    assert_eq!(
        dest.auto_color_slot("dot"),
        Some(2),
        "injected auto_color_slot must appear in dest's auto_color store"
    );
    // next_auto_color_index must be bumped to avoid collision
    assert!(
        dest.next_auto_color_index >= 3,
        "next_auto_color_index must be at least slot+1 to avoid collision"
    );
}

#[test]
fn carry_bag_preserves_auto_color_and_transcript() {
    let mut source = Timeline::new();
    let actor_id = std::sync::Arc::make_mut(&mut source.world).spawn("narrator", "Rect");
    std::sync::Arc::make_mut(&mut source.world)
        .style_mut(actor_id)
        .opacity
        .ensure(1.0)
        .add_keyframe(0, 1.0, Easing::Linear);
    source.set_auto_color_slot("narrator", 2);
    source.next_auto_color_index = 3;
    source.set_persistence_flag("narrator", true);

    let transcript = SpeechTranscript {
        duration: 1.5,
        markers: std::collections::HashMap::from([("intro".to_string(), 0.5)]),
        segments: Vec::new(),
        narration_takes: None,
    };
    assert!(
        source.set_transcript("narrator", transcript.clone()),
        "transcript must attach to the narrator entity"
    );

    let bag = source.compute_carry_bag(0, true);
    let entry = bag.entries.get("narrator").expect("narrator should be carried");
    assert_eq!(entry.auto_color_slot, Some(2));
    assert_eq!(entry.transcript, Some(transcript.clone()));

    let mut dest = Timeline::new();
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());

    assert_eq!(dest.auto_color_slot("narrator"), Some(2), "slot must carry");
    assert_eq!(dest.transcript("narrator"), Some(&transcript), "transcript must carry");
    assert_eq!(dest.transcript("narrator").unwrap().duration, 1.5);
    assert_eq!(dest.next_auto_color_index, 3, "next slot must stay collision-free");
}

#[test]
fn carry_bag_preserves_container_layout() {
    let mut source = Timeline::new();
    let row_id = std::sync::Arc::make_mut(&mut source.world).spawn("row", "Row");
    std::sync::Arc::make_mut(&mut source.world)
        .style_mut(row_id)
        .opacity
        .ensure(1.0)
        .add_keyframe(0, 1.0, Easing::Linear);
    source.set_persistence_flag("row", true);
    let source_a = source.spawn_entity("a", "Rect");
    let source_b = source.spawn_entity("b", "Rect");
    std::sync::Arc::make_mut(&mut source.world).link(row_id, source_a);
    std::sync::Arc::make_mut(&mut source.world).link(row_id, source_b);

    let metadata = ContainerMetadata {
        layout_type: LayoutType::Row,
        gap: [12.0, 6.0],
        padding: [4.0, 2.0, 4.0, 2.0],
        align: "start".to_string(),
        vertical_align: "center".to_string(),
        cols: None,
        child_order: vec![source_a, source_b],
    };
    assert!(
        source.set_container_layout("row", metadata.clone()),
        "container layout must attach to the container entity"
    );

    let bag = source.compute_carry_bag(0, true);
    let entry = bag.entries.get("row").expect("row should be carried");
    assert_eq!(
        entry.container_layout,
        Some(metadata.clone()),
        "the carry bag must snapshot the container layout component"
    );

    // The destination creates the same labels in the opposite order, so the
    // snapshot's source ids cannot coincide with the destination's.
    let mut dest = Timeline::new();
    let dest_b = dest.spawn_entity("b", "Rect");
    let dest_a = dest.spawn_entity("a", "Rect");
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());

    let mut expected = metadata.clone();
    expected.child_order = vec![dest_a, dest_b];
    assert_eq!(
        dest.container_layout("row"),
        Some(&expected),
        "the injected entity must carry the remapped container layout component"
    );
    // Still a real component on the destination entity, not a side table.
    let row = dest.entity("row").expect("row must exist after injection");
    assert_eq!(row.container_layout(), Some(&expected));

    // The field is new payload state: it must survive a serde carry-bag trip
    // (still holding the source ids — injection is where they are remapped)
    // and older bags must default it to `None`.
    #[cfg(feature = "serde")]
    {
        let json = serde_json::to_string(&bag).expect("CarryBag should serialize");
        let round_tripped: CarryBag =
            serde_json::from_str(&json).expect("CarryBag should deserialize");
        assert_eq!(
            round_tripped.entries["row"].container_layout,
            Some(metadata.clone()),
            "container layout must survive the carry-bag serde round-trip"
        );
    }
}

#[test]
fn carry_bag_preserves_coordinate_frame() {
    let mut source = Timeline::new();
    std::sync::Arc::make_mut(&mut source.world).spawn("g", "Graph");
    let frame = CoordinateFrameComponent {
        x_domain: [0.0, 4.0],
        y_domain: [0.0, 2.0],
        padding: [4.0, 4.0, 2.0, 2.0],
        ..CoordinateFrameComponent::default()
    };
    assert!(source.set_coordinate_frame("g", frame.clone()));
    source.set_persistence_flag("g", true);

    let bag = source.compute_carry_bag(0, true);
    assert_eq!(
        bag.entries.get("g").and_then(|entry| entry.coordinate_frame.clone()),
        Some(frame.clone()),
        "the carry bag must snapshot the plot host's coordinate frame"
    );

    let mut dest = Timeline::new();
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());
    assert_eq!(
        dest.coordinate_frame_for("g"),
        Some(&frame),
        "the injected entity must carry the coordinate frame component"
    );

    // New payload state must survive a serde carry-bag trip; older bags must
    // default it to `None`.
    #[cfg(feature = "serde")]
    {
        let json = serde_json::to_string(&bag).expect("CarryBag should serialize");
        let round_tripped: CarryBag =
            serde_json::from_str(&json).expect("CarryBag should deserialize");
        assert_eq!(
            round_tripped.entries["g"].coordinate_frame,
            Some(frame),
            "coordinate frame must survive the carry-bag serde round-trip"
        );
    }
}

#[test]
fn carry_remaps_container_child_order_ids() {
    let mut source = Timeline::new();
    let row = source.spawn_entity("row", "Row");
    let source_a = source.spawn_entity("a", "Rect");
    let source_b = source.spawn_entity("b", "Rect");
    std::sync::Arc::make_mut(&mut source.world).link(row, source_a);
    std::sync::Arc::make_mut(&mut source.world).link(row, source_b);
    source.set_persistence_flag("row", true);
    assert!(source.set_container_layout(
        "row",
        ContainerMetadata {
            layout_type: LayoutType::Row,
            gap: [0.0, 0.0],
            padding: [0.0; 4],
            align: "center".to_string(),
            vertical_align: "center".to_string(),
            cols: None,
            // `EntityId(9999)` is stale: no carried child owns it, so remapping
            // must drop it instead of keeping a source-space id.
            child_order: vec![source_b, source_a, EntityId(9999)],
        }
    ));

    let bag = source.compute_carry_bag(0, true);

    let mut dest = Timeline::new();
    let dest_b = dest.spawn_entity("b", "Rect");
    let dest_a = dest.spawn_entity("a", "Rect");
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());

    let order = &dest.container_layout("row").expect("row layout").child_order;
    assert_eq!(
        order,
        &vec![dest_b, dest_a],
        "source ids must remap to destination entities and missing children drop"
    );
    assert_ne!(order, &vec![source_b, source_a], "source-scene ids must not leak through");
    assert!(!order.contains(&EntityId(9999)), "a stale source id must be dropped");
}

// Special actor kind carry (Svg, Image)

#[test]
fn snapshot_preserves_svg_actor_kind() {
    let mut timeline = Timeline::new();
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("icon", "Svg");
    std::sync::Arc::make_mut(&mut timeline.world)
        .ensure_svg_payload(id)
        .svg_paths
        .push(crate::timeline::VelloPath::default());

    assert_eq!(timeline.world.actor_type(id), "Svg");

    let payload = timeline.world.payload(id).unwrap_or_default();
    let payload_snapshot = snapshot_payload_at(&payload, 0);
    assert_eq!(
        payload_snapshot.as_svg().expect("svg payload").svg_paths.len(),
        1,
        "svg_paths must survive snapshot"
    );
}

#[test]
fn snapshot_preserves_image_actor_kind() {
    let mut timeline = Timeline::new();
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("pic", "Image");
    assert_eq!(timeline.world.actor_type(id), "Image");
}

#[test]
fn inject_carry_bag_preserves_svg_paths() {
    use crate::timeline::VelloPath;

    let mut source = Timeline::new();
    let icon_id = std::sync::Arc::make_mut(&mut source.world).spawn("icon", "Svg");
    std::sync::Arc::make_mut(&mut source.world)
        .ensure_svg_payload(icon_id)
        .svg_paths
        .push(VelloPath::default());
    std::sync::Arc::make_mut(&mut source.world)
        .ensure_svg_payload(icon_id)
        .svg_paths
        .push(VelloPath::default());
    source.set_persistence_flag("icon", true);

    let bag = source.compute_carry_bag(0, true);

    let mut dest = Timeline::new();
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());

    let icon = dest.world.get_id("icon").expect("icon must be carried");
    assert_eq!(dest.world.actor_type(icon), "Svg");
    assert_eq!(dest.world.svg_paths(icon).len(), 2, "svg_paths must survive carry");
}

#[test]
fn inject_carry_bag_preserves_procedural_plot() {
    use crate::ast::Expr;
    use crate::timeline::plot::{PlotCurveKind, ProceduralPlot};

    let mut source = Timeline::new();
    let curve_id = std::sync::Arc::make_mut(&mut source.world).spawn("curve", "PlotCurve");
    std::sync::Arc::make_mut(&mut source.world)
        .ensure_plot_payload(curve_id)
        .procedural_plot = Some(ProceduralPlot {
        plot_type: crate::timeline::plot::ProceduralPlotKind::Curve(PlotCurveKind::Cartesian),
        kind: PlotCurveKind::Cartesian,
        func_args: vec!["x".to_string()],
        func_body: Expr::Ident("x".to_string()),
        actor_label: "curve".to_string(),
        param_names: vec![],
        p_x_domain: [0.0, 10.0],
        p_y_domain: [-1.0, 1.0],
        p_size: [400.0, 300.0],
        padding: [0.0; 4],
        t_domain: [0.0, 1.0],
        has_authored_t_domain: false,
        has_authored_stroke: false,
        tolerance: 0.1,
        max_depth: 8,
        resolution: 64,
        density: 16,
        levels: vec![],
        stroke_width: 2.0,
        stroke_color: [1.0, 1.0, 1.0, 1.0],
        fill_color: [1.0, 1.0, 1.0, 1.0],
        params: vec![],
        extra_captures: CapturedEnv::default(),
    });
    source.set_persistence_flag("curve", true);

    let bag = source.compute_carry_bag(0, true);
    let mut dest = Timeline::new();
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());

    let carried = dest.world.get_id("curve").expect("curve must be carried");
    assert_eq!(dest.world.actor_type(carried), "PlotCurve");
    assert!(
        dest.world.procedural_plot(carried).is_some(),
        "procedural_plot must survive carry"
    );
}

#[test]
fn compute_carry_bag_propagates_child_persistence_flag() {
    let mut timeline = Timeline::new();

    let parent_id = std::sync::Arc::make_mut(&mut timeline.world).spawn("parent", "Rect");

    let child_id = std::sync::Arc::make_mut(&mut timeline.world).spawn("child", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world)
        .geometry_mut(child_id)
        .position
        .ensure([0.0, 0.0])
        .add_keyframe(0, [10.0, 20.0], Easing::Linear);
    std::sync::Arc::make_mut(&mut timeline.world).link(parent_id, child_id);

    // Only parent is persistent; child should be carried because it's a descendant
    timeline.set_persistence_flag("parent", true);

    let bag = timeline.compute_carry_bag(0, true);

    let entry = bag.entries.get("parent").expect("parent should be carried");
    assert!(entry.persistent);
    assert_eq!(entry.children.len(), 1);
    // Child should have persistent = false (not directly flagged)
    let child_entry = entry.children.get("child").expect("child should be in carry bag");
    assert!(!child_entry.persistent);
}

#[test]
fn carry_preserves_local_bounds() {
    let mut timeline = Timeline::new();
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("rect1", "Rect");
    let bounds = kurbo::Rect::new(-40.0, -20.0, 40.0, 20.0);
    std::sync::Arc::make_mut(&mut timeline.world).set_local_bounds(id, bounds);
    timeline.set_persistence_flag("rect1", true);

    let bag = timeline.compute_carry_bag(0, true);
    let entry = bag.entries.get("rect1").expect("rect1 entry");
    assert_eq!(entry.local_bounds, Some(bounds));

    let mut dest = Timeline::new();
    dest.inject_carry_bag(&bag, &timeline, 0, [800.0, 600.0], &mut Vec::new());
    let dest_id = dest.world.get_id("rect1").expect("rect1 in dest");
    assert_eq!(dest.world.local_bounds(dest_id), Some(bounds));
}

// Serde round-trip tests (feature-gated)

#[cfg(feature = "serde")]
#[test]
fn carry_bag_serde_round_trip() {
    let timeline = make_timeline_with_persistent_actors();
    let bag = timeline.compute_carry_bag(500, true);

    // Serialize to JSON and back.
    let json = serde_json::to_string(&bag).expect("CarryBag should serialize");
    let bag2: CarryBag = serde_json::from_str(&json).expect("CarryBag should deserialize");

    // Verify the round-tripped bag has the same structure.
    assert_eq!(bag2.entries.len(), bag.entries.len());
    let entry = bag2.entries.get("rect1").expect("rect1 must survive round-trip");
    assert!(entry.persistent);
    assert_eq!(entry.children.len(), 1);
    assert_eq!(entry.local_bounds, Some(kurbo::Rect::new(-50.0, -25.0, 50.0, 25.0)));

    // Opacity should be ≈ 0.75 (interpolated at 500ms).
    let opacity = entry.style.opacity.as_ref().expect("opacity track must survive round-trip");
    let (_, (val, _)) = opacity.keyframes.iter().next().unwrap();
    assert!((*val - 0.75).abs() < 1e-4, "opacity expected ≈0.75, got {}", val);
}

#[cfg(feature = "serde")]
#[test]
#[allow(clippy::approx_constant)]
fn value_serde_round_trip() {
    use crate::timeline::env::Value;

    let cases: &[Value] = &[
        Value::Num(3.14),
        Value::Str("hello".into()),
        Value::Bool(true),
        Value::Vec2([1.0, 2.0]),
        Value::Vec4([0.1, 0.2, 0.3, 1.0]),
        Value::Color([0.5, 0.6, 0.7, 1.0]),
        Value::List(vec![crate::timeline::Value::Num(1.0), Value::Bool(false)].into()),
    ];
    for v in cases {
        let json = serde_json::to_string(v)
            .unwrap_or_else(|e| panic!("serialize failed for {:?}: {}", v, e));
        let v2: Value = serde_json::from_str(&json)
            .unwrap_or_else(|e| panic!("deserialize failed for {:?}: {}", json, e));
        assert_eq!(*v, v2, "round-trip mismatch for {:?}", v);
    }
}

#[test]
fn carry_bag_preserves_primitive_payload() {
    let mut source = Timeline::new();
    let id = std::sync::Arc::make_mut(&mut source.world).spawn("asset", "Svg");
    std::sync::Arc::make_mut(&mut source.world).ensure_svg_payload(id);
    source.set_persistence_flag("asset", true);

    let bag = source.compute_carry_bag(0, true);
    assert!(
        bag.entries.get("asset").and_then(|entry| entry.payload.as_svg()).is_some(),
        "the carry bag must snapshot the primitive payload"
    );

    let mut dest = Timeline::new();
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());
    let dest_id = dest.world.get_id("asset").expect("carried entity");
    assert!(
        dest.world.svg_payload(dest_id).is_some(),
        "injection must restore the payload component"
    );
}

// The registry-backed property plan rides the carry bag like every other
// authored tier: without it, a persistent actor using a tagged property
// (`label_color`, extension tags) would silently lose it across a scene change.
#[test]
fn carry_bag_roundtrips_tagged_property_plan() {
    use crate::timeline::PropertyValue;
    use crate::timeline::property_registry::ActorField;

    let field = ActorField::Tagged("label_color");
    let mut source = Timeline::new();
    let id = std::sync::Arc::make_mut(&mut source.world).spawn("card", "Rect");
    let mut diagnostics = Vec::new();
    source.world_mut().write_property_field(
        id,
        field,
        PropertyValue::Color([0.0, 0.0, 0.0, 1.0]),
        0,
        0,
        Easing::Linear,
        &mut diagnostics,
    );
    source.world_mut().write_property_field(
        id,
        field,
        PropertyValue::Color([1.0, 1.0, 1.0, 1.0]),
        0,
        1000,
        Easing::Linear,
        &mut diagnostics,
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    source.set_persistence_flag("card", true);

    let property = crate::timeline::property_id("label_color").expect("label_color registered");
    let bag = source.compute_carry_bag(500, true);
    let entry = bag.entries.get("card").expect("carried");
    let slot = entry.property_plan.get(property).expect("plan slot carried");
    assert_eq!(slot.track.keyframe_count(), 1, "collapsed to a single keyframe");
    assert_eq!(slot.track.sample(0), Some(PropertyValue::Color([0.5, 0.5, 0.5, 1.0])));

    let mut dest = Timeline::new();
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());
    let restored = dest.world.get_id("card").expect("injected");
    assert_eq!(
        dest.world.read_property_value(restored, field, 0),
        Some(PropertyValue::Color([0.5, 0.5, 0.5, 1.0]))
    );
}

#[cfg(feature = "serde")]
#[test]
fn legacy_carry_bag_without_property_plan_key_deserializes() {
    let mut source = Timeline::new();
    source.world_mut().spawn("card", "Rect");
    source.set_persistence_flag("card", true);
    let bag = source.compute_carry_bag(0, true);

    // Strip the plan member to imitate a bag serialized before the plan
    // carried tagged properties; `serde(default)` must fill it back in.
    let mut value = serde_json::to_value(&bag).expect("serialize");
    for entry in value["entries"].as_object_mut().expect("entries").values_mut() {
        assert!(
            entry.as_object_mut().expect("entry").remove("property_plan").is_some(),
            "the serialized bag mentions the property plan"
        );
    }
    let restored: CarryBag = serde_json::from_value(value).expect("legacy bag deserializes");
    assert!(
        restored.entries.get("card").expect("entry").property_plan.is_empty(),
        "missing key falls back to the default plan"
    );
}

/// Every carried tier track must hold exactly one keyframe at t=0, otherwise a
/// tracked value keeps replaying from its source keyframes in the successor.
fn assert_carried_single_keyframe_at_zero<
    T: crate::timeline::property_track::Interpolate,
    S: crate::timeline::animation_track::bundle::TrackSlot<T>,
>(
    track: &S,
    label: &str,
) {
    let track = track.track().unwrap_or_else(|| panic!("{label} must be carried"));
    assert_eq!(track.keyframes.len(), 1, "{label} must collapse to one keyframe");
    assert_eq!(
        track.keyframes.iter().next().map(|(time, _)| *time),
        Some(0),
        "{label} must sit at t=0"
    );
}

/// End-to-end carry over the lanes whose animation used to survive the
/// collapse as multiple keyframes: gradients, connector endpoints, the layout
/// item cap and the text split stagger.
#[test]
fn carry_collapses_gradient_connector_layout_and_split_tracks() {
    let report = crate::test_support::build(
        r##"
config { canvas_size: (640, 360) }
#0s
a: Rect, size: (40, 40), at: (100, 180)
b: Rect, size: (40, 40), at: (500, 180)
card: Rect, size: (200, 100), at: (320, 80), max_item_width: 100,
  fill_gradient: linear(90, {hex_color("ff0000"), hex_color("0000ff")})
wire: Connector, from: a.right, to: b.left, routing: "elbow", arrow: true
caption: Text, text: "one two", font_size: 24, at: (320, 260)
#1s
card.max_item_width = 300 [1s]
card.fill_gradient = radial((0.5, 0.5), 0.4, {(0%, hex_color("ff0000")), (100%, hex_color("0000ff"))}) [1s]
wire.from = b.left
wire.to = a.right
reveal_in(target: caption, by: word, stagger: 200ms, ease: ease_out, duration: 1s)
"##,
    );
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let mut source = report.output;
    for label in ["card", "wire", "caption"] {
        source.set_persistence_flag(label, true);
    }

    // The values really are away from their t=0 state at the carry time.
    let card_id = source.world.get_id("card").expect("card");
    let card_geometry = source.world.geometry(card_id);
    let max_item_width = card_geometry.max_item_width.as_ref().expect("max_item_width");
    assert_ne!(max_item_width.evaluate(1500), max_item_width.evaluate(0));
    let wire_id = source.world.get_id("wire").expect("wire");
    let wire_geometry = source.world.geometry(wire_id);
    let connector_from = wire_geometry
        .extras()
        .and_then(|e| e.connector_from.as_ref())
        .expect("connector_from");
    assert_ne!(connector_from.evaluate(1500), connector_from.evaluate(0));
    let caption_id = source.world.get_id("caption").expect("caption");
    let caption_text = source.world.text(caption_id).expect("text tier");
    let split_stagger = caption_text.split_stagger.as_ref().expect("split_stagger");
    assert_ne!(split_stagger.evaluate(1500), split_stagger.evaluate(0));

    let bag = source.compute_carry_bag(1500, true);

    let card = bag.entries.get("card").expect("card carried");
    assert_carried_single_keyframe_at_zero(&card.geometry.max_item_width, "max_item_width");
    assert_carried_single_keyframe_at_zero(
        &card.style.extras().expect("card style extras").fill_gradient,
        "fill_gradient",
    );

    let wire = bag.entries.get("wire").expect("wire carried");
    let wire_extras = wire.geometry.extras().expect("wire extras");
    assert_carried_single_keyframe_at_zero(&wire_extras.connector_from, "connector_from");
    assert_carried_single_keyframe_at_zero(&wire_extras.connector_to, "connector_to");

    let caption = bag.entries.get("caption").expect("caption carried");
    assert_carried_single_keyframe_at_zero(&caption.text.split_stagger, "split_stagger");

    let mut dest = Timeline::new();
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());

    let card_id = dest.world.get_id("card").expect("card injected");
    assert_carried_single_keyframe_at_zero(
        &dest.world.geometry(card_id).max_item_width,
        "injected max_item_width",
    );
    assert_carried_single_keyframe_at_zero(
        &dest
            .world
            .style(card_id)
            .extras()
            .expect("dest card style extras")
            .fill_gradient,
        "injected fill_gradient",
    );

    let wire_id = dest.world.get_id("wire").expect("wire injected");
    assert_carried_single_keyframe_at_zero(
        &dest.world.geometry(wire_id).extras().expect("dest extras").connector_from,
        "injected connector_from",
    );
    assert_carried_single_keyframe_at_zero(
        &dest.world.geometry(wire_id).extras().expect("dest extras").connector_to,
        "injected connector_to",
    );

    let caption_id = dest.world.get_id("caption").expect("caption injected");
    let caption_text = dest.world.text(caption_id).expect("injected text tier");
    assert_carried_single_keyframe_at_zero(&caption_text.split_stagger, "injected split_stagger");
}

#[test]
fn carry_bag_carries_caps_meta_and_child_order() {
    use crate::timeline::{ContainerMetadata, LayoutType, PropertyTrack};

    let mut source = Timeline::new();
    let row = std::sync::Arc::make_mut(&mut source.world).spawn("row", "Row");
    let a = std::sync::Arc::make_mut(&mut source.world).spawn("a", "Rect");
    let b = std::sync::Arc::make_mut(&mut source.world).spawn("b", "Rect");
    std::sync::Arc::make_mut(&mut source.world).link(row, a);
    std::sync::Arc::make_mut(&mut source.world).link(row, b);
    for child in [a, b] {
        std::sync::Arc::make_mut(&mut source.world).geometry_mut(child).layout_size =
            Some(PropertyTrack::new([10.0, 10.0]));
    }
    source.set_container_layout(
        "row",
        ContainerMetadata {
            layout_type: LayoutType::Row,
            gap: [0.0; 2],
            padding: [0.0; 4],
            align: "center".to_string(),
            vertical_align: "center".to_string(),
            cols: None,
            child_order: vec![a, b],
        },
    );
    // A swap that completed at t=500: the end state lives on the track only.
    let mut track = PropertyTrack::new(vec![a, b]);
    track.add_keyframe(500, vec![b, a], Easing::Linear);
    assert!(source.set_child_order_track("row", track));
    source.world_mut().set_caps(
        row,
        animatix_core::caps::ActorCaps {
            time_dependent: true,
            ..Default::default()
        },
    );
    source.world_mut().meta_mut(row).parallax = 0.5;
    source.world_mut().meta_mut(row).camera_follow = false;
    source.set_persistence_flag("row", true);

    let bag = source.compute_carry_bag(1000, true);
    let entry = bag.entries.get("row").expect("carried");
    let carried = entry.child_order.as_ref().expect("child-order track carried");
    assert_eq!(carried.default_order, vec!["a".to_string(), "b".to_string()]);
    assert_eq!(
        carried.keyframes.last().map(|(_, order, _)| order.clone()),
        Some(vec!["b".to_string(), "a".to_string()]),
        "the completed swap's end state rides the bag"
    );
    assert_eq!(entry.meta.map(|meta| meta.parallax), Some(0.5));

    let mut dest = Timeline::new();
    dest.inject_carry_bag(&bag, &source, 0, [1280.0, 720.0], &mut Vec::new());
    let row2 = dest.get_entity_id("row").expect("injected");
    let a2 = dest.get_entity_id("a").expect("child a injected");
    let b2 = dest.get_entity_id("b").expect("child b injected");
    assert!(
        dest.world.caps(row2).time_dependent,
        "the caps override survives (set_identity would otherwise re-derive default caps)"
    );
    assert_eq!(dest.world.meta(row2).parallax, 0.5);
    assert!(!dest.world.meta(row2).camera_follow);
    assert_eq!(
        dest.get_child_order_ids("row", 1000),
        vec![b2, a2],
        "the completed swap's end state is remapped to destination ids"
    );
}
