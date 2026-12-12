//! Scene-camera (`camera.at` / `camera.zoom` / `camera.rotation`) build and
//! sampling behaviour.

use super::support::{build_ignoring_warnings, build_timeline};
use crate::timeline::{SceneDimensions, Timeline, Value};
use kurbo::{Affine, Point};

fn scene() -> SceneDimensions {
    SceneDimensions {
        width: 640,
        height: 360,
    }
}

const PLAIN: &str = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
a: Rect, size: (100, 100), at: (200, 100), color: accent.primary
"#;

#[test]
fn diagnostic_tests() {
    let cases = [
        (
            r#"config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
               #0s
               a: Rect, size: (100, 100), at: (200, 100)
               camera.zoom = (1.0, 2.0)"#,
            "camera.zoom` expects a number",
        ),
        (
            r#"config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
               #0s
               camera: Rect, size: (100, 100), at: (200, 100)"#,
            "is reserved",
        ),
        (
            r#"config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
               #0s
               deck: Col, at: (320, 180) {
                 hud: Rect, size: (40, 40), camera_follow: false
               }"#,
            "not a root actor",
        ),
    ];

    for (source, expected_msg) in cases {
        let (_, diagnostics) = build_ignoring_warnings(source);
        assert!(
            diagnostics.iter().any(|d| d.message.contains(expected_msg)),
            "Expected diagnostic message containing '{}', got: {:?}",
            expected_msg,
            diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_scene_that_never_addresses_the_camera_stays_untransformed() {
    let timeline = build_timeline(PLAIN);
    assert!(!timeline.is_camera_used(), "an untouched camera must not engage the frame path");
    let affine = timeline.camera.affine(0, scene(), None);
    assert_eq!(affine, Affine::IDENTITY);
}

#[test]
fn camera_zoom_magnifies_about_the_scene_center() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
a: Rect, size: (100, 100), at: (200, 100), color: accent.primary
camera.zoom = 2.0
"#,
    );
    assert!(timeline.is_camera_used());
    let affine = timeline.camera.affine(0, scene(), None);
    // The center is fixed; a point 100 px right of it lands 200 px right.
    assert_eq!(affine * Point::new(320.0, 180.0), Point::new(320.0, 180.0));
    assert_eq!(affine * Point::new(420.0, 180.0), Point::new(520.0, 180.0));
}

/// A camera axis first addressed at a later stamp holds its identity until that
/// stamp. The delayed-write path seeds the track with the value in effect
/// before it, and for a track that did not exist that used to be `T::default()`
/// — `0.0` for `zoom`, which collapsed the whole scene to its center point for
/// every frame before the stamp.
#[test]
fn a_delayed_camera_write_holds_its_identity_until_its_stamp() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
a: Rect, size: (100, 100), at: (200, 100), color: accent.primary
#1s
camera.zoom = 2.0
"#,
    );
    // Before the stamp: no transform at all, not a zero-scale collapse.
    assert_eq!(timeline.camera.affine(0, scene(), None), Affine::IDENTITY);
    assert_eq!(timeline.camera.affine(999, scene(), None), Affine::IDENTITY);
    // After it: the authored zoom, about the same center.
    let affine = timeline.camera.affine(1500, scene(), None);
    assert_eq!(affine * Point::new(420.0, 180.0), Point::new(520.0, 180.0));
}

#[test]
fn camera_pan_shifts_in_screen_pixels_after_the_zoom() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
a: Rect, size: (100, 100), at: (200, 100), color: accent.primary
camera.zoom = 2.0
camera.at = (10.0, -20.0)
"#,
    );
    let affine = timeline.camera.affine(0, scene(), None);
    assert_eq!(affine * Point::new(420.0, 180.0), Point::new(530.0, 160.0));
}

#[test]
fn camera_axes_interpolate_over_their_authored_duration() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
a: Rect, size: (100, 100), at: (200, 100), color: accent.primary
camera.zoom = 1.0
#1s
camera.zoom = 3.0 [1000ms, ease: linear]
"#,
    );
    let start = timeline.camera.affine(1000, scene(), None) * Point::new(420.0, 180.0);
    let middle = timeline.camera.affine(1500, scene(), None) * Point::new(420.0, 180.0);
    let end = timeline.camera.affine(2000, scene(), None) * Point::new(420.0, 180.0);
    assert_eq!(start.x, 420.0, "zoom 1 keeps the point where it is");
    assert_eq!(end.x, 620.0, "zoom 3 → 300 px from center");
    assert!(
        (middle.x - 520.0).abs() < 1e-6,
        "linear halfway should sit at 520, got {middle:?}"
    );
}

#[test]
fn an_always_block_camera_write_engages_the_frame_path() {
    // `always` never touches the camera tracks — it writes the frame override
    // map — so `refresh_camera_used` has to read the modifier statements.
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
always { camera.at = (4.0, 4.0) }
#0s
a: Rect, size: (100, 100), at: (200, 100), color: accent.primary
"#,
    );
    assert!(timeline.is_camera_used(), "an `always`-driven camera must count as used");

    let mut per_axis = std::collections::HashMap::new();
    per_axis.insert("at".to_string(), Value::Vec2([7.0, -7.0]));
    let affine = timeline.camera.affine(
        0,
        scene(),
        Some(crate::timeline::modifier_runtime::ir::NodeOverrides::from_map(&per_axis)),
    );
    assert_eq!(affine * Point::new(320.0, 180.0), Point::new(327.0, 173.0));
}

#[test]
fn an_unknown_camera_axis_is_reported() {
    let (_, diagnostics) = build_ignoring_warnings(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
a: Rect, size: (100, 100), at: (200, 100)
camera.tilt = 0.4
"#,
    );
    let message = diagnostics
        .iter()
        .find(|d| d.message.contains("has no property"))
        .expect("unknown camera axis is reported");
    assert!(
        message.message.contains("rotation / spin"),
        "the report should name the axes that do exist: {}",
        message.message
    );
}

/// World-space bounds centre of `label` after evaluating the frame at `time_s`.
/// `precise_bounds` is camera-included world space — the same space `verify`
/// reads — so it is where an opt-out has to show up.
fn bounds_centre(timeline: &Timeline, time_s: f64, label: &str) -> Point {
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    let mut backend: Option<&mut dyn crate::timeline::effects::FilterBackend> = None;
    let program = timeline.evaluate_program_with_debug(
        time_s,
        dims,
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );
    let rect = *program
        .precise_bounds
        .get(label)
        .unwrap_or_else(|| panic!("{label} has no bounds at {time_s}s"));
    Point::new((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0)
}

/// `camera_follow: false` is the HUD case: the scene pushes in, the overlay does
/// not move. Measured against an identical actor that stays camera'd, in the same
/// scene, so the control cannot drift.
#[test]
fn a_camera_follow_false_root_stays_put_under_a_push_in() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
scrolled: Rect, size: (40, 40), at: (420, 180), color: accent.primary
hud: Rect, size: (40, 40), at: (420, 180), color: accent.secondary, camera_follow: false
#1s
camera.zoom = 2.0
"#,
    );
    assert!(timeline.is_camera_used());
    // Before the push both are where they were authored.
    assert_eq!(bounds_centre(&timeline, 0.0, "scrolled"), Point::new(420.0, 180.0));
    assert_eq!(bounds_centre(&timeline, 0.0, "hud"), Point::new(420.0, 180.0));

    // At 2x about the scene center (320, 180) the camera'd actor's x travels
    // 320 + (420 - 320) * 2 = 520. The HUD keeps its authored 420 — y is the
    // center line, so it moves for neither.
    assert_eq!(bounds_centre(&timeline, 2.0, "scrolled"), Point::new(520.0, 180.0));
    assert_eq!(bounds_centre(&timeline, 2.0, "hud"), Point::new(420.0, 180.0));
}

/// The flag is read once at build: a frame-time toggle would need a plan slot and
/// a track, which the opt-out does not ask for. Say so rather than accept an
/// assignment that quietly does nothing.
#[test]
fn camera_follow_cannot_be_assigned_at_frame_time() {
    let (_, diagnostics) = build_ignoring_warnings(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
hud: Rect, size: (40, 40), at: (420, 180), camera_follow: false
#1s
hud.camera_follow = true [300ms]
"#,
    );
    assert!(
        diagnostics.iter().any(|d| {
            d.message.contains("camera_follow")
                && (d.message.contains("not part of the current runtime assignment surface")
                    || d.message.contains("not assignable"))
        }),
        "a frame-time `camera_follow` write must be reported, got {:?}",
        diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

/// A declaration that is not a bool is the type layer's business, and `check`
/// reports it with a span — measured on the CLI:
/// `type-mismatch: Type mismatch for 'Rect.camera_follow': expected Bool, found Str`.
/// What the engine has to guarantee is that a rejected value cannot reach the
/// frame: `value_parser`'s Bool arm returns `None` for anything but a bool, so
/// the flag keeps its default and the actor stays camera'd.
#[test]
fn a_non_bool_camera_follow_declaration_keeps_the_default() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
hud: Rect, size: (40, 40), at: (420, 180), camera_follow: "no"
"#,
    );
    let track = timeline.world.tracks.get_id("hud").expect("hud track");
    assert!(
        timeline.world.meta(track).camera_follow,
        "a value the bool parser rejects must not flip the flag"
    );
}

/// A `Filter` scope that opts out keeps its authored `bounds:` as screen
/// coordinates. The rule lives inside `effect_scope_region` (it consults the
/// track it is given), so it is pinned here instead of through a render.
#[test]
fn a_camera_follow_false_scope_keeps_its_authored_region() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
bg: Filter, bounds: (40, 30, 120, 80), camera_follow: false {
  soft: Blur, radius: 10
  img: Rect, size: (100, 100)
}
#1s
camera.zoom = 2.0
"#,
    );
    let scope = timeline.world.tracks.get_id("bg").expect("filter scope");
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    let camera = timeline.camera.affine(2000, dims, None);
    assert_ne!(camera, Affine::IDENTITY, "the scene is pushed in");

    let region = timeline
        .effect_scope_region(scope, dims, 2000, None)
        .expect("valid authored bounds")
        .expect("the scope has a region");
    // Exactly what the identity camera gives the same authored rectangle:
    // (40, 30)-(160, 110), padded by the blur's 10 px support on each side.
    assert_eq!(region.origin, [30.0, 20.0]);
    assert_eq!(region.size.width, 140);
    assert_eq!(region.size.height, 100);
}

/// The flag has to reach **every** actor family. Text builds through
/// `process_text_actor_decl`, which returns before the generic property walk, so
/// a declaration read placed in the generic path is honoured on a `Rect` and
/// silently ignored on a `Text` — the first version of this feature did exactly
/// that, and the pinned overlay in `examples/animation/37_hud_overlay.amx` still
/// moved (and was then culled off-screen by the camera it should not have seen).
#[test]
fn camera_follow_reaches_the_actor_families_that_build_their_own_declaration() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (1280, 720) }
#0s
plate: Rect, size: (300, 200), at: (400, 400), color: accent.primary
hud: Text, text: "LIVE", font_size: 24, color: accent.secondary, at: (1088, 84), camera_follow: false
#1s
camera.zoom = 1.45
"#,
    );
    assert!(
        !timeline
            .world
            .meta(timeline.world.tracks.get_id("hud").expect("hud track"))
            .camera_follow
    );
    assert!(
        timeline
            .world
            .meta(timeline.world.tracks.get_id("plate").expect("plate track"))
            .camera_follow
    );

    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    let mut backend: Option<&mut dyn crate::timeline::effects::FilterBackend> = None;
    let program = timeline.evaluate_program_with_debug(
        2.6,
        dims,
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );
    // 1.45x about (640, 360): the plate's own width grows from 300 to 435 and
    // its centre slides from 400 to 292.
    let plate = program.precise_bounds.get("plate").expect("plate bounds");
    assert!(
        (plate.x1 - plate.x0 - 435.0).abs() < 1.0,
        "the camera'd plate must be magnified 1.45x: {plate:?}"
    );
    assert!(plate.x0 < 100.0, "and pushed left of its authored edge: {plate:?}");
    let hud = program.precise_bounds.get("hud").expect("hud bounds");
    let centre = Point::new((hud.x0 + hud.x1) / 2.0, (hud.y0 + hud.y1) / 2.0);
    assert!(
        (centre.x - 1088.0).abs() < 1.0 && (centre.y - 84.0).abs() < 1.0,
        "a pinned Text overlay must stay at its authored position, got {hud:?}"
    );
}

#[test]
fn test_camera_focus_target_and_padding() {
    let source = r#"
#0s
card: Rect, at: (300, 200), size: (100, 80), color: (1, 1, 1, 1)

#1s
camera.focus = card [padding: 40]
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    let non_lints: Vec<_> =
        crate::timeline::tests::without_content_lints(&report.diagnostics).collect();
    assert!(non_lints.is_empty(), "unexpected diagnostics: {non_lints:?}");

    let timeline = report.output;

    // Verify camera keyframes generated at 1000ms
    assert!(
        timeline.camera.pan().unwrap().keyframes.contains_key(&1000),
        "Camera pan keyframe expected at 1000ms"
    );
    assert!(
        timeline.camera.zoom().unwrap().keyframes.contains_key(&1000),
        "Camera zoom keyframe expected at 1000ms"
    );

    let (pan_target, _) = timeline.camera.pan().unwrap().keyframes[&1000];
    let (zoom_target, _) = timeline.camera.zoom().unwrap().keyframes[&1000];

    assert_eq!(pan_target, [6600.0, 3400.0]);
    assert_eq!(zoom_target, 10.0);
}

#[test]
fn a_nested_reserved_camera_path_does_not_write_a_scene_axis() {
    let (timeline, diagnostics) = build_ignoring_warnings(
        r#"
config { canvas_size: (640, 360), duration: 2 }
#0s
subject: Rect, at: (90, 100), size: (30, 30)
#1s
camera.rotor.rotation = pi / 2 [0s]
"#,
    );

    assert_eq!(bounds_centre(&timeline, 1.0, "subject"), Point::new(90.0, 100.0));
    assert!(diagnostics.iter().any(|d| d.message.contains("has no child targets")));
}

#[test]
fn rotated_focus_centers_nested_target_and_respects_padding_in_both_orientations() {
    for (width, height) in [(400, 240), (240, 400)] {
        let timeline = build_timeline(&format!(
            r#"
config {{ canvas_size: ({width}, {height}) }}
#0s
plate: Group, at: (120,80) {{
  card: Rect, at: (40,20), size: (80,60), color: (1,0,0,1)
}}
badge: Rect, at:(15,20), size:(10,6), camera_follow:false
camera.rotation = deg_to_rad(90)
#1s
camera.focus = card [padding:min(scene_width, scene_height) / 4]
"#
        ));
        let program = timeline.evaluate_program_with_debug(
            1.1,
            SceneDimensions { width, height },
            Default::default(),
            &mut None,
        );
        let bounds = program.precise_bounds["card"];
        assert!(
            (bounds.center() - Point::new(f64::from(width) / 2., f64::from(height) / 2.)).hypot()
                < 0.01,
            "{bounds:?}"
        );
        assert!((bounds.x0.min(bounds.y0) - 60.0).abs() < 0.01, "{bounds:?}");
        assert_eq!(program.precise_bounds["badge"].center(), Point::new(15., 20.));
    }
}

#[test]
fn fractional_parallax_preserves_size_and_authored_turn_direction() {
    let timeline = build_timeline(
        r#"
config { canvas_size:(640,360) }
#0s
card: Rect, at:(360,180), size:(80,60), parallax:0.5
#1s
camera.rotation = deg_to_rad(180)
#2s
camera.rotation = deg_to_rad(360)
"#,
    );
    for (time, center, size) in [
        (1., Point::new(320., 220.), (60., 80.)),
        (2., Point::new(280., 180.), (80., 60.)),
    ] {
        let program =
            timeline.evaluate_program_with_debug(time, scene(), Default::default(), &mut None);
        let bounds = program.precise_bounds["card"];
        assert!((bounds.center() - center).hypot() < 0.01, "{bounds:?}");
        assert!(
            (bounds.width() - size.0).abs() < 0.01 && (bounds.height() - size.1).abs() < 0.01,
            "{bounds:?}"
        );
    }
}

#[test]
fn follow_locks_current_frame_geometry_with_rotation_parallax_and_additive_pan() {
    let source = r#"
config { canvas_size:(640,360) }
#0s
plate: Group, at:(100,80), parallax:0.5 {
    dot: Rect, at:(20,10), size:(20,10)
}
badge: Rect, at:(50,30), size:(12,8), camera_follow:false
always { dot.at = (50*t, 20*t) }
camera.zoom = 1.5
camera.rotation = 0.7
camera.at = (8, -4)
#1s
camera.follow = plate.dot.center [2s, anchor:(0.4,0.5)]
"#;
    let timeline = build_timeline(source);
    assert_eq!(timeline.duration_seconds(), 3.);
    let base = build_timeline(
        &source.replace("camera.follow = plate.dot.center [2s, anchor:(0.4,0.5)]", ""),
    );
    for t in [2.5, 1., 3., 0.7, 2., 1.2] {
        let expected = if (1.0..3.0).contains(&t) {
            Point::new(260., 178.)
        } else {
            bounds_centre(&base, t, "dot")
        };
        assert!((bounds_centre(&timeline, t, "dot") - expected).hypot() < 0.001, "time {t}");
        assert_eq!(bounds_centre(&timeline, t, "badge"), Point::new(50., 30.));
    }
}

#[test]
fn follow_ramps_into_and_out_of_the_authored_camera_and_rejects_overlaps() {
    let source = r#"
config { canvas_size:(640,360) }
#0s
dot: Rect, at:(120,180), size:(20,10)
camera.follow = dot.center [4s, ramp:0.25, ease:linear]
"#;
    let timeline = build_timeline(source);
    for (t, x) in [(0., 120.), (0.5, 220.), (1., 320.), (3.5, 220.), (4., 120.)] {
        assert!((bounds_centre(&timeline, t, "dot").x - x).abs() < 0.001);
    }
    for (extra, message) in [
        ("#2s\ncamera.follow = dot.center [3s]", "overlap"),
        ("#4s\ncamera.follow = dot.center", "positive duration"),
        ("#4s\ncamera.follow = missing.center [1s]", "unknown"),
        ("#4s\ncamera.follow = dot.center [1s, anchor:(1.1,0)]", "anchor"),
        ("#4s\ncamera.follow = dot.center [1s, ramp:0.9]", "ramp"),
    ] {
        let (_, diagnostics) = build_ignoring_warnings(&format!("{source}\n{extra}"));
        assert!(diagnostics.iter().any(|d| d.message.contains(message)), "{diagnostics:?}");
    }
}

#[test]
fn directional_lead_handles_turns_stops_and_random_access() {
    let timeline = build_timeline(
        r#"
config { canvas_size:(640,360) }
#0s
dot: Rect, size:(10,10)
always { dot.at = (100 + 200 * max(0, 1 - abs(t - 1)), 80) }
camera.follow = dot.center [3s, lead:(50,0)]
"#,
    );
    for (t, expected) in [(1.5, 1.), (0.5, -1.), (1., 0.), (2.5, 0.), (0.5, -1.)] {
        let delta = bounds_centre(&timeline, t, "dot") - Point::new(320., 180.);
        assert!((delta.x - expected * 50. * 1.6_f64.tanh()).abs() < 0.01, "{t}: {delta:?}");
        assert!(delta.y.abs() < 0.01);
    }
}

#[test]
fn group_camera_fits_moving_bounds_and_caps_coincident_targets() {
    let src = r#"
config { canvas_size:(640,360) }
#0s
a: Rect, at:(200,150), size:(20,20)
b: Rect, size:(20,20)
always { b.at = (200 + 400*t,150) }
camera.frame = {a,b} [3s, padding:40, max_zoom:2]
"#;
    let timeline = build_timeline(src);
    for time in [2., 0., 1., 2.] {
        let frame =
            timeline.evaluate_program_with_debug(time, scene(), Default::default(), &mut None);
        let a = frame.precise_bounds["a"];
        let bounds = a.union(frame.precise_bounds["b"]);
        assert!(bounds.x0 >= 39.99 && bounds.x1 <= 600.01, "{bounds:?}");
        assert!((bounds.center() - Point::new(320., 180.)).hypot() < 0.01);
        if time == 0. {
            assert!((a.width() - 40.).abs() < 0.01);
        }
    }
    for (replacement, message) in [("{a,a}", "distinct"), ("{a,missing}", "unknown")] {
        let (_, diagnostics) = build_ignoring_warnings(&src.replace("{a,b}", replacement));
        assert!(diagnostics.iter().any(|d| d.message.contains(message)), "{diagnostics:?}");
    }
}

#[test]
fn review_aim_includes_layer_pan_and_lead_and_survives_cached_reads() {
    let timeline = build_timeline(
        r#"
config { canvas_size:(640,360) }
#0s
dot: Rect, size:(10,10), parallax:0.5
always { dot.at = (80 + 100*t,100) }
camera.at = (12,-8)
camera.follow = dot.center [2s, lead:(80,0)]
"#,
    );
    for t in [1., 1., 0.8] {
        let frame = timeline.evaluate_program_with_debug(t, scene(), Default::default(), &mut None);
        let aim = frame.camera_follow_aim.unwrap();
        let expected = Point::new(326. - 80. * 0.5_f64.tanh(), 176.);
        assert!((Point::new(aim[0], aim[1]) - expected).hypot() < 0.01);
        assert!((frame.precise_bounds["dot"].center() - expected).hypot() < 0.01);
    }
    assert!(
        timeline
            .evaluate_program_with_debug(2., scene(), Default::default(), &mut None)
            .camera_follow_aim
            .is_none()
    );
}

#[test]
fn framing_keeps_strokes_that_cross_the_view_with_an_offscreen_origin() {
    let timeline = build_timeline(
        r#"
config { canvas_size:(640,360) }
#0s
a: Rect, at:(600,500), size:(5,5)
b: Rect, at:(800,500), size:(5,5)
join: Line, from:(600,500), to:(800,500), stroke_width:3
camera.frame = {a,b} [2s, padding:30, max_zoom:2]
"#,
    );
    let frame = timeline.evaluate_program_with_debug(0.5, scene(), Default::default(), &mut None);
    let line = frame.precise_bounds["join"];
    assert!(
        line.x0 < 121. && line.x1 > 519. && (line.center().y - 180.).abs() < 0.01,
        "{line:?}"
    );
}

#[test]
fn eased_reversal_rounds_camera_velocity_without_retiming_the_subject() {
    let src = r#"
config { canvas_size:(640,360) }
#0s
marker: Rect, at:(320,180), size:(10,10)
dot: Rect, size:(10,10)
always { dot.at = (100 + 240 * max(0,1-abs(t-1.5)),150) }
camera.follow = dot.center [3s, lead:(80,0), smooth:900ms]
"#;
    let soft = build_timeline(src);
    let direct = build_timeline(&src.replace("900ms", "0ms"));
    let jump = |scene: &Timeline| {
        let at = |t| bounds_centre(scene, t, "marker").x;
        (at(1.55) - 2. * at(1.5) + at(1.45)).abs()
    };
    assert!(jump(&soft) < 0.3 * jump(&direct));
    let first = bounds_centre(&soft, 1.45, "marker");
    let _ = bounds_centre(&soft, 2.9, "marker");
    assert_eq!(first, bounds_centre(&soft, 1.45, "marker"));
    let invalid = build_ignoring_warnings(&src.replace("900ms", "-1s")).1;
    assert!(invalid.iter().any(|d| d.message.contains("nonnegative duration")));
}

#[test]
fn eased_group_keeps_live_subjects_inside_padding_even_between_knots() {
    let timeline = build_timeline(
        r#"
config { canvas_size:(640,360) }
#0s
a: Rect, at:(180,170), size:(12,12)
b: Rect, size:(18,18)
always { b.at = (250+700*max(0,1-abs(t-0.15)*20),170) }
camera.frame = {a,b} [2s,padding:40,max_zoom:2,smooth:900ms]
"#,
    );
    for t in [1.6, 0.15, 0.14, 0.3, 0.15, 0.8] {
        let frame = timeline.evaluate_program_with_debug(t, scene(), Default::default(), &mut None);
        let bounds = frame.precise_bounds["a"].union(frame.precise_bounds["b"]);
        assert!(bounds.x0 >= 39.99 && bounds.x1 <= 600.01, "{t}: {bounds:?}");
        assert!(bounds.y0 >= 39.99 && bounds.y1 <= 320.01);
    }
}

#[test]
fn composition_parameters_travel_with_the_shot_ease() {
    let timeline = build_timeline(
        r#"
config { canvas_size:(640,360) }
#0s
dot: Rect, size:(10,10)
always { dot.at = (50 + 300*t, 80) }
camera.follow = dot.center [2s, anchor:(0.25,0.5), anchor_to:(0.75,0.5), lead:(0,0), lead_to:(50,0), ease:ease_in_out]
#2s
camera.follow = dot.center [1s, anchor:(0.75,0.5), lead:(50,0)]
"#,
    );
    for t in [1.5, 0.5, 1., 0.5] {
        let p = f64::from(crate::easing::apply_easing(
            (t / 2.) as f32,
            crate::timeline::Easing::EaseInOut,
        ));
        let limit = 50. * p;
        let x = 160. + 320. * p - limit * (120. / limit).tanh();
        assert!((bounds_centre(&timeline, t, "dot").x - x).abs() < 0.02);
    }
}

#[test]
fn tiny_viewports_keep_positive_framing_space_and_reject_impossible_margins() {
    let source = r#"
config { canvas_size: (64, 48) }
#0s
a: Rect, at:(20,12), size:(4,8)
b: Rect, at:(40,28), size:(4,8)
camera.frame = {a,b} [1s]
"#;
    let timeline = build_timeline(source);
    let shots = timeline.camera_shots();
    assert!(matches!(
        shots[0].subject,
        super::super::CameraShotSubject::Frame { padding: 23.5, .. }
    ));
    for cue in [
        "camera.frame = {a,b} [1s, padding:24]",
        "camera.focus = a [padding:24]",
    ] {
        let (_, diagnostics) =
            build_ignoring_warnings(&source.replace("camera.frame = {a,b} [1s]", cue));
        assert!(diagnostics.iter().any(|d| d.message.contains("positive viewport")));
    }
}

#[test]
fn review_reports_the_authored_point_and_current_anchor_after_seeking() {
    let dims = SceneDimensions {
        width: 300,
        height: 500,
    };
    let timeline = build_timeline(
        r#"
config { canvas_size:(300,500) }
#0s
card: Rect, size:(50,30), parallax:0.5
always { card.at = (60 + 80*t, 140) }
camera.follow = card.top_right [2s, anchor:(0.25,0.7), anchor_to:(0.75,0.3), ramp:0.25, smooth:400ms, ease:ease_in_out]
"#,
    );
    for (time, expected_anchor) in [(1000, [150., 250.]), (0, [75., 350.]), (1000, [150., 250.])] {
        let frame = timeline.evaluate_program_with_debug(
            time as f64 / 1000.,
            dims,
            Default::default(),
            &mut None,
        );
        let points = frame.camera_follow_points.unwrap();
        let by_time = timeline.camera_follow_points(time, dims).unwrap();
        assert_eq!(points.actual, by_time.actual);
        assert_eq!(points.anchor, expected_anchor);
        let bounds = frame.precise_bounds["card"];
        assert!((points.actual[0] - bounds.x1).abs() < 0.01);
        assert!((points.actual[1] - bounds.y0).abs() < 0.01);
    }
    assert!(timeline.camera_follow_points(2000, dims).is_none());
}

#[test]
fn focus_samples_live_geometry_once_and_preserves_later_axis_writes() {
    let timeline = build_timeline(
        r#"
config { canvas_size: (320, 180), duration: 3 }
#0s
card: Rect, at: (60, 90), size: (20, 20)
#1s
camera.focus = card [padding: 30]
always { card.at = (60 + 100*t, 90) }
#2s
camera.zoom = 2 [0.5s, ease: linear]
"#,
    );
    assert_eq!(timeline.camera.values_at(1000), ([0., 0.], 6., 0.));
    assert_eq!(timeline.camera.values_at(1500), ([0., 0.], 6., 0.));
    assert_eq!(timeline.camera.values_at(2250).1, 4.);
}

#[test]
fn root_scene_bindings_follow_camera_while_hud_stays_viewport_fixed() {
    let dims = SceneDimensions {
        width: 360,
        height: 640,
    };
    let timeline = build_timeline(
        r#"
config { canvas: (360, 640) }
#0s
pct: Rect, size: (40, 20), at: (22%, 68%), color: #ffffff
centered: Rect, size: (20, 20), anchor: center, color: #ffffff
hud: Rect, size: (60, 20), at: (50%, 10%), color: #ffffff, camera_follow: false
#1s
camera.at = (25, -40) [0.5s, ease: linear]
camera.zoom = 1.5 [0.5s, ease: linear]
"#,
    );

    let frame = timeline.evaluate_program_with_debug(1.5, dims, Default::default(), &mut None);
    let cam = timeline.camera.affine(1500, dims, None);

    let center_of = |label: &str| {
        let b = frame.precise_bounds[label];
        Point::new((b.x0 + b.x1) * 0.5, (b.y0 + b.y1) * 0.5)
    };

    let pct_expected = cam * Point::new(0.22 * 360.0, 0.68 * 640.0);
    let pct_actual = center_of("pct");
    assert!(
        (pct_actual.x - pct_expected.x).abs() < 0.05
            && (pct_actual.y - pct_expected.y).abs() < 0.05,
        "pct expected {:?}, got {:?}",
        pct_expected,
        pct_actual
    );

    let centered_expected = cam * Point::new(180.0, 320.0);
    let centered_actual = center_of("centered");
    assert!(
        (centered_actual.x - centered_expected.x).abs() < 0.05
            && (centered_actual.y - centered_expected.y).abs() < 0.05,
        "centered expected {:?}, got {:?}",
        centered_expected,
        centered_actual
    );

    let hud_actual = center_of("hud");
    assert!(
        (hud_actual.x - 180.0).abs() < 0.05 && (hud_actual.y - 64.0).abs() < 0.05,
        "hud expected (180, 64), got {:?}",
        hud_actual
    );
}
