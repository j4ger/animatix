//! Integration tests for P2 runtime features:
//! - R4.1: Unified trailing `[...]` timing modifiers on action & UFCS method calls.
//! - R4.2: Compound property sub-field tweening (`Space3D.view.{pitch_deg, azimuth_deg, distance}`).
//! - R5.2: Declarative relative layout (`above`, `below`, `left_of`, `right_of`, `gap`).

use std::collections::HashMap;
use std::path::Path;

use animatix_syntax::diagnostics::DiagnosticCode;
use animatix_syntax::module::ModuleGraph;

use super::support::{build, build_clean, build_ignoring_warnings, parse, render_paths};
use super::*;
use crate::composition::Composition;
use crate::scene::Draw;
use crate::timeline::{SceneDimensions, Value};

fn build_composition(source: &str) -> Composition {
    let ast = parse(source);
    let report = Composition::build_with_options(
        &ast,
        &HashMap::new(),
        crate::timeline::BuildOptions::default(),
    );
    assert!(
        report.diagnostics.iter().all(|d| !d.is_error()),
        "unexpected composition build errors: {:?}",
        report.diagnostics
    );
    report.output
}

fn build_with_modules(source: &str) -> BuildReport<Timeline> {
    let mut modules = ModuleGraph::new();
    let program = modules
        .load_program_with_source(Path::new("virtual:///p2_scene.amx"), Some(source))
        .expect("load program");
    let expanded = program.expand_components().expect("expand components");
    Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    )
}

fn frame_item_pos(timeline: &Timeline, label: &str, time_s: f64) -> [f64; 2] {
    let mut filter_backend = None;
    let program = timeline.evaluate_program_with_debug(
        time_s,
        SceneDimensions {
            width: 640,
            height: 360,
        },
        DebugRenderOptions::default(),
        &mut filter_backend,
    );
    let item = program
        .items
        .iter()
        .find(|i| i.label == label)
        .unwrap_or_else(|| panic!("no rendered SceneItem for '{label}' at {time_s}s"));
    let t = item.transform.translation();
    [t.x, t.y]
}

fn read_view_num(timeline: &Timeline, label: &str, field: &str, ms: u64) -> f64 {
    let id = timeline.world.get_id(label).unwrap_or_else(|| panic!("no actor {label}"));
    let proj = timeline.world.geometry(id).projection.as_ref().expect("Space3D projection");
    match proj.read(field, ms) {
        Some(Value::Num(v)) => v,
        other => panic!("expected Value::Num for {label}.{field} at {ms}ms, got {other:?}"),
    }
}

fn opacity_at(timeline: &Timeline, label: &str, ms: u64) -> f32 {
    let id = timeline.world.get_id(label).unwrap_or_else(|| panic!("no actor {label}"));
    timeline.world.style(id).opacity.get(ms, 1.0)
}

#[test]
fn r4_1_action_call_trailing_modifiers_match_legacy_and_advance_cursor() {
    let source = r#"
a: Text("A"), at: (100, 100)
b: Text("B"), at: (200, 100)
c: Text("C"), at: (300, 100)
box1: Rect((40, 40)), at: (100, 200), opacity: 1

#0s
  fade_in(a) [1s, out]
  b.fade_in() [1s, out]
  fade_in(target: c, duration: 1s, ease: ease_out)
  shift(box1, (100, 0)) [0.5s, delay: 0.2s, linear]

#>
  box1.opacity = 0.5 [0.3s, linear]
"#;
    let timeline = build_clean(source);

    // Trailing modifier, UFCS trailing modifier, and legacy named args agree at every sample.
    for ms in [0, 250, 500, 750, 1000] {
        let oa = opacity_at(&timeline, "a", ms);
        let ob = opacity_at(&timeline, "b", ms);
        let oc = opacity_at(&timeline, "c", ms);
        assert!(
            (oa - oc).abs() < 1e-5 && (ob - oc).abs() < 1e-5,
            "at {ms}ms expected identical opacity: a={oa}, b={ob}, c={oc}"
        );
    }
    // `out` easing lifts midpoint above 0.5 and settles at 1.0.
    assert!(opacity_at(&timeline, "a", 500) > 0.6);
    assert!((opacity_at(&timeline, "a", 1000) - 1.0).abs() < 1e-5);

    // `shift(box1, (100, 0)) [0.5s, delay: 0.2s, linear]` runs 200ms..700ms.
    let dims = [640.0, 360.0];
    let p_200 = timeline.resolve_actor_world_position("box1", 200, dims).unwrap();
    let p_450 = timeline.resolve_actor_world_position("box1", 450, dims).unwrap();
    let p_700 = timeline.resolve_actor_world_position("box1", 700, dims).unwrap();
    assert!((p_200[0] - 100.0).abs() < 1e-3, "got {p_200:?}");
    assert!((p_450[0] - 150.0).abs() < 1e-3, "got {p_450:?}");
    assert!((p_700[0] - 200.0).abs() < 1e-3, "got {p_700:?}");

    // `#>` advances past the 1s fade_in (1000ms), so box1.opacity runs 1000ms..1300ms.
    assert!((opacity_at(&timeline, "box1", 1000) - 1.0).abs() < 1e-5);
    assert!((opacity_at(&timeline, "box1", 1150) - 0.75).abs() < 1e-4);
    assert!((opacity_at(&timeline, "box1", 1300) - 0.5).abs() < 1e-5);
}

#[test]
fn r4_1_block_defaults_stagger_and_duplicate_conflict_error() {
    let source = r#"
config { ease: out }
a: Rect((40, 40)), at: (100, 100)
b: Rect((40, 40)), at: (200, 100)
c: Rect((40, 40)), at: (300, 100)

#0s [0.8s]
  fade_in(a)
  stagger [0.2s] {
    fade_in(b) [0.4s, linear]
    fade_in(c) [0.4s, linear]
  }
"#;
    let timeline = build_clean(source);
    // `a` inherits block duration 0.8s and config ease `out`.
    assert!(opacity_at(&timeline, "a", 400) > 0.6);
    assert!((opacity_at(&timeline, "a", 800) - 1.0).abs() < 1e-5);
    // Staggered calls with trailing `[0.4s, linear]` run 0..400ms and 200..600ms.
    assert!((opacity_at(&timeline, "b", 200) - 0.5).abs() < 1e-4);
    assert!((opacity_at(&timeline, "c", 200) - 0.0).abs() < 1e-4);
    assert!((opacity_at(&timeline, "c", 400) - 0.5).abs() < 1e-4);
    assert!((opacity_at(&timeline, "c", 600) - 1.0).abs() < 1e-4);

    // Duplicate timing argument + trailing modifier must emit a build error.
    let conflict = build("a: Rect((20, 20))\n#0s\n  fade_in(a, duration: 2s) [1s]\n");
    assert!(
        conflict.diagnostics.iter().any(|d| d.is_error()),
        "expected build error on conflicting duration arg & modifier, got: {:?}",
        conflict.diagnostics
    );
}

#[test]
fn r4_2_space3d_view_subfields_tween_independently_and_concurrently() {
    let source = r#"
#0s
  persp: Space3D, anchor: center, view: perspective(azimuth_deg: 20, pitch_deg: 10, distance: 800) {
    cube: Box3D, size: (40, 40, 40), color: #f9b980
  }
  flat: Space3D, anchor: center, view: ortho(15, 0) {
    cube2: Box3D, size: (40, 40, 40), color: #69c0ff
  }

#0s
  persp.view.azimuth_deg = 120 [1s, linear]
  persp.view.pitch_deg = 50 [0.5s, linear]
  persp.view.distance = 400 [0.8s, linear]
  flat.view.pitch_deg = 30 [0.5s, linear]
"#;
    let timeline = build_clean(source);

    // At 250ms: azimuth = 20 + 100*0.25 = 45, pitch = 10 + 40*0.5 = 30.
    assert!((read_view_num(&timeline, "persp", "view.azimuth_deg", 250) - 45.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "persp", "view.pitch_deg", 250) - 30.0).abs() < 1e-3);
    // At 500ms: pitch settled at 50, azimuth still halfway at 70!
    assert!((read_view_num(&timeline, "persp", "view.azimuth_deg", 500) - 70.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "persp", "view.pitch_deg", 500) - 50.0).abs() < 1e-3);
    // At 400ms (halfway through 0.8s distance tween from 800 -> 400 via inverse_distance):
    // inv_d = 0.5 * (1/800 + 1/400) = 3/1600 => distance = 1600/3 ≈ 533.333.
    let mid_dist = read_view_num(&timeline, "persp", "view.distance", 400);
    assert!(
        (mid_dist - (1600.0 / 3.0)).abs() < 0.5,
        "expected harmonic-midpoint distance ~533.33, got {mid_dist}"
    );
    assert!((read_view_num(&timeline, "persp", "view.distance", 800) - 400.0).abs() < 1e-2);
    assert!((read_view_num(&timeline, "persp", "view.azimuth_deg", 1000) - 120.0).abs() < 1e-3);

    // Ortho Space3D keeps azimuth 15 and remains orthographic (distance == 0 / non-perspective)
    // while pitch_deg tweens independently.
    assert!((read_view_num(&timeline, "flat", "view.azimuth_deg", 500) - 15.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "flat", "view.pitch_deg", 250) - 15.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "flat", "view.pitch_deg", 500) - 30.0).abs() < 1e-3);
}

#[test]
fn r4_2_prd_example_a_orbit_a_coil_builds_and_evaluates() {
    let source = r#"
config { canvas: (640, 360), bg: #202c39, ease: in_out }
let pitch = 90
let helix = (u) => (83*cos(u), 83*sin(u), 15*u - 70)

#0s
  coil: Space3D, anchor: center, view: ortho(0, 0) {
    wire: Tube(helix, (0, 3*tau/2)), radius: 5, color: #f9b980
  }
  angle: Text("View elevation  {pitch}°"), at: (50%, 85%), font_size: 22, color: #c4d2df, opacity: 0

#>0.7s
  coil.view.pitch_deg = pitch * 0.36 [0.85s]
#>0.6s
  coil.view.pitch_deg = pitch [0.95s]
#>
  angle.opacity = 1 [0.3s]
"#;
    let timeline = build_clean(source);

    assert!(
        (timeline.playback_duration_seconds() - 3.4).abs() < 1e-6,
        "expected auto duration 3.4s, got {}",
        timeline.playback_duration_seconds()
    );
    assert!((read_view_num(&timeline, "coil", "view.azimuth_deg", 0) - 0.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.pitch_deg", 0) - 0.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.pitch_deg", 1550) - 32.4).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.pitch_deg", 2150) - 32.4).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.pitch_deg", 3100) - 90.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.azimuth_deg", 3100) - 0.0).abs() < 1e-3);
    assert!((opacity_at(&timeline, "angle", 3100) - 0.0).abs() < 1e-4);
    assert!((opacity_at(&timeline, "angle", 3400) - 1.0).abs() < 1e-4);

    timeline.set_gpu_spatial(true);
    for t in [0.0, 1.5, 3.2] {
        let scene = timeline.evaluate(
            t,
            SceneDimensions {
                width: 640,
                height: 360,
            },
        );
        let spatial = scene.draws().iter().find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        });
        assert!(
            spatial.is_some_and(|layer| !layer.patches.is_empty()),
            "expected non-empty Space3D patches at t={t}s"
        );
    }
}

#[test]
fn r4_2_view_subfield_reads_always_overrides_validation_and_carry() {
    // 1. Reading `coil.view.{pitch_deg, azimuth_deg, distance}` in build & `always` expressions,
    //    and `always { coil.view.pitch_deg = 60 }` overriding pitch without wiping azimuth.
    let dynamic = build_clean(
        r#"
#0s
  coil: Space3D, anchor: center, view: perspective(azimuth_deg: 45, pitch_deg: 20, distance: 600) {
    cube: Box3D, size: (50, 50, 50), color: #f9b980
  }
  marker: Rect((10, 10)), at: (coil.view.azimuth_deg, coil.view.pitch_deg)
  always {
    coil.view.pitch_deg = 60
    marker.at = (coil.view.pitch_deg, coil.view.distance / 2)
  }
"#,
    );
    let marker_pos = dynamic.resolve_actor_world_position("marker", 0, [640.0, 360.0]).unwrap();
    assert!(
        (marker_pos[0] - 45.0).abs() < 1e-3 && (marker_pos[1] - 20.0).abs() < 1e-3,
        "marker={marker_pos:?}"
    );
    // In frame evaluation, `marker` reads the updated `coil.view.pitch_deg` (60) and `coil.view.distance / 2` (300).
    let marker_frame = frame_item_pos(&dynamic, "marker", 0.5);
    assert!(
        (marker_frame[0] - 60.0).abs() < 1e-2 && (marker_frame[1] - 300.0).abs() < 1e-2,
        "expected marker center (60, 300) from always read of coil.view.*, got {marker_frame:?}"
    );

    let reference = build_clean(
        r#"
#0s
  coil: Space3D, anchor: center, view: perspective(azimuth_deg: 45, pitch_deg: 60, distance: 600) {
    cube: Box3D, size: (50, 50, 50), color: #f9b980
  }
"#,
    );
    dynamic.set_gpu_spatial(true);
    reference.set_gpu_spatial(true);
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    let dyn_layer = dynamic
        .evaluate(0.5, dims)
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer.patches.len()),
            _ => None,
        })
        .expect("dynamic Space3D layer");
    let ref_layer = reference
        .evaluate(0.5, dims)
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer.patches.len()),
            _ => None,
        })
        .expect("reference Space3D layer");
    assert_eq!(dyn_layer, ref_layer);
    assert!(dyn_layer > 0);

    // 2. Out-of-range pitch and non-positive distance produce build errors.
    let bad = build(
        r#"
#0s
  coil: Space3D, anchor: center, view: ortho(0, 0)
#1s
  coil.view.pitch_deg = 120
  coil.view.distance = 0
"#,
    );
    let error_count = bad.diagnostics.iter().filter(|d| d.is_error()).count();
    assert!(error_count >= 2, "expected >=2 validation errors, got: {:?}", bad.diagnostics);

    // 3. Carry-forward persistence keeps independent view tracks intact.
    let comp_src = r#"
# s1
config { duration: 1s }
#0s
  coil: Space3D, anchor: center, view: perspective(azimuth_deg: 10, pitch_deg: 15, distance: 500) {
    cube: Box3D, size: (40, 40, 40), color: #f9b980
  }
  coil.view.pitch_deg = 55 [1s, linear]
#1s
  persist(target: coil)
  play s2

# s2
config { duration: 1s }
#0s
  coil.view.azimuth_deg = 70 [1s, linear]
"#;
    let comp = build_composition(comp_src);
    let s2 = &comp.scenes["s2"].timeline;
    assert!((read_view_num(s2, "coil", "view.pitch_deg", 0) - 55.0).abs() < 1e-2);
    assert!((read_view_num(s2, "coil", "view.azimuth_deg", 0) - 10.0).abs() < 1e-2);
    assert!((read_view_num(s2, "coil", "view.azimuth_deg", 1000) - 70.0).abs() < 1e-2);
    assert!((read_view_num(s2, "coil", "view.distance", 0) - 500.0).abs() < 1.0);
}

#[test]
fn r5_2_relative_placement_edges_gap_offset_containers_and_components() {
    let dims = [640.0, 360.0];
    let source = r#"
#0s
  card: Rect((100, 60)), at: (320, 180)
  top_box: Rect((40, 20)), above: card, gap: 15
  bot_box: Rect((40, 20)), below: card, gap: 10, offset: (5, 0)
  left_box: Rect((40, 20)), left_of: card, gap: 12
  right_box: Rect((40, 20)), right_of: card, gap: 8
  left_text: Text("Hi"), text_anchor: "left", right_of: card, gap: 16
  row: Row, at: (320, 300), gap: 20, padding: 10 {
    r1: Rect((60, 40))
    r2: Rect((60, 40))
  }
  over_row: Rect((40, 20)), above: row, gap: 25
"#;
    let timeline = build_clean(source);

    // card bounds: x in [270, 370], y in [150, 210], center (320, 180).
    let top = timeline.resolve_actor_world_position("top_box", 0, dims).unwrap();
    assert!((top[0] - 320.0).abs() < 1e-2 && (top[1] - 125.0).abs() < 1e-2, "top={top:?}");

    let bot = timeline.resolve_actor_world_position("bot_box", 0, dims).unwrap();
    assert!((bot[0] - 325.0).abs() < 1e-2 && (bot[1] - 230.0).abs() < 1e-2, "bot={bot:?}");

    let left = timeline.resolve_actor_world_position("left_box", 0, dims).unwrap();
    assert!(
        (left[0] - 238.0).abs() < 1e-2 && (left[1] - 180.0).abs() < 1e-2,
        "left={left:?}"
    );

    let right = timeline.resolve_actor_world_position("right_box", 0, dims).unwrap();
    assert!(
        (right[0] - 398.0).abs() < 1e-2 && (right[1] - 180.0).abs() < 1e-2,
        "right={right:?}"
    );

    // `left_text` has text_anchor: "left", so its local left edge is at x = 0 -> origin x == card.x1 + 16 = 386.
    let lt = timeline.resolve_actor_world_position("left_text", 0, dims).unwrap();
    assert!((lt[0] - 386.0).abs() < 1e-2 && (lt[1] - 180.0).abs() < 1e-2, "left_text={lt:?}");

    // `row` has children height 40 + padding 10 top/bottom -> top edge at 300 - 30 = 270.
    // `over_row` (height 20, half 10) with gap 25 -> center y = 270 - 25 - 10 = 235.
    let over_row = timeline.resolve_actor_world_position("over_row", 0, dims).unwrap();
    assert!(
        (over_row[0] - 320.0).abs() < 1e-2 && (over_row[1] - 235.0).abs() < 1e-2,
        "over_row={over_row:?}"
    );

    // Component instance (`Group`) placed above a container via module expansion.
    let comp_report = build_with_modules(
        r#"
pub component SceneCaption(text: Str = "Caption") {
  pub default self.label.text
  bg: Rect((120, 30))
  label: Text(text)
}

#0s
  row: Row, at: (320, 220), gap: 16 {
    Rect((60, 40))
    Rect((60, 40))
  }
  cap: SceneCaption("Hello"), above: row, gap: 40
"#,
    );
    assert!(
        comp_report.diagnostics.iter().all(|d| !d.is_error()),
        "unexpected errors: {:?}",
        comp_report.diagnostics
    );
    // row top = 220 - 20 = 200; cap bg height = 30 (half 15); gap = 40 -> cap y = 200 - 40 - 15 = 145.
    let cap_pos = comp_report
        .output
        .resolve_actor_world_position("cap", 0, dims)
        .expect("cap position");
    assert!(
        (cap_pos[0] - 320.0).abs() < 1e-2 && (cap_pos[1] - 145.0).abs() < 2.0,
        "expected cap centered above row at ~(320, 145), got {cap_pos:?}"
    );
}

#[test]
fn r5_2_dynamic_tracking_runtime_tweens_and_forward_reference() {
    let dims = [640.0, 360.0];
    let source = r#"
#0s
  // Forward reference: `badge` declared before `card`.
  badge: Rect((40, 20)), above: card, gap: 20
  card: Rect((100, 60)), at: (200, 200)

#0s
  card.at = (400, 200) [1s, linear]
  card.size = (200, 100) [1s, linear]

#1s
  badge.right_of = card [1s, linear]

#2s
  badge.gap = 60 [1s, linear]
"#;
    let timeline = build_clean(source);

    // t=0ms: card center (200, 200), size (100, 60) -> top=170 -> badge (200, 170-20-10 = 140).
    let p0 = timeline.resolve_actor_world_position("badge", 0, dims).unwrap();
    assert!((p0[0] - 200.0).abs() < 1e-2 && (p0[1] - 140.0).abs() < 1e-2, "p0={p0:?}");

    // t=500ms: card center (300, 200), size (150, 80) -> top=160 -> badge (300, 160-20-10 = 130).
    let p500 = timeline.resolve_actor_world_position("badge", 500, dims).unwrap();
    assert!(
        (p500[0] - 300.0).abs() < 1e-2 && (p500[1] - 130.0).abs() < 1e-2,
        "p500={p500:?}"
    );

    // t=1000ms: card center (400, 200), size (200, 100) -> top=150 -> badge (400, 120).
    let p1000 = timeline.resolve_actor_world_position("badge", 1000, dims).unwrap();
    assert!(
        (p1000[0] - 400.0).abs() < 1e-2 && (p1000[1] - 120.0).abs() < 1e-2,
        "p1000={p1000:?}"
    );

    // t=2000ms: badge is right_of card (gap preserved = 20): x = 400 + 100 + 20 + 20 = 540, y = 200.
    let p2000 = timeline.resolve_actor_world_position("badge", 2000, dims).unwrap();
    assert!(
        (p2000[0] - 540.0).abs() < 1e-2 && (p2000[1] - 200.0).abs() < 1e-2,
        "p2000={p2000:?}"
    );

    // t=1500ms: smooth midpoint between above (400, 120) and right_of (540, 200) -> (470, 160).
    let p1500 = timeline.resolve_actor_world_position("badge", 1500, dims).unwrap();
    assert!(
        (p1500[0] - 470.0).abs() < 1e-2 && (p1500[1] - 160.0).abs() < 1e-2,
        "p1500={p1500:?}"
    );

    // t=2500ms: gap tweening 20 -> 60 -> gap=40 -> x = 400 + 100 + 40 + 20 = 560.
    let p2500 = timeline.resolve_actor_world_position("badge", 2500, dims).unwrap();
    assert!(
        (p2500[0] - 560.0).abs() < 1e-2 && (p2500[1] - 200.0).abs() < 1e-2,
        "p2500={p2500:?}"
    );

    // t=3000ms: gap=60 -> x = 400 + 100 + 60 + 20 = 580.
    let p3000 = timeline.resolve_actor_world_position("badge", 3000, dims).unwrap();
    assert!(
        (p3000[0] - 580.0).abs() < 1e-2 && (p3000[1] - 200.0).abs() < 1e-2,
        "p3000={p3000:?}"
    );

    // `always` override on target dynamically moves relative dependent during frame evaluation.
    let always_tl = build_clean(
        r#"
#0s
  card: Rect((100, 60)), at: (100, 100)
  badge: Rect((40, 20)), above: card, gap: 10
  always {
    card.at = (450, 260)
  }
"#,
    );
    let badge_frame = frame_item_pos(&always_tl, "badge", 0.5);
    assert!(
        (badge_frame[0] - 450.0).abs() < 1e-2 && (badge_frame[1] - 210.0).abs() < 1e-2,
        "expected badge at (450, 210) tracking `always` card.at override, got {badge_frame:?}"
    );
}

#[test]
fn r5_2_relative_layout_diagnostics_and_carry_persistence() {
    let dims = [640.0, 360.0];

    // 1. Self-reference error.
    let self_ref = build("#0s\n  a: Rect((40, 40)), above: a\n");
    assert!(
        self_ref
            .diagnostics
            .iter()
            .any(|d| d.is_error() && d.message.contains("itself")),
        "expected self-reference error, got: {:?}",
        self_ref.diagnostics
    );

    // 2. Cycle error (and safe frame evaluation without infinite recursion).
    let cycle = build("#0s\n  a: Rect((40, 40)), above: b\n  b: Rect((40, 40)), below: a\n");
    assert!(
        cycle.diagnostics.iter().any(|d| d.is_error() && d.message.contains("Cyclic")),
        "expected cycle error, got: {:?}",
        cycle.diagnostics
    );
    let _ = render_paths(&cycle.output, 0.0);

    // 3. Unknown target error.
    let unknown = build("#0s\n  a: Rect((40, 40)), above: nonexistent\n");
    assert!(
        unknown.diagnostics.iter().any(|d| d.code == DiagnosticCode::UnknownTargetPath),
        "expected UnknownTargetPath, got: {:?}",
        unknown.diagnostics
    );

    // 4. Conflict with `at` emits warning and `above` takes precedence.
    let (conflict_tl, conflict_diags) = build_ignoring_warnings(
        "#0s\n  b: Rect((100, 60)), at: (300, 200)\n  a: Rect((40, 20)), at: (10, 10), above: b, gap: 10\n",
    );
    assert!(
        conflict_diags
            .iter()
            .any(|d| d.code == DiagnosticCode::ConflictingPositionBinding),
        "expected ConflictingPositionBinding warning, got: {conflict_diags:?}"
    );
    let a_pos = conflict_tl.resolve_actor_world_position("a", 0, dims).unwrap();
    assert!(
        (a_pos[0] - 300.0).abs() < 1e-2 && (a_pos[1] - 150.0).abs() < 1e-2,
        "a={a_pos:?}"
    );

    // 5. Carry-forward persistence: both actors carried -> remaps EntityId and keeps tracking.
    let comp_both = build_composition(
        r#"
# s1
config { duration: 1s }
#0s
  card: Rect((100, 60)), at: (200, 200)
  badge: Rect((40, 20)), above: card, gap: 20
#1s
  persist(target: card)
  persist(target: badge)
  play s2

# s2
config { duration: 1s }
#0s
  card.at = (400, 250) [1s, linear]
"#,
    );
    let s2_both = &comp_both.scenes["s2"].timeline;
    let s2_end = s2_both.resolve_actor_world_position("badge", 1000, dims).unwrap();
    assert!(
        (s2_end[0] - 400.0).abs() < 1e-2 && (s2_end[1] - 190.0).abs() < 1e-2,
        "carried badge should track carried card in s2: {s2_end:?}"
    );

    // 6. Carry-forward persistence: only dependent carried -> bakes exit position safely.
    let comp_solo = build_composition(
        r#"
# s1
config { duration: 1s }
#0s
  card: Rect((100, 60)), at: (200, 200)
  badge: Rect((40, 20)), above: card, gap: 20
#1s
  persist(target: badge)
  play s2

# s2
config { duration: 1s }
#0s
  other: Rect((50, 50)), at: (500, 100)
"#,
    );
    let s2_solo = &comp_solo.scenes["s2"].timeline;
    let baked = s2_solo.resolve_actor_world_position("badge", 0, dims).unwrap();
    assert!(
        (baked[0] - 200.0).abs() < 1e-2 && (baked[1] - 140.0).abs() < 1e-2,
        "badge carried without target should preserve baked exit pos (200, 140), got {baked:?}"
    );
}
