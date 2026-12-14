use super::*;
use crate::timeline::{BuildReport, Timeline};

fn build(source: &str) -> BuildReport<Timeline> {
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default())
}

#[test]
fn open_curves_transport_endpoint_tangents_independently() {
    let source = include_str!("../../../../../tests/fixtures/amx/animation/path-map-open.amx");
    let report = build(&format!("{source}\nlet result = path_map(guide, bend)"));
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let path = to_path(&report.output.env.get("result").unwrap()).unwrap();
    let [
        PathEl::MoveTo(start),
        PathEl::CurveTo(h1, h2, join),
        PathEl::CurveTo(h3, h4, end),
    ] = path.elements()
    else {
        panic!("an open cubic and an elevated quadratic: {:?}", path.elements())
    };
    // Independently expand f(x + s*dx) = f(x) + s*2*x*dx/80 + s²*dx²/80.
    let tangent_y = |x: f64, dx: f64| (2.0 * x * dx + 0.01 * dx * dx) / 80.0;
    let expected = [
        Point::new(-60.0, 45.0),
        Point::new(-48.0, 45.0 - 40.0 + tangent_y(-60.0, 12.0)),
        Point::new(-28.0, 30.0 + tangent_y(0.0, -28.0)),
        Point::new(0.0, 0.0),
        Point::new(44.0 / 3.0, -20.0 + tangent_y(0.0, 44.0 / 3.0)),
        Point::new(50.0 - 56.0 / 3.0, 36.25 - 70.0 / 3.0 + tangent_y(50.0, -56.0 / 3.0)),
        Point::new(50.0, 36.25),
    ];
    for (got, want) in [start, h1, h2, join, h3, h4, end].into_iter().zip(expected) {
        assert!(got.distance(want) < 1e-9, "{got:?}, expected {want:?}");
    }
}

#[test]
fn mapping_keeps_implicit_closing_edges_and_disconnected_subpaths() {
    let report = build(
        r#"
let transform = (p) => (p.x + 3, p.y + p.x * p.x)
let routes = {move_to(1, 0), line_to(4, 0), close(), line_to(1, 3), move_to(9, 1), close()}
let mapped = path_map(routes, transform, handle_scale: 1)
#0s
dot: Ellipse, size: (2, 2)
move(target: dot, along: mapped, duration: 1s)
"#,
    );
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let path = to_path(&report.output.env.get("mapped").unwrap()).unwrap();
    assert_eq!(
        path.elements(),
        &[
            PathEl::MoveTo((4., 1.).into()),
            PathEl::CurveTo((5., 4.).into(), (6., 9.).into(), (7., 16.).into()),
            PathEl::CurveTo((6., 9.).into(), (5., 4.).into(), (4., 1.).into()),
            PathEl::ClosePath,
            PathEl::CurveTo((4., 2.).into(), (4., 3.).into(), (4., 4.).into()),
            PathEl::MoveTo((12., 82.).into()),
            PathEl::ClosePath,
        ]
    );
}

#[test]
fn mapping_normalized_relative_svg_uses_the_same_absolute_anchors_and_controls() {
    use crate::timeline::{evaluate_expr, path_data::parse_svg_path_data};
    let report = build(
        r#"
let bend = (p) => (p.x, p.y + p.x * p.x)
let absolute = {
    move_to(2,3), line_to(6,2), quad_to(7,4,9,11), curve_to(11,10,12,13,14,15), close(),
    line_to(3,5), move_to(8,8), line_to(16,8), close(), move_to(9,7)
}
let expected = path_map(absolute, bend)
"#,
    );
    let env = &report.output.env;
    let relative = parse_svg_path_data("m2 3 4 -1 q1 2 3 9 c2 -1 3 2 5 4 z l1 2 m5 3 l8 0 Z m1 -1");
    let args = [
        evaluate_expr(&relative, env).unwrap(),
        env.get("bend").unwrap(),
        Value::Num(0.01),
    ];
    assert_eq!(
        to_path(&path_map(&args, env).unwrap()).unwrap().elements(),
        to_path(&env.get("expected").unwrap()).unwrap().elements(),
    );
}

#[test]
fn invalid_mapping_diagnoses_the_offending_geometry_without_writing_a_partial_path() {
    for (commands, message) in [
        (
            "path_map({move_to(0,0),line_to(2,1)}, (p) => (exp(p.x * 1000), p.y))",
            "finite Vec2",
        ),
        ("path_map({line_to(2,1)}, (p) => p)", "begin with move_to"),
        ("path_map({move_to(0,0)}, (p) => p, handle_scale: 0)", "handle_scale"),
        ("path_map({move_to(0,0), 42}, (p) => p)", "invalid path command"),
        (r#"path_map("m2 3 l4 -1", (p) => p)"#, "expects List<Any>"),
    ] {
        let report = build(&format!(
            "#0s\np: Path, commands: {{move_to(0,0),line_to(25,0)}}\n#1s\np.commands = {commands}"
        ));
        assert!(
            report.diagnostics.iter().any(|d| d.message.contains(message)),
            "{:?}",
            report.diagnostics
        );
        let frame = report.output.evaluate_program_with_debug(
            1.0,
            crate::timeline::SceneDimensions {
                width: 100,
                height: 100,
            },
            Default::default(),
            &mut None,
        );
        let actor = frame.items.iter().find(|actor| actor.label == "p").unwrap();
        let crate::primitives::RenderCommand::Paths { paths } = &actor.commands[0] else {
            panic!("existing path disappeared")
        };
        assert!(
            paths.iter().any(|path| path.path.elements()
                == [
                    PathEl::MoveTo(Point::ORIGIN),
                    PathEl::LineTo((25., 0.).into())
                ]),
            "invalid mapping changed the previous path"
        );
    }
}
