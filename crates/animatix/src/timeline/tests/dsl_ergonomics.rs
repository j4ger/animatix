use super::support::build_ignoring_warnings;
use crate::diagnostics::DiagnosticCode;
use crate::timeline::property_track::TrackAccessor;
use crate::timeline::scene_eval::containers::captions::build_cue_words;
use crate::timeline::{SceneDimensions, Timeline, Value};

fn build_with_diags(src: &str) -> (Timeline, Vec<crate::diagnostics::Diagnostic>) {
    build_ignoring_warnings(src)
}

#[test]
fn highlight_defaults_to_normal_supports_all_blend_modes_shadowing_and_conditionals() {
    use crate::timeline::animation_track::BlendMode;

    let (tl_default, diags_default) = build_with_diags(
        r#"#0s
  eq: Math("x^2"), at: (480, 270)
#0.2s
  highlight(eq, color: #ff0000) [200ms]
"#,
    );
    assert!(
        diags_default.iter().all(|d| !d.is_error()),
        "unexpected errors: {diags_default:?}"
    );
    let eq_id = tl_default.world.views().find(|e| e.label() == "eq").expect("eq entity").id();
    let hl = tl_default.world.highlight(eq_id).expect("highlight tracks");
    assert_eq!(hl.highlight_blend, BlendMode::Normal);

    // Bare enum identifier works for all 16 CSS blend modes (e.g. color_dodge).
    let (tl_dodge, diags_dodge) = build_with_diags(
        r#"#0s
  eq: Math("x^2"), at: (480, 270)
#0.2s
  highlight(eq, color: #ff0000, blend: color_dodge) [200ms]
"#,
    );
    assert!(diags_dodge.iter().all(|d| !d.is_error()), "{diags_dodge:?}");
    let eq_id = tl_dodge.world.views().find(|e| e.label() == "eq").expect("eq entity").id();
    assert_eq!(tl_dodge.world.highlight(eq_id).unwrap().highlight_blend, BlendMode::ColorDodge);

    // Enum variant wins over a same-named user variable (`let screen = ...`).
    let (tl_shadow, diags_shadow) = build_with_diags(
        r#"let screen = (1920, 1080)
#0s
  eq: Math("x^2"), at: (480, 270)
#0.2s
  highlight(eq, color: #ff0000, blend: screen) [200ms]
"#,
    );
    assert!(diags_shadow.iter().all(|d| !d.is_error()), "{diags_shadow:?}");
    let eq_id = tl_shadow.world.views().find(|e| e.label() == "eq").expect("eq entity").id();
    assert_eq!(tl_shadow.world.highlight(eq_id).unwrap().highlight_blend, BlendMode::Screen);

    // Conditional expressions propagate expected enum type into branches.
    let (tl_cond, diags_cond) = build_with_diags(
        r#"let dark = true
#0s
  eq: Math("x^2"), at: (480, 270)
#0.2s
  highlight(eq, color: #ff0000, blend: if dark { screen } else { multiply }) [200ms]
"#,
    );
    assert!(diags_cond.iter().all(|d| !d.is_error()), "{diags_cond:?}");
    let eq_id = tl_cond.world.views().find(|e| e.label() == "eq").expect("eq entity").id();
    assert_eq!(tl_cond.world.highlight(eq_id).unwrap().highlight_blend, BlendMode::Screen);

    // Quoted string literal is strictly rejected (no backwards-compat fallback).
    let (_, diags_str) = build_with_diags(
        r#"#0s
  eq: Math("x^2"), at: (480, 270)
#0.2s
  highlight(eq, color: #ff0000, blend: "screen") [200ms]
"#,
    );
    assert!(
        diags_str.iter().any(|d| d.is_error()),
        "expected error diagnostic for quoted string blend literal, got: {diags_str:?}"
    );

    // Invalid blend identifier emits an error diagnostic (never silently falls back).
    let (_, diags_bad) = build_with_diags(
        r#"#0s
  eq: Math("x^2"), at: (480, 270)
#0.2s
  highlight(eq, color: #ff0000, blend: bogus) [200ms]
"#,
    );
    assert!(
        diags_bad.iter().any(|d| d.is_error()),
        "expected error diagnostic for invalid blend, got: {diags_bad:?}"
    );
}

#[test]
fn interp_supports_optional_easing_and_rejects_bad_4th_arg() {
    let (tl, diags) = build_with_diags(
        r#"let lin = interp(0.5, {0, 1}, {0, 100})
let eased = interp(0.5, {0, 1}, {0, 100}, ease_in)
let stats_eased = stats::interp(0.5, {0, 1}, {0, 100}, in_out)
#0s
  _: Circle(10)
"#,
    );
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let Some(Value::Num(lin)) = tl.env.get("lin") else {
        panic!("expected num for lin");
    };
    let Some(Value::Num(eased)) = tl.env.get("eased") else {
        panic!("expected num for eased");
    };
    let Some(Value::Num(stats_eased)) = tl.env.get("stats_eased") else {
        panic!("expected num for stats_eased");
    };
    assert!((lin - 50.0).abs() < 1e-6);
    assert!(eased < 50.0 && eased > 0.0, "ease_in at 0.5 should be < 50, got {eased}");
    assert!(
        (stats_eased - 50.0).abs() < 1e-5,
        "in_out at 0.5 should be ~50, got {stats_eased}"
    );

    // Bad 4th arg fails even when x <= xs[0].
    let (_, bad_diags) = build_with_diags(
        r#"let bad = interp(0, {0, 1}, {0, 100}, "linear")
#0s
  _: Circle(10)
"#,
    );
    assert!(!bad_diags.is_empty(), "expected diagnostic for non-easing 4th arg to interp");
}

#[test]
fn polyline_works_with_scan_and_short_lists() {
    let (tl, diags) = build_with_diags(
        r#"let pts = scan((0, 0), {1, 2, 3}, (p, i) => (p[0] + i * 10, p[1] + 5))
let cmds = polyline(pts)
let empty_cmds = polyline({})
let single_cmds = polyline({(10, 20)})
#0s
  p: Path, commands: cmds, stroke: #ffffff, stroke_width: 2
  p_empty: Path, commands: empty_cmds, stroke: #ffffff, stroke_width: 2
  p_single: Path, commands: single_cmds, stroke: #ffffff, stroke_width: 2
"#,
    );
    assert!(diags.iter().all(|d| !d.is_error()), "unexpected errors: {diags:?}");
    let Some(Value::List(cmds)) = tl.env.get("cmds") else {
        panic!("expected list for cmds");
    };
    assert_eq!(cmds.len(), 3);
    let Some(Value::List(empty)) = tl.env.get("empty_cmds") else {
        panic!("expected list for empty_cmds");
    };
    assert!(empty.is_empty());
    let Some(Value::List(single)) = tl.env.get("single_cmds") else {
        panic!("expected list for single_cmds");
    };
    assert!(single.is_empty());
}

#[test]
fn color_formats_as_hex_inside_math_tagged_interpolation() {
    let (tl, diags) = build_with_diags(
        r#"let accent = #58c4dd
let semi = rgba(1.0, 0.0, 0.5, 0.5)
let formula = "@a{color({accent}, a)}^2"
let semi_str = "{semi}"
#0s
  eq: Math(formula), at: (480, 270)
"#,
    );
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    assert_eq!(tl.env.get("formula"), Some(Value::Str("@a{color(#58c4dd, a)}^2".to_string())));
    assert_eq!(tl.env.get("semi_str"), Some(Value::Str("#ff008080".to_string())));
}

#[test]
fn graph_custom_tick_labels_zip_before_filter_and_sort() {
    let (tl, diags) = build_with_diags(
        r#"#0s
  g: Graph, at: (480, 270), size: (600, 300),
    x_domain: (0, 3 * pi), y_domain: (-1, 1),
    ticks: true, tick_labels: x,
    x_ticks: {3 * pi, 0, pi, 2 * pi, 99},
    x_tick_labels: {"3π", "0", "π", "", "out"}
"#,
    );
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let mut x_labels: Vec<(String, String)> = tl
        .world
        .views()
        .filter_map(|e| {
            let lbl = e.label();
            if lbl.starts_with("g_tick_x_") {
                let text = tl.world.text(e.id())?.text_content.get(0, String::new());
                Some((lbl.to_string(), text))
            } else {
                None
            }
        })
        .collect();
    x_labels.sort_by(|a, b| a.0.cmp(&b.0));
    let texts: Vec<String> = x_labels.into_iter().map(|(_, t)| t).collect();
    assert_eq!(texts, vec!["0", "π", "3π"]);

    // Length mismatch on explicit values emits a warning.
    let (_, mismatch_diags) = build_with_diags(
        r#"#0s
  g: Graph, at: (480, 270), size: (600, 300),
    x_domain: (0, 10), y_domain: (-1, 1),
    ticks: true, x_ticks: {0, 5, 10}, x_tick_labels: {"a", "b"}
"#,
    );
    assert!(
        mismatch_diags.iter().any(|d| d.code == DiagnosticCode::InvalidPropertyValue),
        "expected length mismatch warning for Values, got: {mismatch_diags:?}"
    );

    // Length mismatch on explicit Count emits a warning.
    let (_, count_diags) = build_with_diags(
        r#"#0s
  g: Graph, at: (480, 270), size: (600, 300),
    x_domain: (0, 10), y_domain: (-1, 1),
    ticks: true, x_ticks: 3, x_tick_labels: {"a", "b"}
"#,
    );
    assert!(
        count_diags.iter().any(|d| d.code == DiagnosticCode::InvalidPropertyValue),
        "expected length mismatch warning for Count, got: {count_diags:?}"
    );
}

#[test]
fn anonymous_actors_in_loop_get_unique_entities() {
    let (tl, diags) = build_with_diags(
        r#"#0s
  for i in range(0, 4) {
    _: Circle(10), at: (100 + i * 40, 200)
  }
  _: Text("footer"), at: (480, 500)
"#,
    );
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let anon_count = tl.world.views().filter(|e| e.label().starts_with("__anon_decl_")).count();
    assert_eq!(anon_count, 5, "expected 5 unique anonymous entities");
}

#[test]
fn anonymous_actors_and_components_survive_module_expansion() {
    let source = r#"import "std/fx"
config { canvas: (1280, 720), theme: "studio", appearance: dark, duration: 2s }
component Pill(label: Str) {
  bg: Rect((140, 40)), corner_radius: 20
  txt: Text(label), at: (0, 0)
}
_: Backdrop(dot_grid), opacity: 0.15
#0s
  _: Rect((400, 200)), at: (640, 360)
  _: Text("HELLO"), at: (640, 360)
  Circle(18), at: (200, 200)
  Pill(label: "ONE"), at: (400, 120)
  _: Pill(label: "TWO"), at: (800, 120)
"#;
    let mut graph = crate::module::ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(std::path::Path::new("anon-module-expansion.amx"), Some(source))
        .expect("load program");
    assert!(
        program.typecheck().iter().all(|d| !d.is_error()),
        "unexpected typecheck diagnostics"
    );
    let expanded = program.expand_components().expect("expand components");

    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        report.diagnostics.iter().all(|d| !d.is_error()),
        "unexpected build diagnostics: {:?}",
        report.diagnostics
    );

    let labels: Vec<&str> = report.output.world.views().map(|e| e.label()).collect();
    assert!(labels.contains(&"__anon_0"), "missing __anon_0 in {labels:?}");
    assert!(labels.contains(&"__anon_1"), "missing __anon_1 in {labels:?}");
    assert!(labels.contains(&"__anon_2"), "missing __anon_2 in {labels:?}");
    let prim_anon = labels.iter().filter(|l| l.starts_with("__anon_decl_")).count();
    assert_eq!(prim_anon, 3, "expected 3 primitive anonymous actors in {labels:?}");
    assert!(!labels.contains(&"_"), "colliding literal '_' survived in {labels:?}");
}

#[test]
fn captions_word_backdrop_props_and_cue_word_timings_verified() {
    // 1. Verify exact word_timings, short-list tail distribution, and clamping.
    let (words, is_real) = build_cue_words("Write scenes fast", 0.0, 2.0, Some(&[0.0, 0.3, 1.2]));
    assert!(is_real);
    assert_eq!(words.len(), 3);
    assert!((words[0].start_s - 0.0).abs() < 1e-5 && (words[0].end_s - 0.3).abs() < 1e-5);
    assert!((words[1].start_s - 0.3).abs() < 1e-5 && (words[1].end_s - 1.2).abs() < 1e-5);
    assert!((words[2].start_s - 1.2).abs() < 1e-5 && (words[2].end_s - 2.0).abs() < 1e-5);

    // Short list: 4 words in [0, 4] with timings [0.0, 0.5] -> word 0 = [0, 0.5], remaining 3 share [0.5, 4.0] evenly.
    let (short_words, short_real) = build_cue_words("a b c d", 0.0, 4.0, Some(&[0.0, 0.5]));
    assert!(short_real);
    assert_eq!(short_words.len(), 4);
    assert!((short_words[0].end_s - 0.5).abs() < 1e-5);
    assert!(
        short_words[2].end_s > short_words[2].start_s,
        "trailing words must not collapse"
    );
    assert!(short_words[3].end_s > short_words[3].start_s, "last word must not collapse");
    assert!((short_words[3].end_s - 4.0).abs() < 1e-5);

    // Out-of-order / negative timestamps are clamped monotonically >= start_s.
    let (clamped, _) = build_cue_words("one two three", 1.0, 4.0, Some(&[-0.5, 2.0, 1.2]));
    assert!(clamped[0].start_s >= 1.0);
    assert!(clamped[1].start_s >= clamped[0].start_s);
    assert!(clamped[2].start_s >= clamped[1].start_s);

    // None -> uniform fallback with real_word_timings == false.
    let (uniform, uniform_real) = build_cue_words("one two", 0.0, 2.0, None);
    assert!(!uniform_real);
    assert!((uniform[0].end_s - 1.0).abs() < 1e-5);

    // 2. Verify Captions entity stores and samples word_backdrop_padding and word_backdrop_radius.
    let (tl, diags) = build_with_diags(
        r#"#0s
  caps: Captions, at: (480, 460), font_size: 32,
    caption_mode: "karaoke",
    word_backdrop_color: #58c4dd,
    word_backdrop_padding: (10, 4),
    word_backdrop_radius: 8 {
    c1: Cue, text: "Write scenes fast", start: 0s, end: 2s, word_timings: {0s, 0.3s, 1.2s}
    c2: Cue, text: "With exact timing", start: 2s, end: 4s, word_timings: {2.0, 2.5, 3.1}
  }
"#,
    );
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let caps_id = tl.world.views().find(|e| e.label() == "caps").expect("caps entity").id();
    let plan = tl.world.property_plan(caps_id);
    assert_eq!(plan.sample_vec2_prop("word_backdrop_padding", 500, [4.0, 2.0]), [10.0, 4.0]);
    assert_eq!(plan.sample_f32_prop("word_backdrop_radius", 500, 3.0), 8.0);
    let _scene = tl.evaluate(0.5, SceneDimensions::default());
    let _scene2 = tl.evaluate(2.6, SceneDimensions::default());
}

#[test]
fn enum_property_supports_match_and_let_chain_with_shadowing() {
    use crate::timeline::animation_track::BlendMode;

    let (tl, diags) = build_with_diags(
        r#"let screen = (1920, 1080)
let k = 1
#0s
  a: Rect, size: (40, 40), blend: match k { 1 => screen, _ => multiply }
  b: Rect, size: (40, 40), blend: if k == 1 { color_dodge } else { normal }
"#,
    );
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let a_id = tl.world.get_id("a").expect("a entity");
    let b_id = tl.world.get_id("b").expect("b entity");
    assert_eq!(
        tl.world.style(a_id).extras.as_ref().unwrap().blend.get(0, BlendMode::Normal),
        BlendMode::Screen
    );
    assert_eq!(
        tl.world.style(b_id).extras.as_ref().unwrap().blend.get(0, BlendMode::Normal),
        BlendMode::ColorDodge
    );
}

#[test]
fn for_loop_let_bindings_are_captured_per_iteration_by_always() {
    let (tl, diags) = build_with_diags(
        r#"let speed = 10
#0s
  for i in range(0, 3) {
    let offset = i * 50 + 10
    let row_y = i * 100 + 25
    dot[i]: Circle(8), at: (0, 0), color: #ffffff
    always {
      dot[i].at = (offset + t * speed, row_y)
    }
  }
"#,
    );
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");

    // At t = 1.0s, each dot[i] must retain its own per-iteration `offset` and `row_y`
    // while still reading the untouched outer `speed` dynamically.
    for i in 0..3 {
        let pos = super::support::frame_item_pos(&tl, &format!("dot__{i}"), 1.0);
        let expected_x = (i as f64) * 50.0 + 10.0 + 10.0;
        let expected_y = (i as f64) * 100.0 + 25.0;
        assert!(
            (pos[0] - expected_x).abs() < 1e-3 && (pos[1] - expected_y).abs() < 1e-3,
            "dot[{i}] at {pos:?}, expected ({expected_x}, {expected_y})"
        );
    }
}

#[test]
fn captions_word_backdrop_transition_interpolates_same_line_only() {
    use crate::timeline::scene_eval::containers::captions::interpolate_word_backdrop_bounds;
    use kurbo::Rect;

    let prev = Rect::new(10.0, 20.0, 60.0, 50.0);
    let active_same_line = Rect::new(70.0, 20.0, 140.0, 50.0);
    let active_next_line = Rect::new(10.0, 70.0, 80.0, 100.0);

    // Zero transition snaps immediately.
    assert_eq!(
        interpolate_word_backdrop_bounds(prev, active_same_line, 0.05, 0.0),
        active_same_line
    );

    // Mid-transition on the same line uses cubic ease-out: u = 0.5 -> e = 1 - 0.5^3 = 0.875.
    let mid = interpolate_word_backdrop_bounds(prev, active_same_line, 0.1, 0.2);
    assert!((mid.x0 - (10.0 + 60.0 * 0.875)).abs() < 1e-6);
    assert!((mid.x1 - (60.0 + 80.0 * 0.875)).abs() < 1e-6);

    // Past transition settles exactly on active.
    assert_eq!(
        interpolate_word_backdrop_bounds(prev, active_same_line, 0.3, 0.2),
        active_same_line
    );

    // Across line breaks, snaps directly to active (no diagonal jump).
    assert_eq!(
        interpolate_word_backdrop_bounds(prev, active_next_line, 0.05, 0.2),
        active_next_line
    );

    // Non-finite or negative transition_s snaps directly to active; negative elapsed clamps to prev.
    assert_eq!(
        interpolate_word_backdrop_bounds(prev, active_same_line, 0.05, -0.1),
        active_same_line
    );
    assert_eq!(
        interpolate_word_backdrop_bounds(prev, active_same_line, 0.05, f64::NAN),
        active_same_line
    );
    assert_eq!(
        interpolate_word_backdrop_bounds(prev, active_same_line, 0.05, f64::INFINITY),
        active_same_line
    );
    assert_eq!(
        interpolate_word_backdrop_bounds(prev, active_same_line, f64::NAN, 0.2),
        active_same_line
    );
    assert_eq!(interpolate_word_backdrop_bounds(prev, active_same_line, -0.05, 0.2), prev);

    // Verify DSL property parsing and sampling.
    let (tl, diags) = build_with_diags(
        r#"#0s
  caps: Captions, at: (480, 460), font_size: 32,
    caption_mode: karaoke,
    word_backdrop_color: #58c4dd,
    word_backdrop_transition: 140ms {
    c1: Cue, text: "Smooth pill glide", start: 0s, end: 2s, word_timings: {0s, 0.5s, 1.1s}
  }
"#,
    );
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let caps_id = tl.world.views().find(|e| e.label() == "caps").expect("caps entity").id();
    let plan = tl.world.property_plan(caps_id);
    assert!((plan.sample_f32_prop("word_backdrop_transition", 500, 0.0) - 0.14).abs() < 1e-4);
    let _scene = tl.evaluate(0.55, SceneDimensions::default());
}

#[test]
fn std_diagram_exports_planar_arrow_3d() {
    let source = r#"import "std/diagram"
#0s
  stage: Space3D, at: (480, 270) {
    ax: PlanarArrow3D, length: 4, head_length: 0.35, head_width: 0.35, ink: #e2e8f0
  }
"#;
    let report = super::support::build_with_modules(source);
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let labels: Vec<&str> = report.output.world.views().map(|e| e.label()).collect();
    for suffix in ["shaft", "head", "tail", "tip"] {
        assert!(
            labels.iter().any(|l| l.ends_with(suffix)),
            "expected PlanarArrow3D child ending with '{suffix}', got {labels:?}"
        );
    }
    let _scene = report.output.evaluate(0.0, SceneDimensions::default());
}

#[test]
fn std_fx_exports_flow_stream_with_polyline_arrows_and_speed_ramp() {
    let source = r#"import "std/fx"
#0s
  stage: Space3D, at: (480, 270) {
    flow: FlowStream,
      points: {(-60, 0, 0), (0, 0, 0), (0, 0, 80)},
      radius: 4,
      color: #5eead4,
      speed: 0,
      arrow_at: {0.25, 0.75}
  }
#1s
  stage.flow.speed = 1.0 [1s, linear]
#2s
  stage.flow.speed = 0 [1s, linear]
"#;
    let report = super::support::build_with_modules(source);
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let labels: Vec<&str> = report.output.world.views().map(|e| e.label()).collect();
    for suffix in ["stream", "arrow__0", "arrow__1", "start", "end"] {
        assert!(
            labels.iter().any(|l| l.ends_with(suffix)),
            "expected FlowStream child ending with '{suffix}', got {labels:?}"
        );
    }
    let _scene0 = report.output.evaluate(0.0, SceneDimensions::default());
    let _scene1 = report.output.evaluate(1.5, SceneDimensions::default());
    let _scene2 = report.output.evaluate(2.5, SceneDimensions::default());
}

#[test]
fn for_loop_let_capture_does_not_leak_across_iterations_or_break_outer_tracks() {
    let (tl, diags) = build_with_diags(
        r#"let dyn_y = 10
let total = 0
#0s
  for i in range(0, 2) {
    if i == 0 {
      let dyn_y = 99
    }
    let x = i * 25
    total = total + 5
    d[i]: Circle(4), at: (0, 0), color: #ffffff
    always {
      d[i].at = (x, dyn_y)
    }
  }
  after_total: Circle(4), at: (total, 0), color: #ffffff
#0s
  dyn_y = 200 [1s, linear]
"#,
    );
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");

    // Outer accumulator assignment still accumulates across iterations.
    let after_pos = super::support::frame_item_pos(&tl, "after_total", 0.5);
    assert!(
        (after_pos[0] - 10.0).abs() < 1e-3,
        "after_total at {after_pos:?}, expected x=10"
    );

    // Iteration 0 captured its conditional `let dyn_y = 99`, while iteration 1 did not
    // declare `let dyn_y` so it tracks the animated `dyn_y` variable track at t=1.0s.
    let p0 = super::support::frame_item_pos(&tl, "d__0", 1.0);
    let p1 = super::support::frame_item_pos(&tl, "d__1", 1.0);
    assert!(
        (p0[0] - 0.0).abs() < 1e-3 && (p0[1] - 99.0).abs() < 1e-3,
        "d[0] at {p0:?}, expected (0, 99)"
    );
    assert!(
        (p1[0] - 25.0).abs() < 1e-3 && (p1[1] - 200.0).abs() < 1e-3,
        "d[1] at {p1:?}, expected (25, 200)"
    );
}

#[test]
fn dotted_indexed_always_override_updates_nested_children() {
    let source = r#"
config { duration: 3 }
#0s
  field: Group {
    for i in range(0, 2) {
      pulse[i]: Line((-40, i * 20), (40, i * 20)), stroke: #ffffff, stroke_width: 2, dash_pattern: {10, 6}
    }
  }
always {
  for i in range(0, 2) {
    field.pulse[i].dash_offset = -t * 100
  }
}
"#;
    let (timeline, diags) = build_with_diags(source);
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let dims = SceneDimensions {
        width: 960,
        height: 540,
    };
    let dash_at = |time_s: f64| -> f32 {
        let frame =
            timeline.evaluate_program_with_debug(time_s, dims, Default::default(), &mut None);
        frame
            .items
            .iter()
            .find(|item| item.label.ends_with("pulse__0"))
            .and_then(|item| {
                item.commands.iter().find_map(|cmd| match cmd {
                    crate::primitives::RenderCommand::Paths { paths } => {
                        paths.first().map(|p| p.dash_offset)
                    },
                    _ => None,
                })
            })
            .expect("pulse__0 path")
    };
    assert!((dash_at(0.0) - 0.0).abs() < 1e-3);
    assert!(
        (dash_at(2.0) - (-200.0)).abs() < 1e-3,
        "expected dash_offset -200.0 at t=2s, got {}",
        dash_at(2.0)
    );
}

#[test]
fn filter_subtree_bounds_union_inflates_for_stroke_width() {
    let source = r#"
#0s
  f: Filter, effects: { Blur(radius: 0) } {
    line: Path, commands: {move_to(0, 0), line_to(100, 0)}, at: (200, 100),
      fill_opacity: 0, stroke: #ffffff, stroke_width: 12
  }
"#;
    let (timeline, diags) = build_with_diags(source);
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let dims = SceneDimensions {
        width: 960,
        height: 540,
    };
    let _ = timeline.evaluate_program_with_debug(0.0, dims, Default::default(), &mut None);
    let base = timeline.precise_bounds_for("line").expect("line precise bounds");
    let mut content = None;
    timeline.subtree_bounds_union(
        "line",
        0,
        crate::timeline::modifiers::FrameOverridesRef::Empty,
        &mut content,
    );
    let rect = content.expect("filter content bounds");
    assert!(
        rect.y0 <= base.y0 - 6.0 && rect.y1 >= base.y1 + 6.0,
        "expected stroke-padded vertical bounds around {base:?}, got {rect:?}"
    );
    assert!(
        rect.x0 <= base.x0 - 6.0 && rect.x1 >= base.x1 + 6.0,
        "expected stroke-padded horizontal bounds around {base:?}, got {rect:?}"
    );
}

#[test]
fn blueprint_arrow_keeps_arrowhead_fill_only() {
    let source = r#"
#0s
  a: Arrow((-60, 0), (60, 0)), stroke: #ffffff, stroke_width: 3, render_style: blueprint
"#;
    let (timeline, diags) = build_with_diags(source);
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let dims = SceneDimensions {
        width: 960,
        height: 540,
    };
    let frame = timeline.evaluate_program_with_debug(0.0, dims, Default::default(), &mut None);
    let item = frame.items.iter().find(|it| it.label == "a").expect("arrow item");
    let paths = item
        .commands
        .iter()
        .find_map(|c| match c {
            crate::primitives::RenderCommand::Paths { paths } => Some(paths),
            _ => None,
        })
        .expect("arrow paths");
    assert!(
        paths.iter().any(|p| p.fill.is_some() && p.stroke.is_none()),
        "blueprint arrow should retain an unstroked filled arrowhead"
    );
}

#[test]
fn arrow_stroke_progress_hides_arrowhead_until_shaft_reaches_tip() {
    let source = r#"
#0s
  a: Arrow((-80, 0), (80, 0)), stroke: #ffffff, stroke_width: 3, stroke_progress: 0.0
  tail_trimmed: Arrow((-80, 40), (80, 40)), stroke: #ffffff, stroke_width: 3,
    stroke_start: 0.5, stroke_end: 1.0
  a.stroke_progress = 1.0 [1s, ease: linear]
"#;
    let (timeline, diags) = build_with_diags(source);
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let dims = SceneDimensions {
        width: 960,
        height: 540,
    };

    let arrow_paths_at = |time_s: f64, label: &str| -> Vec<crate::timeline::VelloPath> {
        let frame =
            timeline.evaluate_program_with_debug(time_s, dims, Default::default(), &mut None);
        frame
            .items
            .iter()
            .find(|it| it.label == label)
            .and_then(|it| {
                it.commands.iter().find_map(|c| match c {
                    crate::primitives::RenderCommand::Paths { paths } => Some(paths.clone()),
                    _ => None,
                })
            })
            .unwrap_or_default()
    };

    let at_zero = arrow_paths_at(0.0, "a");
    assert!(
        at_zero.iter().all(|p| p.fill.is_none() && p.stroke.is_none()),
        "stroke_progress=0 should draw neither shaft nor head: {at_zero:?}"
    );

    let at_half = arrow_paths_at(0.5, "a");
    assert!(
        at_half.iter().any(|p| p.stroke.is_some()),
        "stroke_progress=0.5 should draw trimmed shaft"
    );
    assert!(
        at_half.iter().all(|p| p.fill.is_none()),
        "stroke_progress=0.5 must omit filled arrowhead until shaft reaches tip"
    );

    let at_full = arrow_paths_at(1.0, "a");
    assert!(
        at_full.iter().any(|p| p.stroke.is_some())
            && at_full.iter().any(|p| p.fill.is_some() && p.stroke.is_none()),
        "stroke_progress=1.0 should draw both shaft and filled arrowhead"
    );

    let tail = arrow_paths_at(0.0, "tail_trimmed");
    assert!(
        tail.iter().any(|p| p.fill.is_some() && p.stroke.is_none()),
        "tail-trimmed arrow (0.5..1.0) still reaches the tip and should keep its arrowhead"
    );
}

#[test]
fn captions_word_backdrop_transition_snaps_active_color_across_line_break() {
    use crate::timeline::scene_eval::containers::captions::resolve_gliding_active_word;

    let prev = kurbo::Rect::new(10.0, 100.0, 60.0, 130.0);
    let same_line = kurbo::Rect::new(72.0, 101.0, 140.0, 131.0);
    let next_line = kurbo::Rect::new(10.0, 150.0, 160.0, 180.0);

    // Same-line pre-midpoint (elapsed 0.04s < 0.10s) holds previous word active.
    assert_eq!(
        resolve_gliding_active_word(
            Some(1),
            Some(1),
            Some(same_line),
            Some(prev),
            0.04,
            0.20,
            true
        ),
        (Some(0), Some(0), Some(prev))
    );

    // Same-line at/after midpoint (elapsed 0.10s >= 0.10s) switches to new word.
    assert_eq!(
        resolve_gliding_active_word(
            Some(1),
            Some(1),
            Some(same_line),
            Some(prev),
            0.10,
            0.20,
            true
        ),
        (Some(1), Some(1), Some(same_line))
    );

    // Cross-line wrap snaps active word immediately even at elapsed = 0.01s.
    assert_eq!(
        resolve_gliding_active_word(
            Some(2),
            Some(2),
            Some(next_line),
            Some(same_line),
            0.01,
            0.20,
            true
        ),
        (Some(2), Some(2), Some(next_line))
    );

    // Transparent/disabled word backdrop never delays active word color.
    assert_eq!(
        resolve_gliding_active_word(
            Some(1),
            Some(1),
            Some(same_line),
            Some(prev),
            0.02,
            0.20,
            false
        ),
        (Some(1), Some(1), Some(same_line))
    );
}
