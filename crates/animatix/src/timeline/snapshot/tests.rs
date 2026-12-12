use super::*;
use crate::scene::{Draw, Scene};
use kurbo::{Point, Shape};

fn report(source: &str) -> crate::diagnostics::BuildReport<Timeline> {
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default())
}

fn centers(scene: &Scene) -> Vec<Point> {
    scene
        .draws()
        .iter()
        .filter_map(|d| match d {
            Draw::Fill {
                path, transform, ..
            } => Some(*transform * path.bounding_box().center()),
            Draw::FillRect {
                rect, transform, ..
            } => Some(*transform * rect.center()),
            _ => None,
        })
        .skip(1)
        .collect()
}

#[test]
fn held_exposures_follow_shutter_time_on_cold_forward_and_reverse_seeks() {
    let doc = report(
        r#"
#0s
  camera: Group, at:(-4000,0), scale:3 {
    rotor: Group { pattern: Group { mark: Rect, at:(20,0), size:(4,4) } }
  }
  always { camera.rotor.rotation = t * pi / 2 }
#1s
  photo: Snapshot, source:camera.rotor.pattern, relative_to:camera, at:(100,100)
#2s
  photo.capture()
  photo.at = (200,100) [500ms]
"#,
    );
    assert!(!doc.diagnostics.iter().any(|d| d.is_error()), "{:?}", doc.diagnostics);
    let tl = doc.output;
    let dims = SceneDimensions {
        width: 320,
        height: 200,
    };
    for (t, x, y) in [
        (2.7, 180., 100.),
        (0.99, 0., 0.),
        (1., 100., 120.),
        (1.999, 100., 120.),
        (2., 80., 100.),
        (2.7, 180., 100.),
    ] {
        let scene = tl.evaluate(t, dims);
        let points = centers(&scene);
        if t < 1. {
            assert!(points.is_empty(), "{points:?}");
            continue;
        }
        assert_eq!(points.len(), 1, "{points:?}");
        assert!(points[0].distance(Point::new(x, y)) < 0.001, "t={t} {points:?}");
        let cold = tl.clone().evaluate_for_presentation(t, dims, &mut None);
        assert!(scene.draws() == cold.draws(), "presentation at {t}");
    }
}

#[test]
fn invalid_capture_sources_and_receivers_are_diagnosed() {
    for (source, expected) in [
        ("p: Snapshot", "requires source"),
        ("p: Snapshot, source:missing", "previously declared"),
        ("r: Rect\ng: Group\np: Snapshot, source:r, relative_to:g", "ancestor"),
        ("r: Text, text:\"source\"\np: Snapshot, source:r", "unsupported Text"),
        ("r: Rect\np: Snapshot, source:r\nq: Snapshot, source:p", "unsupported Snapshot"),
        ("r: Rect\nr.capture()", "requires a Snapshot"),
        ("r: Rect\np: Snapshot, source:r\np.source = r", "fixed at declaration"),
    ] {
        let result = report(&format!("#0s\n{source}"));
        assert!(
            result.diagnostics.iter().any(|d| d.is_error() && d.message.contains(expected)),
            "{source}: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn mounted_capture_uses_stretched_shutter_clock_and_caches_by_input() {
    let doc = report(
        r#"
config { runtime_inputs: {"gain"} }
let gain = 2
#0s
  body: Group, at:(-2000,0) { mark: Rect, size:(2,2) }
  always { body.mark.at = (t * gain, 0) }
  photo: Snapshot, source: body, at:(100,100)
  let pair = #{ #1s
    photo.capture()
    #2s
    photo.capture()
  }
#1s
  stretch(pair, 2)
"#,
    );
    assert!(!doc.diagnostics.iter().any(|d| d.is_error()), "{:?}", doc.diagnostics);
    let tl = doc.output;
    let photo = tl.world.snapshots.get(tl.world.get_id("photo").unwrap()).unwrap();
    assert_eq!(photo.times.iter().copied().collect::<Vec<_>>(), [0, 3000, 5000]);
    for (t, gain, x) in [(4.9, 2., 106.), (5., 2., 110.), (4.9, 3., 109.)] {
        let inputs = tl.validate_runtime_inputs(&[("gain".into(), gain)].into()).unwrap();
        let frame = tl.evaluate_with_inputs(t, Default::default(), &inputs).unwrap();
        let points = centers(&frame);
        assert_eq!(points, [Point::new(x, 100.)]);
    }
    assert_eq!(photo.cache.borrow().images.len(), 1, "replaced input context");
}

#[test]
fn editing_the_source_invalidates_the_sampled_ink_and_its_evaluator() {
    use crate::timeline::{Easing, TrackAccessor};
    let mut tl = report("#0s\ng: Group, at:(-2000,0) { r: Rect, at:(10,0), size:(4,4) }\n#1s\np: Snapshot, source:g, at:(100,80)").output;
    let dims = SceneDimensions::default();
    assert_eq!(centers(&tl.evaluate(2., dims)), [Point::new(110., 80.)]);
    let id = tl.world.get_id("r").unwrap();
    tl.world_mut().geometry_mut(id).position.ensure([0., 0.]).add_keyframe(
        1000,
        [40., 0.],
        Easing::Linear,
    );
    assert_eq!(centers(&tl.evaluate(2., dims)), [Point::new(140., 80.)]);
}

#[test]
fn shutter_only_cues_are_navigable_on_the_exact_fractional_frame_tick() {
    use crate::time::{frame_seconds, sample_tick_millis};
    let doc = report(
        r#"
config { duration: 10 }
#0s
  camera: Group, at:(-4000,0), scale:3 {
    rotor: Group { pattern: Group { mark: Rect, at:(20,0), size:(4,4) } }
  }
  always { camera.rotor.rotation = (t - 1) * pi / (2 * 7.04) }
#1s
  photo: Snapshot, source:camera.rotor.pattern, relative_to:camera, at:(100,100)
#8040ms
  photo.capture()
"#,
    );
    assert!(!doc.diagnostics.iter().any(|d| d.is_error()), "{:?}", doc.diagnostics);
    let tl = doc.output;
    let dims = SceneDimensions {
        width: 320,
        height: 200,
    };
    let exact = frame_seconds(201, 25.);
    let before = exact.next_down();
    assert_eq!([sample_tick_millis(before), sample_tick_millis(exact)], [8039, 8040]);
    for (t, expected) in [
        (exact, Point::new(100., 120.)),
        (before, Point::new(120., 100.)),
        (frame_seconds(200, 25.), Point::new(120., 100.)),
        (exact, Point::new(100., 120.)),
        (9.0, Point::new(100., 120.)),
    ] {
        let points = centers(&tl.evaluate(t, dims));
        assert_eq!(points.len(), 1, "t={t}: {points:?}");
        assert!(points[0].distance(expected) < 0.001, "t={t}: {points:?}");
        assert_eq!(points, centers(&tl.clone().evaluate_for_presentation(t, dims, &mut None)));
    }

    let photo = tl.world.get_id("photo").unwrap();
    assert_eq!(
        crate::timeline::collect_all_keyframe_times(photo, None, &tl.world),
        [1.0, exact]
    );
    assert_eq!(tl.keyframe_times_s(), [0., 1., exact]);
}
