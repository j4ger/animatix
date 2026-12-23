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
