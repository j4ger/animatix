use super::support::{build, build_output};
use super::*;

#[test]
fn layout_backdrop_uses_the_measured_box_without_a_child_actor() {
    let timeline = super::support::build_timeline(
        r#"
config { canvas_size: (400, 220), duration: 3 }
#0s
  panel: Col, at: (200, 100), size: (auto, auto), padding: 12,
    backdrop: true, backdrop_color: theme.color.surface, backdrop_radius: 8 {
    child: Rect, size: (60, 30)
  }
always { panel.backdrop_color = if t < 1 { theme.color.accent } else { theme.color.info } }
"#,
    );
    let dims = SceneDimensions {
        width: 400,
        height: 220,
    };
    for time in [0.0, 1.5, 0.5] {
        let program = timeline.evaluate_program_with_debug(
            time,
            dims,
            DebugRenderOptions::default(),
            &mut None,
        );
        let panel = program.items.iter().find(|item| item.label == "panel").unwrap();
        let [crate::primitives::RenderCommand::RoundedSurface { rect, .. }] =
            panel.commands.as_slice()
        else {
            panic!("layout backdrop should be one vector command: {:?}", panel.commands);
        };
        assert_eq!((rect.width(), rect.height()), (84.0, 54.0));
        let bounds = program.precise_bounds["panel"];
        assert_eq!((bounds.width(), bounds.height()), (84.0, 54.0));
        assert_eq!(program.items.len(), 2);
    }
}

#[test]
fn text_backdrop_follows_new_wrapped_glyphs_and_can_be_switched_off() {
    let timeline = super::support::build_timeline(
        r#"
config { canvas_size: (400, 220), duration: 4 }
#0s
  label: Text, at: (200, 100), text: "Short", font_size: 24,
    text_max_width: 180, backdrop: true, backdrop_padding: (12, 8)
#1s
  label.text = "A longer caption that needs to wrap on the stage."
#2s
  label.backdrop = false
"#,
    );
    let dims = SceneDimensions {
        width: 400,
        height: 220,
    };
    let sample = |time| {
        let program = timeline.evaluate_program_with_debug(
            time,
            dims,
            DebugRenderOptions::default(),
            &mut None,
        );
        let label = program.items.iter().find(|item| item.label == "label").unwrap();
        (label.commands.len(), program.precise_bounds["label"])
    };
    let (commands, short) = sample(0.0);
    assert_eq!(commands, 2);
    let (commands, wrapped) = sample(1.5);
    assert_eq!(commands, 2);
    assert!(wrapped.height() > short.height() + 20.0);
    let (commands, plain) = sample(2.5);
    assert_eq!(commands, 1);
    assert!((wrapped.height() - plain.height() - 16.0).abs() < 0.1);
    assert_eq!(sample(0.0), (2, short));
}
use kurbo::Shape;

#[test]
fn test_stack_align_start_and_end() {
    use crate::timeline::PlacementMode;
    use crate::timeline::layout::ChildExtent;

    let children = vec![
        ChildExtent {
            half_size: [50.0, 30.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
        ChildExtent {
            half_size: [40.0, 20.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
    ];

    // "center" alignment — all children at origin
    let positions_center = crate::timeline::layout::compute_stack_layout(&children, "center");
    assert_eq!(positions_center[0], [0.0, 0.0]);
    assert_eq!(positions_center[1], [0.0, 0.0]);

    // The Stack is a 100×60 box: `start` puts the child's top-left corner on
    // the box's top-left corner, so the largest layer sits at the origin and a
    // smaller layer inset from it. This is the bug: `start` used to pin the
    // child's bottom-right corner on the box centre (position `-half_size`).
    let positions_start =
        crate::timeline::layout::compute_stack_layout_in_box(&children, "start", [100.0, 60.0]);
    assert_eq!(positions_start[0], [0.0, 0.0]);
    assert_eq!(positions_start[1], [-10.0, -10.0]);

    // "end" mirrors it: bottom-right corner on the box's bottom-right corner.
    let positions_end =
        crate::timeline::layout::compute_stack_layout_in_box(&children, "end", [100.0, 60.0]);
    assert_eq!(positions_end[0], [0.0, 0.0]);
    assert_eq!(positions_end[1], [10.0, 10.0]);
}

#[test]
fn test_stack_sizes_to_child_union_extent() {
    // A Stack overlaps its layers, so its own extent is the largest layer per
    // axis (plus padding) — not zero, which made a nested Stack collapse in its
    // parent's layout.
    use crate::timeline::layout::ChildExtent;
    use crate::timeline::{ContainerMetadata, EntityId, LayoutType, PlacementMode};

    let children = vec![
        ChildExtent {
            half_size: [130.0, 150.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
        ChildExtent {
            half_size: [20.0, 40.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
    ];
    let metadata = ContainerMetadata {
        layout_type: LayoutType::Stack,
        gap: [0.0, 0.0],
        padding: [4.0, 6.0, 8.0, 10.0],
        align: "center".to_string(),
        vertical_align: "center".to_string(),
        cols: None,
        child_order: vec![EntityId(0), EntityId(1)],
    };

    let size = crate::timeline::layout::compute_container_size(&children, &metadata);
    assert_eq!(size, [260.0 + 12.0, 300.0 + 16.0]);
}

#[test]
fn test_baseline_alignment_via_layout_engine() {
    use crate::timeline::layout::ChildExtent;
    use crate::timeline::{ContainerMetadata, LayoutEngine, LayoutType, PlacementMode};

    let children = vec![
        ChildExtent {
            half_size: [50.0, 30.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
        ChildExtent {
            half_size: [40.0, 20.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
    ];

    let metadata = ContainerMetadata {
        layout_type: LayoutType::Row,
        gap: [0.0, 0.0],
        padding: [0.0, 0.0, 0.0, 0.0],
        align: "center".to_string(),
        vertical_align: "baseline".to_string(),
        cols: None,
        child_order: vec![EntityId(0), EntityId(1)],
    };

    let child_baselines = vec![-8.0, -4.0];
    let positions =
        LayoutEngine::compute_positions_with_baselines(&metadata, &children, &child_baselines);

    assert_eq!(positions.len(), 2);
    assert!(
        (positions[0][1]).abs() > 0.01 || (positions[1][1]).abs() > 0.01,
        "Baseline alignment should produce non-zero Y adjustments"
    );

    let positions_no_baselines =
        LayoutEngine::compute_positions_with_baselines(&metadata, &children, &[]);
    assert!((positions_no_baselines[0][1]).abs() < 0.01);
    assert!((positions_no_baselines[1][1]).abs() < 0.01);

    let metadata_center = ContainerMetadata {
        vertical_align: "center".to_string(),
        ..metadata.clone()
    };
    let positions_center = LayoutEngine::compute_positions_with_baselines(
        &metadata_center,
        &children,
        &child_baselines,
    );
    assert!((positions_center[0][1]).abs() < 0.01);
    assert!((positions_center[1][1]).abs() < 0.01);
}

#[test]
fn explicit_text_max_width_not_overridden_by_col_width() {
    use crate::timeline::TrackAccessor;

    // Regression: an explicitly set `text_max_width` on a Text directly inside a
    // Col must NOT be overridden by the container's propagated (collapsed) width.
    // Before the fix, the guard only honored an explicit value tighter than (or
    // equal to) the container width, so a value LOOSER than a collapsed CJK width
    // was replaced by the propagated width — the "Chinese labels wrap after 2-3
    // chars" symptom. Make the Col far narrower than the explicit value so the
    // bug is actually exercised, then assert the explicit value survives.
    let source = r#"
panel:
  Col, size: (200, 300), anchor: scene.center {
    label: Text, text: "中文测试", text_max_width: 10000, font_size: 24
  }
"#;
    let timeline = build_output(source);
    let track = timeline.world.tracks.get_id("label").expect("label track exists");
    let width = timeline.world.text_or_default(track).text_max_width.get(0, 0.0);
    assert!(
        (width - 10000.0).abs() < 0.01,
        "explicit text_max_width should be preserved by width propagation, got {width}, want 10000"
    );
}

#[test]
fn test_fixed_size_layout_still_works() {
    use crate::timeline::layout::ChildExtent;
    let children = vec![
        ChildExtent {
            half_size: [50.0, 25.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
        ChildExtent {
            half_size: [50.0, 25.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
    ];

    let metadata = ContainerMetadata {
        layout_type: LayoutType::Row,
        gap: [10.0, 10.0],
        padding: [5.0, 5.0, 5.0, 5.0],
        align: "center".to_string(),
        vertical_align: "center".to_string(),
        cols: None,
        child_order: vec![EntityId(0), EntityId(1)],
    };

    let positions = crate::timeline::LayoutEngine::compute_positions(&metadata, &children);

    assert_eq!(positions.len(), 2);
    assert!(positions[0][0] < 0.0, "First child should be left of center");
    assert!(positions[1][0] > 0.0, "Second child should be right of center");

    let positions_with_specs = crate::timeline::LayoutEngine::compute_positions_with_specs(
        &metadata,
        &children,
        &[],
        &[],
        &[],
        [0.0, 0.0],
    );
    assert_eq!(positions.len(), positions_with_specs.len());
    for i in 0..positions.len() {
        assert!(
            (positions[i][0] - positions_with_specs[i][0]).abs() < 0.01
                && (positions[i][1] - positions_with_specs[i][1]).abs() < 0.01,
            "Position mismatch at index {}: {:?} vs {:?}",
            i,
            positions[i],
            positions_with_specs[i]
        );
    }
}

fn evaluate_layout_bounds(timeline: &Timeline, time_s: f64) {
    timeline.evaluate_with_debug(
        time_s,
        SceneDimensions {
            width: 640,
            height: 360,
        },
        DebugRenderOptions {
            compute_hit_regions: true,
            ..Default::default()
        },
        &mut None,
    );
}

fn assert_layout_coordinate(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 0.1, "expected {expected}, got {actual}");
}

#[test]
fn fixed_linear_containers_align_to_their_padded_cross_edges() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
labels: Col, at: (180, 100), size: (200, auto), gap: 9, padding: (11, 7, 19, 13), align: "start" {
  narrow: Rect, size: (20, 12)
  wide: Rect, size: (70, 18)
}
icons: Row, at: (400, 240), size: (auto, 100), gap: 9, padding: (11, 7, 19, 13), align: "end" {
  short: Rect, size: (20, 12)
  tall: Rect, size: (28, 38)
}
"#;
    let timeline = build_output(source);
    evaluate_layout_bounds(&timeline, 0.0);
    let bounds = |label| timeline.precise_bounds_for(label).expect("rendered bounds");

    for label in ["narrow", "wide"] {
        assert_layout_coordinate(bounds(label).x0, 91.0);
    }
    for label in ["short", "tall"] {
        assert_layout_coordinate(bounds(label).y1, 277.0);
    }
    assert_layout_coordinate(bounds("wide").y0 - bounds("narrow").y1, 9.0);
    assert_layout_coordinate(bounds("tall").x0 - bounds("short").x1, 9.0);
}

#[test]
fn digital_column_keeps_its_right_edge_through_resize_and_reorder() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
numbers: Col, at: (420, 150), size: (200, 90), gap: 10, padding: (11, 7, 19, 13), align: "end" {
  short_value: Text, text: "0.02", font_size: 24, font_family: "mono"
  long_value: Text, text: "0.350", font_size: 24, font_family: "mono"
}
numbers.size = (300, 90) [2s]
#2s
swap(short_value, long_value, duration: 1s)
"#;
    let timeline = build_output(source);

    for (time, right_edge) in [
        (0.0, 501.0),
        (1.0, 526.0),
        (2.0, 551.0),
        (2.5, 551.0),
        (3.0, 551.0),
    ] {
        evaluate_layout_bounds(&timeline, time);
        let short = timeline.precise_bounds_for("short_value").expect("first value bounds");
        let long = timeline.precise_bounds_for("long_value").expect("second value bounds");
        assert_layout_coordinate(short.x1, right_edge);
        assert_layout_coordinate(long.x1, right_edge);
        assert!(short.width() < long.width());
        if time == 0.0 {
            assert!(short.y1 < long.y0);
        } else if time == 3.0 {
            assert!(long.y1 < short.y0);
        }
    }
}

#[test]
fn mixed_font_sizes_share_the_painted_baseline_in_a_fixed_row() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
value: Row, at: (320, 180), size: (auto, 90), gap: 6, vertical_align: "baseline" {
  big: Text, text: "HH", font_size: 52
  small: Text, text: "H", font_size: 20
}
"#;
    let timeline = build_output(source);
    evaluate_layout_bounds(&timeline, 0.0);
    // The flat bottom of H is on the baseline at both sizes.
    let big = timeline.precise_bounds_for("big").expect("large text bounds");
    let small = timeline.precise_bounds_for("small").expect("small text bounds");
    assert_layout_coordinate(big.y1, small.y1);
    assert_layout_coordinate(small.x0 - big.x1, 6.0);
    assert!(big.height() > 2.0 * small.height());
}

/// Regression: `Stack align: "start"` must put the child's top-left corner on
/// the declared Stack box's top-left corner. Before the fix the child's
/// *bottom-right* corner landed on the Stack centre (position `-half_size`
/// regardless of the box), so a start-aligned layer drifted up-left by half its
/// own size.
#[test]
fn stack_align_start_places_child_at_box_top_left() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
stack: Stack, at: (320, 180), size: (400, 200), align: "start" {
  a: Rect, size: (100, 50)
}
"#;
    let timeline = build_output(source);
    let id = timeline.world.get_id("a").expect("child track");
    let position = timeline.world.geometry(id).position.last([0.0, 0.0]);
    // Box top-left is (-200, -100) in the Stack's centre-relative frame.
    assert_eq!(position, [-150.0, -75.0]);
}

/// Regression: an unsized Stack overlaps its children, so it publishes the
/// union of their measured extents as its own `layout_size` instead of leaving
/// it at the default 100×100 (or zero). A parent container can then place the
/// Stack by the box it actually covers.
#[test]
fn unsized_stack_publishes_measured_union_extent() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
panel: Stack, at: (320, 180) {
  bg: Rect, size: (260, 300)
  dot: Ellipse, size: (40, 40)
}
"#;
    let timeline = build_output(source);
    let id = timeline.world.get_id("panel").expect("panel track");
    let half = timeline
        .world
        .geometry(id)
        .layout_size_last()
        .expect("panel publishes a measured layout_size");
    assert_eq!(half, [130.0, 150.0]);
}

/// Regression: a `Group` wrapper forwards its children's placed union extent to
/// the layout. Before the fix the group published the default 100×100 box, so a
/// Row reserved a 100 px slot and a Col reserved 100 px of cross-extent for a
/// single line of text.
#[test]
fn group_publishes_children_union_extent() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
row: Row, at: (320, 180), gap: 10 {
  wrap: Group {
    inner: Rect, size: (120, 40)
  }
  tail: Rect, size: (40, 40)
}
"#;
    let timeline = build_output(source);
    let wrap = timeline.world.get_id("wrap").expect("group track");
    let half = timeline
        .world
        .geometry(wrap)
        .layout_size_last()
        .expect("group publishes a measured layout_size");
    assert_eq!(half, [60.0, 20.0]);
}

/// Regression: an unsized nested `Col` publishes its measured content extent,
/// not the default 100×100 box. A parent Row then reserves the real column
/// width (before the fix the sibling overlapped the 300 px-wide content).
#[test]
fn unsized_nested_col_publishes_measured_extent() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
row: Row, at: (320, 180), gap: 0, align: "center" {
  c: Col, gap: 0, align: "center" {
    r: Rect, size: (300, 100)
  }
  m: Rect, size: (20, 20)
}
"#;
    let timeline = build_output(source);
    let col = timeline.world.get_id("c").expect("col track");
    let half = timeline
        .world
        .geometry(col)
        .layout_size_last()
        .expect("nested Col publishes a measured layout_size");
    assert_eq!(half, [150.0, 50.0]);
}

/// A dynamic Row must size each slot from the sampled size track, regardless
/// of whether the declaration used literals or a build-time expression.
#[test]
fn dynamic_row_reflows_literal_size_animation_with_measured_bounds() {
    use crate::timeline::SceneDimensions;

    let source = |width: &str| {
        format!(
            r#"
config {{ canvas_size: (640, 360) }}
let initial_width = 90
#0s
row: Row, size: (500, 180), at: (320, 180), gap: 12 {{
  a: Rect, size: ({width}, 120)
  b: Rect, size: (90, 120)
}}
a.size = (180, 60) [2s]
"#
        )
    };
    let dimensions = SceneDimensions {
        width: 640,
        height: 360,
    };

    let bounds = |timeline: &Timeline, label: &str, time_ms: u64| {
        let affine = timeline
            .actor_world_affine(label, time_ms, dimensions)
            .expect("actor transform");
        let coeffs = affine.as_coeffs();
        let id = timeline.world.get_id(label).expect("actor entity");
        let half = timeline.world.geometry(id).size.get(time_ms, [0.0, 0.0]);
        let center = [coeffs[4] as f32, coeffs[5] as f32];
        [
            [center[0] - half[0], center[0] + half[0]],
            [center[1] - half[1], center[1] + half[1]],
        ]
    };

    let horizontal_gap = |a: [[f32; 2]; 2], b: [[f32; 2]; 2]| b[0][0] - a[0][1];
    for initial_width in ["90", "initial_width"] {
        let timeline = build_output(&source(initial_width));
        let a0 = bounds(&timeline, "a", 0);
        let b0 = bounds(&timeline, "b", 0);
        let a2 = bounds(&timeline, "a", 2000);
        let b2 = bounds(&timeline, "b", 2000);

        assert!(
            (horizontal_gap(a0, b0) - 12.0).abs() < 0.1,
            "initial gap for {initial_width}: {}",
            horizontal_gap(a0, b0)
        );
        assert!(
            (horizontal_gap(a2, b2) - 12.0).abs() < 0.1,
            "animated gap for {initial_width}: {}",
            horizontal_gap(a2, b2)
        );
        assert!((a2[1][1] - a2[1][0] - 60.0).abs() < 0.1);
        assert!((b2[1][1] - b2[1][0] - 120.0).abs() < 0.1);
        assert!((a2[1][0] + a2[1][1] - b2[1][0] - b2[1][1]).abs() < 0.1);
    }
}

#[test]
fn mixed_container_size_seeds_fixed_literal_and_expression_axes() {
    let source = r#"
config { canvas_size: (640, 360) }
let W = 180
#0s
outer: Col, size: (420, 320), at: (320, 180), gap: 10 {
  fixed: Col, size: (240, auto), gap: 0 {
    fixed_child: Rect, size: (80, 40)
  }
  expression: Col, size: (W, auto), gap: 0 {
    expression_child: Rect, size: (70, 30)
  }
}
"#;
    let timeline = build_output(source);

    for (label, expected_width) in [("fixed", 240.0), ("expression", 180.0)] {
        let id = timeline.world.get_id(label).expect("column entity");
        let half_size = timeline
            .world
            .geometry(id)
            .layout_size_last()
            .expect("column measured layout size");
        assert!(
            (half_size[0] * 2.0 - expected_width).abs() < 0.1,
            "{label} column width should remain {expected_width}, got {}",
            half_size[0] * 2.0
        );
        let expected_height = if label == "fixed" { 40.0 } else { 30.0 };
        assert!(
            (half_size[1] * 2.0 - expected_height).abs() < 0.1,
            "{label} column auto height should measure {expected_height}, got {}",
            half_size[1] * 2.0
        );
    }
}

#[test]
fn fixed_width_grid_reflows_nested_wrapped_text_and_auto_height() {
    for width in [420.0f32, 840.0] {
        let source = format!(
            r#"
config {{ canvas_size: (1200, 900) }}
#0s
cards: Grid, size: ({width}, auto), cols: 2, gap: 18, padding: 12, at: (600, 420) {{
  first: Col, size: fill, padding: 12, gap: 8 {{
    first_body: Col, size: fill, gap: 4 {{
      chinese: Text, text: "嵌套网格中的文字应当根据最终单元格宽度换行，并把真实高度反馈给上层容器。", font_size: 18, transform: (1, 0.15, 0.25, 1, 4, -3)
      formula: Math, text: "x^2 + frac(a, b)", font_size: 18
      explicit: Text, text: "Keep the authored width", font_size: 18, text_max_width: 64
      empty: Text, text: "", font_size: 18
    }}
  }}
  second: Col, size: fill, padding: 12, gap: 8 {{
    second_body: Col, size: fill {{
      fallback: Text, text: "A deliberately long unbroken word Supercalifragilisticexpialidocious plus fallback glyphs ΩЖ漢字.", font_size: 18, font_family: "Animatix Missing Layout Test Font"
    }}
  }}
  next_first: Rect, size: (120, 12), color: red
  next_second: Rect, size: (120, 12), color: red
}}
"#
        );
        let report = build(&source);
        assert!(
            report.diagnostics.iter().all(|diagnostic| !diagnostic.is_error()),
            "Math/text compilation or layout build failed: {:?}",
            report.diagnostics
        );
        let timeline = report.output;
        let max_width = |label: &str| {
            let id = timeline.world.get_id(label).expect("text entity");
            timeline.world.text_or_default(id).text_max_width.get(0, 0.0)
        };
        let chinese_width = max_width("chinese");
        let fallback_width = max_width("fallback");
        let expected_cell_width = (width - 24.0 - 18.0) / 2.0 - 24.0;
        let extent = |label: &str| {
            let id = timeline.world.get_id(label).expect("layout entity");
            timeline.world.geometry(id).layout_size_last().unwrap_or([0.0, 0.0])
        };
        assert!(
            (chinese_width - expected_cell_width).abs() < 1.0,
            "width={width}: nested Chinese text should receive the final card content width {expected_cell_width}, got {chinese_width}; grid/card/body half extents: {:?}/{:?}/{:?}",
            extent("cards"),
            extent("first"),
            extent("first_body")
        );
        assert!(
            (fallback_width - expected_cell_width).abs() < 1.0,
            "width={width}: fallback-font text should receive the final card content width {expected_cell_width}, got {fallback_width}"
        );
        assert_eq!(max_width("explicit"), 64.0, "authored text width must stay fixed");

        let size = |label: &str| {
            let id = timeline.world.get_id(label).expect("layout entity");
            timeline.world.geometry(id).layout_size_last().expect("measured extent")
        };
        let body_size = size("first_body");
        let first_size = size("first");
        let second_size = size("second");
        let grid_size = size("cards");
        assert!(
            body_size[1] > 20.0,
            "wrapped nested body should have multiple lines: {body_size:?}"
        );
        let glyph_bounds = |label: &str| {
            let id = timeline.world.get_id(label).expect("text entity");
            let text = timeline.world.text_or_default(id);
            assert!(
                text.static_paths.is_none(),
                "recompiled '{label}' must not reuse the declaration's stale static glyph cache"
            );
            text.evaluate_paths(timeline.world.style(id), 0)
                .into_iter()
                .map(|path| path.path.bounding_box())
                .reduce(|bounds, path| bounds.union(path))
                .expect("recompiled text should contain drawable glyph paths")
        };
        let command_bounds = |label: &str| {
            let id = timeline.world.get_id(label).expect("text entity");
            timeline
                .world
                .text_or_default(id)
                .evaluate_paths(timeline.world.style(id), 0)
                .into_iter()
                .map(|path| path.bounds)
                .reduce(|bounds, path| bounds.union(path))
                .expect("text command should contain drawable glyph bounds")
        };
        let chinese_bounds = glyph_bounds("chinese");
        assert!(
            chinese_bounds.width() <= expected_cell_width as f64 + 1.0,
            "rendered CJK glyph paths should fit the measured wrap width: {chinese_bounds:?}"
        );
        assert!(
            chinese_bounds.height() > 35.0,
            "rendered CJK glyph paths should occupy multiple lines: {chinese_bounds:?}"
        );
        let fallback_bounds = glyph_bounds("fallback");
        assert!(
            fallback_bounds.height() > 20.0,
            "fallback-font paths should have valid measured bounds: {fallback_bounds:?}"
        );
        let overflow_warning = report.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == crate::diagnostics::DiagnosticCode::LayoutSizeFallback
                && diagnostic.location.subject.as_deref() == Some("fallback")
                && diagnostic.message.contains("unbreakable content")
        });
        let actual_glyph_overflow = fallback_bounds.width() > expected_cell_width as f64 + 0.5;
        assert_eq!(
            overflow_warning,
            actual_glyph_overflow,
            "long-word overflow warning should match measured glyph bounds (width={} vs cell={expected_cell_width}): {:?}",
            fallback_bounds.width(),
            report.diagnostics
        );
        assert!(glyph_bounds("formula").height() > 0.0, "Math formula should compile to paths");

        let text_id = timeline.world.get_id("chinese").expect("CJK text entity");
        assert_eq!(timeline.world.local_bounds(text_id), None);
        timeline.evaluate_with_debug(
            0.0,
            crate::timeline::SceneDimensions {
                width: 1200,
                height: 900,
            },
            crate::timeline::DebugRenderOptions {
                compute_hit_regions: true,
                ..Default::default()
            },
            &mut None,
        );
        let local_bounds = command_bounds("chinese");
        let world_transform = timeline
            .actor_world_affine(
                "chinese",
                0,
                crate::timeline::SceneDimensions {
                    width: 1200,
                    height: 900,
                },
            )
            .expect("CJK actor world transform")
            * kurbo::Affine::new([1.0, 0.15, 0.25, 1.0, 4.0, -3.0]);
        let expected_world_bounds =
            crate::timeline::scene_eval::transform_rect_bbox(&world_transform, local_bounds);
        let precise_bounds = timeline
            .precise_bounds_for("chinese")
            .expect("frame evaluation records precise text bounds");
        let hit_bounds = timeline
            .hit_regions()
            .into_iter()
            .find(|(label, _)| label == "chinese")
            .map(|(_, bounds)| bounds)
            .expect("frame evaluation records a CJK hit region");
        let rects_match = |actual: kurbo::Rect, expected: kurbo::Rect| {
            (actual.x0 - expected.x0).abs() < 0.1
                && (actual.y0 - expected.y0).abs() < 0.1
                && (actual.x1 - expected.x1).abs() < 0.1
                && (actual.y1 - expected.y1).abs() < 0.1
        };
        assert!(
            rects_match(precise_bounds, expected_world_bounds),
            "precise bounds should follow transformed wrapped glyph paths: actual={precise_bounds:?}, expected={expected_world_bounds:?}"
        );
        assert!(
            rects_match(hit_bounds, expected_world_bounds),
            "hit region should follow transformed wrapped glyph paths: actual={hit_bounds:?}, expected={expected_world_bounds:?}"
        );
        assert!(first_size[1] * 2.0 >= body_size[1] * 2.0 + 20.0);
        assert!(
            grid_size[1] * 2.0 >= first_size[1].max(second_size[1]) * 2.0,
            "Grid auto height should include both reflowed cards: grid={grid_size:?}, cards={first_size:?}/{second_size:?}"
        );

        let first_id = timeline.world.get_id("first").expect("first card");
        let next_id = timeline.world.get_id("next_first").expect("next row");
        let first_y = timeline.world.geometry(first_id).position.last([0.0, 0.0])[1];
        let next_y = timeline.world.geometry(next_id).position.last([0.0, 0.0])[1];
        let next_half_height = size("next_first")[1];
        let physical_gap = (next_y - first_y).abs() - first_size[1] - next_half_height;
        assert!(
            physical_gap >= 18.0 - 0.5,
            "the following grid row should preserve the 18px gap: first_y={first_y}, next_y={next_y}, actual_gap={physical_gap}, first_half_height={}, next_half_height={next_half_height}",
            first_size[1],
        );
    }
}

#[test]
fn propagated_width_reports_an_unbreakable_glyph_without_shrinking_the_font() {
    let report = build(
        "#0s\ncolumn: Col, size: (1, auto) {\n\
         wide: Text, text: \"W\", font_size: 200\n}",
    );
    assert!(
        report.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == crate::diagnostics::DiagnosticCode::LayoutSizeFallback
                && diagnostic.location.subject.as_deref() == Some("wide")
                && diagnostic.message.contains("unbreakable content")
        }),
        "impossible width must produce a layout diagnostic: {:?}",
        report.diagnostics
    );
    let id = report.output.get_entity_id("wide").unwrap();
    assert_eq!(report.output.world().text_or_default(id).font_size.get(0, 0.0), 200.0);
}

#[test]
fn dynamic_col_grid_reflow_uses_sampled_sizes_without_scaling_slots() {
    use crate::timeline::SceneDimensions;

    let dimensions = SceneDimensions {
        width: 640,
        height: 360,
    };
    let center = |timeline: &Timeline, label: &str, time_ms| {
        let affine = timeline
            .actor_world_affine(label, time_ms, dimensions)
            .expect("actor transform");
        let coeffs = affine.as_coeffs();
        [coeffs[4] as f32, coeffs[5] as f32]
    };

    for (container, positioning_axis) in [("Col", 1), ("Grid", 0)] {
        let container_props = if container == "Grid" { "cols: 2, " } else { "" };
        let source = format!(
            r#"
config {{ canvas_size: (640, 360) }}
#0s
layout: {container}, {container_props}size: (400, 280), at: (320, 180), gap: 12 {{
  a: Rect, size: (90, 90), scale: 2
  b: Rect, size: (90, 90)
}}
a.size = (180, 60) [2s]
"#
        );
        let timeline = build_output(&source);
        let a0 = center(&timeline, "a", 0);
        let b0 = center(&timeline, "b", 0);
        let a2 = center(&timeline, "a", 2000);
        let b2 = center(&timeline, "b", 2000);
        let separation =
            |a: [f32; 2], b: [f32; 2]| (b[positioning_axis] - a[positioning_axis]).abs();

        let initial_expected = 45.0 + 12.0 + 45.0;
        let animated_expected = if container == "Col" {
            30.0 + 12.0 + 45.0
        } else {
            90.0 + 12.0 + 45.0
        };
        assert!(
            (separation(a0, b0) - initial_expected).abs() < 0.1,
            "{container} initial slot distance: {}",
            separation(a0, b0)
        );
        assert!(
            (separation(a2, b2) - animated_expected).abs() < 0.1,
            "{container} animated slot distance: {}",
            separation(a2, b2)
        );

        let a_id = timeline.world.get_id("a").expect("scaled child");
        let a_affine = timeline
            .actor_world_affine("a", 2000, dimensions)
            .expect("scaled actor transform");
        assert!(
            (a_affine.as_coeffs()[0].abs() - 2.0).abs() < 0.01,
            "the scale should remain a visual transform"
        );
        assert_eq!(
            timeline
                .world
                .geometry(a_id)
                .layout_size_get(2000)
                .expect("sampled layout size"),
            [90.0, 30.0],
            "scale must not change the layout size track"
        );
    }
}

#[test]
fn per_container_dynamic_layout_skips_static_containers_and_preserves_fixed_actor_points() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
static_row: Row, at: (160, 120), gap: 10 {
    s1: Rect, size: (40, 30), fill: #3b82f6
    s2: Rect, size: (40, 30), fill: #22c55e
}
dyn_row: Row, at: (460, 120), gap: 10 {
    d1: Rect, size: (40, 30), fill: #f97316
    d2: Rect, size: (40, 30), fill: #eab308
}
link: Line, from: s1.right, to: s2.left, stroke: #ffffff

#1s
d1.size = (120, 30) [0.5s]
"#;
    let timeline = build_timeline(source);
    let static_row = timeline.get_entity_id("static_row").unwrap();
    let dyn_row = timeline.get_entity_id("dyn_row").unwrap();
    let s1 = timeline.get_entity_id("s1").unwrap();
    let d1 = timeline.get_entity_id("d1").unwrap();

    assert!(!timeline.is_dynamic_layout_container(static_row));
    assert!(timeline.is_dynamic_layout_container(dyn_row));
    assert!(!timeline.has_dynamic_layout_ancestor(s1));
    assert!(timeline.has_dynamic_layout_ancestor(d1));

    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    timeline.evaluate_with_debug(0.0, dims, Default::default(), &mut None);
    timeline.evaluate_with_debug(1.5, dims, Default::default(), &mut None);

    // Static row never hits the dynamic layout engine during frame eval.
    assert!(timeline.layout_engine.cache.borrow().get(&static_row).is_none());
    assert!(timeline.layout_engine.cache.borrow().get(&dyn_row).is_some());
    // Static actors retain fixed_actor_points folding while dynamic containers reflow.
    assert!(
        timeline
            .eval_caches
            .fixed_actor_points
            .borrow()
            .get(&(s1, crate::timeline::ActorPoint::named("right").unwrap()))
            .is_some_and(Option::is_some),
        "static actor inside a static Row should fold into fixed_actor_points"
    );
}

#[test]
fn dynamic_row_reflows_counter_digit_growth_without_overlap() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
hud: Row, at: (320, 180), gap: 12 {
    cnt: Counter, value: 0, font_size: 36, color: #ffffff
    unit: Text, text: "ms", font_size: 36, color: #94a3b8
}

#1s
cnt.value = 1000 [0.5s]
"#;
    let timeline = build_timeline(source);
    let hud = timeline.get_entity_id("hud").unwrap();
    assert!(timeline.is_dynamic_layout_container(hud));

    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    timeline.evaluate_with_debug(0.0, dims, Default::default(), &mut None);
    let cnt_0 = timeline.precise_bounds_for("cnt").expect("cnt bounds at t=0");
    let unit_0 = timeline.precise_bounds_for("unit").expect("unit bounds at t=0");
    assert!(
        unit_0.x0 >= cnt_0.x1 - 1.0,
        "unit should sit to the right of cnt at t=0: cnt={cnt_0:?} unit={unit_0:?}"
    );

    timeline.evaluate_with_debug(1.5, dims, Default::default(), &mut None);
    let cnt_1 = timeline.precise_bounds_for("cnt").expect("cnt bounds at t=1.5");
    let unit_1 = timeline.precise_bounds_for("unit").expect("unit bounds at t=1.5");
    assert!(
        cnt_1.width() > cnt_0.width() + 20.0,
        "4-digit counter should be wider than 1-digit: w0={} w1={}",
        cnt_0.width(),
        cnt_1.width()
    );
    assert!(
        unit_1.x0 >= cnt_1.x1 - 1.0,
        "unit should reflow right without overlapping wider counter: cnt={cnt_1:?} unit={unit_1:?}"
    );
    assert!(
        unit_1.center().x > unit_0.center().x + 10.0,
        "unit center should shift right as counter grows: x0={} x1={}",
        unit_0.center().x,
        unit_1.center().x
    );
}

#[test]
fn dynamic_row_reflows_always_text_and_counter_overrides() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
hud: Row, at: (320, 180), gap: 14 {
    badge: Text, text: "A", font_size: 32, color: #ffffff
    tag: Rect, size: (30, 30), fill: #38bdf8
}
always {
    badge.text = if t < 0.5 { "A" } else { "LONG LABEL TEXT" }
}
"#;
    let timeline = build_timeline(source);
    let hud = timeline.get_entity_id("hud").unwrap();
    assert!(timeline.is_dynamic_layout_container(hud));

    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    timeline.evaluate_with_debug(0.1, dims, Default::default(), &mut None);
    let badge_short = timeline.precise_bounds_for("badge").expect("badge short bounds");
    let tag_short = timeline.precise_bounds_for("tag").expect("tag short bounds");

    timeline.evaluate_with_debug(0.8, dims, Default::default(), &mut None);
    let badge_long = timeline.precise_bounds_for("badge").expect("badge long bounds");
    let tag_long = timeline.precise_bounds_for("tag").expect("tag long bounds");

    assert!(
        badge_long.width() > badge_short.width() + 60.0,
        "always text override should widen badge: short={} long={}",
        badge_short.width(),
        badge_long.width()
    );
    assert!(
        tag_long.x0 >= badge_long.x1 - 1.0,
        "tag should reflow right of widened badge: badge={badge_long:?} tag={tag_long:?}"
    );
    assert!(
        tag_long.center().x > tag_short.center().x + 25.0,
        "tag center should shift right on always text growth: x0={} x1={}",
        tag_short.center().x,
        tag_long.center().x
    );
}

#[test]
fn counter_half_size_matches_render_counter_columns_exact() {
    let font_ctx = crate::renderer::text::FontContext::new();
    let prebaked = crate::primitives::counter::prebake_counter(
        crate::renderer::text::DEFAULT_FONT_FAMILY,
        36.0,
        400.0,
        "normal",
        1.2,
        [1.0, 1.0, 1.0, 1.0],
        0.0,
        2,
        true,
        "$",
        " USD",
        &font_ctx,
    )
    .expect("prebake counter");

    for &(value, decimals, use_comma, roll) in &[
        (0.0_f32, 0_u32, false, true),
        (9.5, 0, false, true),
        (10.0, 0, false, false),
        (999.0, 2, true, true),
        (1000.0, 2, true, false),
        (-12345.67, 2, true, true),
    ] {
        let (_, clip) = crate::primitives::counter::render_counter_columns_with_options(
            &prebaked.data,
            value,
            decimals,
            use_comma,
            roll,
            None,
            None,
        );
        let fast = crate::primitives::counter::counter_half_size(
            &prebaked.data,
            value,
            decimals,
            use_comma,
            roll,
            None,
            None,
        );
        assert!(
            ((clip.width() as f32 * 0.5) - fast[0]).abs() < 1e-3,
            "width mismatch for value={value}: clip={} fast={}",
            clip.width() * 0.5,
            fast[0]
        );
        assert!(
            ((clip.height() as f32 * 0.5) - fast[1]).abs() < 1e-3,
            "height mismatch for value={value}: clip={} fast={}",
            clip.height() * 0.5,
            fast[1]
        );
    }
}

#[test]
fn dynamic_container_backdrop_grows_with_auto_axis_reflow() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
panel: Col, at: (320, 180), size: (220, auto), padding: 16, gap: 10,
    backdrop: true, backdrop_color: #1e293b {
    a: Rect, size: (120, 40), fill: #38bdf8
    b: Rect, size: (120, 40), fill: #f59e0b
}
#1s
a.size = (120, 120) [0.5s]
"#;
    let timeline = build_timeline(source);
    let panel = timeline.get_entity_id("panel").unwrap();
    assert!(timeline.is_dynamic_layout_container(panel));

    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    timeline.evaluate_with_debug(0.0, dims, Default::default(), &mut None);
    let bounds_t0 = timeline.precise_bounds_for("panel").expect("panel t=0 bounds");

    timeline.evaluate_with_debug(1.5, dims, Default::default(), &mut None);
    let bounds_t1 = timeline.precise_bounds_for("panel").expect("panel t=1.5 bounds");

    assert!(
        (bounds_t0.width() - 220.0).abs() < 1.5 && (bounds_t1.width() - 220.0).abs() < 1.5,
        "fixed width should stay 220: t0={} t1={}",
        bounds_t0.width(),
        bounds_t1.width()
    );
    assert!(
        bounds_t1.height() > bounds_t0.height() + 70.0,
        "auto-height backdrop should grow when child grows by 80px: t0={} t1={}",
        bounds_t0.height(),
        bounds_t1.height()
    );
}

#[test]
fn always_color_only_override_keeps_container_static() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
row: Row, at: (320, 180), gap: 12 {
    a: Rect, size: (60, 40), fill: #38bdf8
    b: Rect, size: (60, 40), fill: #f59e0b
}
always {
    a.color = #ef4444
    b.opacity = 0.5 + 0.5 * sin(t)
}
"#;
    let timeline = build_timeline(source);
    let row = timeline.get_entity_id("row").unwrap();
    assert!(
        !timeline.is_dynamic_layout_container(row),
        "color/opacity-only always writes must not mark Row as dynamic layout"
    );
    assert!(
        !timeline.has_any_dynamic_layout_container(),
        "timeline with only color/opacity always writes should have no dynamic layout containers"
    );
}

#[test]
fn always_size_and_text_override_marks_container_dynamic() {
    let source = r#"
config { canvas_size: (640, 360) }
#0s
row: Row, at: (320, 180), gap: 16 {
    a: Rect, size: (60, 40), fill: #38bdf8
    b: Rect, size: (60, 40), fill: #f59e0b
}
always {
    a.size = (60 + t * 80, 40)
}
"#;
    let timeline = build_timeline(source);
    let row = timeline.get_entity_id("row").unwrap();
    assert!(timeline.is_dynamic_layout_container(row));
    assert!(timeline.has_any_dynamic_layout_container());

    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    timeline.evaluate_with_debug(0.0, dims, Default::default(), &mut None);
    let b_t0 = timeline.precise_bounds_for("b").expect("b at t=0");

    timeline.evaluate_with_debug(1.0, dims, Default::default(), &mut None);
    let b_t1 = timeline.precise_bounds_for("b").expect("b at t=1");

    assert!(
        b_t1.center().x > b_t0.center().x + 30.0,
        "sibling b should shift right as always expands a.size: t0={} t1={}",
        b_t0.center().x,
        b_t1.center().x
    );
}

#[test]
fn direct_linear_fast_path_matches_taffy_parity() {
    use crate::timeline::layout::ChildExtent;
    use crate::timeline::taffy_layout::{SizeConstraints, compute_taffy_linear_layout_with_specs};

    let children = vec![
        ChildExtent {
            half_size: [40.0, 20.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
        ChildExtent {
            half_size: [65.0, 35.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
        ChildExtent {
            half_size: [25.0, 15.0],
            placement_mode: PlacementMode::LayoutManaged,
        },
    ];
    let baselines = [12.0_f32, 26.0, 9.0];
    let force_taffy = vec![
        SizeConstraints {
            min_width: Some(0.0),
            max_width: None,
            min_height: None,
            max_height: None,
        };
        children.len()
    ];

    for layout_type in [LayoutType::Row, LayoutType::Col] {
        for align in ["start", "center", "end"] {
            for (v_align, bl) in [("center", &[][..]), ("baseline", &baselines[..])] {
                for cross_size in [None, Some(140.0)] {
                    let padding = [10.0, 14.0, 18.0, 6.0];
                    let gap = [12.0, 8.0];
                    let fast = compute_taffy_linear_layout_with_specs(
                        &children,
                        layout_type,
                        gap,
                        padding,
                        align,
                        bl,
                        v_align,
                        &[],
                        &[],
                        [0.0, 0.0],
                        cross_size,
                    );
                    let ref_taffy = compute_taffy_linear_layout_with_specs(
                        &children,
                        layout_type,
                        gap,
                        padding,
                        align,
                        bl,
                        v_align,
                        &[],
                        &force_taffy,
                        [0.0, 0.0],
                        cross_size,
                    );
                    assert!(
                        (fast.container_size[0] - ref_taffy.container_size[0]).abs() < 1e-3
                            && (fast.container_size[1] - ref_taffy.container_size[1]).abs() < 1e-3,
                        "container_size mismatch ({layout_type:?}, {align}, {v_align}, {cross_size:?}): fast={:?} taffy={:?}",
                        fast.container_size,
                        ref_taffy.container_size
                    );
                    for (i, (f, t)) in
                        fast.positions.iter().zip(ref_taffy.positions.iter()).enumerate()
                    {
                        assert!(
                            (f.position[0] - t.position[0]).abs() < 1e-3
                                && (f.position[1] - t.position[1]).abs() < 1e-3
                                && (f.size[0] - t.size[0]).abs() < 1e-3
                                && (f.size[1] - t.size[1]).abs() < 1e-3,
                            "child {i} mismatch ({layout_type:?}, {align}, {v_align}, {cross_size:?}): fast={f:?} taffy={t:?}"
                        );
                    }
                }
            }
        }
    }
}
