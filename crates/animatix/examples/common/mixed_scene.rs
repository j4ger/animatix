//! Shared large mixed-scene fixture for storage/build measurements.
//!
//! Included with `#[path]` from `benches/storage.rs` (Criterion) and
//! `examples/ecs_alloc_driver.rs` (dhat), so the timed and allocation views
//! cover the exact same workload.
//!
//! The mix mirrors the corpus shape rather than one primitive: roughly 51%
//! shapes, 22% text, 10% container members (each container plus two children
//! counts as three actors), 5% plots (a `Graph` plus one `PlotCurve`), and 12%
//! rare annotation/data actors. Every actor gets a first declaration inside
//! `#0s`; a representative subset also writes a `#2s` keyframe so build work
//! includes plan/tier keyframe writes rather than declaration-only insertion.

// The bench target uses source/build/DIMS but not the frame helper, while the
// allocation driver uses all four; a single shared module cannot be selective.
#![allow(dead_code)] // see above: caller subsets differ between bench and driver

use animatix::timeline::{SceneDimensions, Timeline};

/// Scene canvas used by the bench and the allocation driver.
pub const DIMS: SceneDimensions = SceneDimensions {
    width: 1920,
    height: 1080,
};

/// Deterministic frame time helper (60 Hz, one second of distinct times).
pub fn frame_time(i: u64) -> f64 {
    (i % 60) as f64 / 60.0
}

/// Build deterministic AMX source with exactly `actor_count` actors.
pub fn source(actor_count: usize) -> String {
    let mut src = String::with_capacity(actor_count.saturating_mul(160));
    src.push_str("config { style: \"editorial\", theme: \"studio\" }\n\n#0s\n");

    // Percentages are of the actor budget; a container group spends 3 slots
    // (its own declaration plus two children), a plot spends 2 (Graph + curve).
    let text = actor_count * 22 / 100;
    let container_groups = actor_count * 10 / 300;
    let plots = actor_count * 5 / 200;
    let rare = actor_count * 12 / 100;
    let shapes = actor_count.saturating_sub(text + container_groups * 3 + plots * 2 + rare);

    let mut slot = 0usize;
    for i in 0..shapes {
        push_shape(&mut src, i, slot);
        slot += 1;
    }
    for i in 0..text {
        push_text(&mut src, i, slot);
        slot += 1;
    }
    for i in 0..container_groups {
        push_container(&mut src, i, slot);
        slot += 3;
    }
    for i in 0..plots {
        push_plot(&mut src, i, slot);
        slot += 2;
    }
    for i in 0..rare {
        push_rare(&mut src, i, slot);
        slot += 1;
    }

    push_animation(&mut src, shapes, text, container_groups, plots, rare);
    src
}

fn pos(slot: usize) -> (f64, f64) {
    let x = 110.0 + (slot % 10) as f64 * 172.0;
    let y = 96.0 + ((slot / 10) % 6) as f64 * 158.0;
    (x, y)
}

fn push_shape(src: &mut String, i: usize, slot: usize) {
    let (x, y) = pos(slot);
    match i % 5 {
        0 => src.push_str(&format!(
            "shape{i}: Rect, size: (60, 40), color: theme.color.accent, at: ({x:.0}, {y:.0})\n"
        )),
        1 => src.push_str(&format!(
            "shape{i}: Ellipse, size: (56, 56), color: theme.color.danger, at: ({x:.0}, {y:.0})\n"
        )),
        2 => src.push_str(&format!(
            "shape{i}: Line, from: (-30, 0), to: (30, 0), stroke: theme.color.info, stroke_width: 3, at: ({x:.0}, {y:.0})\n"
        )),
        3 => src.push_str(&format!(
            "shape{i}: Arrow, from: (-30, 0), to: (30, 0), stroke: theme.color.ink_secondary, stroke_width: 3, at: ({x:.0}, {y:.0})\n"
        )),
        _ => src.push_str(&format!(
            "shape{i}: Polygon, points: {{(-30, 20), (0, -30), (30, 20)}}, color: theme.color.warn, at: ({x:.0}, {y:.0})\n"
        )),
    }
}

fn push_text(src: &mut String, i: usize, slot: usize) {
    let (x, y) = pos(slot);
    match i % 3 {
        0 => src.push_str(&format!(
            "text{i}: Text, text: \"Section {i}: layout timing\", font_size: 24, color: theme.color.ink, at: ({x:.0}, {y:.0})\n"
        )),
        1 => src.push_str(&format!(
            "code{i}: Code, code: \"let step_{i} = state + {i};\", language: \"rust\", font_size: 20, color: theme.color.ink, at: ({x:.0}, {y:.0})\n"
        )),
        _ => {
            let n = i + 2;
            src.push_str(&format!(
                "math{i}: Math, text: \"sum_(k=1)^({n}) k = frac({n}({n}+1), 2)\", font_size: 28, color: theme.color.ink, at: ({x:.0}, {y:.0})\n"
            ));
        }
    }
}

fn push_container(src: &mut String, i: usize, slot: usize) {
    let (x, y) = pos(slot);
    match i % 4 {
        0 => src.push_str(&format!(
            "container{i}: Row, at: ({x:.0}, {y:.0}), gap: 8 {{\n  container{i}_a: Rect, size: (32, 24), color: theme.color.accent\n  container{i}_b: Rect, size: (32, 24), color: theme.color.danger\n}}\n"
        )),
        1 => src.push_str(&format!(
            "container{i}: Col, at: ({x:.0}, {y:.0}), gap: 8 {{\n  container{i}_a: Rect, size: (32, 24), color: theme.color.accent\n  container{i}_b: Rect, size: (32, 24), color: theme.color.danger\n}}\n"
        )),
        2 => src.push_str(&format!(
            "container{i}: Stack, at: ({x:.0}, {y:.0}) {{\n  container{i}_a: Rect, size: (32, 24), color: theme.color.accent\n  container{i}_b: Rect, size: (32, 24), color: theme.color.danger\n}}\n"
        )),
        _ => src.push_str(&format!(
            "container{i}: Group, at: ({x:.0}, {y:.0}) {{\n  container{i}_a: Rect, size: (32, 24), color: theme.color.accent, at: (0, 0)\n  container{i}_b: Rect, size: (32, 24), color: theme.color.danger, at: (44, 0)\n}}\n"
        )),
    }
}

fn push_plot(src: &mut String, i: usize, slot: usize) {
    let (x, y) = pos(slot);
    src.push_str(&format!(
        "plot{i}: Graph, at: ({x:.0}, {y:.0}), size: (320, 180), x_domain: (-3.14, 3.14), y_domain: (-2, 2), grid: true {{\n  plot{i}_curve: PlotCurve, kind: \"cartesian\", func: (x) => sin(x), stroke: theme.color.info, stroke_width: 2\n}}\n"
    ));
}

fn push_rare(src: &mut String, i: usize, slot: usize) {
    let (x, y) = pos(slot);
    match i % 6 {
        0 => src.push_str(&format!(
            "rare{i}: Callout, from: ({x:.0}, {y:.0}), to: ({:.0}, {:.0}), label: \"Note {i}\", stroke: theme.color.warn, stroke_width: 2\n",
            x + 84.0,
            y - 42.0
        )),
        1 => src.push_str(&format!(
            "rare{i}: Connector, from: ({x:.0}, {y:.0}), to: ({:.0}, {:.0}), routing: \"elbow\", arrow: true, stroke: theme.color.accent, stroke_width: 2\n",
            x + 120.0,
            y + 40.0
        )),
        2 => src.push_str(&format!(
            "rare{i}: BarChart, data: {{(\"a\", 1.0), (\"b\", 0.55), (\"c\", 0.3)}}, size: (220, 120), at: ({x:.0}, {y:.0}), bar_colors: {{theme.color.accent, theme.color.danger, theme.color.ink_secondary}}, show_axis: true, show_labels: true\n"
        )),
        3 => src.push_str(&format!(
            "rare{i}: Counter, value: {i}, suffix: \" fps\", font_size: 36, color: theme.color.ink, at: ({x:.0}, {y:.0})\n"
        )),
        4 => src.push_str(&format!(
            "rare{i}: NumberPlane, x_domain: (-6, 6), y_domain: (-6, 6), x_range: (-6, 6, 2), y_range: (-6, 6, 2), size: (220, 220), at: ({x:.0}, {y:.0}), stroke: #334155\n"
        )),
        _ => src.push_str(&format!(
            "rare{i}: Legend, at: ({x:.0}, {y:.0}), title: \"Series {i}\", swatch_size: 16, gap: 8, text_max_width: 240\n"
        )),
    }
}

/// A representative subset gets a second keyframe: shape geometry/colour,
/// text typography, a container move, plot layout width, and a counter value.
fn push_animation(
    src: &mut String,
    shapes: usize,
    text: usize,
    container_groups: usize,
    plots: usize,
    rare: usize,
) {
    if shapes == 0 {
        return;
    }
    src.push_str("\n#2s\n");
    let (x, y) = pos(11);
    src.push_str("  shape0.size = (80, 50)\n");
    src.push_str("  shape0.color = theme.color.info\n");
    src.push_str(&format!("  shape0.at = ({x:.0}, {y:.0})\n"));
    if shapes > 1 {
        let (x, y) = pos(12);
        src.push_str(&format!("  shape1.at = ({x:.0}, {y:.0})\n"));
    }
    if text > 0 {
        src.push_str("  text0.font_size = 30\n");
    }
    if container_groups > 0 {
        src.push_str("  container0.at = (240, 620)\n");
    }
    if plots > 0 {
        src.push_str("  plot0.max_item_width = 280\n");
        src.push_str("  plot0_curve.stroke_width = 3\n");
    }
    if let Some(counter) = (0..rare).find(|i| i % 6 == 3) {
        src.push_str(&format!("  rare{counter}.value = 42\n"));
    }
}

/// Parse and build [`source`], panicking with printed diagnostics if the
/// fixture regresses into a parse or build error.
pub fn build(actor_count: usize) -> Timeline {
    let source = source(actor_count);
    let (stmts, errors) = animatix_syntax::parser::parse_source(&source);
    if !errors.is_empty() {
        for error in &errors {
            eprintln!("{error:?}");
        }
        panic!(
            "mixed scene fixture ({actor_count} actors) produced {} parse errors",
            errors.len()
        );
    }
    let ast = stmts.expect("parse produced no AST");
    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    if !report.diagnostics.is_empty() {
        for diagnostic in &report.diagnostics {
            eprintln!("{diagnostic:?}");
        }
        panic!(
            "mixed scene fixture ({actor_count} actors) produced {} build diagnostics",
            report.diagnostics.len()
        );
    }
    report.output
}
