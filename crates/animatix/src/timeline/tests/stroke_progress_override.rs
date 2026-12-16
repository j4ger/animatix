use super::support::build_clean;
use crate::primitives::RenderCommand;
use crate::timeline::{DebugRenderOptions, SceneDimensions, Timeline, VelloPath};

fn actor_paths(timeline: &Timeline, label: &str, time_s: f64) -> Vec<VelloPath> {
    let mut filter_backend = None;
    let program = timeline.evaluate_program_with_debug(
        time_s,
        SceneDimensions {
            width: 640,
            height: 360,
        },
        DebugRenderOptions::default(),
        &mut filter_backend,
    );

    let mut paths = Vec::new();
    for item in program.items.into_iter().filter(|item| item.label == label) {
        for command in item.commands {
            if let RenderCommand::Paths { paths: rendered } = command {
                paths.extend(rendered);
            }
        }
    }
    paths
}

fn stroke_paths(timeline: &Timeline, label: &str, time_s: f64) -> Vec<VelloPath> {
    actor_paths(timeline, label, time_s)
        .into_iter()
        .filter(|path| path.stroke.is_some())
        .collect()
}

fn endpoints(path: &VelloPath) -> (kurbo::Point, kurbo::Point) {
    let mut start = None;
    let mut end = None;
    for element in path.path.elements() {
        match element {
            kurbo::PathEl::MoveTo(point) => {
                start.get_or_insert(*point);
            },
            kurbo::PathEl::LineTo(point)
            | kurbo::PathEl::QuadTo(_, point)
            | kurbo::PathEl::CurveTo(_, _, point) => end = Some(*point),
            kurbo::PathEl::ClosePath => {},
        }
    }
    (start.expect("stroke path has a start"), end.expect("stroke path has an end"))
}

#[test]
fn always_override_controls_shape_stroke_progress() {
    let timeline = build_clean(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

signal: Path, commands: {move_to(100, 180), line_to(540, 180)},
  stroke: accent.primary, stroke_width: 6, fill_opacity: 0.0, opacity: 1.0

always { signal.stroke_progress = t / 2.0 }
"#,
    );

    assert!(stroke_paths(&timeline, "signal", 0.0).is_empty());

    let half = stroke_paths(&timeline, "signal", 1.0);
    assert_eq!(half.len(), 1);
    let (start, end) = endpoints(&half[0]);
    assert!((start.x - 100.0).abs() < 0.5 && (start.y - 180.0).abs() < 0.5);
    assert!((end.x - 320.0).abs() < 1.0 && (end.y - 180.0).abs() < 0.5, "got {end:?}");

    let full = stroke_paths(&timeline, "signal", 2.0);
    assert_eq!(full.len(), 1);
    let (_, end) = endpoints(&full[0]);
    assert!((end.x - 540.0).abs() < 0.5 && (end.y - 180.0).abs() < 0.5, "got {end:?}");
}

#[test]
fn always_override_controls_plot_stroke_progress() {
    let timeline = build_clean(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

graph: Graph, x_domain: (-10, 10), y_domain: (-10, 10), size: (400, 400), at: (320, 180) {
  signal: PlotCurve, kind: "cartesian", func: (x) => x,
    color: accent.primary, stroke_width: 4, opacity: 1.0
}

always { signal.stroke_progress = t / 2.0 }
"#,
    );

    assert!(stroke_paths(&timeline, "signal", 0.0).is_empty());

    let half = stroke_paths(&timeline, "signal", 1.0);
    assert_eq!(half.len(), 1);
    let (start, half_end) = endpoints(&half[0]);

    let full = stroke_paths(&timeline, "signal", 2.0);
    assert_eq!(full.len(), 1);
    let (_, full_end) = endpoints(&full[0]);
    let expected_midpoint = start + (full_end - start) * 0.5;
    assert!(
        (half_end - expected_midpoint).hypot() < 1.0,
        "half progress should end at the plot's arc-length midpoint: start={start:?}, half={half_end:?}, full={full_end:?}"
    );
}

#[test]
fn frame_commands_drive_path_geometry_with_an_offscreen_origin_and_reverse_seeks() {
    let mut report = super::support::build(
        r#"
config { canvas_size: (640, 360), duration: 3 }
#0s
  track: Path, at: (1200, 180), fill_opacity: 0, stroke: white, stroke_width: 2,
    commands: {move_to(0,0), line_to(10,0)}
  always {
    track.commands = {move_to(-1100, 0), line_to(-900, t * 20)}
  }
#1s
  track.commands = {move_to(0,0), line_to(20,20)} [1s, blend: opacity]
"#,
    );
    // The overlap is intentional: the evaluated commands must win at the midpoint.
    report
        .diagnostics
        .retain(|d| d.code != crate::diagnostics::DiagnosticCode::AlwaysOverridesKeyframes);
    super::support::assert_clean(&report);
    let timeline = report.output;
    for time in [0.25, 1.5, 2.5, 0.25] {
        let paths = stroke_paths(&timeline, "track", time);
        assert_eq!(paths.len(), 1, "{time}");
        assert_eq!(endpoints(&paths[0]), ((-1100.0, 0.0).into(), (-900.0, time * 20.0).into()));
    }
}

#[test]
fn plot_curve_stroke_progress_trims_to_exact_arclength_fractions() {
    use kurbo::ParamCurveArclen;

    let timeline = build_clean(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360), duration: 2 }

graph: Graph, x_domain: (-4, 4), y_domain: (-2, 2), size: (480, 240), at: (320, 180) {
  curve: PlotCurve, kind: "cartesian", func: (x) => sin(x) + 0.25 * x,
    color: accent.primary, stroke_width: 4, opacity: 1.0
}

always { curve.stroke_progress = t }
"#,
    );

    let full = stroke_paths(&timeline, "curve", 1.0);
    assert_eq!(full.len(), 1);
    let full_path = &full[0].path;
    let total_arclen: f64 = full_path.segments().map(|seg| seg.arclen(1e-9)).sum();
    assert!(total_arclen > 100.0, "expected non-trivial curve arclen, got {total_arclen}");

    for fraction in [0.25, 0.50, 0.60] {
        let partial = stroke_paths(&timeline, "curve", fraction);
        assert_eq!(partial.len(), 1, "fraction {fraction}");
        let (_, rendered_end) = endpoints(&partial[0]);
        let expected_end =
            crate::timeline::path_progress::trimmed_path_endpoint(full_path, fraction)
                .expect("trimmed endpoint");
        assert!(
            (rendered_end - expected_end).hypot() < 1e-3,
            "fraction {fraction}: rendered {rendered_end:?} vs expected {expected_end:?}"
        );
        let partial_arclen: f64 = partial[0].path.segments().map(|seg| seg.arclen(1e-9)).sum();
        assert!(
            (partial_arclen - fraction * total_arclen).abs() < 1e-3,
            "fraction {fraction}: arclen {partial_arclen} vs expected {}",
            fraction * total_arclen
        );
    }
}

#[test]
fn evaluate_plot_only_trims_stroke_only_paths() {
    use kurbo::Shape;

    let timeline = build_clean(
        r#"
config { canvas_size: (640, 360), duration: 2 }

chart: BarChart, data: {("A", 10), ("B", 20)}, at: (320, 180), size: (360, 200),
  show_axis: true, show_labels: false, stroke_width: 2, opacity: 1.0

always { chart.stroke_progress = t }
"#,
    );

    let full_paths = actor_paths(&timeline, "chart", 1.0);
    let half_paths = actor_paths(&timeline, "chart", 0.5);
    assert_eq!(full_paths.len(), half_paths.len());

    // Filled bar paths stay untrimmed; stroke-only axis path is trimmed to 50%.
    let mut saw_fill = false;
    let mut saw_stroke_only = false;
    for (full, half) in full_paths.iter().zip(half_paths.iter()) {
        if full.fill.is_some() {
            saw_fill = true;
            assert_eq!(
                half.path.elements(),
                full.path.elements(),
                "filled plot path should not be trimmed by stroke_progress"
            );
        } else if full.stroke.is_some() {
            saw_stroke_only = true;
            let full_w = full.path.bounding_box().width();
            let half_w = half.path.bounding_box().width();
            assert!(
                (half_w - full_w * 0.5).abs() < 1e-3,
                "stroke-only axis should trim to half width: full={full_w}, half={half_w}"
            );
        }
    }
    assert!(saw_fill && saw_stroke_only);
}
