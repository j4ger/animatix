use super::support::{baked_paths, build_clean, build_ignoring_warnings, path_bounds};
use super::*;

/// Property-variant fixtures whose only expectation is a clean build.
macro_rules! clean_build {
    ($name:ident, $source:expr) => {
        #[test]
        fn $name() {
            let _ = build_clean($source);
        }
    };
}

clean_build!(
    bar_colors_scheme_token_list,
    r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: {theme.color.danger, theme.color.ok}
    "#
);
clean_build!(
    bar_colors_mixed_list,
    r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: {theme.color.danger, (0, 1, 0, 1)}
    "#
);
clean_build!(
    bar_colors_auto,
    r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: auto
    "#
);
clean_build!(
    bar_colors_from_palette_let,
    r#"
        let palette = {theme.color.danger, theme.color.ok}
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: palette
    "#
);
clean_build!(
    bar_colors_from_palette_function,
    r#"
        fn palette() -> List<Color> {
          {theme.color.danger, theme.color.ok}
        }
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: palette()
    "#
);
clean_build!(
    bar_width_with_variable,
    r#"
        let w = 30
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_width: w
    "#
);
clean_build!(
    show_axis_bool,
    r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, show_axis: true
    "#
);
clean_build!(
    show_axis_string,
    r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, show_axis: "false"
    "#
);
clean_build!(
    bar_width_auto_string_is_valid,
    r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_width: "auto"
    "#
);
clean_build!(
    max_value_with_variable,
    r#"
        let m = 100
        chart: BarChart, data: {("A", 10), ("B", 20)}, max_value: m
    "#
);

#[test]
fn bar_colors_scheme_token_single() {
    let timeline = build_clean(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20), ("C", 30)}, bar_colors: theme.color.danger
    "#,
    );
    assert!(timeline.world.tracks.contains_key("chart"), "chart track should exist");
}

#[test]
fn bar_colors_invalid_token_emits_diagnostic() {
    let (timeline, diagnostics) = build_ignoring_warnings(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: nonexistent.token
    "#,
    );
    assert!(
        diagnostics.iter().any(|d| d.code == DiagnosticCode::UnknownColorReference),
        "Expected UnknownColorReference diagnostic, got: {diagnostics:?}"
    );
    assert!(timeline.world.tracks.contains_key("chart"), "chart track should exist");
}

#[test]
fn bar_colors_invalid_scalar_emits_diagnostic_and_keeps_chart() {
    let (timeline, diagnostics) = build_ignoring_warnings(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: 42
    "#,
    );
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code == DiagnosticCode::InvalidPropertyValue
                && diagnostic.message.contains("bar_colors")
        }),
        "expected a bar_colors invalid-value diagnostic, got {diagnostics:?}"
    );
    assert!(timeline.world.tracks.contains_key("chart"), "chart track should exist");
}

#[test]
fn bar_colors_palette_let_is_applied_per_bar() {
    let inline = build_clean(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20)},
          bar_colors: {(0.1, 0.2, 0.3, 0.4), (0.5, 0.6, 0.7, 0.8)}, show_labels: false
    "#,
    );
    let timeline = build_clean(
        r#"
        let palette = {(0.1, 0.2, 0.3, 0.4), (0.5, 0.6, 0.7, 0.8)}
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: palette, show_labels: false
    "#,
    );
    let inline_fills: Vec<_> =
        baked_paths(&inline, "chart").iter().filter_map(|path| path.fill).collect();
    let fills: Vec<_> =
        baked_paths(&timeline, "chart").iter().filter_map(|path| path.fill).collect();
    assert!(fills.len() >= 2, "expected two bar fills, got {fills:?}");
    assert_eq!(
        &fills[..2],
        &inline_fills[..2],
        "computed RGBA colors, including alpha, should match inline colors"
    );
}

#[test]
fn bar_colors_variable_rgba_list_remains_one_color() {
    let inline = build_clean(
        r#"
        let r = 0.1
        let a = 0.4
        chart: BarChart, data: {("A", 10), ("B", 20)},
          bar_colors: {r, 0.2, 0.3, a}, show_labels: false
    "#,
    );
    let computed = build_clean(
        r#"
        let r = 0.1
        let a = 0.4
        let tone = {r, 0.2, 0.3, a}
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: tone, show_labels: false
    "#,
    );
    let inline_fills: Vec<_> =
        baked_paths(&inline, "chart").iter().filter_map(|path| path.fill).collect();
    let computed_fills: Vec<_> =
        baked_paths(&computed, "chart").iter().filter_map(|path| path.fill).collect();
    assert_eq!(
        &computed_fills[..2],
        &inline_fills[..2],
        "a computed RGBA list remains one color, including its alpha channel"
    );
}

#[test]
fn bar_colors_palette_function_is_applied_per_bar() {
    let inline = build_clean(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20)},
          bar_colors: {(0.1, 0.2, 0.3, 0.4), (0.5, 0.6, 0.7, 0.8)}, show_labels: false
    "#,
    );
    let timeline = build_clean(
        r#"
        fn palette() -> List<Color> {
          {(0.1, 0.2, 0.3, 0.4), (0.5, 0.6, 0.7, 0.8)}
        }
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: palette(), show_labels: false
    "#,
    );
    let inline_fills: Vec<_> =
        baked_paths(&inline, "chart").iter().filter_map(|path| path.fill).collect();
    let fills: Vec<_> =
        baked_paths(&timeline, "chart").iter().filter_map(|path| path.fill).collect();
    assert!(fills.len() >= 2, "expected two bar fills, got {fills:?}");
    assert_eq!(
        &fills[..2],
        &inline_fills[..2],
        "function-returned RGBA colors, including alpha, should match inline colors"
    );
}

#[test]
fn computed_bar_color_channel_errors_keep_the_evaluation_diagnostic() {
    let (_, diagnostics) = build_ignoring_warnings(
        r#"
        let palette = {rgb(2, 0, 0), theme.color.ok}
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_colors: palette
    "#,
    );
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.is_error() && diagnostic.message.contains("must be between 0 and 1")
        }),
        "expected an out-of-range color diagnostic, got {diagnostics:?}"
    );
}

#[test]
fn horizontal_bar_direction_emits_reserved_diagnostic() {
    let (timeline, diagnostics) = build_ignoring_warnings(
        r#"
        chart: BarChart, data: {("A", 10)}, direction: "horizontal"
    "#,
    );
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code == DiagnosticCode::InvalidPropertyValue
                && diagnostic.message.contains("direction")
                && diagnostic.message.contains("reserved")
        }),
        "expected a diagnostic for reserved horizontal direction, got {diagnostics:?}"
    );
    assert!(
        timeline.world.tracks.contains_key("chart"),
        "chart should keep its vertical fallback"
    );
}

#[test]
fn show_axis_invalid_type_emits_diagnostic() {
    let (timeline, diagnostics) = build_ignoring_warnings(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, show_axis: 42
    "#,
    );
    assert!(
        diagnostics.iter().any(|d| d.code == DiagnosticCode::InvalidPropertyValue),
        "Expected InvalidPropertyValue diagnostic, got: {diagnostics:?}"
    );
    assert!(timeline.world.tracks.contains_key("chart"), "chart track should exist");
}

#[test]
fn bar_colors_registry_is_build_time_only() {
    let schema = crate::timeline::property_registry::lookup_property("bar_colors")
        .expect("bar_colors should be registered");
    assert_eq!(
        schema.value_type,
        crate::timeline::property_registry::ValueType::BuildTimeOnly,
        "bar_colors is parsed by the BarChart builder, not stored as a string property"
    );
}

#[test]
fn show_labels_bool_creates_child_label_tracks() {
    let timeline = build_clean(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, show_labels: true
    "#,
    );
    assert!(
        timeline.world.tracks.contains_key("chart_bar_label_0"),
        "Bar labels should create child Text tracks"
    );
    assert!(
        timeline.world.tracks.contains_key("chart_bar_label_1"),
        "Each bar should create a child Text label"
    );
}

#[test]
fn show_labels_string() {
    let timeline = build_clean(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, show_labels: "false"
    "#,
    );
    assert!(
        !timeline.world.tracks.contains_key("chart_bar_label_0"),
        "show_labels: \"false\" should suppress child label tracks"
    );
}

#[test]
fn show_labels_invalid_type_emits_diagnostic() {
    let diagnostics = build_ignoring_warnings(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, show_labels: 42
    "#,
    )
    .1;
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::InvalidPropertyValue
                && d.message.contains("show_labels")),
        "Expected show_labels InvalidPropertyValue diagnostic, got: {diagnostics:?}"
    );
}

#[test]
fn bar_width_invalid_type_emits_diagnostic() {
    let diagnostics = build_ignoring_warnings(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, bar_width: "wide"
    "#,
    )
    .1;
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::InvalidPropertyValue
                && d.message.contains("bar_width")),
        "Expected bar_width InvalidPropertyValue diagnostic, got: {diagnostics:?}"
    );
}

#[test]
fn max_value_invalid_type_emits_diagnostic() {
    let diagnostics = build_ignoring_warnings(
        r#"
        chart: BarChart, data: {("A", 10), ("B", 20)}, max_value: "tall"
    "#,
    )
    .1;
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::InvalidPropertyValue
                && d.message.contains("max_value")),
        "Expected max_value InvalidPropertyValue diagnostic, got: {diagnostics:?}"
    );
}

#[test]
fn test_flat_number_list_diagnostic() {
    let cases = vec![("auto_labeling", "{10, 20, 30}"), ("single_value", "{42}")];

    for (case_name, data) in cases {
        let (timeline, diagnostics) = build_ignoring_warnings(&format!(
            r#"
        chart: BarChart, data: {}
    "#,
            data
        ));
        assert!(
            diagnostics.iter().any(|d| d.code == DiagnosticCode::InvalidPropertyValue
                && d.message.contains("flat number list detected")),
            "failed case: {}. Expected auto-labeling diagnostic, got: {:?}",
            case_name,
            diagnostics
        );
        assert!(
            timeline.world.tracks.contains_key("chart"),
            "chart track should exist for {}",
            case_name
        );
    }
}

#[test]
fn tuple_list_still_works_with_no_diagnostics() {
    let timeline = build_clean(
        r#"
        chart: BarChart, data: {("X", 10), ("Y", 20)}
    "#,
    );
    assert!(timeline.world.tracks.contains_key("chart"), "chart track should exist");
}

/// A BarChart hosted inside a Graph must span the graph's declared axis box.
/// (Regression: `{graph}_size` was seeded as the HALF size while every
/// consumer treated it as full, so hosted plots occupied only the central
/// half of the axis.)
#[test]
fn hosted_bar_chart_spans_graph_axis() {
    let timeline = build_clean(
        r#"
        g: Graph, size: (800, 360), x_domain: (0, 3), y_domain: (0, 50) {
          chart: BarChart, data: {("A", 10), ("B", 40), ("C", 25)}
        }
    "#,
    );

    // The env side-channel carries the declared full-pixel size.
    match timeline.env().get("g_size") {
        Some(crate::timeline::Value::Vec2(sz)) => {
            assert_eq!(sz, [800.0, 360.0], "env size must be the declared full size");
        },
        other => panic!("expected g_size in env, got {other:?}"),
    }

    let paths = baked_paths(&timeline, "chart");
    assert!(!paths.is_empty(), "hosted bars should be baked");
    let (min, max) = path_bounds(&paths);
    let width = max[0] - min[0];
    assert!(
        width > 600.0,
        "hosted bars should span most of the 800px graph, got width {width}"
    );

    // Baseline assertion: with y_domain: (0, 50), baseline is at bottom (y=180 in half-height 180)
    // and bars should grow upward (negative local y).
    // Note: the first path when show_axis is true is the axis line itself (at baseline_y=180).
    use kurbo::Shape as _;
    for path in paths.iter() {
        let bbox = path.path.bounding_box();
        assert!(
            (bbox.y1 - 180.0).abs() < 1e-3,
            "hosted bar baseline should sit exactly on the bottom graph axis at y=180.0, got y1={}",
            bbox.y1
        );
        assert!(bbox.y0 <= bbox.y1, "bar top y0 should be <= baseline y1");
    }
}

#[test]
fn hosted_bar_chart_auto_maps_values_to_graph_axis() {
    use kurbo::Shape;
    // Each case uses a 144px plot. A nonzero-only domain uses the same
    // bottom-edge baseline as Graph itself.
    for (domain, values, expected) in [
        ((-6, 6), (-4, 2), [(0.0, 48.0), (-24.0, 0.0)]),
        ((-2, 10), (-2, 10), [(48.0, 72.0), (-72.0, 48.0)]),
        ((2, 14), (2, 8), [(72.0, 72.0), (0.0, 72.0)]),
        ((-14, -2), (-14, -8), [(72.0, 72.0), (0.0, 72.0)]),
        ((0, 12), (0, 6), [(72.0, 72.0), (0.0, 72.0)]),
    ] {
        let timeline = build_clean(&format!(
            r#"
            g: Graph, size: (300, 144), x_domain: (0, 2), y_domain: {domain:?} {{
              chart: BarChart, data: {{("A", {}), ("B", {})}}, show_labels: false
            }}
            "#,
            values.0, values.1,
        ));
        let paths = baked_paths(&timeline, "chart");
        assert_eq!(paths.len(), 3);
        for (bar, (y0, y1)) in paths[1..].iter().zip(expected) {
            let bounds = bar.path.bounding_box();
            assert!(
                (bounds.y0 - y0).abs() < 1e-6 && (bounds.y1 - y1).abs() < 1e-6,
                "domain {domain:?}: expected y bounds ({y0}, {y1}), got {bounds:?}"
            );
        }
    }
}

#[test]
fn hosted_bar_chart_explicit_max_value_preserves_custom_scale() {
    use kurbo::Shape;
    let timeline = build_clean(
        r#"
        g: Graph, size: (300, 144), x_domain: (0, 2), y_domain: (-6, 6) {
          chart: BarChart, data: {("A", -4), ("B", 2)}, max_value: 24, show_labels: false
        }
        "#,
    );
    let paths = baked_paths(&timeline, "chart");
    assert_eq!(paths.len(), 3);
    let first = paths[1].path.bounding_box();
    let second = paths[2].path.bounding_box();
    assert!(first.y0.abs() < 1e-6 && (first.y1 - 24.0).abs() < 1e-6);
    assert!((second.y0 + 12.0).abs() < 1e-6 && second.y1.abs() < 1e-6);
}

#[test]
fn hosted_bar_chart_crosses_zero_on_the_graph_scale() {
    use kurbo::Shape;
    let timeline = build_clean(
        r#"
config { canvas_size: (640, 360), duration: 4 }
g: Graph, size: (300, 144), at: (320, 180), x_domain: (0, 2), y_domain: (-6, 6), opacity: 1 {
  chart: BarChart, data: {("A", -4)}, show_labels: false, opacity: 1
}
#1s
g.chart.data = {("A", 4)} [2s, ease: linear]
"#,
    );
    for (time, (y0, y1)) in [
        (0.0, (0.0, 48.0)),
        (1.5, (0.0, 24.0)),
        (2.0, (0.0, 0.0)),
        (2.5, (-24.0, 0.0)),
        (3.5, (-48.0, 0.0)),
        (0.0, (0.0, 48.0)),
    ] {
        let program = timeline.evaluate_program_with_debug(
            time,
            SceneDimensions {
                width: 640,
                height: 360,
            },
            Default::default(),
            &mut None,
        );
        let bounds = program
            .items
            .iter()
            .find(|item| item.label == "chart")
            .expect("hosted chart render item")
            .commands
            .iter()
            .find_map(|command| match command {
                crate::primitives::RenderCommand::Paths { paths } => {
                    paths.iter().find(|path| path.fill.is_some())
                },
                _ => None,
            })
            .expect("bar fill path")
            .path
            .bounding_box();
        assert!(
            (bounds.y0 - y0).abs() < 1e-6 && (bounds.y1 - y1).abs() < 1e-6,
            "t={time}: expected y bounds ({y0}, {y1}), got {bounds:?}"
        );
    }
}

/// A cross-file `@slot` fill must reach the expanded component even when
/// the slot container sits DEEPER than the component body's top level.
/// Regression: resolve_slots only handled top-level slots, so nested
/// slots kept their fallbacks and ignored the fill entirely.
#[test]
fn cross_file_slot_fill_applies_at_any_depth() {
    // Mirrors examples/lib/ui.amx's Card: the component body is a multi-statement
    // Col whose header/body slot containers sit ONE LEVEL DEEPER than the body's
    // top level, and the instance fills only `@header`.
    const REPRO_SLOT: &str = r#"
pub component Card(width: Num = 240, height: Num = 150) {
  frame: Rect, size: (width, height), color: theme.color.surface
  root: Col, size: (width, height), gap: 0, align: "start" {
  header: Col, size: (width, 44), align: "start", padding: (14, 18, 0, 18) {
  @slot
  header_fallback: Text, text: "Card", font_size: 16, color: theme.color.ink_secondary
      }
  body: Col, size: (width, height - 44), align: "start", padding: (8, 18, 14, 18) {
  @slot
  body_fallback: Rect, size: fill, color: (0, 0, 0, 0)
      }
    }
}

#0s
card: Card, width: 240, height: 150 {
  @header {
    filled: Text, text: "SLOT FILLED", font_size: 16, color: theme.color.accent
  }
}
"#;
    let mut graph = animatix_syntax::module::ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(
            std::path::Path::new("virtual:///slot_repro.amx"),
            Some(REPRO_SLOT),
        )
        .expect("load program");
    let _diagnostics = program.typecheck();
    let expanded = program.expand_components().expect("component expansion");

    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    let has_track = |needle: &str| report.output.world.tracks.keys().any(|k| k.contains(needle));
    let has_fill_text = report.output.world.tracks.iter().any(|(_k, t)| {
        report
            .output
            .world
            .text_or_default(t)
            .text_content
            .get(0, String::new())
            .contains("SLOT FILLED")
    });

    // Scene-hierarchy regression: a multi-statement component body must expand
    // into ONE root node with the whole subtree linked under it, not orphan the
    // instance wrapper (empty children) with the expanded siblings as
    // independent roots.
    let root_labels: Vec<&str> = report
        .output
        .world
        .root_entities()
        .iter()
        .map(|&id| report.output.get_entity_label(id).expect("root id resolves"))
        .collect();
    assert_eq!(
        root_labels,
        vec!["card"],
        "a multi-statement component instance must be a single root node"
    );
    let card_id = report.output.get_entity_id("card").expect("card track exists");
    assert!(
        !report.output.world.hierarchy(card_id).children.is_empty(),
        "the instance wrapper 'card' must contain the expanded body as children"
    );
    assert!(
        !root_labels.iter().any(|r| r.starts_with("card.")),
        "expanded body children must not become separate root nodes"
    );

    assert!(has_fill_text, "slot fill content must reach the build");
    assert!(has_track("card.header"), "header container should exist (with the fill inside)");
    assert!(!has_track("card.header_fallback"), "filled slot must drop its fallback");
    assert!(has_track("card.body_fallback"), "unfilled slot keeps its fallback");
}

/// Scene-hierarchy regression for the same-file slot demo: each multi-statement
/// `MetricCard` instance inside the `row` container must expand to a single
/// component node (`card1`/`card2`/`card3`) whose expanded body stays nested
/// under it, and the row must contain exactly those three nodes.
#[test]
fn components_gallery_instances_form_single_nodes() {
    let mut graph = animatix_syntax::module::ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(
            std::path::Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../animatix-syntax/tests/fixtures/amx/components/09_components.amx"
            )),
            None,
        )
        .expect("load 09");
    let _diagnostics = program.typecheck();
    let expanded = program.expand_components().expect("component expansion");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );

    let row_id = report.output.get_entity_id("row").expect("row container exists");
    let row_children: Vec<&str> = report.output.world.child_labels(row_id).collect();
    assert_eq!(
        row_children,
        vec!["card1", "card2", "card3"],
        "each MetricCard instance must be a single node in the row, not three spread cells"
    );
    for card in ["card1", "card2", "card3"] {
        let card_id = report.output.get_entity_id(card).expect("card node exists");
        let children: Vec<&str> = report.output.world.child_labels(card_id).collect();
        assert!(
            children.len() == 3,
            "{card} must contain its expanded body (frame, header, value_text), got {children:?}"
        );
    }
    // The slot fills (a/b/c) must live inside each card's header, not ride the
    // scene root.
    let header_id = report.output.get_entity_id("card1.header").expect("card1.header track");
    assert!(
        report.output.world.child_labels(header_id).any(|child| child == "a"),
        "slot fill 'a' must be nested under the owning component's header"
    );
    assert!(
        !report
            .output
            .world
            .root_entities()
            .iter()
            .filter_map(|&id| report.output.get_entity_label(id))
            .any(|label| label == "a"),
        "slot fill 'a' must not be an independent root node"
    );
}

/// A component fn defined in an IMPORTED module must resolve when invoked
/// cross-file (`p.pulse_twice()`): the build inlines it and the analyzer's
/// semantic check accepts it via the merged action set.
#[test]
fn cross_file_component_fn_resolves() {
    use std::path::Path;

    use animatix_syntax::module::{ModuleGraph, SourceAccess};

    let lib = r#"
pub component Pulsar {
  box: Rect, size: (120, 80), color: theme.color.accent
  pub fn pulse_twice() { return #{
    pulse(target: box, duration: 300ms, intensity: 1.5)

} }
}
"#;
    let main = r#"
import "fnlib.amx"

config { canvas_size: (640, 360) }

p: Pulsar

#0s
fade_in(target: p, duration: 200ms)

#0.5s
p.pulse_twice()
"#;
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(Path::new("/proj/fnlib.amx").to_path_buf(), lib.to_string());
    graph.upsert_source(Path::new("/proj/main.amx").to_path_buf(), main.to_string());
    let _ = graph.load_file_standalone(Path::new("/proj/fnlib.amx"));
    let _ = graph.load_file_standalone(Path::new("/proj/main.amx"));

    let mut program = graph
        .load_program_with_source(Path::new("/proj/main.amx"), None)
        .expect("load program");
    let _diagnostics = program.typecheck();
    let expanded = program.expand_components().expect("component expansion");

    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    let unknown: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::UnknownAction)
        .collect();
    assert!(
        unknown.is_empty(),
        "cross-file component fn must not report unknown-action, got: {unknown:?}"
    );
    let id = report.output.get_entity_id("p.box").expect("named component actor");
    let scale = report.output.world.geometry(id).scale.as_ref().expect("pulse scale track");
    assert!(
        scale.evaluate(650) > 1.0,
        "the returned plan targets the imported component instance"
    );
}

/// A hosted PlotCurve's declared `color:` must drive its baked stroke —
/// including tuple values. (Regression: the plot props loop matched only
/// `Value::Color`, so tuples were silently rejected and every curve rendered
/// the default white.)
#[test]
fn plot_curve_color_drives_stroke() {
    let timeline = build_clean(
        r#"
        g: Graph, size: (800, 360), x_domain: (0, 3), y_domain: (0, 50) {
          curve: PlotCurve, kind: "cartesian", func: (x) => x * 10,
            color: (0.2, 0.4, 0.8, 1.0), stroke_width: 3
        }
    "#,
    );
    let paths = baked_paths(&timeline, "curve");
    let strokes: Vec<_> = paths.iter().filter_map(|p| p.stroke).collect();
    assert!(!strokes.is_empty(), "curve strokes should be baked");
    for (color, width) in strokes {
        assert_eq!(width, 3.0);
        let c = color.components;
        assert!(
            (c[0] - 0.2).abs() < 0.02 && (c[1] - 0.4).abs() < 0.02 && (c[2] - 0.8).abs() < 0.02,
            "stroke should carry the declared color, got {c:?}"
        );
    }
}

/// A single `bar_colors` value must color EVERY bar uniformly. (Regression:
/// only bar 0 was colored; bars past the one-element list fell back to the
/// actor default color, contradicting the documented uniform-color intent.)
#[test]
fn single_bar_colors_value_is_uniform() {
    let timeline = build_clean(
        r#"
        chart: BarChart,
          data: {("A", 10), ("B", 40), ("C", 25)},
          bar_colors: theme.color.accent,
          show_labels: false
    "#,
    );
    let paths = baked_paths(&timeline, "chart");
    let fills: Vec<_> = paths.iter().filter_map(|p| p.fill).collect();
    assert!(fills.len() >= 3, "expected three bar fills, got {fills:?}");
    let first = fills[0];
    assert!(
        fills.iter().all(|f| *f == first),
        "single bar_colors value must color all bars identically, got {fills:?}"
    );
}

/// `size:` must drive the baked bar-chart geometry. (Regression: the layout
/// box was read from the pre-declaration track snapshot, so every fresh build
/// laid bars out in the default ~40x40 box regardless of `size:`.)
#[test]
fn size_property_drives_bar_chart_geometry() {
    let timeline = build_clean(
        r#"
        chart: BarChart,
          data: {("A", 10), ("B", 40), ("C", 25)},
          show_axis: false,
          show_labels: false,
          size: (800, 380),
          at: (640, 400)
    "#,
    );
    let track = timeline.world.tracks.get_id("chart").expect("chart track");
    let geometry = timeline.world.geometry(track);
    assert_eq!(geometry.size.last([0.0, 0.0]), [400.0, 190.0]);
    assert_eq!(geometry.position.last([0.0, 0.0]), [640.0, 400.0]);

    // Baked bar paths must span roughly the declared box (800x380 minus
    // hardcoded axis-label margins), not the legacy 40x40 cluster.
    let paths = baked_paths(&timeline, "chart");
    assert!(!paths.is_empty(), "bar paths should be baked");
    let (min, max) = path_bounds(&paths);
    let width = max[0] - min[0];
    let height = max[1] - min[1];
    assert!(width > 600.0, "bars should span most of the 800px box, got width {width}");
    assert!(height > 250.0, "bars should span most of the 380px box, got height {height}");
}

/// `anchor:`/`offset:` on a BarChart must produce a scene-relative position
/// binding like on any other actor, instead of being silently dropped.
#[test]
fn bar_chart_anchor_offset_produce_scene_binding() {
    let timeline = build_clean(
        r#"
        chart: BarChart,
          data: {("A", 10), ("B", 20)},
          anchor: scene.top,
          offset: (0, 60)
    "#,
    );
    let track = timeline.world.tracks.get_id("chart").expect("chart track");
    let geometry = timeline.world.geometry(track);
    match geometry.position_binding.get(0, crate::timeline::PositionBinding::Absolute) {
        crate::timeline::PositionBinding::SceneAnchor { anchor, offset } => {
            assert_eq!(anchor, crate::timeline::SceneAnchor::Top);
            assert_eq!(offset, [0.0, 60.0]);
        },
        other => panic!("expected SceneAnchor binding, got {other:?}"),
    }
}

/// `data = {…}` used to be an error (`unsupported-assignment-property`). It is
/// now a recorded transition carrying the dataset it replaces.
#[test]
fn a_data_assignment_records_a_transition() {
    let timeline = build_clean(
        r#"
config { canvas_size: (640, 360), duration: 3 }
chart: BarChart, data: {("A", 10), ("B", 20)}, at: (320, 180), size: (400, 220), opacity: 1.0
#1s
chart.data = {("A", 30), ("B", 5)} [800ms]
"#,
    );
    let track = timeline.world.tracks.get_id("chart").expect("chart track");
    assert_eq!(timeline.world.bar_data_transitions(track).len(), 1);
    let transition = &timeline.world.bar_data_transitions(track)[0];
    assert_eq!((transition.start_ms, transition.end_ms), (1000, 1800));
    assert_eq!(transition.from, vec![("A".to_string(), 10.0f32), ("B".to_string(), 20.0)]);
    assert_eq!(transition.to, vec![("A".to_string(), 30.0f32), ("B".to_string(), 5.0)]);
    // The side channel is content: the scene must know it ends at 1.8s.
    assert_eq!(timeline.world.max_keyframe_time(track), Some(1800));
}

/// Bars are matched **by label**: a category only the new set has enters from
/// height 0, one it drops leaves toward 0, and `progress` 1 is exactly `to`.
#[test]
fn bar_data_interpolation_matches_by_label() {
    use crate::timeline::plot::interpolate_bar_data;
    let from = vec![("A".to_string(), 10.0f32), ("B".to_string(), 20.0)];
    let to = vec![("A".to_string(), 30.0f32), ("C".to_string(), 40.0)];

    assert_eq!(
        interpolate_bar_data(&from, &to, 0.5),
        vec![
            ("A".to_string(), 20.0f32),
            ("C".to_string(), 20.0),
            ("B".to_string(), 10.0)
        ]
    );
    assert_eq!(interpolate_bar_data(&from, &to, 1.0), to);
    // At the start the entering bar holds its zero slot and the leaving bar is
    // still at full height — the count only drops once the transition is over.
    assert_eq!(
        interpolate_bar_data(&from, &to, 0.0),
        vec![
            ("A".to_string(), 10.0f32),
            ("C".to_string(), 0.0),
            ("B".to_string(), 20.0)
        ]
    );
}

/// The frame-time chooser: declaration before the window, blend inside it,
/// target after it — and *not* back to the declaration, which is what made the
/// procedural-plot sampler keep the frame path alive past the last transition.
#[test]
fn bar_data_at_walks_the_transition_list() {
    use crate::timeline::plot::{BarDataTransition, bar_data_at};
    let base = vec![("A".to_string(), 10.0f32)];
    let transitions = vec![BarDataTransition {
        start_ms: 1000,
        end_ms: 2000,
        easing: crate::easing::Easing::Linear,
        from: base.clone(),
        to: vec![("A".to_string(), 30.0f32)],
    }];

    assert_eq!(bar_data_at(&base, &transitions, 0), base);
    assert_eq!(bar_data_at(&base, &transitions, 1500), vec![("A".to_string(), 20.0f32)]);
    assert_eq!(bar_data_at(&base, &transitions, 2500), vec![("A".to_string(), 30.0f32)]);
}

/// End to end on the geometry: with `max_value` pinned (auto-scaling would
/// otherwise normalise the tallest bar to the full plot height every frame and
/// hide the race), the first bar's rectangle grows across the transition.
#[test]
fn bar_geometry_follows_the_data_transition() {
    use kurbo::Shape;
    let timeline = build_clean(
        r#"
config { canvas_size: (640, 360), duration: 3 }
chart: BarChart, data: {("A", 10), ("B", 20)}, max_value: 40, at: (320, 180), size: (400, 220), opacity: 1.0
#1s
chart.data = {("A", 30), ("B", 5)} [800ms]
"#,
    );
    let track = timeline.world.tracks.get_id("chart").expect("chart track");
    let layout = timeline.world.bar_layout(track).expect("bar layout stored at build");
    let heights = |time_ms: u64| -> Vec<f64> {
        let data = crate::timeline::plot::bar_data_at(
            timeline.world.bar_data(track),
            timeline.world.bar_data_transitions(track),
            time_ms,
        );
        layout
            .paths_for(&data)
            .0
            .iter()
            .skip(1) // paths[0] is the axis line
            .map(|p| p.path.bounding_box().height())
            .collect()
    };

    let before = heights(0);
    let mid = heights(1400);
    let after = heights(2500);
    assert_eq!(before.len(), 2);
    assert!(after[0] > before[0], "bar A must grow: {before:?} -> {after:?}");
    assert!(after[1] < before[1], "bar B must shrink: {before:?} -> {after:?}");
    assert!(
        mid[0] > before[0] && mid[0] < after[0],
        "the halfway frame must sit between the two: {before:?} {mid:?} {after:?}"
    );
}

#[test]
fn a_data_assignment_can_add_bars_and_captions_to_an_empty_chart() {
    let timeline = build_clean(
        r#"
config { canvas_size: (640, 360), duration: 3 }
chart: BarChart, at: (320, 180), size: (400, 220), opacity: 1.0
#1s
chart.data = {("A", 30), ("B", 5)} [800ms]
"#,
    );
    assert_bar_captions(&timeline, 0.5, &[]);
    assert_bar_captions(&timeline, 1.4, &[("chart_bar_label_0", 0), ("chart_bar_label_1", 1)]);
    assert_bar_captions(&timeline, 0.5, &[]);
}

#[test]
fn computed_datasets_keep_captions_with_categories_during_seek() {
    let timeline = build_clean(
        r#"
config { canvas_size: (640, 360), duration: 4 }
let labels = {"A", "B", "C"}
let starting_data = zip(labels, {10, 20, 30})
chart: BarChart, data: starting_data, at: (320, 180), size: (400, 220), opacity: 1
#1s
chart.data = zip({"C", "D", "A"}, {45, 30, 20}) [800ms]
#2s
chart.data = zip({"A", "C"}, {55, 12})
"#,
    );
    let a = "chart_bar_label_0";
    let b = "chart_bar_label_1";
    let c = "chart_bar_label_2";
    let d = "chart_bar_label_3";
    for (time, expected) in [
        (1.4, &[(c, 0), (d, 1), (a, 2), (b, 3)][..]),
        (1.8, &[(c, 0), (d, 1), (a, 2)][..]),
        (2.0, &[(a, 0), (c, 1)][..]),
        (0.0, &[(a, 0), (b, 1), (c, 2)][..]),
        (1.4, &[(c, 0), (d, 1), (a, 2), (b, 3)][..]),
    ] {
        assert_bar_captions(&timeline, time, expected);
    }
}

fn assert_bar_captions(timeline: &Timeline, time: f64, expected: &[(&str, usize)]) {
    let program = timeline.evaluate_program_with_debug(
        time,
        SceneDimensions {
            width: 640,
            height: 360,
        },
        Default::default(),
        &mut None,
    );
    let captions: Vec<_> = program
        .items
        .iter()
        .filter(|item| item.label.starts_with("chart_bar_label_"))
        .collect();
    assert_eq!(
        captions.len(),
        expected.len(),
        "time={time}: {:?}",
        captions.iter().map(|item| &item.label).collect::<Vec<_>>()
    );
    if expected.is_empty() {
        return;
    }
    let chart = program.items.iter().find(|item| item.label == "chart").unwrap();
    let bars: Vec<_> = chart
        .commands
        .iter()
        .filter_map(|command| {
            if let crate::primitives::RenderCommand::Paths { paths } = command {
                Some(paths)
            } else {
                None
            }
        })
        .flatten()
        .filter(|path| path.fill.is_some())
        .collect();
    assert_eq!(bars.len(), expected.len());
    use kurbo::Shape;
    for &(label, slot) in expected {
        let caption = captions.iter().find(|item| item.label == label).unwrap();
        let center = chart.transform * bars[slot].path.bounding_box().center();
        assert!(
            (center.x - caption.transform.as_coeffs()[4]).abs() < 0.01,
            "time={time}, label={label}, bar={center:?}"
        );
    }
}

/// Hidden captions stay hidden when a dataset changes order.
#[test]
fn a_chart_without_captions_may_reorder_silently() {
    let timeline = build_clean(
        r#"
config { canvas_size: (640, 360), duration: 3 }
chart: BarChart, data: {("A", 10), ("B", 20)}, show_labels: false, at: (320, 180), size: (400, 220), opacity: 1.0
#1s
chart.data = {("B", 5), ("A", 30)} [800ms]
"#,
    );
    let track = timeline.world.tracks.get_id("chart").expect("chart track");
    assert_eq!(timeline.world.bar_data_transitions(track).len(), 1);
    assert_eq!(timeline.world.bar_data_transitions(track)[0].to[0].0, "B");
}
#[test]
fn inspector_reads_automatic_and_explicit_bar_spacing() {
    let timeline = super::support::build_timeline(
        r#"automatic: BarChart, data: {("A", 10), ("B", 20)}
explicit: BarChart, data: {("A", 10), ("B", 20)}, bar_width: 16, gap: 6
"#,
    );
    for (property, expected) in [("bar_width", 16.), ("gap", 6.)] {
        let schema = crate::timeline::property_registry::lookup_property(property).unwrap();
        let read = |actor| {
            let id = timeline.get_entity_id(actor).unwrap();
            timeline.world().read_property_value_or_default(id, schema, 0)
        };
        assert_eq!(read("automatic"), crate::timeline::PropertyValue::String("auto".into()));
        assert_eq!(read("explicit"), crate::timeline::PropertyValue::F32(expected));
    }
}

#[test]
fn hosted_bar_chart_ticks_and_graph_map_align_within_subpixel_tolerance() {
    use kurbo::Shape;

    struct Case {
        name: &'static str,
        size: (f64, f64),
        padding: (f64, f64, f64, f64),
        x_domain: (f64, f64),
        y_domain: (f64, f64),
        values: [f64; 4],
    }

    let cases = [
        Case {
            name: "padded_zero_crossing",
            size: (520.0, 280.0),
            padding: (36.0, 14.0, 20.0, 28.0),
            x_domain: (0.0, 4.0),
            y_domain: (-4.0, 8.0),
            values: [-2.0, 3.0, 6.0, -3.5],
        },
        Case {
            name: "padded_positive_domain_custom_size",
            size: (360.0, 200.0),
            padding: (24.0, 16.0, 12.0, 28.0),
            x_domain: (0.0, 4.0),
            y_domain: (2.0, 12.0),
            values: [4.0, 7.5, 10.0, 12.0],
        },
    ];

    for case in cases {
        let source = format!(
            r#"
config {{ canvas_size: (800, 600), duration: 2 }}
g: Graph, at: (410, 305), size: ({}, {}), padding: ({}, {}, {}, {}),
  x_domain: ({}, {}), y_domain: ({}, {}), ticks: true, grid: false,
  tick_labels: "false", opacity: 1 {{
  chart: BarChart,
    data: {{("A", {}), ("B", {}), ("C", {}), ("D", {})}},
    bar_width: 1, gap: 0, show_axis: true, show_labels: false, opacity: 1
  local_probe: Ellipse, size: (4, 4), opacity: 1
}}
scene_probe: Ellipse, size: (4, 4), opacity: 1
always {{
  let graph_pos = g.at
  let _unused = graph_pos[0]
  local_probe.at = g.map(2, {})
  scene_probe.at = g.map(2, {}, space: "scene")
}}
"#,
            case.size.0,
            case.size.1,
            case.padding.0,
            case.padding.1,
            case.padding.2,
            case.padding.3,
            case.x_domain.0,
            case.x_domain.1,
            case.y_domain.0,
            case.y_domain.1,
            case.values[0],
            case.values[1],
            case.values[2],
            case.values[3],
            case.values[2],
            case.values[2],
        );

        let timeline = build_clean(&source);
        let program = timeline.evaluate_program_with_debug(
            0.5,
            SceneDimensions {
                width: 800,
                height: 600,
            },
            Default::default(),
            &mut None,
        );

        // Extract g.map(x, y) directly from env (graph-local).
        let env = timeline.env();
        let map_fn = match env.get("g.map") {
            Some(crate::timeline::Value::NativeFn(f)) => f,
            other => panic!("{}: expected g.map NativeFn, got {other:?}", case.name),
        };
        let map_pt = |mx: f64, my: f64| -> [f64; 2] {
            match map_fn(
                &[
                    crate::timeline::Value::Num(mx),
                    crate::timeline::Value::Num(my),
                ],
                env,
            )
            .expect("g.map call")
            {
                crate::timeline::Value::Vec2(v) => v,
                other => panic!("{}: g.map returned {other:?}", case.name),
            }
        };

        // Verify painted Graph ticks match g.map(...) in local coordinates.
        let graph_paths = baked_paths(&timeline, "g");
        let tick_path = graph_paths
            .iter()
            .find(|p| p.stroke.is_some_and(|(_, w)| (w - 1.5).abs() < 1e-6))
            .expect("painted graph tick path");
        let mut x_tick_xs = Vec::new();
        let mut y_tick_ys = Vec::new();
        for seg in tick_path.path.segments() {
            if let kurbo::PathSeg::Line(l) = seg {
                if (l.p0.x - l.p1.x).abs() < 1e-6 {
                    x_tick_xs.push(l.p0.x);
                } else if (l.p0.y - l.p1.y).abs() < 1e-6 {
                    y_tick_ys.push(l.p0.y);
                }
            }
        }
        for mx in [0.0, 1.0, 2.0, 3.0, 4.0] {
            let [expected_x, _] = map_pt(mx, case.y_domain.0);
            assert!(
                x_tick_xs.iter().any(|&tx| (tx - expected_x).abs() < 1e-3),
                "{}: missing painted x-tick at math x={mx} (expected {expected_x}, ticks={x_tick_xs:?})",
                case.name
            );
        }
        let baseline_math_y = if case.y_domain.0 <= 0.0 && case.y_domain.1 >= 0.0 {
            0.0
        } else {
            case.y_domain.0
        };
        let [_, expected_baseline_y] = map_pt(0.0, baseline_math_y);
        assert!(
            y_tick_ys.iter().any(|&ty| (ty - expected_baseline_y).abs() < 1e-3),
            "{}: missing painted y-tick at baseline {baseline_math_y} (expected {expected_baseline_y}, ticks={y_tick_ys:?})",
            case.name
        );

        // Verify hosted BarChart bars match g.map(...) to < 1e-3 px (left, right, baseline, height).
        let chart_paths = baked_paths(&timeline, "chart");
        let axis_box = chart_paths[0].path.bounding_box();
        let [expected_left, _] = map_pt(case.x_domain.0, baseline_math_y);
        let [expected_right, _] = map_pt(case.x_domain.1, baseline_math_y);
        assert!(
            (axis_box.x0 - expected_left).abs() < 1e-3
                && (axis_box.x1 - expected_right).abs() < 1e-3
                && (axis_box.y0 - expected_baseline_y).abs() < 1e-3,
            "{}: bar axis {axis_box:?} vs mapped x=[{expected_left}, {expected_right}], y={expected_baseline_y}",
            case.name
        );

        let bar_paths: Vec<_> = chart_paths.iter().filter(|p| p.fill.is_some()).collect();
        assert_eq!(bar_paths.len(), 4);
        for (i, (&value, bar)) in case.values.iter().zip(&bar_paths).enumerate() {
            let bbox = bar.path.bounding_box();
            let [bar_left, val_y] = map_pt(i as f64, value);
            let [bar_right, _] = map_pt((i + 1) as f64, value);
            let expected_y0 = expected_baseline_y.min(val_y);
            let expected_y1 = expected_baseline_y.max(val_y);
            assert!(
                (bbox.x0 - bar_left).abs() < 1e-3
                    && (bbox.x1 - bar_right).abs() < 1e-3
                    && (bbox.y0 - expected_y0).abs() < 1e-3
                    && (bbox.y1 - expected_y1).abs() < 1e-3,
                "{} bar {i}: bbox={bbox:?}, expected x=[{bar_left}, {bar_right}], y=[{expected_y0}, {expected_y1}]",
                case.name
            );
        }

        // Verify 2-arg g.map(...) stayed graph-local even with `g.at` referenced in `always`,
        // matching `space: "scene"` on the scene-level probe.
        let local_center = program.precise_bounds["local_probe"].center();
        let scene_center = program.precise_bounds["scene_probe"].center();
        let [mapped_x, mapped_y] = map_pt(2.0, case.values[2]);
        assert!(
            (local_center.x - (410.0 + mapped_x)).abs() < 1e-3
                && (local_center.y - (305.0 + mapped_y)).abs() < 1e-3,
            "{}: local_probe {local_center:?} drifted from graph-local g.map + g.at = ({}, {})",
            case.name,
            410.0 + mapped_x,
            305.0 + mapped_y
        );
        assert!(
            (local_center.x - scene_center.x).abs() < 1e-3
                && (local_center.y - scene_center.y).abs() < 1e-3,
            "{}: local_probe {local_center:?} vs scene_probe {scene_center:?}",
            case.name
        );
    }
}
