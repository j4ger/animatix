use super::*;
use crate::easing::Easing;
use crate::timeline::{Timeline, World};

#[test]
fn static_fast_path_hits_for_t0_declared_children() {
    let mut world = World::new();
    let container = world.spawn("row", "Row");
    let c1 = world.spawn("c1", "Text");
    let c2 = world.spawn("c2", "Text");

    world
        .geometry
        .get_mut(container)
        .ensure_layout_size([100.0, 25.0])
        .add_keyframe(0, [100.0, 25.0], Easing::Linear);
    world.geometry.get_mut(c1).ensure_layout_size([40.0, 15.0]).add_keyframe(
        0,
        [40.0, 15.0],
        Easing::Linear,
    );
    world.geometry.get_mut(c2).ensure_layout_size([30.0, 10.0]).add_keyframe(
        0,
        [30.0, 10.0],
        Easing::Linear,
    );
    world.ensure_text(c1);
    world.ensure_text(c2);
    world
        .text
        .get_mut(c1)
        .unwrap()
        .baseline
        .ensure(0.0)
        .add_keyframe(0, -6.0, Easing::Linear);
    world
        .text
        .get_mut(c2)
        .unwrap()
        .baseline
        .ensure(0.0)
        .add_keyframe(0, -3.0, Easing::Linear);

    let metadata = ContainerMetadata {
        layout_type: LayoutType::Row,
        gap: [10.0, 0.0],
        padding: [0.0; 4],
        align: "center".to_string(),
        vertical_align: "baseline".to_string(),
        cols: None,
        child_order: vec![c1, c2],
    };
    let layout_children = vec![
        ContainerLayoutChild {
            id: c1,
            placement_mode: PlacementMode::LayoutManaged,
        },
        ContainerLayoutChild {
            id: c2,
            placement_mode: PlacementMode::LayoutManaged,
        },
    ];

    let engine = LayoutEngine::new();
    let first = engine.compute_layout_for_time(container, &metadata, &layout_children, 0, &world);
    {
        let cache = engine.cache.borrow();
        let bucket = cache.get(&container).expect("container bucket populated");
        assert!(
            bucket.inputs_are_static,
            "#0s-declared children should trigger static fast path"
        );
        assert!(bucket.static_result.is_some());
        assert_eq!(bucket.entries.len(), 1);
    }

    let second =
        engine.compute_layout_for_time(container, &metadata, &layout_children, 1500, &world);
    assert!(std::sync::Arc::ptr_eq(&first, &second));
    assert_eq!(engine.cache.borrow().get(&container).unwrap().entries.len(), 1);
}

#[test]
fn static_fast_path_hits_for_t0_amx_scene() {
    let (ast, errors) = animatix_syntax::parser::parse_source(
        r#"
config { canvas_size: (640, 360) }
#0s
row: Row, at: (320, 180), gap: 12 {
  left: Rect, size: (60, 40)
  right: Rect, size: (80, 40)
}
"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let timeline = report.output;
    let row_id = timeline.get_entity_id("row").unwrap();
    let dims = crate::timeline::SceneDimensions {
        width: 640,
        height: 360,
    };
    timeline.evaluate_with_debug(0.0, dims, Default::default(), &mut None);
    timeline.evaluate_with_debug(1.0, dims, Default::default(), &mut None);

    // Per-container dynamic layout analysis skips completely static containers
    // during frame evaluation so they incur zero layout-engine overhead.
    assert!(!timeline.is_dynamic_layout_container(row_id));
    assert!(timeline.layout_engine.cache.borrow().get(&row_id).is_none());

    // Direct layout queries still populate and hit the static fast path.
    let _ = timeline.compute_animated_layout(row_id, 0);
    let _ = timeline.compute_animated_layout(row_id, 1000);
    let cache = timeline.layout_engine.cache.borrow();
    let bucket = cache.get(&row_id).expect("row layout cache exists");
    assert!(bucket.inputs_are_static);
    assert!(bucket.static_result.is_some());
    assert_eq!(bucket.entries.len(), 1);
}

#[test]
fn dynamic_layout_cache_eviction_is_bounded_over_200_timestamps() {
    let mut world = World::new();
    let container = world.spawn("row", "Row");
    let child = world.spawn("child", "Rect");

    let size_track = world.geometry.get_mut(child).ensure_layout_size([10.0, 20.0]);
    size_track.add_keyframe(0, [10.0, 20.0], Easing::Linear);
    size_track.add_keyframe(2000, [210.0, 20.0], Easing::Linear);

    let metadata = ContainerMetadata {
        layout_type: LayoutType::Row,
        gap: [0.0; 2],
        padding: [0.0; 4],
        align: "center".to_string(),
        vertical_align: "center".to_string(),
        cols: None,
        child_order: vec![child],
    };
    let layout_children = vec![ContainerLayoutChild {
        id: child,
        placement_mode: PlacementMode::LayoutManaged,
    }];

    let engine = LayoutEngine::new();
    let mut recent = Vec::new();
    for step in 0..200u64 {
        let t = step * 10;
        let pos = engine.compute_layout_for_time(container, &metadata, &layout_children, t, &world);
        if step >= 200 - MAX_LAYOUT_CACHE_ENTRIES as u64 {
            recent.push((t, pos));
        }
    }

    {
        let cache = engine.cache.borrow();
        let bucket = cache.get(&container).expect("container bucket exists");
        assert!(!bucket.inputs_are_static);
        assert!(bucket.static_result.is_none());
        assert_eq!(bucket.entries.len(), MAX_LAYOUT_CACHE_ENTRIES);
        let indexed_slots: usize = bucket.index.values().map(|s| s.len()).sum();
        assert_eq!(indexed_slots, MAX_LAYOUT_CACHE_ENTRIES);
    }

    // Most recent 64 entries must be cache hits (Arc::ptr_eq).
    for (t, expected) in &recent {
        let hit =
            engine.compute_layout_for_time(container, &metadata, &layout_children, *t, &world);
        assert!(std::sync::Arc::ptr_eq(&hit, expected), "expected hit at t={t}");
    }

    // Probing an evicted timestamp recomputes accurately without growing past 64.
    let evicted = engine.compute_layout_for_time(container, &metadata, &layout_children, 0, &world);
    assert_eq!(evicted.get_by_id(child), Some(&[0.0, 0.0]));
    let cache = engine.cache.borrow();
    let bucket = cache.get(&container).unwrap();
    assert_eq!(bucket.entries.len(), MAX_LAYOUT_CACHE_ENTRIES);
    let indexed_slots: usize = bucket.index.values().map(|s| s.len()).sum();
    assert_eq!(indexed_slots, MAX_LAYOUT_CACHE_ENTRIES);
}
