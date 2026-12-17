//! End-to-end tests for `line_cap`/`line_join` enum & rendering propagation,
//! container/inline-loop `let` bindings (`InlineItem::LetDecl`), and 2D `pivot`.

use std::collections::HashMap;

use animatix::primitives::RenderCommand;
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use animatix_syntax::formatter::{FormatConfig, Formatter};
use animatix_syntax::parser::parse_source;
use animatix_syntax::typecheck::TypeEnv;
use kurbo::Shape;

const DIMS: SceneDimensions = SceneDimensions {
    width: 800,
    height: 600,
};

fn build_scene(source: &str) -> Timeline {
    let (ast, errors) = parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.expect("parsed AST"), &HashMap::new());
    assert!(
        report.diagnostics.iter().all(|d| !d.is_error()),
        "unexpected build diagnostics: {:?}",
        report.diagnostics
    );
    report.output
}

fn evaluate_frame(
    timeline: &Timeline,
    time_s: f64,
) -> animatix::timeline::scene_program::SceneProgram {
    let mut backend = None;
    timeline.evaluate_program_with_debug(time_s, DIMS, DebugRenderOptions::default(), &mut backend)
}

fn first_vello_path(
    program: &animatix::timeline::scene_program::SceneProgram,
    label: &str,
) -> animatix::renderer::types::VelloPath {
    let item = program.items.iter().find(|item| item.label == label).unwrap_or_else(|| {
        let labels: Vec<_> = program.items.iter().map(|i| i.label.as_str()).collect();
        panic!("missing evaluated item '{label}'; available: {labels:?}");
    });
    for cmd in &item.commands {
        if let RenderCommand::Paths { paths } = cmd
            && let Some(path) = paths.first()
        {
            return path.clone();
        }
    }
    panic!("actor '{label}' produced no VelloPath commands");
}

fn typecheck_source(source: &str) -> Vec<animatix_syntax::diagnostics::Diagnostic> {
    let (ast, errors) = parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let stmts = ast.expect("parsed AST");
    let empty_components = HashMap::new();
    let empty_fns = HashMap::new();
    let mut env = TypeEnv::new(&empty_components, &empty_fns);
    env.check_statements(&stmts)
}

#[test]
fn line_cap_and_line_join_accept_enums_and_propagate_to_rendered_paths() {
    let source = r#"
#0s
  seg: Line((0, 0), (100, 0)), stroke: #ffffff, stroke_width: 8, line_cap: round, line_join: bevel
  bare: Line((0, 20), (100, 20)), stroke: #ffffff, stroke_width: 8, line_cap: square, line_join: miter
  curve: Path, commands: { move_to(0, 0), line_to(40, 40), line_to(80, 0) },
    color: #00000000, stroke: #ffffff, stroke_width: 6, line_cap: round, line_join: round
#1s
  seg.line_cap = square
always {
  bare.line_cap = round
  bare.line_join = round
}
"#;
    let type_diags = typecheck_source(source);
    assert!(
        type_diags.iter().all(|d| !d.is_error()),
        "expected clean enum typecheck, got {type_diags:?}"
    );

    let timeline = build_scene(source);
    let program = evaluate_frame(&timeline, 0.0);

    let seg_path = first_vello_path(&program, "seg");
    assert_eq!(seg_path.line_cap, 1, "Line.line_cap='round' must propagate as cap=1");
    assert_eq!(seg_path.line_join, 2, "Line.line_join='bevel' must propagate as join=2");

    let curve_path = first_vello_path(&program, "curve");
    assert_eq!(curve_path.line_cap, 1, "Path.line_cap='round' must propagate as cap=1");
    assert_eq!(curve_path.line_join, 1, "Path.line_join='round' must propagate as join=1");

    let bare_path = first_vello_path(&program, "bare");
    assert_eq!(
        bare_path.line_cap, 1,
        "always override bare enum line_cap=round must take effect"
    );
    assert_eq!(
        bare_path.line_join, 1,
        "always override bare enum line_join=round must take effect"
    );

    let program_1s = evaluate_frame(&timeline, 1.0);
    let seg_path_1s = first_vello_path(&program_1s, "seg");
    assert_eq!(
        seg_path_1s.line_cap, 2,
        "keyframe assignment bare enum line_cap=square must take effect"
    );
}

#[test]
fn line_cap_rejects_invalid_enum_variant() {
    let source = r#"
#0s
  seg: Line((0, 0), (100, 0)), line_cap: pointy
always {
  seg.line_join = jagged
}
"#;
    let diags = typecheck_source(source);
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("line_cap") && d.message.contains("pointy")),
        "expected invalid enum diagnostic for line_cap=pointy, got {diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("line_join") && d.message.contains("jagged")),
        "expected invalid enum diagnostic for always line_join=jagged, got {diags:?}"
    );
}

#[test]
fn inline_let_works_in_groups_and_inline_for_loops_with_lexical_scoping() {
    let source = r#"
let x = 10
#0s
  grp: Group, at: (100, 100) {
    let x = 50
    for i in range(0, 3) {
      let offset = x + i * 20
      spoke[i]: Line((0, 0), (offset, 0)), stroke: #ffffff, stroke_width: 2
    }
  }
  after: Rect((x, 20)), at: (x, 200), color: #ffffff
"#;
    // Verify formatter round-trip preserves inline `let`.
    let (ast, errors) = parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let formatted =
        Formatter::new(FormatConfig::default()).format_source(source, &ast.expect("parsed AST"));
    assert!(
        formatted.contains("let x = 50"),
        "formatted output lost container let:\n{formatted}"
    );
    assert!(
        formatted.contains("let offset = x + i * 20"),
        "formatted output lost inline for-loop let:\n{formatted}"
    );

    let timeline = build_scene(source);
    let program = evaluate_frame(&timeline, 0.0);

    // Verify spoke[2] got offset = 50 + 2 * 20 = 90.
    let spoke2_path = first_vello_path(&program, "spoke__2");
    assert!(
        (spoke2_path.path.bounding_box().x1 - 90.0).abs() < 1e-3,
        "expected spoke[2] endpoint at x=90 from inline let, got {}",
        spoke2_path.path.bounding_box().x1
    );

    // Verify outer `x` remained 10 (inner `let x = 50` did not leak).
    let after = program.items.iter().find(|i| i.label == "after").expect("missing after");
    let origin = after.transform * kurbo::Point::ZERO;
    assert!(
        (origin.x - 10.0).abs() < 1e-3,
        "outer `let x = 10` should not be shadowed outside Group, got x={}",
        origin.x
    );
}

#[test]
fn pivot_rotates_and_scales_around_local_pivot_point_and_supports_always_override() {
    let source = r#"
let half_pi = 1.5707963267948966
#0s
  arm: Rect((40, 10)), at: (100, 100), pivot: (50, 0), rotation: half_pi, color: #ffffff
  dyn_arm: Rect((40, 10)), at: (200, 100), color: #ffffff
always {
  dyn_arm.pivot = (30, 0)
  dyn_arm.rotation = half_pi
}
"#;
    let timeline = build_scene(source);
    let program = evaluate_frame(&timeline, 0.0);

    let arm = program.items.iter().find(|i| i.label == "arm").expect("missing arm");

    // Pivot point (50, 0) in local space stays fixed at (150, 100) in world space.
    let world_pivot = arm.transform * kurbo::Point::new(50.0, 0.0);
    assert!(
        (world_pivot.x - 150.0).abs() < 1e-3 && (world_pivot.y - 100.0).abs() < 1e-3,
        "pivot point should stay fixed at (150, 100), got ({}, {})",
        world_pivot.x,
        world_pivot.y
    );

    // Local origin (0, 0) is (-50, 0) relative to pivot -> rotated +90deg -> (0, -50) -> world (150, 50).
    let world_origin = arm.transform * kurbo::Point::ZERO;
    assert!(
        (world_origin.x - 150.0).abs() < 1e-3 && (world_origin.y - 50.0).abs() < 1e-3,
        "local origin rotated +90deg around (50, 0) should land at (150, 50), got ({}, {})",
        world_origin.x,
        world_origin.y
    );

    // Dynamic always override: pivot (30, 0) at (200, 100) stays fixed at (230, 100).
    let dyn_arm = program.items.iter().find(|i| i.label == "dyn_arm").expect("missing dyn_arm");
    let dyn_pivot = dyn_arm.transform * kurbo::Point::new(30.0, 0.0);
    assert!(
        (dyn_pivot.x - 230.0).abs() < 1e-3 && (dyn_pivot.y - 100.0).abs() < 1e-3,
        "dynamic pivot should stay fixed at (230, 100), got ({}, {})",
        dyn_pivot.x,
        dyn_pivot.y
    );
}
