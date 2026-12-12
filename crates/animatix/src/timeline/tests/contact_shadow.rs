use super::*;
use crate::scene::Draw;
use crate::timeline::SceneDimensions;
use kurbo::Point;

const SHOT: &str = r#"
#0s
  desk: Rect, at:(200,200),size:(100,40)
  caster: Group, at:(244,200), contact_shadow:contact(receiver:desk,footprint:(42,12)) {
    metal: Rect, at:(0,-10),size:(12,20)
  }
#1s
  caster.elevation = 24 [1s,ease:linear]
#3s
  desk.shift = (40,0) [1s,ease:linear]
  caster.elevation = 0 [1s,ease:linear]
"#;

#[test]
fn contact_is_clipped_at_receiver_and_lift_survives_removing_it() {
    let lit = build_timeline(SHOT);
    let flat = build_timeline(
        &SHOT.replace(", contact_shadow:contact(receiver:desk,footprint:(42,12))", ""),
    );
    let dims = SceneDimensions::default();
    assert_eq!(lit.world().len(), flat.world().len());
    for (t, height, draws_shadow) in [
        (0., 0., true),
        (1.25, 6., true),
        (2., 24., false),
        (4., 0., true),
        (1.25, 6., true),
        (0., 0., true),
    ] {
        let now = (t * 1000.) as u64;
        let pose = |timeline: &Timeline| {
            timeline.actor_world_affine("caster", now, dims).unwrap() * Point::ORIGIN
        };
        assert_eq!(pose(&lit), Point::new(244., 200. - height));
        assert_eq!(pose(&lit), pose(&flat));
        let sample = lit.evaluate(t, dims);
        let control = flat.evaluate(t, dims);
        let draws = sample.draws();
        assert_eq!(draws.len() - control.draws().len(), if draws_shadow { 3 } else { 0 });
        if draws_shadow {
            let push = draws.iter().position(|d| matches!(d, Draw::Push { .. })).unwrap();
            let Draw::Push { transform, .. } = &draws[push] else {
                unreachable!()
            };
            assert_eq!(
                *transform * Point::ORIGIN,
                Point::new(if t == 4. { 240. } else { 200. }, 200.)
            );
            let Draw::Fill { transform, .. } = &draws[push + 1] else {
                panic!("missing ground stamp")
            };
            assert_eq!(*transform * Point::ORIGIN, Point::new(244., 200.));
            assert!(matches!(draws[push + 2], Draw::Pop));
            assert!(draws.len() > push + 3, "caster must paint after its contact");
        }
    }
}

#[test]
fn invalid_receiver_and_footprint_produce_diagnostics() {
    for declaration in ["target: Group", "target: Text, text:\"table\""] {
        let source = format!(
            "#0s\n {declaration}\n part: Rect, contact_shadow:contact(receiver:target,footprint:(24,8))"
        );
        assert!(
            crate::timeline::tests::support::build(&source)
                .diagnostics
                .iter()
                .any(|d| d.is_error())
        );
    }
    let bad = SHOT.replace("(42,12)", "(42,-1)");
    assert!(
        crate::timeline::tests::support::build(&bad)
            .diagnostics
            .iter()
            .any(|d| d.is_error())
    );
}

#[test]
fn two_casters_share_the_clip_and_keep_their_local_contact_points() {
    let timeline = build_timeline(
        r#"
#0s
  desk: Ellipse, at:(200,200),size:(170,65)
  assembly: Group, at:(200,200),scale:2 {
    a: Rect, at:(10,-5),size:(20,10),elevation:2,contact_shadow:contact(receiver:desk,footprint:(28,10),point:(0,5))
    b: Rect, at:(-20,0),size:(12,8),contact_shadow:contact(receiver:desk,footprint:(20,9))
  }
"#,
    );
    let scene = timeline.evaluate(0., SceneDimensions::default());
    let draws = scene.draws();
    let start = draws.iter().position(|d| matches!(d, Draw::Push { .. })).unwrap();
    for (index, expected) in [
        (start + 1, Point::new(220., 200.)),
        (start + 2, Point::new(160., 200.)),
    ] {
        let Draw::Fill { transform, .. } = &draws[index] else {
            panic!("missing contact")
        };
        assert_eq!(*transform * Point::ORIGIN, expected);
    }
    assert!(matches!(draws[start + 3], Draw::Pop));
}

#[test]
fn contact_falloff_can_be_independent_of_the_footprint_depth() {
    let source = SHOT.replace("footprint:(42,12)", "footprint:(42,12),fade_height:4");
    let timeline = build_timeline(&source);
    let dims = SceneDimensions::default();
    let has_contact = |t| {
        timeline
            .evaluate(t, dims)
            .draws()
            .iter()
            .any(|op| matches!(op, Draw::Push { .. }))
    };
    assert!(has_contact(1.1));
    assert!(!has_contact(1.25));
    let bad = source.replace("fade_height:4", "fade_height:0");
    assert!(super::support::build(&bad).diagnostics.iter().any(|d| d.is_error()));
}

const SPATIAL_TABLE: &str = r#"
config { canvas_size:(320,200) }
#0s
  room: Space3D, at:(160,100), view:ortho(pitch_deg:30) {
    bench: Group {
      desk: Box3D, size:(100,80,16)
      lens: Sphere, radius:12, xyz:(0,0,20),
        contact_shadow:contact(receiver:desk.face("top"),footprint:(28,22),fade_height:16)
    }
  }
  marker: Rect, size:(2,2)
  marker.at = desk.faces.front.center
#1s
  bench.xyz = (0,0,22) [1s]
#2s
  lens.xyz = (0,0,36) [1s]
"#;

#[test]
fn model_contact_uses_support_height_for_each_random_seek() {
    let timeline = super::support::build_clean(SPATIAL_TABLE);
    let caster = timeline.world.get_id("lens").unwrap();
    let receiver = timeline.world.get_id("desk.faces.top").unwrap();
    let overrides = crate::timeline::modifier_runtime::ir::FrameOverridesRef::Empty;
    for (t, gap) in [(3000, 16.), (0, 0.), (2500, 8.), (2000, 0.), (1500, 0.)] {
        let frame = crate::timeline::Timeline::point_query_frame(
            t,
            timeline.canvas_dimensions(),
            overrides,
        );
        let (height, stamp) =
            timeline.model_contact_stamp(caster, receiver, [0.; 3], true, &frame).unwrap();
        assert!((gap - height).abs() < 1e-5);
        assert!((stamp * Point::ORIGIN).distance(Point::ORIGIN) < 1e-5);
        let receiver_transform = timeline.actor_point_transform(receiver, &frame, true).0;
        assert!((receiver_transform * stamp * Point::ORIGIN).is_finite());
    }
    let marker = timeline.actor_world_affine("marker", 0, timeline.canvas_dimensions()).unwrap()
        * Point::ORIGIN;
    // Front is +Y; the camera projects forty model depth units to twenty pixels.
    assert!(marker.distance(Point::new(160., 120.)) < 1e-5, "{marker:?}");
}

#[test]
fn contacts_reject_incompatible_receivers_and_allow_model_fades() {
    for src in [
        SPATIAL_TABLE.replace("desk.face(\"top\")", "desk.face(\"right\")"),
        SPATIAL_TABLE.replace("desk.face(\"top\")", "floor").replace(
            "room: Space3D",
            "other: Space3D { p: Plane { floor: Rect, size:(200,90) } }\n room: Space3D",
        ),
    ] {
        let report = super::support::build(&src);
        assert!(report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
    }
    let fade = SPATIAL_TABLE.replace("lens: Sphere,", "lens: Sphere, opacity:0.4,");
    super::support::build_clean(&fade);
    super::support::build_clean(
        &fade.replace("room: Space3D,", "room: Space3D, order:\"authored\","),
    );
}
