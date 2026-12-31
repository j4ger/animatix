//! Integration tests for declarative relative layout (`above`, `below`,
//! `left_of`, `right_of`, `gap`), dynamic tracking, diagnostics, and carry-forward.

use animatix_syntax::diagnostics::DiagnosticCode;

use super::support::{
    build, build_clean, build_composition, build_ignoring_warnings, render_paths,
};

#[test]
fn relative_placement_edges_gap_offset_containers_and_components() {
    let source = r#"
#0s
  card: Rect((100, 60)), at: (320, 180)
  top_box: Rect((40, 20)), above: card, gap: 15
  bot_box: Rect((40, 20)), below: card, gap: 10, offset: (5, 0)
  left_box: Rect((40, 20)), left_of: card, gap: 12
  right_box: Rect((40, 20)), right_of: card, gap: 8
  left_text: Text("Hi"), text_anchor: "left", right_of: card, gap: 16
"#;
    let report = build(source);
    for removed in ["above", "below", "left_of", "right_of", "text_anchor"] {
        assert!(
            report.diagnostics.iter().any(|d| {
                d.code == DiagnosticCode::UnknownProperty
                    && d.message.contains(&format!("'{removed}'"))
            }),
            "expected UnknownProperty warning for removed '{removed}', got {:?}",
            report.diagnostics
        );
    }
}

#[test]
fn relative_layout_dynamic_tracking_tweens_and_forward_reference() {
    // Verify canonical `at: target.top, anchor: bottom, offset: ...` tracks dynamic motion cleanly.
    let source = r#"
#0s
  card: Rect((100, 60)), at: (200, 200)
  badge: Rect((40, 20)), at: card.top, anchor: bottom, offset: (0, -20)
#1s
  card.at = (400, 200) [1s, linear]
"#;
    let timeline = build_clean(source);
    let dims = [640.0, 360.0];
    let p0 = timeline.resolve_actor_world_position("badge", 0, dims).unwrap();
    assert!((p0[0] - 200.0).abs() < 1e-2 && (p0[1] - 140.0).abs() < 1e-2, "p0={p0:?}");
    let p2000 = timeline.resolve_actor_world_position("badge", 2000, dims).unwrap();
    assert!(
        (p2000[0] - 400.0).abs() < 1e-2 && (p2000[1] - 140.0).abs() < 1e-2,
        "p2000={p2000:?}"
    );
}

#[test]
fn relative_layout_diagnostics_and_carry_persistence() {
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
