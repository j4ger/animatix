//! Tests for the Callout primitive

use super::support::assign;
use super::support::{actor, build, build_ast, keyframe};
use super::*;
use crate::ast::Property;
use crate::timeline::animation_track::{CalloutPlace, GeometryTracks};

// ── AST fixtures ──────────────────────────────────────────────────────────

fn prop(name: &str, value: Expr) -> Property {
    Property {
        name: name.to_string(),
        value,
        value_span: None,
        trailing_comment: None,
    }
}

fn vec2(x: f32, y: f32) -> Expr {
    Expr::Tuple(vec![Expr::Num(x as f64), Expr::Num(y as f64)])
}

fn make_config() -> Stmt {
    Stmt::Config {
        settings: vec![prop("theme", Expr::Str("studio".to_string()))],
        span: None,
    }
}

/// A note actor with the authored `Callout` properties.
fn note(props: Vec<Property>) -> Stmt {
    actor("note", "Callout", props)
}

/// A plain Rect target (half-size) for target-mode callouts.
fn rect(label: &str) -> Stmt {
    actor(
        label,
        "Rect",
        vec![
            prop("position", vec2(200.0, 100.0)),
            prop("size", vec2(80.0, 40.0)),
        ],
    )
}

/// A note targeting `target`, with the standard place/standoff/label.
fn target_note(target: Expr) -> Stmt {
    note(vec![
        prop("target", target),
        prop("place", Expr::Ident("right".to_string())),
        prop("standoff", Expr::Num(40.0)),
        prop("label", Expr::Str("key".to_string())),
    ])
}

/// Build `actors` plus a targeting note at t=0, optionally retargeting at 1s.
fn targeted(actors: Vec<Stmt>, target: Expr, retarget: Option<Expr>) -> Timeline {
    let mut body = actors;
    body.push(target_note(target));
    let mut ast = vec![make_config(), keyframe(0.0, body)];
    if let Some(value) = retarget {
        ast.push(keyframe(1.0, vec![assign("note", "target", value)]));
    }
    build_ast(&ast).output
}

/// Build a minimal timeline with a single Callout actor.
fn build_callout_timeline(
    from: [f32; 2],
    to: [f32; 2],
    label: &str,
    label_at: [f32; 2],
    head_size: f32,
) -> Timeline {
    build(&format!(
        r#"
config {{ theme: "studio" }}
#0s
callout: Callout, from: ({}, {}), to: ({}, {}), label: "{label}", label_at: ({}, {}), head_size: {head_size}, color: theme.color.accent
"#,
        from[0], from[1], to[0], to[1], label_at[0], label_at[1]
    ))
    .output
}

fn make_target_track(
    _label: &str,
    pos: [f32; 2],
    half: [f32; 2],
) -> (&'static str, GeometryTracks) {
    let geometry = GeometryTracks {
        position: Some({
            let mut t = PropertyTrack::new(pos);
            t.add_keyframe(0, pos, Easing::Linear);
            t
        }),
        size: Some({
            let mut t = PropertyTrack::new(half);
            t.add_keyframe(0, half, Easing::Linear);
            t
        }),
        ..Default::default()
    };
    ("Rect", geometry)
}

/// Make a Callout track that targets another actor (place=right, standoff=0).
fn make_callout_track(_label: &str, target: &str) -> (&'static str, GeometryTracks) {
    let geometry = GeometryTracks {
        extras: Some(Box::new(crate::timeline::animation_track::GeometryExtras {
            pivot: None,
            callout_target: Some(Box::new({
                let mut t = PropertyTrack::new(target.to_string());
                t.add_keyframe(0, target.to_string(), Easing::Linear);
                t
            })),
            callout_place: Some(Box::new({
                let mut t = PropertyTrack::new(CalloutPlace::Right);
                t.add_keyframe(0, CalloutPlace::Right, Easing::Linear);
                t
            })),
            callout_standoff: Some(Box::new({
                let mut t = PropertyTrack::new(0.0f32);
                t.add_keyframe(0, 0.0, Easing::Linear);
                t
            })),
            ..Default::default()
        })),
        ..Default::default()
    };
    ("Callout", geometry)
}

fn spawn_seen(
    timeline: &mut crate::timeline::Timeline,
    label: &str,
    actor_type: &str,
    geometry: GeometryTracks,
) -> crate::timeline::EntityId {
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn(label, actor_type);
    *std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(id) = geometry;
    std::sync::Arc::make_mut(&mut timeline.world).meta_mut(id).first_seen_ms = 0;
    id
}

/// The callout tip the frame derives for `note`.
fn derived_to(timeline: &Timeline) -> [f32; 2] {
    let note = timeline.get_entity_id("note").unwrap();
    crate::timeline::callout_geometry::derive_callout_geometry(
        timeline.world().geometry(note),
        timeline.world().shape_or_default(note),
        0,
        Some(timeline),
        SceneDimensions {
            width: 1920,
            height: 1080,
        },
    )
    .to
}

// ── Rendering and property tests ──────────────────────────────────────────

#[test]
fn test_callout_basic_rendering() {
    // A Callout renders both arrow and text: line_from/line_to, label,
    // label_at and head_size all reach their tracks.
    let timeline = build_callout_timeline([0.0, 0.0], [100.0, 0.0], "Test", [10.0, 5.0], 10.0);

    let dims = SceneDimensions {
        width: 1920,
        height: 1080,
    };
    let _scene = timeline.evaluate(0.0, dims);

    let track = timeline.get_entity_id("callout").expect("callout track should exist");
    let geometry = timeline.world.geometry(track);
    assert_eq!(timeline.world.actor_type(track), "Callout", "track kind should be Callout");

    let from = timeline.world().shape_or_default(track).line_from.get(0, [0.0; 2]);
    assert_eq!(from, [0.0, 0.0], "from should be (0, 0)");

    let to = timeline.world().shape_or_default(track).line_to.get(0, [0.0; 2]);
    assert_eq!(to, [100.0, 0.0], "to should be (100, 0)");

    let label_val = timeline.world().text_or_default(track).text_content.get(0, String::new());
    assert_eq!(label_val, "Test", "label should be 'Test'");

    let label_at = geometry.extras().unwrap().label_at.get(0, [0.0; 2]);
    assert_eq!(label_at, [10.0, 5.0], "label_at should be (10, 5)");

    let head = timeline.world().shape_or_default(track).head_size.get(0, 0.0);
    assert_eq!(head, 10.0, "head_size should be 10.0");

    let _scene = timeline.evaluate(2.5, dims);
}

#[test]
fn test_callout_label_positioning() {
    let timeline = build_callout_timeline([0.0, 0.0], [100.0, 0.0], "Note", [10.0, 5.0], 10.0);
    let track = timeline.get_entity_id("callout").expect("callout track should exist");
    let geometry = timeline.world.geometry(track);
    let label_at = geometry.extras().unwrap().label_at.get(0, [0.0; 2]);
    assert_eq!(label_at, [10.0, 5.0], "label_at should be (10,5)");

    let dims = SceneDimensions {
        width: 1920,
        height: 1080,
    };
    let _scene = timeline.evaluate(0.0, dims);
}

#[test]
fn test_callout_animation() {
    // An assignment at 2s adds keyframes to the `to` track.
    let report = build(
        r#"
config { theme: "studio" }
#0s
anim_callout: Callout, from: (0, 0), to: (100, 100), label: "Animated", head_size: 10

#2s
anim_callout.to = (300, 200) [ease: ease_in_out]
"#,
    );
    assert!(
        report.diagnostics.is_empty(),
        "Expected no build diagnostics, got: {:?}",
        report.diagnostics
    );
    let timeline = report.output;
    let track = timeline.get_entity_id("anim_callout").expect("anim_callout track should exist");

    let to_track = timeline
        .world()
        .shape_or_default(track)
        .line_to
        .as_ref()
        .expect("line_to track should exist");
    assert!(
        to_track.keyframes.len() >= 2,
        "line_to should have at least 2 keyframes for animation, got {}",
        to_track.keyframes.len()
    );

    let dims = SceneDimensions {
        width: 1920,
        height: 1080,
    };
    let to_0s = timeline.world().shape_or_default(track).line_to.get(0, [0.0; 2]);
    assert_eq!(to_0s, [100.0, 100.0], "to at 0s should be (100, 100)");

    let _scene_0s = timeline.evaluate(0.0, dims);
    let _scene_2s = timeline.evaluate(2.0, dims);
    let _scene_1s = timeline.evaluate(1.0, dims);
}

#[test]
fn test_callout_arrowhead_size() {
    let timeline_small = build_callout_timeline([0.0, 0.0], [100.0, 0.0], "Small", [0.0, 0.0], 5.0);
    let timeline_large =
        build_callout_timeline([0.0, 0.0], [100.0, 0.0], "Large", [0.0, 0.0], 20.0);

    let track_small = timeline_small.get_entity_id("callout").expect("callout track should exist");
    let track_large = timeline_large.get_entity_id("callout").expect("callout track should exist");

    let head_small = timeline_small.world().shape_or_default(track_small).head_size.get(0, 0.0);
    let head_large = timeline_large.world().shape_or_default(track_large).head_size.get(0, 0.0);

    assert_eq!(head_small, 5.0, "small head_size should be 5.0");
    assert_eq!(head_large, 20.0, "large head_size should be 20.0");
    assert!(
        head_large > head_small,
        "large head_size should be greater than small head_size"
    );
}

#[test]
fn test_callout_no_label_does_not_set_text_content() {
    let timeline = build(
        r#"
config { theme: "studio" }
#0s
no_label: Callout, from: (0, 0), to: (100, 0)
"#,
    )
    .output;

    let track = timeline.get_entity_id("no_label").expect("no_label track should exist");
    assert_eq!(timeline.world.actor_type(track), "Callout");

    let label_val = timeline.world().text_or_default(track).text_content.get(0, String::new());
    assert_eq!(label_val, "", "label should be empty when not provided");

    let dims = SceneDimensions {
        width: 1920,
        height: 1080,
    };
    let _scene = timeline.evaluate(0.0, dims);
}

fn assert_target_assignment(source: &str, start: &str, end: &str) {
    let timeline = build(source).output;
    let note = timeline.get_entity_id("note").expect("note track should exist");
    let geometry = timeline.world.geometry(note);
    assert_eq!(geometry.extras().unwrap().callout_target.get(0, String::new()), start);
    assert_eq!(geometry.extras().unwrap().callout_target.get(1000, String::new()), end);
}

#[test]
fn test_callout_target_assignment() {
    for (source, start, end) in [
        (
            r#"
config { theme: "studio" }
#0s
box1: Rect, at: (200, 100), size: (80, 40)
box2: Rect, at: (200, 100), size: (80, 40)
note: Callout, target: box1, place: right, standoff: 40, label: "key"

#1s
note.target = box2
"#,
            "box1",
            "box2",
        ),
        (
            r#"
config { theme: "studio" }
#0s
bar__0: Rect, at: (200, 100), size: (80, 40)
bar__2: Rect, at: (200, 100), size: (80, 40)
note: Callout, target: bar[0], place: right, standoff: 40, label: "key"

#1s
note.target = bar[2]
"#,
            "bar__0",
            "bar__2",
        ),
    ] {
        assert_target_assignment(source, start, end);
    }
}

#[test]
fn test_callout_target_accepts_namespaced_array_actor_refs() {
    // Component-expanded targets use `instance.label[index]`; the callout
    // target parser must resolve that to `instance.label__N`, not drop the
    // index or reject the path.
    let timeline = targeted(
        vec![rect("bars.bar__2")],
        Expr::Index(
            Box::new(Expr::Path(vec!["bars".to_string(), "bar".to_string()])),
            Box::new(Expr::Num(2.0)),
        ),
        None,
    );
    let note = timeline.get_entity_id("note").expect("note track should exist");
    let geometry = timeline.world.geometry(note);
    assert_eq!(geometry.extras().unwrap().callout_target.get(0, String::new()), "bars.bar__2");
}

#[test]
fn test_callout_target_mode_seeds_tracks() {
    // Verify that target/place/standoff/to_offset are seeded into tracks
    // when a targeted Callout is declared.
    let report = build(
        r#"
config { theme: "studio" }
#0s
box: Rect, at: (200, 100), size: (80, 40)
note: Callout, target: box, place: right, standoff: 40, to_offset: (0, 0), label: "Look here"
"#,
    );
    assert!(
        report.diagnostics.is_empty(),
        "Expected no build diagnostics, got: {:?}",
        report.diagnostics
    );
    let timeline = report.output;
    let note = timeline.get_entity_id("note").expect("note track should exist");
    let geometry = timeline.world.geometry(note);

    assert_eq!(
        geometry.extras().unwrap().callout_target.get(0, String::new()),
        "box",
        "callout_target should be 'box'"
    );
    assert_eq!(
        geometry.extras().unwrap().callout_place.get(0, CalloutPlace::Right),
        CalloutPlace::Right,
        "callout_place should be Right"
    );
    assert!(
        (geometry.extras().unwrap().callout_standoff.get(0, 0.0) - 40.0).abs() < f32::EPSILON,
        "callout_standoff should be 40.0"
    );
    assert_eq!(
        geometry.extras().unwrap().callout_to_offset.get(0, [99.0; 2]),
        [0.0, 0.0],
        "callout_to_offset should be (0, 0)"
    );

    let dims = SceneDimensions {
        width: 1920,
        height: 1080,
    };
    let _scene = timeline.evaluate(0.0, dims);
}

#[test]
fn test_callout_target_mode_derives_positions() {
    // When target mode is active, evaluate() derives `to` at the right edge
    // of the target actor and `from` = to + [standoff, 0]. Exact arrow
    // positions are internal to the render path, so this checks no panic.
    let timeline = build(
        r#"
config { theme: "studio" }
#0s
box: Rect, at: (200, 100), size: (80, 40)
note: Callout, target: box, place: right, standoff: 40, label: "Note"
"#,
    )
    .output;
    let dims = SceneDimensions {
        width: 1920,
        height: 1080,
    };
    let _scene = timeline.evaluate(0.0, dims);
}

#[test]
fn test_callout_place_variants_accepted() {
    // Verify that all valid place identifiers parse to the correct enum variant.
    for (ident, expected) in &[
        ("right", CalloutPlace::Right),
        ("left", CalloutPlace::Left),
        ("top", CalloutPlace::Top),
        ("above", CalloutPlace::Top),
        ("bottom", CalloutPlace::Bottom),
        ("below", CalloutPlace::Bottom),
        ("auto", CalloutPlace::Auto),
    ] {
        let report = build(&format!(
            r#"
config {{ theme: "studio" }}
#0s
note: Callout, place: {ident}
"#
        ));
        assert!(
            report.diagnostics.is_empty(),
            "place={ident} produced unexpected diagnostics: {:?}",
            report.diagnostics
        );
        let track = report.output.get_entity_id("note").unwrap();
        let geometry = report.output.world.geometry(track);
        assert_eq!(
            geometry.extras().unwrap().callout_place.get(0, CalloutPlace::Right),
            *expected,
            "place={ident} should map to {expected:?}"
        );
    }
}

#[test]
fn test_callout_place_invalid_produces_diagnostic() {
    let report = build(
        r#"
config { theme: "studio" }
#0s
note: Callout, place: sideways
"#,
    );
    assert!(
        !report.diagnostics.is_empty(),
        "invalid place 'sideways' should produce a diagnostic"
    );
}

#[test]
fn test_callout_place_default_is_right() {
    let report = build(
        r#"
config { theme: "studio" }
#0s
note: Callout
"#,
    );
    let track = report.output.get_entity_id("note").unwrap();
    let geometry = report.output.world.geometry(track);
    assert_eq!(
        geometry.extras().unwrap().callout_place.get(0, CalloutPlace::Auto),
        CalloutPlace::Right,
        "default callout_place should be Right"
    );
}

// ── Transform-aware target bounds regression tests ────────────────────────

#[test]
fn test_callout_target_translated_world_bounds() {
    // A top-level target at (200, 100) with half=(40, 20).
    // place=right → attach = (240, 100).
    let mut timeline = Timeline::new();
    let (target_type, target_geometry) = make_target_track("box", [200.0, 100.0], [40.0, 20.0]);
    spawn_seen(&mut timeline, "box", target_type, target_geometry);
    let (callout_type, callout_geometry) = make_callout_track("note", "box");
    spawn_seen(&mut timeline, "note", callout_type, callout_geometry);

    let geom = derived_to(&timeline);
    assert!((geom[0] - 240.0).abs() < 0.5, "expected to.x=240, got {}", geom[0]);
    assert!((geom[1] - 100.0).abs() < 0.5, "expected to.y=100, got {}", geom[1]);
}

#[test]
fn test_callout_target_scaled_world_bounds() {
    // Target at (200, 100), half=(40, 20), scale=2 → AABB half=(80, 40).
    // place=right → attach = (280, 100).
    let mut timeline = Timeline::new();
    let (target_type, mut target_geometry) = make_target_track("box", [200.0, 100.0], [40.0, 20.0]);
    target_geometry.scale = Some({
        let mut t = PropertyTrack::new(2.0f32);
        t.add_keyframe(0, 2.0, Easing::Linear);
        t
    });
    spawn_seen(&mut timeline, "box", target_type, target_geometry);
    let (callout_type, callout_geometry) = make_callout_track("note", "box");
    spawn_seen(&mut timeline, "note", callout_type, callout_geometry);

    let geom = derived_to(&timeline);
    assert!(
        (geom[0] - 280.0).abs() < 0.5,
        "expected to.x=280 (scale-aware), got {}",
        geom[0]
    );
    assert!((geom[1] - 100.0).abs() < 0.5, "expected to.y=100, got {}", geom[1]);
}

#[test]
fn test_callout_target_rotated_aabb() {
    // Target at (200, 100), half=(40, 20), rotation=π/2: the AABB swaps axes,
    // so place=right attaches at 200 + half_y = 220.
    let angle_rad = std::f32::consts::FRAC_PI_2;
    let mut timeline = Timeline::new();
    let (target_type, mut target_geometry) = make_target_track("box", [200.0, 100.0], [40.0, 20.0]);
    target_geometry.rotation = Some({
        let mut t = PropertyTrack::new(angle_rad);
        t.add_keyframe(0, angle_rad, Easing::Linear);
        t
    });
    spawn_seen(&mut timeline, "box", target_type, target_geometry);
    let (callout_type, callout_geometry) = make_callout_track("note", "box");
    spawn_seen(&mut timeline, "note", callout_type, callout_geometry);

    let hw = 40.0_f32;
    let hh = 20.0_f32;
    let expected_half_x = hw * angle_rad.cos().abs() + hh * angle_rad.sin().abs();
    let expected_to_x = 200.0 + expected_half_x;
    let geom = derived_to(&timeline);
    assert!(
        (geom[0] - expected_to_x).abs() < 0.5,
        "expected to.x≈{expected_to_x:.1} (rotation-aware AABB), got {}",
        geom[0]
    );
}

#[test]
fn test_callout_target_nested_child_world_bounds() {
    // parent at (100, 0); child nested at (100, 0) relative to parent.
    // Child world centre = (200, 0); place=right → attach = (240, 0).
    let mut timeline = Timeline::new();
    let (parent_type, parent_geometry) = make_target_track("parent", [100.0, 0.0], [50.0, 50.0]);
    let parent_id = spawn_seen(&mut timeline, "parent", parent_type, parent_geometry);
    let (child_type, child_geometry) = make_target_track("child", [100.0, 0.0], [40.0, 20.0]);
    let child_id = spawn_seen(&mut timeline, "child", child_type, child_geometry);
    std::sync::Arc::make_mut(&mut timeline.world).link(parent_id, child_id);

    let (callout_type, callout_geometry) = make_callout_track("note", "child");
    spawn_seen(&mut timeline, "note", callout_type, callout_geometry);

    let geom = derived_to(&timeline);
    assert!(
        (geom[0] - 240.0).abs() < 0.5,
        "expected to.x=240 (nested world bounds), got {}",
        geom[0]
    );
    assert!((geom[1] - 0.0).abs() < 0.5, "expected to.y=0, got {}", geom[1]);
}

#[test]
fn test_callout_missing_target_produces_diagnostic() {
    let report = build(
        r#"
config { theme: "studio" }
#0s
note: Callout, target: "nonexistent"
"#,
    );
    use crate::diagnostics::DiagnosticCode;
    let found = report
        .diagnostics
        .iter()
        .any(|d| matches!(d.code, DiagnosticCode::CalloutTargetNotFound));
    assert!(
        found,
        "expected CalloutTargetNotFound diagnostic, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn canvas_coordinate_path_callout_targets_rendered_edge_without_double_translation() {
    let timeline = build_timeline(
        r#"
        config { canvas_size: (1280, 720) }
        plot: Path, commands: {move_to(180, 300), curve_to(360, 140, 560, 140, 740, 300), curve_to(880, 400, 980, 360, 1080, 240)}, at: (-40, 20), stroke_width: 5, fill_opacity: 0, opacity: 1
        note: Callout, target: plot, place: right, standoff: 24, label: "", opacity: 1
        "#,
    );
    let dimensions = SceneDimensions {
        width: 1280,
        height: 720,
    };
    // Deliberately descending labels (plot, note) exercise the bounds slot
    // lookup, and a repeated frame exercises the frame-cache restoration.
    for _ in 0..2 {
        let _scene = timeline.evaluate(0.0, dimensions);
        let plot = timeline.precise_bounds_for("plot").expect("rendered path bounds");
        assert!((135.0..=140.0).contains(&plot.x0), "path left edge: {plot:?}");
        assert!((1040.0..=1045.0).contains(&plot.x1), "path right edge: {plot:?}");
        let note = timeline.get_entity_id("note").unwrap();
        let geometry = crate::timeline::callout_geometry::derive_callout_geometry(
            timeline.world.geometry(note),
            timeline.world.shape_or_default(note),
            0,
            Some(&timeline),
            dimensions,
        );
        assert!(geometry.is_targeted);
        assert!((geometry.to[0] as f64 - plot.x1).abs() < 0.01);
        assert!((geometry.to[1] as f64 - plot.center().y).abs() < 0.01);
        assert!((geometry.from[0] - geometry.to[0] - 24.0).abs() < 0.01);
        assert!(geometry.from[0] < dimensions.width as f32);
        let arrow = timeline.precise_bounds_for("note").expect("callout arrow bounds");
        assert!(arrow.x0 >= 0.0 && arrow.x1 <= dimensions.width as f64, "{arrow:?}");
        assert!(arrow.y0 >= 0.0 && arrow.y1 <= dimensions.height as f64, "{arrow:?}");
    }
}

#[test]
fn callout_accepts_dotted_target_path_and_filter_child_at_does_not_warn() {
    let src = r#"
stages: Row, gap: 24 {
    stage_a: Col, padding: 12 {
        Text, text: "A"
    }
    stage_b: Col, padding: 12 {
        Text, text: "B"
    }
}
note: Callout, target: stages.stage_b, label: "Target", place: "top"
fx: Filter {
    Bloom, intensity: 0.4
    orb: Circle, radius: 30, at: (120, -40)
}
"#;
    let report = build(src);
    let (_timeline, diags) = (report.output, report.diagnostics);
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "dotted Callout.target should resolve cleanly: {errors:?}");
    let layout_warns: Vec<_> = diags
        .iter()
        .filter(|d| {
            d.code == crate::diagnostics::DiagnosticCode::AbsolutePositionOnLayoutManagedChild
        })
        .collect();
    assert!(
        layout_warns.is_empty(),
        "Filter child using `at:` must not warn AbsolutePositionOnLayoutManagedChild: {layout_warns:?}"
    );
}

#[test]
fn test_callout_target_tracks_3d_anchor_and_origin_in_animated_space3d() {
    use crate::timeline::callout_geometry::TargetResolver;
    let report = build(
        r#"
config { canvas_size: (640, 360), duration: 1s }
#0s
rig: Space3D, at: (320, 180), size: (500, 300), view: iso {
    arm: Group, rotate_deg: (0, 0, 0) {
        tip: Anchor, xyz: (80, 0, 20)
    }
}
note: Callout, target: rig.arm.tip, place: right, standoff: 40, label: "Tip"
dot: Circle, radius: 4, at: (0, 0)
always {
    dot.at = rig.arm.tip.origin
}
rig.arm.rotate_deg = (0, 0, 90) [1s]
"#,
    );
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected diagnostics: {errors:?}");
    let timeline = report.output;
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    let (p0, half0) = timeline
        .target_bounds("rig.arm.tip", 0, dims)
        .expect("3D Anchor must resolve in target_bounds at t=0");
    let (p1, half1) = timeline
        .target_bounds("rig.arm.tip", 1000, dims)
        .expect("3D Anchor must resolve in target_bounds at t=1000");
    assert_eq!(half0, [0.0, 0.0]);
    assert_eq!(half1, [0.0, 0.0]);
    let dist = ((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2)).sqrt();
    assert!(
        dist > 20.0,
        "projected 3D Anchor target must move when parent Group rotates: p0={p0:?}, p1={p1:?}"
    );
    // Also verify evaluating the scene with Callout + Anchor.origin does not panic.
    let _scene0 = timeline.evaluate(0.0, dims);
    let _scene1 = timeline.evaluate(1.0, dims);
}

#[test]
fn callout_dynamic_3d_anchor_center_and_behind_camera_suppression() {
    use crate::timeline::callout_geometry::TargetResolver;
    let report = build(
        r#"
config { canvas_size: (640, 360), duration: 1s }
#0s
rig: Space3D, at: (320, 180), size: (500, 300), view: { azimuth: 0, pitch: 0, distance: 300 } {
    pin: Anchor, xyz: (0, -100, 0)
}
note: Callout, target: rig.pin, place: right, standoff: 40, label: "Pin"
#1s
rig.pin.xyz = (0, 600, 0) [1s]
"#,
    );
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected diagnostics: {errors:?}");
    let timeline = report.output;
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };

    // At t=0 the anchor is in front of the perspective camera and resolves dynamically.
    let front = timeline.target_bounds("rig.pin", 0, dims);
    assert!(front.is_some(), "in-front 3D Anchor must resolve at t=0");
    let scene_front = timeline.evaluate(0.0, dims);
    assert!(
        !scene_front.items.is_empty(),
        "Callout targeting visible 3D Anchor must emit draw commands at t=0"
    );

    // At t=1s the anchor moves behind the camera near plane; target_bounds returns None
    // and evaluate_callout suppresses the leader/label instead of drawing a stale fallback.
    let behind = timeline.target_bounds("rig.pin", 1000, dims);
    assert!(
        behind.is_none(),
        "3D Anchor behind camera near plane must return None from target_bounds, got {behind:?}"
    );
    let scene_behind = timeline.evaluate(1.0, dims);
    let count_front = scene_front.items.len();
    let count_behind = scene_behind.items.len();
    assert!(
        count_behind < count_front,
        "Callout must be suppressed when 3D Anchor is behind camera near plane (front={count_front}, behind={count_behind})"
    );
}
