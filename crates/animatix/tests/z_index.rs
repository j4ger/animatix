//! Regression coverage for 2D sibling-scoped `z_index` paint and hit-test order.

use std::collections::HashMap;

use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use animatix_syntax::parser::parse_source;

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

fn frame(timeline: &Timeline, time_s: f64) -> animatix::timeline::scene_program::SceneProgram {
    let mut backend = None;
    timeline.evaluate_program_with_debug(
        time_s,
        DIMS,
        DebugRenderOptions {
            compute_hit_regions: true,
            ..DebugRenderOptions::default()
        },
        &mut backend,
    )
}

fn item_index(program: &animatix::timeline::scene_program::SceneProgram, label: &str) -> usize {
    program.items.iter().position(|item| item.label == label).unwrap_or_else(|| {
        panic!(
            "missing scene item {label:?}; observed {:?}",
            program.items.iter().map(|item| &item.label).collect::<Vec<_>>()
        )
    })
}

fn hit_index(timeline: &Timeline, label: &str) -> usize {
    let regions = timeline.hit_regions();
    regions.iter().position(|(l, _)| l == label).unwrap_or_else(|| {
        panic!(
            "missing hit region {label:?}; observed {:?}",
            regions.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>()
        )
    })
}

#[test]
fn root_z_index_orders_negative_default_positive_and_preserves_ties() {
    let src = r#"
#0s
top_first: Rect, at: (400, 300), size: (120, 120), color: #ef4444, z_index: 5
mid_a: Rect, at: (400, 300), size: (120, 120), color: #22c55e
back: Rect, at: (400, 300), size: (120, 120), color: #3b82f6, z_index: -3
mid_b: Rect, at: (400, 300), size: (120, 120), color: #eab308
top_second: Rect, at: (400, 300), size: (120, 120), color: #a855f7, z_index: 5
"#;
    let timeline = build_inline(src);
    let prog = frame(&timeline, 0.0);

    let order = [
        item_index(&prog, "back"),
        item_index(&prog, "mid_a"),
        item_index(&prog, "mid_b"),
        item_index(&prog, "top_first"),
        item_index(&prog, "top_second"),
    ];
    assert!(
        order.windows(2).all(|w| w[0] < w[1]),
        "expected paint order back < mid_a < mid_b < top_first < top_second, got {order:?}"
    );

    // Hit-region list matches paint order (GUI traverses it in reverse for top-first picking).
    let hit_order = [
        hit_index(&timeline, "back"),
        hit_index(&timeline, "mid_a"),
        hit_index(&timeline, "mid_b"),
        hit_index(&timeline, "top_first"),
        hit_index(&timeline, "top_second"),
    ];
    assert!(
        hit_order.windows(2).all(|w| w[0] < w[1]),
        "expected hit-region order to match paint order, got {hit_order:?}"
    );
}

#[test]
fn row_child_z_index_lifts_paint_order_without_changing_layout_slots() {
    let src = r#"
#0s
cards: Row, at: (400, 300), gap: 20 {
    left_card: Rect, size: (140, 100), color: #ef4444, z_index: 10
    right_card: Rect, size: (140, 100), color: #3b82f6
}
"#;
    let timeline = build_inline(src);
    let prog = frame(&timeline, 0.0);

    // Layout slot stays unchanged: left_card is still to the left of right_card.
    let left_x = prog.precise_bounds["left_card"].center().x;
    let right_x = prog.precise_bounds["right_card"].center().x;
    assert!(
        left_x < right_x - 100.0,
        "layout order must stay declaration-ordered: left_x={left_x}, right_x={right_x}"
    );

    // Paint and hit-test order respect z_index: left_card draws on top of right_card.
    assert!(
        item_index(&prog, "right_card") < item_index(&prog, "left_card"),
        "left_card (z_index: 10) should paint after right_card (z_index: 0)"
    );
    assert!(
        hit_index(&timeline, "right_card") < hit_index(&timeline, "left_card"),
        "hit-test order should match paint order inside Row"
    );
}

#[test]
fn keyframed_and_always_z_index_updates_across_time() {
    let src = r#"
#0s
a: Rect, at: (380, 300), size: (120, 120), color: #ef4444, z_index: 0
b: Rect, at: (420, 300), size: (120, 120), color: #3b82f6, z_index: 0

#1s
a.z_index = 2

#2s
a.z_index = 0
"#;
    let timeline = build_inline(src);

    let t0 = frame(&timeline, 0.0);
    assert!(
        item_index(&t0, "a") < item_index(&t0, "b"),
        "at t=0s, declaration order puts b on top"
    );

    let t1 = frame(&timeline, 1.0);
    assert!(
        item_index(&t1, "b") < item_index(&t1, "a"),
        "at t=1s, a.z_index=2 puts a on top"
    );

    let t2 = frame(&timeline, 2.0);
    assert!(
        item_index(&t2, "a") < item_index(&t2, "b"),
        "at t=2s, a.z_index=0 restores b on top"
    );

    // Also verify `always`-driven z_index override.
    let always_src = r#"
a: Rect, at: (380, 300), size: (120, 120), color: #ef4444
b: Rect, at: (420, 300), size: (120, 120), color: #3b82f6
#2s
a.color = #ef4444

always {
    a.z_index = if t >= 1.0 { 5 } else { 0 }
}
"#;
    let always_tl = build_inline(always_src);
    let before = frame(&always_tl, 0.5);
    assert!(item_index(&before, "a") < item_index(&before, "b"));
    let after = frame(&always_tl, 1.5);
    assert!(item_index(&after, "b") < item_index(&after, "a"));
}

#[test]
fn z_index_is_sibling_scoped_and_never_escapes_parent_container() {
    let src = r#"
panel: Group, at: (400, 300) {
    bg: Rect, at: (0, 0), size: (160, 160), color: #64748b
    high_child: Rect, at: (0, 0), size: (100, 100), color: #f97316, z_index: 100
}
overlay: Rect, at: (400, 300), size: (80, 80), color: #ffffff
"#;
    let timeline = build_inline(src);
    let prog = frame(&timeline, 0.0);

    // Inside `panel`, high_child draws above bg.
    assert!(item_index(&prog, "bg") < item_index(&prog, "high_child"));
    // Across container boundary, `overlay` is a later sibling of `panel` (both z_index: 0),
    // so `panel.high_child` cannot escape above `overlay`.
    assert!(
        item_index(&prog, "high_child") < item_index(&prog, "overlay"),
        "child z_index: 100 must stay scoped within parent container `panel`"
    );
}
