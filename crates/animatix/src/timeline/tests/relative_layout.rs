//! Integration tests for declarative relative layout (`above`, `below`,
//! `left_of`, `right_of`, `gap`), dynamic tracking, diagnostics, and carry-forward.

use animatix_syntax::diagnostics::DiagnosticCode;

use super::support::{
    build, build_clean, build_composition, build_ignoring_warnings, build_with_modules,
    frame_item_pos, render_paths,
};

#[test]
fn relative_placement_edges_gap_offset_containers_and_components() {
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
fn relative_layout_dynamic_tracking_tweens_and_forward_reference() {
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
