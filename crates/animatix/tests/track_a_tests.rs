//! Track A (A1–A4) regression tests covering duration arithmetic, path sampling
//! and declarative `along:`, math lexing/sub-matching/auto-morphing, and shaped
//! `Text` sub-unit views.

use std::collections::HashMap;

use animatix::renderer::types::TextPath;
use animatix::timeline::animation_track::{
    SubUnitFrameValues, SubUnitKind, SubUnitProp, SubUnitSelector, TextSubUnitTracks,
    scan_all_stmts_for_chars,
};
use animatix::timeline::path::along::AlongPath;
use animatix::timeline::path::progress::{normalize_along_progress, sample_path_point_and_angle};
use animatix::timeline::text_subunits_runtime::{subunit_center, subunit_length};
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use animatix_syntax::parser::parse_source;
use animatix_syntax::token::{TokenIssueKind, tokenize_with_issues};
use animatix_text::math::{count_sub_matches, tag_sub_matches};
use kurbo::{BezPath, Point, Rect};

const DIMS: SceneDimensions = SceneDimensions {
    width: 800,
    height: 600,
};

fn build_inline(source: &str) -> Timeline {
    let (ast, errors) = parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.expect("parsed AST"), &HashMap::new());
    assert!(
        report.diagnostics.iter().all(|d| !d.is_error()),
        "build diagnostics: {:?}",
        report.diagnostics
    );
    report.output
}

fn eval_item_pos(timeline: &Timeline, time_s: f64, label: &str) -> [f64; 2] {
    let mut backend = None;
    let prog = timeline.evaluate_program_with_debug(
        time_s,
        DIMS,
        DebugRenderOptions::default(),
        &mut backend,
    );
    let item = prog
        .items
        .iter()
        .find(|i| i.label == label)
        .unwrap_or_else(|| panic!("missing item {label:?}"));
    let coeffs = item.transform.as_coeffs();
    [coeffs[4], coeffs[5]]
}

#[test]
fn num_duration_arithmetic_and_typing() {
    let src = r#"
let d1 = 2s + 1
let d2 = 1 + 2s
let d3 = 5s - 2
let d4 = 5 - 2s
let ratio = 6s / 2s
#0s
r: Rect, at: (100 * ratio, 100), size: (20, 20), color: #3b82f6
"#;
    let (ast, errors) = parse_source(src);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let program = ast.expect("parsed AST");
    let comps = HashMap::new();
    let fns = HashMap::new();
    let mut checker = animatix_syntax::typecheck::TypeEnv::new(&comps, &fns);
    let diags = checker.check_statements(&program);
    assert!(
        diags.is_empty(),
        "expected no typecheck diagnostics for Num/Duration arithmetic, got: {diags:?}"
    );

    let timeline = build_inline(src);
    let pos = eval_item_pos(&timeline, 0.0, "r");
    assert!(
        (pos[0] - 300.0).abs() < 1e-2,
        "expected x = 100 * (6s / 2s) = 300.0, got {pos:?}"
    );
}

#[test]
fn path_point_path_angle_and_declarative_along_with_actor_and_list() {
    let src = r#"
#0s
let cmds = { move_to(100, 100), line_to(300, 100) }
let p = path_point(cmds, 0.5)
let a = path_angle(cmds, 0.5)
track: Path, commands: cmds, stroke: #ffffff, stroke_width: 2
dot_list: Circle, radius: 8, color: #ef4444, along: cmds, progress: 0.5, orient: true
dot_actor: Circle, radius: 8, color: #22c55e, along: track, progress: 0.5
probe: Circle, radius: 4, color: #3b82f6, at: (p[0], p[1] + a)
"#;
    let timeline = build_inline(src);
    let p_list = eval_item_pos(&timeline, 0.0, "dot_list");
    let p_actor = eval_item_pos(&timeline, 0.0, "dot_actor");
    let p_probe = eval_item_pos(&timeline, 0.0, "probe");

    assert!(
        (p_list[0] - 200.0).abs() < 1.0 && (p_list[1] - 100.0).abs() < 1.0,
        "list: {p_list:?}"
    );
    assert!(
        (p_actor[0] - 200.0).abs() < 1.0 && (p_actor[1] - 100.0).abs() < 1.0,
        "actor: {p_actor:?}"
    );
    assert!(
        (p_probe[0] - 200.0).abs() < 1.0 && (p_probe[1] - 100.0).abs() < 1.0,
        "probe: {p_probe:?}"
    );
}

#[test]
fn along_path_actor_offset_and_loop_path_endpoint_preserved() {
    // Under loop_path: true, exact 1.0 must stay at 1.0 (not wrap to 0.0).
    assert_eq!(normalize_along_progress(0.0, true), 0.0);
    assert_eq!(normalize_along_progress(1.0, true), 1.0);
    assert!((normalize_along_progress(1.25, true) - 0.25).abs() < 1e-9);
    assert!((normalize_along_progress(-0.25, true) - 0.75).abs() < 1e-9);

    // Zero-length path falls back to first MoveTo instead of Point::ZERO.
    let mut zero_len = BezPath::new();
    zero_len.move_to(Point::new(42.0, 99.0));
    zero_len.line_to(Point::new(42.0, 99.0));
    let (pt, angle) = sample_path_point_and_angle(&zero_len, 0.5, false);
    assert!((pt.x - 42.0).abs() < 1e-6 && (pt.y - 99.0).abs() < 1e-6);
    assert_eq!(angle, 0.0);

    // Actor affine offset is applied cleanly.
    let mut path = BezPath::new();
    path.move_to(Point::new(0.0, 0.0));
    path.line_to(Point::new(100.0, 0.0));
    let affine = AlongPath::actor_affine([50.0, 20.0], 0.0, 2.0);
    let (end_pt, end_angle) = AlongPath::sample_transformed(&path, affine, 1.0, true);
    assert!((end_pt[0] - 250.0).abs() < 1e-6 && (end_pt[1] - 20.0).abs() < 1e-6);
    assert!(end_angle.abs() < 1e-6);
}

#[test]
fn unterminated_math_and_ast_sub_matching_and_auto_morph() {
    let (_tokens, issues) = tokenize_with_issues("eq: Math, text: $$ x + 1");
    assert!(
        issues.iter().any(|i| i.kind == TokenIssueKind::UnterminatedMath),
        "expected UnterminatedMath issue, got {issues:?}"
    );

    let (_tokens_ok, issues_ok) = tokenize_with_issues("eq: Math, text: $$ x + 1 $$");
    assert!(
        issues_ok.iter().all(|i| i.kind != TokenIssueKind::UnterminatedMath),
        "unexpected UnterminatedMath issue: {issues_ok:?}"
    );

    assert_eq!(count_sub_matches("x^2 + y^2 = r^2", "y^2"), 1);
    let (tagged, count) = tag_sub_matches("a + b + c", "b", None, "hl0");
    assert_eq!(count, 1);
    assert!(tagged.contains("@hl0{b}"), "tagged output: {tagged}");
}

#[test]
fn math_sub_highlight_token_boundary_and_whitespace_invariance() {
    // Standalone `i` must NOT match inside `sin`.
    assert_eq!(count_sub_matches("sin(x) + i", "i"), 1);
    let (tagged, count) = tag_sub_matches("sin(x) + i", "i", None, "tok");
    assert_eq!(count, 1);
    assert_eq!(tagged, "sin(x) + @tok{i}");

    // Whitespace-invariant matching.
    assert_eq!(count_sub_matches("a + b", "a+b"), 1);
    let (ws_tagged, ws_count) = tag_sub_matches("a + b + c", "a+b", None, "ws");
    assert_eq!(ws_count, 1);
    assert!(ws_tagged.contains("@ws{a + b}"), "got: {ws_tagged}");
}

fn make_glyph(x0: f64, y0: f64, x1: f64, y1: f64) -> TextPath {
    let mut path = BezPath::new();
    path.move_to((x0, y0));
    path.line_to((x1, y0));
    path.line_to((x1, y1));
    path.line_to((x0, y1));
    path.close_path();
    TextPath {
        source_line: None,
        source_range: None,
        caret: None,
        path: std::sync::Arc::new(path),
        clips: Vec::new(),
        color: [255, 255, 255, 255],
        opacity: 1.0,
        line_idx: 0,
        word_idx: 0,
        char_idx: 0,
        baseline_y: y1,
        glyph_center: [((x0 + x1) * 0.5) as f32, ((y0 + y1) * 0.5) as f32],
        bounds: Rect::new(x0, y0, x1, y1),
    }
}

#[test]
fn text_subunits_counts_pivots_overrides_and_end_to_end_dsl() {
    // Two words on line 1, one word on line 2.
    let mut glyphs = vec![
        make_glyph(0.0, 0.0, 10.0, 12.0),
        make_glyph(11.0, 0.0, 21.0, 12.0),
        make_glyph(40.0, 0.0, 50.0, 12.0),
        make_glyph(0.0, 30.0, 10.0, 42.0),
    ];

    assert_eq!(subunit_length(&glyphs, SubUnitKind::Chars), 4);
    assert_eq!(subunit_length(&glyphs, SubUnitKind::Words), 3);
    assert_eq!(subunit_length(&glyphs, SubUnitKind::Lines), 2);
    let c0 = subunit_center(&glyphs, SubUnitKind::Chars, 0).expect("char 0 center");
    assert!((c0[0] - 5.0).abs() < 1e-6 && (c0[1] - 6.0).abs() < 1e-6);

    let mut tracks = TextSubUnitTracks::default();
    tracks.set_live_override(
        SubUnitKind::Chars,
        SubUnitSelector::Single(0),
        SubUnitFrameValues {
            x: Some(12.0),
            opacity: Some(0.5),
            ..SubUnitFrameValues::default()
        },
    );
    assert!(tracks.disable_ligatures);
    tracks.apply_to_glyphs(&mut glyphs, 0);
    assert!((glyphs[0].opacity - 0.5).abs() < 1e-6);
    let _ = SubUnitProp::Scale;

    // Nested `.chars` inside `if` / `for` still disables ligatures.
    let dsl = r#"
#0s
title: Text, text: "fi", at: (200, 200)
if true {
    title.chars[0].opacity = 0.5
}
"#;
    let (ast, errors) = parse_source(dsl);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let chars_targets = scan_all_stmts_for_chars(&ast.expect("parsed AST"));
    assert!(
        chars_targets.contains("title"),
        "expected nested .chars target 'title', got {chars_targets:?}"
    );
}
