use super::{ActorPoint, SceneAnchor};
use crate::timeline::{SceneDimensions, Timeline, Value};

#[test]
fn bound_static_point_is_folded_and_rebuilt_after_an_edit() {
    let source = r#"
#0s
  group: Group, at: (120, 80), transform: (2, 1) {
    marker: Rect, at: (10, 0), size: (20, 20)
  }
  edge: Line, from: group.marker.right, to: (200, 80)
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(
        !report.diagnostics.iter().any(|diag| diag.is_error()),
        "{:?}",
        report.diagnostics
    );
    let mut timeline = report.output;
    let id = timeline.world.get_id("marker").unwrap();
    let key = (id, ActorPoint::Bounds(SceneAnchor::Right));
    let folded = timeline.eval_caches.fixed_actor_points.borrow()[&key].unwrap().position;
    let frame = Timeline::point_query_frame(
        100,
        SceneDimensions::default(),
        crate::timeline::modifiers::FrameOverridesRef::Empty,
    );
    assert_eq!(timeline.actor_point(id, key.1, &frame, true), Some(folded));
    assert_eq!(folded, timeline.sample_actor_point(id, key.1, &frame, true));

    let mut overrides = crate::timeline::modifiers::FrameOverrides::new();
    overrides.set_by_world_label(&timeline.world, "marker", "at", Value::Vec2([30.0, 0.0]));
    let override_frame = Timeline::point_query_frame(
        100,
        SceneDimensions::default(),
        crate::timeline::modifiers::FrameOverridesRef::from(&overrides),
    );
    let shifted = timeline.sample_actor_point(id, key.1, &override_frame, true);
    assert_ne!(folded, shifted);
    assert_eq!(timeline.actor_point(id, key.1, &override_frame, true), Some(shifted));

    timeline.world_mut().geometry.get_mut(id).position =
        Some(crate::timeline::PropertyTrack::new([30.0, 0.0]));
    assert!(timeline.eval_caches.fixed_actor_points.borrow().is_empty());
    assert_eq!(timeline.actor_point(id, key.1, &frame, true), Some(shifted));
}

#[test]
fn viewport_bound_ancestor_prevents_folding() {
    let source = r#"
#0s
  group: Group, anchor: scene.center {
    marker: Rect, at: (10, 0), size: (20, 20)
  }
  edge: Line, from: group.marker.origin, to: (200, 80)
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(
        !report.diagnostics.iter().any(|diag| diag.is_error()),
        "{:?}",
        report.diagnostics
    );
    let timeline = report.output;
    let id = timeline.world.get_id("marker").unwrap();
    let point = ActorPoint::Origin;
    assert!(timeline.eval_caches.fixed_actor_points.borrow()[&(id, point)].is_none());
    let overrides = crate::timeline::modifiers::FrameOverridesRef::Empty;
    let sample = |width| {
        let frame =
            Timeline::point_query_frame(0, SceneDimensions { width, height: 100 }, overrides);
        timeline.actor_point(id, point, &frame, true).unwrap()
    };
    assert_eq!(sample(200) - sample(100), kurbo::Vec2::new(50.0, 0.0));
}

#[test]
fn anchor_center_is_zero_extent_in_canvas_and_projected_through_model_spaces() {
    let source = r#"
#0s
  canvas_tip: Anchor, at:(32,44)
  rig: Space3D, at:(120,100), view:"front" {
    model_tip: Anchor, xyz:(20,0,0)
    surface: Plane, mount:"top", size:(80,80) {
      surface_tip: Anchor, at:(0,15)
    }
  }
#1s
  rig.view = "right" [1s]
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(
        !report.diagnostics.iter().any(|diag| diag.is_error()),
        "{:?}",
        report.diagnostics
    );
    let timeline = report.output;
    let center = ActorPoint::Bounds(SceneAnchor::Center);
    let overrides = crate::timeline::modifiers::FrameOverridesRef::Empty;
    let at_time =
        |time_ms| Timeline::point_query_frame(time_ms, SceneDimensions::default(), overrides);
    let canvas_tip = timeline.world.get_id("canvas_tip").unwrap();
    let model_tip = timeline.world.get_id("model_tip").unwrap();
    let surface_tip = timeline.world.get_id("surface_tip").unwrap();
    assert_eq!(
        timeline.actor_point(canvas_tip, center, &at_time(1000), false),
        Some(kurbo::Point::new(32.0, 44.0))
    );
    let mt = timeline.actor_point(model_tip, center, &at_time(0), false).unwrap();
    assert!((mt.x - 140.0).abs() < 1e-9 && (mt.y - 100.0).abs() < 1e-9, "mt={mt:?}");
    let mt2 = timeline.actor_point(model_tip, center, &at_time(2000), false).unwrap();
    assert!(
        (mt2.x - 120.0).abs() < 1e-5 && (mt2.y - 100.0).abs() < 1e-5,
        "the model anchor follows the camera after the one-second view transition: {mt2:?}"
    );
    let st = timeline.actor_point(surface_tip, center, &at_time(0), false).unwrap();
    assert!((st.x - 120.0).abs() < 1e-5 && (st.y - 100.0).abs() < 1e-5, "st={st:?}");
    let st2 = timeline.actor_point(surface_tip, center, &at_time(2000), false).unwrap();
    assert!(
        (st2.x - 105.0).abs() < 1e-5 && (st2.y - 100.0).abs() < 1e-5,
        "the surface anchor follows its mounted Plane and camera after the view transition: {st2:?}"
    );
}

#[test]
fn polygon_centroid_memo_is_dropped_when_the_world_epoch_moves() {
    use crate::timeline::Easing;

    let source = r#"
#0s
tri: Polygon, points: {(-30, 0), (30, 0), (0, 30)}, at: (0, 0)
tri.points = {(-30, 0), (30, 0), (0, 30)}
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(
        !report.diagnostics.iter().any(|diag| diag.is_error()),
        "{:?}",
        report.diagnostics
    );
    let mut timeline = report.output;
    let id = timeline.world.get_id("tri").expect("tri");
    assert_eq!(
        timeline.world.caps(id).shape,
        Some(crate::timeline::ShapeKind::Polygon),
        "fixture must be a polygon"
    );
    let shape = timeline.world.shape(id).expect("shape tier");
    assert!(shape.points.is_some(), "fixture must carry a points track");

    let before = timeline.local_area_centroid(id, 0).expect("centroid");
    // `world_mut()` bumps the shape epoch before the write, so the memo below
    // must be recomputed rather than served from the old epoch.
    timeline
        .world_mut()
        .shape
        .get_mut(id)
        .expect("shape tier")
        .points
        .as_mut()
        .expect("points track")
        .add_keyframe(0, vec![[-60.0, 0.0], [60.0, 0.0], [0.0, 60.0]], Easing::Linear);
    let after = timeline.local_area_centroid(id, 0).expect("centroid");

    assert_ne!(before, after, "the polygon centroid memo must follow the world epoch");
}

#[test]
fn polygon_centroid_is_area_weighted_and_independent_of_winding() {
    let triangle = [[0.0, 0.0], [90.0, 0.0], [0.0, 60.0]];
    let reverse = [triangle[0], triangle[2], triangle[1]];
    let centroid = kurbo::Point::new(30.0, 20.0);
    assert_eq!(super::polygon_centroid(&triangle), Some(centroid));
    assert_eq!(super::polygon_centroid(&reverse), Some(centroid));
    assert_eq!(super::polygon_centroid(&triangle[..2]), None);
}

#[test]
fn actor_point_in_a_function_follows_nested_transforms_and_frame_writes() {
    let source = r#"
fn edge(target: Actor) -> Vec2 { return target.right }
#0s
  cluster: Group, at: (120, 80), transform: (2, 1) {
    child: Rect, at: (10, 0), size: (20, 20)
  }
  pointer: Rect, size: (4, 4)
  always {
    child.at = (20, 0)
    pointer.at = edge(cluster.child)
  }
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(
        !report.diagnostics.iter().any(|diag| diag.is_error()),
        "{:?}",
        report.diagnostics
    );
    let timeline = report.output;
    let frame = timeline.evaluate_program_with_debug(
        0.0,
        SceneDimensions::default(),
        Default::default(),
        &mut None,
    );
    assert!(
        timeline.runtime_diagnostics().is_empty(),
        "{:?}",
        timeline.runtime_diagnostics()
    );
    let child = frame.precise_bounds["child"];
    let pointer = frame.precise_bounds["pointer"].center();
    assert_eq!(pointer, kurbo::Point::new(child.x1, child.center().y));
}

#[test]
fn length_path_only_accepts_property_syntax() {
    use crate::timeline::{Environment, Value, evaluate_expr};
    let mut env = Environment::new();
    env.set("items", Value::List(vec![Value::Num(4.0), Value::Num(5.0)].into()));
    env.set("text", Value::Str("é".into()));
    for receiver in ["items", "text"] {
        let field = crate::ast::Expr::Path(vec![receiver.into(), "length".into()]);
        let method = crate::ast::Expr::Call(
            Box::new(crate::ast::Expr::Field(
                Box::new(crate::ast::Expr::Ident(receiver.into())),
                "length".into(),
            )),
            vec![],
        );
        assert_eq!(evaluate_expr(&field, &env).unwrap(), Value::Num(2.0));
        assert!(
            evaluate_expr(&method, &env)
                .unwrap_err()
                .to_string()
                .contains("without parentheses")
        );
    }
}
