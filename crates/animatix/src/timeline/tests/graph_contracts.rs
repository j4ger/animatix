//! Runtime contract checks for Graph's boolean grid and tick flags.

use std::path::Path;

use animatix_syntax::module::ModuleGraph;

use super::support::{baked_paths, build};
use crate::timeline::Timeline;

fn path_stroke_widths(timeline: &Timeline, label: &str) -> Vec<f64> {
    baked_paths(timeline, label)
        .iter()
        .filter_map(|path| path.stroke.map(|(_, width)| width as f64))
        .collect()
}

fn has_width(widths: &[f64], expected: f64) -> bool {
    widths.iter().any(|width| (*width - expected).abs() < 1e-6)
}

#[test]
fn graph_boolean_variables_and_component_params_reach_runtime_paths() {
    let source = r#"
let enabled = true
pub component AxisGraph(draw: Bool) {
  graph: Graph, size: (300, 240), x_domain: (-2, 2), y_domain: (-2, 2),
    grid: draw, ticks: draw
}

from_variable: Graph, size: (300, 240), x_domain: (-2, 2), y_domain: (-2, 2),
  grid: enabled, ticks: enabled
from_component: AxisGraph, draw: true
disabled: AxisGraph, draw: false
"#;
    let mut modules = ModuleGraph::new();
    let mut program = modules
        .load_program_with_source(Path::new("virtual:///graph_flags.amx"), Some(source))
        .expect("load Graph flag source");
    let diagnostics = program.typecheck();
    assert!(
        diagnostics.iter().all(|diagnostic| !diagnostic.is_error()),
        "component argument diagnostics: {diagnostics:?}"
    );
    let expanded = program.expand_components().expect("component expansion");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    let timeline = report.output;

    for label in ["from_variable", "from_component.graph"] {
        let widths = path_stroke_widths(&timeline, label);
        assert!(has_width(&widths, 1.0), "{label} should render grid paths: {widths:?}");
        assert!(has_width(&widths, 1.5), "{label} should render tick paths: {widths:?}");
    }
    let disabled_widths = path_stroke_widths(&timeline, "disabled.graph");
    assert!(
        !has_width(&disabled_widths, 1.0),
        "false must suppress grid paths: {disabled_widths:?}"
    );
    assert!(
        !has_width(&disabled_widths, 1.5),
        "false must suppress tick paths: {disabled_widths:?}"
    );
    assert!(has_width(&disabled_widths, 2.0), "axes remain visible: {disabled_widths:?}");
}

#[test]
fn number_plane_grid_is_independent_of_graph_grid_and_ticks_flags() {
    let source = r#"
plain: NumberPlane, size: (200, 160), x_domain: (-5, 5), y_domain: (-4, 4),
  x_range: (-5, 5, 1), y_range: (-4, 4, 1)
explicit: NumberPlane, size: (200, 160), x_domain: (-5, 5), y_domain: (-4, 4),
  x_range: (-5, 5, 1), y_range: (-4, 4, 1), grid: false, ticks: false
"#;
    let report = build(source);
    let plain = baked_paths(&report.output, "plain");
    let explicit = baked_paths(&report.output, "explicit");
    let encode = |paths: &[crate::timeline::VelloPath]| {
        paths
            .iter()
            .map(|path| (path.path.elements().to_vec(), path.stroke.map(|(_, width)| width)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        encode(&plain),
        encode(&explicit),
        "NumberPlane draws from x_range/y_range and does not consume Graph-only flags"
    );
}

fn nested_graph_entrance_fixture() -> Timeline {
    let source = r#"
config { canvas_size: (1280, 720), duration: 5 }
pub component PlotCard() {
    graph: Graph, size: (400, 300), x_domain: (-pi, pi), y_domain: (-2, 2) {
        curve: PlotCurve, kind: cartesian, func: (x) => sin(x), stroke_width: 4
        hidden: PlotCurve, kind: cartesian, func: (x) => cos(x), stroke_width: 4, opacity: 0
    }
}
pub component Pane() {
    root: Group, at: (0, 0), opacity: 1 {
        card: PlotCard, at: (320, 240)
    }
}
live: Pane
idle: Pane
#1s
fade_in(target: live.card, duration: 1s)
#3s
fade_in(target: live.card.hidden, duration: 1s)
"#;
    let mut modules = ModuleGraph::new();
    let mut program = modules
        .load_program_with_source(Path::new("virtual:///nested_graph_entrance.amx"), Some(source))
        .expect("load nested Graph entrance fixture");
    let type_diagnostics = program.typecheck();
    assert!(type_diagnostics.iter().all(|d| !d.is_error()), "{type_diagnostics:?}");
    let expanded = program.expand_components().expect("component expansion");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    for label in [
        "live.card",
        "live.card.curve",
        "live.card.hidden",
        "idle.card",
        "idle.card.curve",
        "idle.card.hidden",
    ] {
        assert!(report.output.world.get_id(label).is_some(), "missing {label}");
    }
    report.output
}

#[test]
fn nested_component_graph_entrance_preserves_authored_hidden_child_across_seek_and_cache() {
    let timeline = nested_graph_entrance_fixture();
    let dimensions = crate::timeline::SceneDimensions {
        width: 1280,
        height: 720,
    };
    // Repeat frames for cache hits, seek backwards after the first entrance,
    // then repeat after the explicitly hidden child gets its own entrance.
    for time in [
        0.0, 1.0, 1.5, 2.0, 2.0, 0.0, 2.0, 3.0, 3.5, 4.0, 4.0, 0.0, 4.0,
    ] {
        let mut filter_backend = None;
        let program = timeline.evaluate_program_with_debug(
            time,
            dimensions,
            crate::timeline::DebugRenderOptions::default(),
            &mut filter_backend,
        );
        assert!(program.diagnostics.iter().all(|d| !d.is_error()), "{:?}", program.diagnostics);
        for label in ["live.card.graph", "live.card.curve", "live.card.hidden"] {
            let start = if label.ends_with(".hidden") { 3.0 } else { 1.0 };
            let items: Vec<_> = program.items.iter().filter(|item| item.label == label).collect();
            if time <= start {
                assert!(
                    items.iter().all(|item| item.opacity == 0.0 || item.commands.is_empty()),
                    "{label} leaked before its entrance at {time}s"
                );
            } else {
                assert!(!items.is_empty(), "{label} missing after entrance at {time}s");
                assert!(items.iter().any(|item| !item.commands.is_empty()), "{label} has no draws");
                assert!(items.iter().all(|item| item.opacity > 0.0), "{label} still hidden");
                if time < start + 1.0 {
                    assert!(items.iter().all(|item| item.opacity < 1.0), "{label} skipped fade");
                } else {
                    assert!(items.iter().all(|item| (item.opacity - 1.0).abs() < 1e-6));
                }
                let bounds = program.precise_bounds.get(label).expect("visible actor bounds");
                assert!(bounds.width() > 0.0 && bounds.height() > 0.0, "{label}: {bounds:?}");
                assert_eq!(
                    timeline.precise_bounds_for(label),
                    Some(*bounds),
                    "{label} cache bounds"
                );
            }
        }
        for label in ["idle.card.graph", "idle.card.curve", "idle.card.hidden"] {
            assert!(
                program
                    .items
                    .iter()
                    .filter(|item| item.label == label)
                    .all(|item| item.opacity == 0.0 || item.commands.is_empty()),
                "entrance leaked to the other component instance: {label} at {time}s"
            );
        }
    }
}

#[test]
fn graph_origin_zero_tick_labels_avoid_axis_and_neighbor_collisions_in_precise_bounds() {
    use kurbo::Rect;

    use crate::timeline::TrackAccessor;

    let dimensions = crate::timeline::SceneDimensions {
        width: 800,
        height: 600,
    };

    let evaluate = |source: &str| {
        let report = build(source);
        assert!(
            report.diagnostics.iter().all(|d| !d.is_error()),
            "diagnostics: {:?}",
            report.diagnostics
        );
        let timeline = report.output;
        let program = timeline.evaluate_program_with_debug(
            0.0,
            dimensions,
            crate::timeline::DebugRenderOptions::default(),
            &mut None,
        );
        (timeline, program)
    };

    let tick_text = |timeline: &Timeline, label: &str| -> String {
        let id = timeline.world.get_id(label).expect("tick entity");
        timeline.world.text_or_default(id).text_content.get(0, String::new())
    };

    let rects_overlap = |a: Rect, b: Rect| a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0;

    // 1. Centered (-5, 5) x (-5, 5) default style: suppress duplicate Y "0",
    //    shift X "0" clear of Y-axis stroke band (axis_x +/- 2.5) and neighbors.
    let (timeline, program) = evaluate(
        r#"
config { canvas_size: (800, 600) }
g: Graph, at: (400, 300), size: (400, 300), x_domain: (-5, 5), y_domain: (-5, 5),
  ticks: true, tick_labels: "both", opacity: 1
"#,
    );
    let x_labels: Vec<(String, String, Rect)> = program
        .precise_bounds
        .iter()
        .filter(|(label, _)| label.starts_with("g_tick_x_"))
        .map(|(label, &rect)| (label.clone(), tick_text(&timeline, label), rect))
        .collect();
    let y_labels: Vec<(String, String, Rect)> = program
        .precise_bounds
        .iter()
        .filter(|(label, _)| label.starts_with("g_tick_y_"))
        .map(|(label, &rect)| (label.clone(), tick_text(&timeline, label), rect))
        .collect();

    assert!(
        y_labels.iter().all(|(_, text, _)| text != "0"),
        "duplicate Y-axis '0' must be suppressed when axes cross inside: {y_labels:?}"
    );
    let (_, _, x_zero) = x_labels
        .iter()
        .find(|(_, text, _)| text == "0")
        .expect("centered Graph should keep shifted X-axis '0'");
    let y_axis_band = Rect::new(400.0 - 2.5, 150.0, 400.0 + 2.5, 450.0);
    let x_axis_band = Rect::new(200.0, 300.0 - 2.5, 600.0, 300.0 + 2.5);
    assert!(
        !rects_overlap(*x_zero, y_axis_band),
        "X-axis '0' {x_zero:?} must clear Y-axis stroke band {y_axis_band:?}"
    );
    assert!(
        !rects_overlap(*x_zero, x_axis_band),
        "X-axis '0' {x_zero:?} must clear X-axis stroke band {x_axis_band:?}"
    );
    for (label, text, rect) in x_labels.iter().chain(y_labels.iter()) {
        if text != "0" {
            assert!(
                !rects_overlap(*x_zero, *rect),
                "X-axis '0' {x_zero:?} overlapped neighbor {label} ('{text}') {rect:?}"
            );
        }
    }

    // 2. Centered (-5, 5) x (-5, 5) under style: "math-explainer".
    let (timeline, program) = evaluate(
        r#"
config { canvas_size: (800, 600), theme: "paper", style: "math-explainer" }
g: Graph, at: (400, 300), size: (460, 300), x_domain: (-5, 5), y_domain: (-5, 5), opacity: 1
"#,
    );
    let x_labels: Vec<(String, String, Rect)> = program
        .precise_bounds
        .iter()
        .filter(|(label, _)| label.starts_with("g_tick_x_"))
        .map(|(label, &rect)| (label.clone(), tick_text(&timeline, label), rect))
        .collect();
    let (_, _, math_x_zero) = x_labels
        .iter()
        .find(|(_, text, _)| text == "0")
        .expect("math-explainer centered Graph should keep shifted X-axis '0'");
    let math_y_axis_band = Rect::new(400.0 - 2.5, 150.0, 400.0 + 2.5, 450.0);
    assert!(
        !rects_overlap(*math_x_zero, math_y_axis_band),
        "math-explainer X-axis '0' {math_x_zero:?} must clear Y-axis stroke band {math_y_axis_band:?}"
    );
    for (label, text, rect) in &x_labels {
        if text != "0" {
            assert!(
                !rects_overlap(*math_x_zero, *rect),
                "math-explainer X-axis '0' {math_x_zero:?} overlapped {label} ('{text}') {rect:?}"
            );
        }
    }

    // 3. Corner axes (0, 10) x (0, 10): preserve both naturally disjoint "0" labels.
    let (timeline, program) = evaluate(
        r#"
config { canvas_size: (800, 600) }
g: Graph, at: (400, 300), size: (400, 300), x_domain: (0, 10), y_domain: (0, 10),
  ticks: true, tick_labels: "both", opacity: 1
"#,
    );
    let corner_x_zero = program
        .precise_bounds
        .iter()
        .filter(|(label, _)| label.starts_with("g_tick_x_"))
        .find(|(label, _)| tick_text(&timeline, label) == "0")
        .map(|(_, &rect)| rect)
        .expect("corner Graph should preserve X-axis '0'");
    let corner_y_zero = program
        .precise_bounds
        .iter()
        .filter(|(label, _)| label.starts_with("g_tick_y_"))
        .find(|(label, _)| tick_text(&timeline, label) == "0")
        .map(|(_, &rect)| rect)
        .expect("corner Graph should preserve Y-axis '0'");
    let corner_y_axis_band = Rect::new(200.0 - 2.5, 150.0, 200.0 + 2.5, 450.0);
    let corner_x_axis_band = Rect::new(200.0, 450.0 - 2.5, 600.0, 450.0 + 2.5);
    assert!(
        !rects_overlap(corner_x_zero, corner_y_zero),
        "corner X '0' {corner_x_zero:?} and Y '0' {corner_y_zero:?} must be disjoint"
    );
    assert!(
        !rects_overlap(corner_x_zero, corner_x_axis_band)
            && !rects_overlap(corner_x_zero, corner_y_axis_band),
        "corner X '0' {corner_x_zero:?} must clear both axis bands"
    );
    assert!(
        !rects_overlap(corner_y_zero, corner_x_axis_band)
            && !rects_overlap(corner_y_zero, corner_y_axis_band),
        "corner Y '0' {corner_y_zero:?} must clear both axis bands"
    );
}

#[test]
fn paper_theme_graph_uses_proportional_tick_size_and_labels_symmetric_y_domain() {
    let source = r#"
config { theme: "paper", appearance: light, canvas: (1280, 720) }
#0s
wave_graph: Graph, at: (892, 372), size: (560, 300),
  x_domain: (0, 6.283), y_domain: (-1.45, 1.45),
  grid: true, ticks: true {
  synth_wave: PlotCurve, func: x => sin(x), stroke: theme.color.accent, stroke_width: 3.5
}
"#;
    let report = build(source);
    crate::timeline::tests::support::assert_clean(&report);
    let timeline = report.output;
    let x_labels: Vec<_> = timeline
        .world
        .views()
        .filter(|e| e.label().starts_with("wave_graph_tick_x_"))
        .collect();
    let y_labels: Vec<_> = timeline
        .world
        .views()
        .filter(|e| e.label().starts_with("wave_graph_tick_y_"))
        .collect();
    assert!(!x_labels.is_empty(), "expected X-axis tick labels");
    assert!(
        y_labels.len() >= 2,
        "symmetric y_domain (-1.45, 1.45) must emit non-zero Y-axis tick labels, got {}",
        y_labels.len()
    );
    for entity in x_labels.iter().chain(y_labels.iter()) {
        let size = timeline
            .world
            .text(entity.id())
            .unwrap()
            .font_size
            .as_ref()
            .unwrap()
            .evaluate(0);
        assert!(
            (12.0..=18.0).contains(&size),
            "paper theme tick label '{}' should use proportional sizing (12..=18px), got {size}",
            entity.label()
        );
    }
}

#[test]
fn graph_ticks_false_suppresses_auto_tick_labels_unless_explicit() {
    let source = r#"
g_auto: Graph, size: (320, 220), x_domain: (-4, 4), y_domain: (-2, 2), ticks: false
g_explicit: Graph, size: (320, 220), x_domain: (-4, 4), y_domain: (-2, 2), ticks: false, tick_labels: both
"#;
    let report = build(source);
    let auto_labels: Vec<_> = report
        .output
        .world
        .views()
        .filter(|e| e.label().starts_with("g_auto_tick_"))
        .collect();
    let explicit_labels: Vec<_> = report
        .output
        .world
        .views()
        .filter(|e| e.label().starts_with("g_explicit_tick_"))
        .collect();
    assert!(
        auto_labels.is_empty(),
        "ticks: false with auto tick_labels must not spawn tick labels, got {}",
        auto_labels.len()
    );
    assert!(
        !explicit_labels.is_empty(),
        "explicit tick_labels: both must still spawn tick labels when ticks: false"
    );
}
