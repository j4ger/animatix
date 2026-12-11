//! P2 analyzer tests:
//! - R4.1: Trailing `[...]` timing modifiers on action & method calls.
//! - R4.2: `Space3D.view.{pitch_deg, azimuth_deg, distance}` diagnostics & completions.
//! - R5.2: Relative layout (`above`/`below`/`left_of`/`right_of` + `gap`) symbol refs & diagnostics.
//! - R6: `bracket-list-literal` diagnostic code, span, and fix-it wording.

use animatix_analyzer::{Analyzer, DiagnosticSeverity};

#[test]
fn r4_1_action_call_modifiers_analyze_cleanly_and_flag_conflicts() {
    let clean = r#"
title: Text("Hello")
line: Line, from: (0, 0), to: (100, 0)
box1: Rect((80, 40)), at: (100, 100)

#0s
  fade_in(title) [1s, out]
  title.fade_in() [1s, out]
  draw_in(line) [0.8s, delay: 0.2s, in_out]
  shift(box1, (100, 0)) [0.6s, out]
  fade_in(title) [out]
"#;
    let diags = Analyzer::new(clean).diagnostics();
    let errors: Vec<_> = diags.iter().filter(|d| d.severity == DiagnosticSeverity::Error).collect();
    assert!(errors.is_empty(), "expected zero errors on R4.1 calls, got: {errors:?}");

    let conflict = "title: Text(\"Hi\")\n#0s\n  fade_in(title, duration: 2s) [1s]\n";
    let conflict_diags = Analyzer::new(conflict).diagnostics();
    assert!(
        conflict_diags.iter().any(|d| d.severity == DiagnosticSeverity::Error),
        "expected conflict error, got: {conflict_diags:?}"
    );
}

#[test]
fn r4_2_space3d_view_subfields_analyze_cleanly_and_complete() {
    let example_a = r#"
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
    let diags = Analyzer::new(example_a).diagnostics();
    let non_hints: Vec<_> =
        diags.iter().filter(|d| d.severity != DiagnosticSeverity::Hint).collect();
    assert!(
        non_hints.is_empty(),
        "PRD Example A should have zero errors/warnings/info: {non_hints:?}"
    );
    assert!(
        diags.iter().all(|d| !(d.code.as_deref() == Some("unused-label")
            && d.subject.as_deref() == Some("coil"))),
        "`coil` is referenced by `coil.view.pitch_deg` assignments: {diags:?}"
    );

    // Invalid Space3D.view sub-field produces an error.
    let bad = "#0s\n  coil: Space3D, view: ortho(0, 0)\n#1s\n  coil.view.roll_deg = 15\n";
    let bad_diags = Analyzer::new(bad).diagnostics();
    assert!(
        bad_diags
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error && d.message.contains("roll_deg")),
        "expected error on unknown coil.view.roll_deg, got: {bad_diags:?}"
    );

    let completion_src = "#0s\n  coil: Space3D, view: ortho(0, 0)\n#1s\n  coil.view.\n";
    let items = Analyzer::new(completion_src).completions_at(3, 12);
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    for expected in ["pitch_deg", "azimuth_deg", "distance"] {
        assert!(
            labels.contains(&expected),
            "expected '{expected}' completion after `coil.view.`, got: {labels:?}"
        );
    }
}

#[test]
fn r5_2_relative_layout_tracks_symbol_references_and_allows_gap() {
    let source = r#"
#0s
  row: Row, at: center, gap: 16 {
    Rect((60, 40))
    Rect((60, 40))
  }
  caption: Text("Above row"), above: row, gap: 40
#1s
  caption.gap = 32 [0.5s]
"#;
    let diags = Analyzer::new(source).diagnostics();
    let non_hints: Vec<_> =
        diags.iter().filter(|d| d.severity != DiagnosticSeverity::Hint).collect();
    assert!(
        non_hints.is_empty(),
        "relative placement should accept `above` and `gap` cleanly, got: {non_hints:?}"
    );
    assert!(
        diags
            .iter()
            .all(|d| !(d.code.as_deref() == Some("unused-label")
                && d.subject.as_deref() == Some("row"))),
        "`row` must not be flagged unused when referenced by `above: row`: {diags:?}"
    );
}

#[test]
fn array_slice_fixit_reports_array_slice_syntax_code_and_span() {
    for (label, source) in [
        ("python slice", "#0s\nbox: Rect((10, 10))\nbox[0:4].opacity = 1\n"),
        ("half-open slice", "#0s\nbox: Rect((10, 10))\nbox[0..4].opacity = 1\n"),
    ] {
        let diags = Analyzer::new(source).diagnostics();
        let diag = diags
            .iter()
            .find(|d| d.code.as_deref() == Some("array-slice-syntax"))
            .unwrap_or_else(|| {
                panic!("{label}: expected array-slice-syntax diagnostic: {diags:?}")
            });
        assert_eq!(diag.severity, DiagnosticSeverity::Error, "{label}");
        assert_eq!(diag.line, 2, "{label}");
        assert!(
            diag.message.contains("..="),
            "{label}: the fix-it must suggest inclusive range syntax: {}",
            diag.message
        );
    }
}

#[test]
fn r6_bracket_list_diagnostic_reports_exact_code_and_span() {
    let source = "let nums = [1, 2, 3]\n#0s\na: Text(\"{nums}\")\n";
    let diags = Analyzer::new(source).diagnostics();
    let diag = diags
        .iter()
        .find(|d| d.code.as_deref() == Some("bracket-list-literal"))
        .expect("expected bracket-list-literal diagnostic");
    assert_eq!(diag.severity, DiagnosticSeverity::Error);
    assert_eq!(diag.line, 0);
    assert_eq!(diag.col, 11);
    assert_eq!(diag.end_line, 0);
    assert_eq!(diag.end_col, 20);
    assert!(
        diag.message.contains("{...}"),
        "diagnostic message should guide author to '{{...}}': {}",
        diag.message
    );
}

#[test]
fn array_broadcast_targets_typecheck_cleanly() {
    let source = r#"
let mid = 2
#0s
  for i in {0, 1, 2, 3} {
    sorted[i]: Rect((10, 10)), at: (i * 40, 100), opacity: 1
  }
  sorted[*].opacity = 1 [0.4s]
  box[0..=mid].scale = 0.95 [0.3s]
"#;
    let diags = Analyzer::new(source).diagnostics();
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(
        errors.is_empty(),
        "wildcard and slice broadcast targets must typecheck without false errors: {errors:?}"
    );
}

#[test]
fn always_rejects_broadcast_array_targets() {
    let source = r#"
#0s
  for i in {0, 1} {
    box[i]: Rect((10, 10)), at: (i * 40, 100)
  }
always {
  box[*].opacity = 1
}
"#;
    let diags = Analyzer::new(source).diagnostics();
    assert!(
        diags.iter().any(|d| d.is_error()
            && d.code.as_deref() == Some("invalid-assignment-target")
            && d.message.contains("broadcasts")),
        "`always` must reject a `[*]` broadcast target: {diags:?}"
    );
}
