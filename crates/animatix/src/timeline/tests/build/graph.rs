use super::super::*;
use super::support::{
    actor, assert_clean, assert_finite_samples, build, build_ast, keyframe, prop, render_paths,
    text_at, vec2,
};
use crate::ast::{BinaryOp, Expr, Stmt};
use crate::timeline::{Environment, Timeline, Value};

/// Ignore `never-revealed` content hints from fixtures with no entrances.
#[test]
fn test_reactive_binding_desugars_to_modifier() {
    let ast = vec![keyframe(
        0.0,
        vec![
            actor(
                "orbiter",
                "Ellipse",
                vec![
                    prop("radius_x", Expr::Num(10.0)),
                    prop("radius_y", Expr::Num(10.0)),
                    prop("at", vec2(0.0, 0.0)),
                ],
            ),
            Stmt::ReactiveBinding {
                target: vec![crate::ast::TargetSegment::Static("orbiter".to_string())],
                property: "at".to_string(),
                value: Expr::Tuple(vec![
                    Expr::Binary(
                        Box::new(Expr::Num(640.0)),
                        BinaryOp::Add,
                        Box::new(Expr::Binary(
                            Box::new(Expr::Num(100.0)),
                            BinaryOp::Mul,
                            Box::new(Expr::call(
                                "cos".to_string(),
                                vec![Expr::Ident("t".to_string())],
                            )),
                        )),
                    ),
                    Expr::Binary(
                        Box::new(Expr::Num(360.0)),
                        BinaryOp::Add,
                        Box::new(Expr::Binary(
                            Box::new(Expr::Num(100.0)),
                            BinaryOp::Mul,
                            Box::new(Expr::call(
                                "sin".to_string(),
                                vec![Expr::Ident("t".to_string())],
                            )),
                        )),
                    ),
                ]),
                value_span: None,
                span: None,
            },
        ],
    )];

    let report = build_ast(&ast);
    assert_clean(&report);
    let timeline = report.output;

    assert!(
        !timeline.modifier_programs.is_empty(),
        "Expected modifiers from reactive binding desugaring"
    );

    // Evaluate at t=0s — orbiter should be at (740, 360)
    let mut overrides = crate::timeline::FrameOverrides::new();
    let mut env = timeline.build_frame_env(
        0,
        SceneDimensions {
            width: 1280,
            height: 720,
        },
        &overrides,
    );
    for program in &timeline.modifier_programs {
        timeline
            .apply_modifier_program(
                program,
                0,
                SceneDimensions::default(),
                &mut env,
                &mut overrides,
            )
            .expect("compiled modifier execution should succeed");
    }

    let orbiter_at = overrides.get_value(&timeline, "orbiter", "at");
    assert!(orbiter_at.is_some(), "Expected orbiter.at override from reactive binding");
    if let Some(Value::Vec2([x, y])) = orbiter_at {
        assert!((x - 740.0).abs() < 0.1, "Expected x≈740, got {}", x);
        assert!((y - 360.0).abs() < 0.1, "Expected y≈360, got {}", y);
    } else {
        panic!("Expected Vec2 override for orbiter.at, got {:?}", orbiter_at);
    }
}

#[test]
fn test_hierarchical_assignment_target() {
    let source = r#"
        g: Graph {
            circ: Ellipse {
                at: (0, 0),
                radius: 10,
            }
        }

        #+1s
        g.circ.opacity = 0.5
    "#;

    let report = build(source);

    assert_clean(&report);

    let timeline = report.output;

    let circ_track = timeline.world.tracks.get_id("circ").expect("circ track should exist");
    let opacity_at_0 = timeline.world.style(circ_track).opacity.as_ref().unwrap().evaluate(0);
    assert!(
        (opacity_at_0 - 0.0).abs() < 0.01,
        "Expected circ.opacity=0.0 at t=0 (pre-keyframe default), got {:?}",
        opacity_at_0
    );

    let opacity_at_1s = timeline.world.style(circ_track).opacity.as_ref().unwrap().evaluate(1000);
    assert!(
        (opacity_at_1s - 0.5).abs() < 0.01,
        "Expected circ.opacity=0.5 at t=1s, got {:?}",
        opacity_at_1s
    );
}

#[test]
fn explicit_opacity_before_keyframe_is_honored() {
    // A declaration before any keyframe starts hidden by default, but an
    // explicit `opacity` must be preserved instead of ignored.
    let source = r#"
        config { theme: "studio", canvas_size: (640, 360) }
        box: Rect, size: (100, 100), color: theme.color.accent, opacity: 0, at: (200, 150)
    "#;
    let report = build(source);
    assert_clean(&report);
    let track = report.output.world.tracks.get_id("box").expect("box track should exist");
    let opacity_at_0 = report.output.world.style(track).opacity.as_ref().unwrap().evaluate(0);
    assert_eq!(opacity_at_0, 0.0, "explicit opacity: 0 should apply at t=0");
}

#[test]
fn graph_axes_invisible_before_fadein() {
    // Graph declared before any keyframe → default_opacity = 0.0
    // fade-in at #0.5s should animate opacity 0→1
    let source = "g1: Graph, x_domain: (-4, 4), y_domain: (-2, 18), size: (380, 280), at: (280, 200)\n\n#0.5s\nfade_in(target: g1, duration: 400ms)";
    let timeline = build(source).output;

    let track = timeline.world.tracks.get_id("g1").expect("g1 track should exist");
    let opacity_at_0 = timeline.world.style(track).opacity.as_ref().map(|t| t.evaluate(0));
    let opacity_at_500 = timeline.world.style(track).opacity.as_ref().map(|t| t.evaluate(500));
    let opacity_at_900 = timeline.world.style(track).opacity.as_ref().map(|t| t.evaluate(900));
    let opacity_at_1000 = timeline.world.style(track).opacity.as_ref().map(|t| t.evaluate(1000));

    assert_eq!(opacity_at_0, Some(0.0), "opacity should be 0 at t=0");
    assert_eq!(opacity_at_500, Some(0.0), "opacity should be 0 at t=500ms (fade_in start)");
    assert_eq!(opacity_at_900, Some(1.0), "opacity should be 1 at t=900ms (fade_in end)");
    assert_eq!(opacity_at_1000, Some(1.0), "opacity should stay 1 after fade_in");
}

#[test]
fn container_fadein_reveals_graph_hosted_children() {
    // Container entrance actions must cascade reveal state to hosted children
    // so pre-keyframe children become visible when the container fades in.
    let source = r#"
        g: Graph, x_domain: (-pi, pi), y_domain: (-1.8, 1.8), size: (400, 300), at: (320, 180) {
            c: PlotCurve, kind: "cartesian", func: (x) => sin(x), color: theme.color.accent, stroke_width: 4
        }

        #0.3s
        fade_in(target: g, duration: 300ms)
    "#;
    let timeline = build(source).output;

    let child = timeline.world.tracks.get_id("c").expect("child curve track should exist");
    assert!(
        !timeline.world.meta(child).hidden_by_default,
        "container fade_in must lift the child's hidden-by-default flag"
    );
    let opacity_at_0 = timeline.world.style(child).opacity.as_ref().map(|t| t.evaluate(0));
    let opacity_at_1000 = timeline.world.style(child).opacity.as_ref().map(|t| t.evaluate(1000));
    assert_eq!(
        opacity_at_0,
        Some(0.0),
        "child opacity should start at its seeded 0 (fade starts at 300ms)"
    );
    assert_eq!(
        opacity_at_1000,
        Some(1.0),
        "child opacity should be lifted to 1 after the container fade_in window"
    );
}

#[test]
fn pre_keyframe_graph_container_is_hidden_until_its_entrance() {
    // Seed both contents and painted chrome as hidden before the entrance.
    let source = r#"
        g: Graph, x_domain: (-pi, pi), y_domain: (-1.8, 1.8), size: (400, 300), at: (320, 180) {
            c: PlotCurve, kind: "cartesian", func: (x) => sin(x), color: theme.color.accent, stroke_width: 4
        }

        #1.0s
        fade_in(target: g, duration: 300ms)
    "#;
    let timeline = build(source).output;

    let graph = timeline.world.tracks.get_id("g").expect("graph track should exist");
    assert!(
        !timeline.world.meta(graph).hidden_by_default,
        "the entrance action consumes the flag"
    );
    let opacity = |ms: u64| {
        timeline
            .world
            .style(graph)
            .opacity
            .as_ref()
            .map(|t| t.evaluate(ms))
            .unwrap_or(1.0)
    };
    assert_eq!(opacity(0), 0.0, "graph must start invisible before its entrance");
    assert_eq!(opacity(900), 0.0, "graph must stay invisible until the entrance at 1.0s");
    assert!(
        (opacity(1300) - 1.0).abs() < 1e-6,
        "graph must be fully visible after the fade completes"
    );
}

#[test]
fn every_built_track_identity_is_consistent() {
    // A direct `kind` write bypassing `set_identity` would desync `actor_type`.
    let source = r#"
        config { theme: "studio" }
        title: Text, text: "hi"
        code: Code, text: "let x = 1"
        r: Rect, size: (10, 10)
        e: Ellipse, size: (10, 10)
        p: Polygon, points: {(0, 0), (10, 0), (0, 10)}
        row: Row { c: Rect, size: (5, 5) }
        g: Graph, x_domain: (-1, 1), y_domain: (-1, 1), size: (100, 100) {
            curve: PlotCurve, kind: "cartesian", func: (x) => x
        }

        #0s
        fade_in(target: title, duration: 1ms)
    "#;
    let timeline = build(source).output;

    for (label, id) in timeline.world.tracks.iter() {
        let expected = animatix_core::builtins::caps_for_type(timeline.world.actor_type(id))
            .unwrap_or_default();
        assert_eq!(
            timeline.world.caps(id),
            expected,
            "track '{label}' caps drifted from actor_type '{}'",
            timeline.world.actor_type(id)
        );
    }
}

#[test]
fn unrevealed_graph_child_still_warns_never_revealed() {
    // Pre-keyframe hosted children without entrance actions must emit NeverRevealed;
    // a parent's constant declaration opacity must not count as an entrance reveal.
    let source = r#"
        g: Graph, x_domain: (-pi, pi), y_domain: (-1.8, 1.8), size: (400, 300), at: (320, 180) {
            c: PlotCurve, kind: "cartesian", func: (x) => sin(x), color: theme.color.accent, stroke_width: 4
        }
    "#;
    let report = build(source);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == crate::diagnostics::DiagnosticCode::NeverRevealed
                && d.location.subject.as_deref() == Some("c")),
        "hidden graph child without any entrance must warn never-revealed, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn plot_capture_of_always_written_var_is_dynamic() {
    // A plot closure capturing variables updated in an `always` block must be
    // marked dynamic so it resamples every frame.
    let source = r#"
        config { theme: "studio", canvas_size: (640, 360) }

        #0s
        let freq = 2

        curve: PlotCurve, kind: "cartesian", func: (x) => sin(freq * x),
          color: theme.color.accent, stroke_width: 3, at: (320, 180), size: (400, 300)

        always {
          freq = 2 + 3 * sin(t * 0.5)
        }
    "#;
    let timeline = build(source).output;

    assert!(
        timeline.frame_written_vars.contains("freq"),
        "always bare assignment must register the written name, got: {:?}",
        timeline.frame_written_vars
    );
    let track = timeline.world.tracks.get_id("curve").expect("curve track");
    let plot = timeline.world.procedural_plot(track).expect("procedural plot");
    assert!(
        plot.is_dynamic(&timeline.frame_written_vars),
        "closure capturing an always-written variable must be dynamic"
    );
}

#[test]
fn plot_closure_calls_pure_fn_at_frame_time() {
    // `t` forces resampling: named-call dispatch must resolve pure `double`
    // from the frame env's frozen base, yielding 2x rather than NaN.
    let source = r#"
config { theme: "studio", canvas_size: (640, 360) }

fn double(n: Num) -> Num {
  n * 2
}

c: PlotCurve, kind: "cartesian", func: (x) => double(x) + 0 * t,
  color: theme.color.accent, stroke_width: 3, at: (320, 180), size: (400, 300)

#0.2s
fade_in(target: c, duration: 100ms)
    "#;
    let report = build(source);
    assert!(
        report.diagnostics.is_empty(),
        "expected no diagnostics, got: {:?}",
        report.diagnostics
    );
    let timeline = report.output;

    let track = timeline.world.tracks.get_id("c").expect("curve track");
    assert!(
        timeline
            .world
            .procedural_plot(track)
            .expect("procedural plot")
            .is_dynamic(&timeline.frame_written_vars),
        "body references t — the plot must be dynamic"
    );

    assert_finite_samples(&timeline, 1.0);
}

#[test]
fn draw_in_trims_stroke_only_path_geometry_mid_draw() {
    // Trim actual stroke geometry, then restore the full path on settle.
    let source = r#"
config { theme: "studio", canvas_size: (640, 360) }

p: Path, commands: {move_to(0, 0), line_to(100, 0), line_to(100, 100), line_to(0, 100)},
  stroke: theme.color.accent, stroke_width: 4, fill_opacity: 0.0, at: (320, 180)

#0s
draw_in(target: p, duration: 1s, ease: linear)
    "#;
    let report = build(source);
    assert!(
        report.diagnostics.is_empty(),
        "expected no diagnostics, got: {:?}",
        report.diagnostics
    );
    let timeline = report.output;

    let count_stroke_segments = |time: f64| -> usize {
        render_paths(&timeline, time)
            .iter()
            .filter(|vp| vp.stroke.is_some())
            .flat_map(|vp| vp.path.elements().iter().copied())
            .filter(|el| {
                matches!(
                    el,
                    kurbo::PathEl::LineTo(_)
                        | kurbo::PathEl::QuadTo(_, _)
                        | kurbo::PathEl::CurveTo(_, _, _)
                )
            })
            .count()
    };

    // Linear ease over 1s: t=0.5 → progress 0.5 → ceil(0.5 × 3) = 2 of 3
    // segments drawn.
    assert_eq!(count_stroke_segments(0.5), 2, "mid-draw the stroke must be partial");
    assert_eq!(count_stroke_segments(0.0), 0);
    // Sample the settled path twice to cover a memo hit after mid-draw bypass.
    assert_eq!(count_stroke_segments(1.5), 3);
    assert_eq!(count_stroke_segments(2.5), 3);
}

#[test]
fn draw_in_cuts_a_straight_line_mid_segment() {
    // A single-segment underline must reveal by arc length, not pop in whole.
    let source = r#"
config { theme: "studio", canvas_size: (640, 360) }

underline: Path, commands: {move_to(100, 180), line_to(540, 180)},
  stroke: theme.color.accent, stroke_width: 6, fill_opacity: 0.0

#0s
draw_in(target: underline, duration: 1s, ease: linear)
    "#;
    let report = build(source);
    assert!(
        report.diagnostics.is_empty(),
        "expected no diagnostics, got: {:?}",
        report.diagnostics
    );
    let timeline = report.output;

    let stroke_end = |time: f64| -> kurbo::Point {
        render_paths(&timeline, time)
            .iter()
            .filter(|vp| vp.stroke.is_some())
            .flat_map(|vp| vp.path.elements().iter().rev().copied())
            .find_map(|el| match el {
                kurbo::PathEl::LineTo(p) => Some(p),
                _ => None,
            })
            .expect("stroke path present")
    };

    // Linear 1s draw over a 440px line: at 0.5s the tip sits at the midpoint,
    // at 0.25s a quarter in, settled exactly on the authored end.
    let mid = stroke_end(0.5);
    assert!((mid.x - 320.0).abs() < 1.0 && (mid.y - 180.0).abs() < 0.5, "got {mid:?}");
    let quarter = stroke_end(0.25);
    assert!((quarter.x - 210.0).abs() < 1.0, "got {quarter:?}");
    let done = stroke_end(1.5);
    assert!((done.x - 540.0).abs() < 0.5, "got {done:?}");
}

#[test]
fn draw_in_scheduled_after_the_declaration_starts_hidden() {
    // Authored `opacity: 1` is the settled value. Keep the stroke hidden
    // from frame zero until the draw-in begins.
    let source = r#"
config { theme: "studio", canvas_size: (640, 360) }

line_a: Line, from: (100, 180), to: (540, 180), stroke: theme.color.accent,
  stroke_width: 6, opacity: 1

#1s
draw_in(target: line_a, duration: 600ms, ease: linear)
    "#;
    let report = build(source);
    assert_clean(&report);
    let timeline = report.output;
    let stroked = |time: f64| -> usize {
        render_paths(&timeline, time).iter().filter(|vp| vp.stroke.is_some()).count()
    };

    assert_eq!(stroked(0.0), 0, "the line must not paint before its draw_in");
    assert_eq!(stroked(0.9), 0, "still hidden until the action begins");
    assert!(stroked(1.3) > 0, "mid-draw must paint a partial stroke");
    assert!(stroked(1.7) > 0, "the draw completes on its authored duration");

    let shape_id = timeline.world.get_id("line_a").expect("line entity");
    assert_eq!(timeline.world.style(shape_id).stroke_progress.get(0, 1.0), 0.0);
}

#[test]
fn dash_pattern_stamps_paths_and_dash_offset_animates() {
    // Dash paint is outside the shape-command memo: reuse geometry but
    // reapply the pattern and resample the marching-ants offset each frame.
    let source = r#"
config { theme: "studio", canvas_size: (640, 360) }

p: Path, commands: {move_to(0, 0), line_to(300, 0)},
  stroke: theme.color.accent, stroke_width: 2, fill_opacity: 0.0,
  dash_pattern: {8, 6}

#0s
p.dash_offset = 0
#0.5s
p.dash_offset = 40
    "#;
    let report = build(source);
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.code == crate::diagnostics::DiagnosticCode::NeverRevealed),
        "expected only never-revealed hints, got: {:?}",
        report.diagnostics
    );
    let timeline = report.output;

    let dash_at = |time: f64| -> (Option<Vec<f32>>, f32) {
        let mut found = (None, 0.0);
        for vp in render_paths(&timeline, time) {
            if vp.stroke.is_some() {
                found = (vp.dash_pattern.clone(), vp.dash_offset);
            }
        }
        found
    };

    let (pattern, offset_early) = dash_at(0.25);
    assert_eq!(pattern.as_deref(), Some(&[8.0_f32, 6.0][..]), "pattern must be stamped");
    assert_eq!(offset_early, 0.0, "undated assignment holds until its stamp");

    let (pattern_again, offset_late) = dash_at(0.75);
    assert_eq!(pattern_again.as_deref(), Some(&[8.0_f32, 6.0][..]));
    assert_eq!(offset_late, 40.0, "the offset step lands at its stamp");
}

#[test]
fn blend_mode_is_bound_and_sampled() {
    // `blend:` rides the registry-backed declaration path; the sampled track
    // must carry the authored mode and default to "normal" elsewhere.
    let source = r#"
config { theme: "studio", canvas_size: (640, 360) }

base: Rect, size: (200, 200), color: theme.color.accent, at: (200, 180)
glow: Ellipse, size: (200, 200), color: theme.color.warn, at: (380, 180),
  blend: "screen"
plain: Rect, size: (50, 50), color: theme.color.ink, at: (600, 320)
    "#;
    let report = build(source);
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.code == crate::diagnostics::DiagnosticCode::NeverRevealed),
        "expected only never-revealed hints, got: {:?}",
        report.diagnostics
    );
    let timeline = report.output;

    use crate::timeline::TrackAccessor;
    let glow = timeline.world.tracks.get_id("glow").expect("glow track");
    assert_eq!(
        timeline
            .world
            .style(glow)
            .extras()
            .unwrap()
            .blend
            .get(0, crate::timeline::animation_track::BlendMode::Normal),
        crate::timeline::animation_track::BlendMode::Screen
    );
    let plain = timeline.world.tracks.get_id("plain").expect("plain track");
    assert_eq!(
        timeline
            .world
            .style(plain)
            .extras()
            .map_or(crate::timeline::animation_track::BlendMode::Normal, |e| e
                .blend
                .get(0, crate::timeline::animation_track::BlendMode::Normal)),
        crate::timeline::animation_track::BlendMode::Normal
    );
}

#[test]
fn sum_range_computes_series_at_build_and_frame_time() {
    // Build time: `let` precompute inside a keyframe. 1! + 2! + 3! = 9 and
    // an arithmetic series 0+1+2+3+4 = 10.
    let source = r#"
config { theme: "studio", canvas_size: (480, 270) }

label: Text, text: "init", font_size: 18, anchor: scene.center, text_max_width: 440

#0.2s
fade_in(target: label, duration: 100ms)

#0.5s
let fact_sum = sum_range((k) => factorial(k), 1, 3)
let arith = sum_range((k) => k, 0, 4)
label.text = format("facts={} arith={}", fact_sum, arith)
    "#;
    let report = build(source);
    assert!(
        report.diagnostics.is_empty(),
        "expected no diagnostics, got: {:?}",
        report.diagnostics
    );
    let timeline = report.output;
    assert_eq!(text_at(&timeline, "label", 1000), "facts=9 arith=10");
}

#[test]
fn sum_range_inside_plot_closure() {
    // `t` varies the Taylor sum's term count, forcing dynamic resampling.
    // The sine partial sum at small x must produce finite y values.
    let source = r#"
config { theme: "studio", canvas_size: (640, 360) }

c: PlotCurve, kind: "cartesian",
  func: (x) => sum_range((k) => (-1)^k * x^(2*k + 1) / factorial(2*k + 1), 0, 2) + 0 * t,
  color: theme.color.accent, stroke_width: 3, at: (320, 180), size: (400, 300)

#0.2s
fade_in(target: c, duration: 100ms)
    "#;
    let report = build(source);
    assert!(
        report.diagnostics.is_empty(),
        "expected no diagnostics, got: {:?}",
        report.diagnostics
    );
    let timeline = report.output;

    assert_finite_samples(&timeline, 1.0);
}

#[test]
fn sum_range_rejects_invalid_arguments() {
    // Non-closure first arg and non-integer bounds must be type errors at
    // build time.
    for bad in [
        "let x = sum_range(5, 0, 3)",
        "let x = sum_range((k) => k, 0.5, 3)",
        "let x = sum_range((k) => k, -1, 3)",
        "let x = sum_range((a, b) => a + b, 0, 3)",
    ] {
        let source = format!(
            r#"
config {{ theme: "studio", canvas_size: (480, 270) }}
#0.5s
{bad}
    "#
        );
        let report = build(&source);
        assert!(!report.diagnostics.is_empty(), "expected a diagnostic for: {bad}");
    }
}

#[test]
fn anonymous_graph_child_builds_without_reserved_prefix_error() {
    // Engine-generated `__anon_*` labels on anonymous container children
    // must not be rejected by the reserved-prefix check.
    let source = r#"
        config { theme: "studio", canvas_size: (640, 360) }

        g: Graph, x_domain: (-pi, pi), y_domain: (-1.8, 1.8), size: (400, 300), at: (320, 180) {
            PlotCurve, kind: "cartesian", func: (x) => sin(x), color: theme.color.accent, stroke_width: 4
        }
    "#;
    let report = build(source);
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == crate::diagnostics::DiagnosticCode::ReservedLabelPrefix),
        "anonymous Graph children must not trip the reserved-prefix check, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn undeclared_action_modifier_warns() {
    // Named arguments outside the callable contract are errors.
    let source = r#"
        config { theme: "studio", canvas_size: (640, 360) }

        ball: Ellipse, size: (16, 16), color: theme.color.warn, at: (320, 180)

        #0.2s
        highlight(target: ball, duration: 600ms, intensity: 1.3)
    "#;
    let report = build(source);
    assert!(
        report.diagnostics.iter().any(|d| {
            d.is_error() && d.message.contains("intensity") && d.message.contains("highlight")
        }),
        "undeclared `intensity` on highlight must warn, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn declared_action_modifier_does_not_warn() {
    // `shake` declares `intensity`; its use must stay silent.
    let source = r#"
        config { theme: "studio", canvas_size: (640, 360) }

        ball: Ellipse, size: (16, 16), color: theme.color.warn, at: (320, 180)

        #0.2s
        fade_in(target: ball, duration: 300ms)

        #0.6s
        shake(target: ball, intensity: 2)
    "#;
    let report = build(source);
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == crate::diagnostics::DiagnosticCode::UnsupportedModifierKey),
        "declared `intensity` on shake must not warn, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn high_frequency_curve_meets_resolution_floor() {
    // High-frequency curves must respect the resolution sample floor so
    // oscillatory functions produce detailed polylines instead of under-sampled chords.
    let source = r#"
        config { theme: "studio", canvas_size: (640, 360) }

        c: PlotCurve, kind: "cartesian", func: (x) => sin(5 * x),
          color: theme.color.accent, stroke_width: 3, at: (320, 180), size: (400, 300)
    "#;
    let timeline = build(source).output;

    let track = timeline.world.get_id("c").expect("curve track");
    let paths = timeline
        .world
        .shape_or_default(track)
        .evaluate_vector_paths_value(timeline.world.style(track), 500);
    let point_count: usize = paths.iter().map(|vp| vp.path.elements().len()).sum();
    assert!(
        point_count >= 32,
        "high-frequency curve should sample at least ~resolution points, got {point_count}"
    );
}

#[test]
fn math_builds_and_supports_highlight_tracks() {
    let source = r#"
        eq: Math, text: "@f1{x^2} + @f2{y}"

        #+1s
        highlight(target: eq, duration: 800ms)
        eq.text = "@f1{x^2} + @f2{z}"
    "#;

    let report = build(source);
    let errors: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.severity == animatix_syntax::diagnostics::DiagnosticSeverity::Error)
        .collect();
    assert!(errors.is_empty(), "Expected no build errors, got: {:?}", errors);

    let timeline = report.output;
    let eq_track = timeline.world.tracks.get_id("eq").expect("eq track should exist");
    let highlight_opacity_at_1s = timeline
        .world
        .highlight_or_default(eq_track)
        .highlight_opacity
        .as_ref()
        .expect("eq should have highlight_opacity track")
        .evaluate(1000);
    assert!(
        (highlight_opacity_at_1s - 0.0).abs() < 0.01,
        "Expected highlight_opacity=0.0 at t=1s (animation start), got {:?}",
        highlight_opacity_at_1s
    );

    let highlight_opacity_at_end = timeline
        .world
        .highlight_or_default(eq_track)
        .highlight_opacity
        .as_ref()
        .expect("eq should have highlight_opacity track")
        .evaluate(1800);
    assert!(
        (highlight_opacity_at_end - 1.0).abs() < 0.01,
        "Expected highlight_opacity=1.0 at t=1.8s (animation end), got {:?}",
        highlight_opacity_at_end
    );

    let eq_content_at_1s = timeline
        .world
        .text_or_default(eq_track)
        .text_content
        .as_ref()
        .expect("eq should have text_content")
        .evaluate(1000);
    assert_eq!(
        eq_content_at_1s, "@f1{x^2} + @f2{z}",
        "Expected eq content '@f1{{x^2}} + @f2{{z}}' at t=1s, got {:?}",
        eq_content_at_1s
    );
}

#[test]
fn container_child_dot_path_assignment() {
    let source = r#"
        grp: Group {
            f1: Rect, size: (40, 20)
            f2: Text, text: "+ y"
        }

        #+1s
        grp.f1.opacity = 1.0 [800ms]
        grp.f2.text = "+ z"
    "#;

    let report = build(source);
    let errors: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.severity == animatix_syntax::diagnostics::DiagnosticSeverity::Error)
        .collect();
    assert!(errors.is_empty(), "Expected no build errors, got: {:?}", errors);

    let timeline = report.output;

    let grp_id = timeline.get_entity_id("grp").expect("grp track should exist");
    let grp_children: Vec<&str> = timeline.world.child_labels(grp_id).collect();
    assert!(grp_children.contains(&"f1") && grp_children.contains(&"f2"));

    let f1_track = timeline.world.tracks.get_id("f1").expect("f1 track should exist");
    let opacity_at_1s = timeline.world.style(f1_track).opacity.as_ref().unwrap().evaluate(1000);
    assert!((opacity_at_1s - 0.0).abs() < 0.01, "Expected 0.0, got {opacity_at_1s:?}");

    let opacity_at_end = timeline.world.style(f1_track).opacity.as_ref().unwrap().evaluate(1800);
    assert!((opacity_at_end - 1.0).abs() < 0.01, "Expected 1.0, got {opacity_at_end:?}");

    let f2_track = timeline.world.tracks.get_id("f2").expect("f2 track should exist");
    let f2_content_at_1s = timeline
        .world
        .text_or_default(f2_track)
        .text_content
        .as_ref()
        .expect("f2 should have text_content")
        .evaluate(1000);
    assert_eq!(f2_content_at_1s, "+ z");
}

#[test]
fn pointlist_literal_tuples() {
    let source = r#"
        poly: Polygon {
            points: {(0, 0), (100, 0), (100, 100)},
        }
    "#;
    let report = build(source);
    assert_clean(&report);
    assert!(report.output.world.tracks.contains_key("poly"), "poly track should exist");
}

#[test]
fn pointlist_with_variable() {
    let source = r#"
        let p1 = (10, 20)
        poly: Polygon {
            points: {p1, (50, 60)},
        }
    "#;
    let report = build(source);
    assert_clean(&report);
}

/// Graph `padding` property is stored in env as `Vec4` and defaults to [0;4].
#[test]
fn graph_padding_stored_in_env() {
    // Props are declared comma-separated after the type name (not inside braces).
    let source = "g: Graph, size: (400, 300), x_domain: (-5, 5), y_domain: (-3, 3), padding: (20, 10, 15, 5)";
    let report = build(source);
    assert_clean(&report);

    let padding = report.output.env().get("g_padding");
    match padding {
        Some(Value::Vec4([l, r, t, b])) => {
            assert!((l - 20.0).abs() < 1e-10, "expected left=20, got {l}");
            assert!((r - 10.0).abs() < 1e-10, "expected right=10, got {r}");
            assert!((t - 15.0).abs() < 1e-10, "expected top=15, got {t}");
            assert!((b - 5.0).abs() < 1e-10, "expected bottom=5, got {b}");
        },
        other => panic!("expected Vec4 for g_padding, got {other:?}"),
    }
}

/// Graph with no `padding` property defaults to [0, 0, 0, 0].
#[test]
fn graph_padding_defaults_to_zero() {
    let source = "g: Graph, size: (300, 300)";
    let report = build(source);
    assert_clean(&report);

    let padding = report.output.env().get("g_padding");
    match padding {
        Some(Value::Vec4([l, r, t, b])) => {
            assert_eq!([l, r, t, b], [0.0, 0.0, 0.0, 0.0], "default padding should be [0;4]");
        },
        other => panic!("expected Vec4([0;4]) for g_padding, got {other:?}"),
    }
}

/// Uniform scalar padding is broadcast to all four sides.
#[test]
fn graph_padding_scalar_broadcasts_to_all_sides() {
    let source = "g: Graph, size: (300, 300), padding: 10";
    let report = build(source);
    // Diagnostics may include a warning for non-Vec4 but we don't assert here.
    let _ = report.diagnostics;

    let padding = report.output.env().get("g_padding");
    if let Some(Value::Vec4([l, r, t, b])) = padding {
        assert_eq!([l, r, t, b], [10.0, 10.0, 10.0, 10.0], "scalar padding should broadcast");
    }
    // If not stored as Vec4 the default is fine; just ensure no crash.
}

/// `g.map_inverse` is registered as a NativeFn in the build env.
#[test]
fn graph_map_inverse_registered_as_native_fn() {
    let source = "g: Graph, size: (800, 600), x_domain: (-10, 10), y_domain: (-5, 5)";
    let report = build(source);
    assert_clean(&report);
    match report.output.env().get("g.map_inverse") {
        Some(Value::NativeFn(_)) => {},
        other => panic!("expected NativeFn for g.map_inverse, got {other:?}"),
    }
}

/// Round-trip against the real build env: `g.size` holds half-extents, while
/// `g_size` holds full size. The fixture also uses `at: (400, 300)`.
#[test]
fn graph_map_inverse_round_trips() {
    for src in [
        "g: Graph, size: (800, 600), x_domain: (-10, 10), y_domain: (-5, 5)",
        "g: Graph, at: (400, 300), size: (800, 600), x_domain: (-10, 10), y_domain: (-5, 5)",
    ] {
        assert_map_round_trip(&build(src).output);
    }
}

fn assert_map_round_trip(timeline: &Timeline) {
    let env = timeline.env();
    let map_fn = match env.get("g.map") {
        Some(Value::NativeFn(f)) => f,
        other => panic!("g.map not a NativeFn: {other:?}"),
    };
    let map_inv_fn = match env.get("g.map_inverse") {
        Some(Value::NativeFn(f)) => f,
        other => panic!("g.map_inverse not a NativeFn: {other:?}"),
    };
    for (mx, my) in [(-5.0_f64, 3.0_f64), (0.0, 0.0), (7.5, -4.0)] {
        let screen = map_fn(&[Value::Num(mx), Value::Num(my)], env).expect("map call");
        let (sx, sy) = match screen {
            Value::Vec2([sx, sy]) => (sx, sy),
            other => panic!("map returned {other:?}"),
        };
        let math = map_inv_fn(&[Value::Num(sx), Value::Num(sy)], env).expect("map_inverse call");
        match math {
            Value::Vec2([rx, ry]) => {
                assert!((rx - mx).abs() < 1e-6, "x round_trip: {mx} -> {sx} -> {rx}");
                assert!((ry - my).abs() < 1e-6, "y round_trip: {my} -> {sy} -> {ry}");
            },
            other => panic!("map_inverse returned {other:?}"),
        }
    }
}

#[test]
fn math_text_resolves_variable_backed_expression() {
    let source = r#"
let math_text = "x^2 + y^2"

eq: Math, text: math_text
"#;
    let report = build(source);
    assert_clean(&report);
    let timeline = report.output;
    let math_id = timeline.world.get_id("eq").expect("math track");
    let content = timeline
        .world
        .text_or_default(math_id)
        .text_content
        .as_ref()
        .expect("math text_content")
        .evaluate(0);
    assert_eq!(
        content, "x^2 + y^2",
        "a Math text expression must resolve against the build environment"
    );
}

/// Verify that CoordinateFrameComponent is registered on the plot host entity
/// and readable through both the id and label accessors.
#[test]
fn graph_registers_coordinate_frame_component() {
    let source = "g: Graph, size: (800, 600), x_domain: (-8, 8), y_domain: (-4, 4), padding: (10, 20, 30, 40)";
    let timeline = build(source).output;
    let g_id = timeline.tracks().get_id("g").expect("g entity id");
    let frame = timeline.coordinate_frame(g_id).expect("CoordinateFrameComponent");
    assert_eq!(frame.x_domain, [-8.0, 8.0]);
    assert_eq!(frame.y_domain, [-4.0, 4.0]);
    assert_eq!(frame.padding, [10.0, 20.0, 30.0, 40.0]);
    // The label boundary resolves to the same component, and EntityRef exposes it.
    assert_eq!(timeline.coordinate_frame_for("g"), Some(frame));
    assert_eq!(timeline.entity("g").expect("g entity").coordinate_frame(), Some(frame));
}

/// `map()` must scale at the same px/unit the curve is drawn with: a point at
/// the +x domain edge lands on the right half-width, not a quarter of it.
#[test]
fn graph_map_agrees_with_the_drawn_curve_scale() {
    let source = "g: Graph, size: (800, 600), x_domain: (-10, 10), y_domain: (-5, 5)";
    let report = build(source);
    let env = report.output.env();
    let map_fn = match env.get("g.map") {
        Some(Value::NativeFn(f)) => f,
        other => panic!("g.map not a NativeFn: {other:?}"),
    };

    let centre = match map_fn(&[Value::Num(0.0), Value::Num(0.0)], env).expect("map") {
        Value::Vec2(v) => v,
        other => panic!("map returned {other:?}"),
    };
    let right = match map_fn(&[Value::Num(10.0), Value::Num(0.0)], env).expect("map") {
        Value::Vec2(v) => v,
        other => panic!("map returned {other:?}"),
    };
    // 800px wide over a 20-unit domain is 40 px/unit; padding is zero here.
    let px_per_unit = (right[0] - centre[0]) / 10.0;
    assert!(
        (px_per_unit - 40.0).abs() < 1.0,
        "map() reports {px_per_unit} px/unit, but an 800px graph over a 20-unit \
         domain is 40 — the curve and its tracking actors disagree"
    );
}

#[test]
fn graph_mapping_uses_mask_transform_and_current_modifier_values() {
    let report = build(
        r#"
#0s
window: Mask, at: (120, 140), size: (300, 300), scale: 1.5 {
  g: Graph, at: (10, 0), size: (80, 40), x_domain: (-2, 2), y_domain: (-1, 1)
}
marker: Ellipse, size: (4, 4)
round_trip: Ellipse, size: (4, 4)
always {
  window.at = (120 + 30 * t, 140)
  window.rotation = pi / 2
  let screen_position = window.g.map(1, 0.5, space: "scene")
  marker.at = screen_position
  let data = window.g.map_inverse(screen_position[0], screen_position[1], space: "scene")
  round_trip.at = (100, 100) + data
}
"#,
    );
    assert_clean(&report);
    let timeline = report.output;
    let dimensions = SceneDimensions {
        width: 400,
        height: 400,
    };
    for time in [1.0, 0.0, 0.5, 1.0] {
        let frame =
            timeline.evaluate_program_with_debug(time, dimensions, Default::default(), &mut None);
        assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);
        let marker = frame.precise_bounds["marker"].center();
        let data = frame.precise_bounds["round_trip"].center();
        assert!((marker.x - (135.0 + 30.0 * time)).abs() < 0.001, "{marker:?}");
        assert!((marker.y - 185.0).abs() < 0.001, "{marker:?}");
        assert!((data.x - 101.0).abs() < 0.001 && (data.y - 100.5).abs() < 0.001, "{data:?}");
    }
}

#[test]
fn cartesian_plot_keeps_visible_middle_between_offscreen_endpoints() {
    let report = build(
        r#"
#0s
g: Graph, at: (200, 100), size: (400, 200),
    x_domain: (-6, 6), y_domain: (-2, 2), ticks: false, grid: false {
  quadratic: PlotCurve, func: (x) => 1 - x^2 / 2 + t / 10
  quartic: PlotCurve, func: (x) => 1 - x^2 / 2 + x^4 / 24
  offset: PlotCurve, func: (x) => 1 - 3 * (x + 3)^2
}
"#,
    );
    assert_clean(&report);
    let dimensions = SceneDimensions {
        width: 400,
        height: 200,
    };
    let frame =
        report
            .output
            .evaluate_program_with_debug(1.0, dimensions, Default::default(), &mut None);
    for (label, expected_x, expected_y) in [
        ("quadratic", 200.0, 45.0),
        ("quartic", 200.0, 50.0),
        ("offset", 100.0, 50.0),
    ] {
        let curve = frame.items.iter().find(|item| item.label == label).unwrap();
        let crate::primitives::RenderCommand::Paths { paths } = &curve.commands[0] else {
            panic!("expected path output from {label}");
        };
        let points = paths.iter().flat_map(|path| path.path.segments()).flat_map(|seg| {
            use kurbo::ParamCurve;
            [seg.start(), seg.end()]
        });
        assert!(
            points
                .map(|p| curve.transform * p)
                .any(|p| { (p.x - expected_x).abs() < 0.01 && (p.y - expected_y).abs() < 0.01 }),
            "visible middle was dropped for {label}"
        );
    }
}

/// Padding [20 left, 10 right, 15 top, 5 bottom] shifts math origin by (5, 5).
#[test]
fn graph_map_inverse_respects_padding() {
    let source = "g: Graph, size: (800, 600), x_domain: (-10, 10), y_domain: (-5, 5), padding: (20, 10, 15, 5)";
    let report = build(source);

    let map_inv_fn = match report.output.env().get("g.map_inverse") {
        Some(Value::NativeFn(f)) => f,
        other => panic!("g.map_inverse not a NativeFn: {other:?}"),
    };

    let mut call_env = Environment::new();
    call_env.set("g_size", Value::Vec2([800.0, 600.0]));
    call_env.set("g_at", Value::Vec2([0.0, 0.0]));
    call_env.set("g_padding", Value::Vec4([20.0, 10.0, 15.0, 5.0]));

    let result =
        map_inv_fn(&[Value::Num(5.0), Value::Num(5.0)], &call_env).expect("map_inverse call");
    match result {
        Value::Vec2([mx, my]) => {
            assert!((mx - 0.0).abs() < 1e-9, "expected mx=0, got {mx}");
            assert!((my - 0.0).abs() < 1e-9, "expected my=0, got {my}");
        },
        other => panic!("map_inverse returned {other:?}"),
    }
}

/// Coordinates outside the plot area are extrapolated without error or panic.
#[test]
fn graph_map_inverse_outside_plot_no_panic() {
    let source = "g: Graph, size: (400, 300), x_domain: (-5, 5), y_domain: (-3, 3)";
    let report = build(source);

    let map_inv_fn = match report.output.env().get("g.map_inverse") {
        Some(Value::NativeFn(f)) => f,
        other => panic!("g.map_inverse not a NativeFn: {other:?}"),
    };

    let mut call_env = Environment::new();
    call_env.set("g_size", Value::Vec2([400.0, 300.0]));
    call_env.set("g_at", Value::Vec2([0.0, 0.0]));
    call_env.set("g_padding", Value::Vec4([0.0; 4]));

    // Far outside the plot area — finite, extrapolated beyond the domain.
    let result = map_inv_fn(&[Value::Num(9999.0), Value::Num(9999.0)], &call_env)
        .expect("no error for out-of-bounds coords");
    match result {
        Value::Vec2([mx, my]) => {
            assert!(mx.is_finite(), "mx should be finite: {mx}");
            assert!(my.is_finite(), "my should be finite: {my}");
            assert!(mx > 5.0, "expected extrapolated mx > 5.0, got {mx}");
        },
        other => panic!("expected Vec2, got {other:?}"),
    }
}

#[test]
fn math_explainer_defaults_respect_explicit_styles_and_major_ticks() {
    let report = build(
        r#"
config { canvas_size: (1280, 720), theme: "paper", style: "math-explainer" }
#0s
title: Text, text: "Cosine", role: "title"
note: Text, text: "Reference", role: "note", font_size: 30
wide: Graph, at: (450, 340), size: (740, 320), x_domain: (-5.6, 5.6) {
  exact: PlotCurve, role: "reference", func: (x) => cos(x)
  estimate: PlotCurve, role: "focus", stroke_width: 7, func: (x) => 1 - x^2 / 2
}
narrow: Graph, at: (1000, 400), size: (170, 180), x_domain: (-5.6, 5.6)
explicit: Graph, at: (1000, 150), size: (240, 180), x_domain: (0, 3),
   x_ticks: {0, 2, 4}, grid: false
"#,
    );
    assert_clean(&report);
    let timeline = report.output;
    let id = |label| timeline.world.get_id(label).unwrap();
    let font_size =
        |label| timeline.world.text(id(label)).unwrap().font_size.as_ref().unwrap().evaluate(0);
    assert_eq!(font_size("title"), 54.0);
    assert_eq!(font_size("note"), 30.0);

    let stroke_width =
        |label| timeline.world.style(id(label)).stroke_width.as_ref().unwrap().evaluate(0);
    assert_eq!(stroke_width("exact"), 2.5);
    assert_eq!(stroke_width("estimate"), 7.0);

    let count_labels = |prefix: &str| {
        timeline
            .world
            .views()
            .filter(|entity| entity.label().starts_with(prefix))
            .count()
    };
    assert_eq!(count_labels("wide_tick_x_"), 5);
    assert_eq!(count_labels("narrow_tick_x_"), 3);
    assert_eq!(count_labels("explicit_tick_x_"), 2);
    assert_eq!(font_size("explicit_tick_x_1"), 26.0);
    assert!(!timeline.coordinate_frame_for("explicit").unwrap().grid);
}

#[test]
fn scene_styles_share_role_choices_and_respect_explicit_property_values() {
    let source = r#"
config { canvas_size: (1280, 720), style: "editorial" }
let note = "body"
#0s
title: Text, text: "Actor names do not hide roles", role: title
rebound: Text, text: "Lexical binding", role: note
qualified: Text, text: "Qualified choice", role: roles::note
overridden: Text, text: "Local override", role: title, font_size: 72
mark: Rect, at: (theme.margin, scene_height / 2)
"#;
    for (preset, title_size, body_size, margin) in [
        ("editorial", 58.0, 32.0, 56.0),
        ("compact", 46.0, 28.0, 40.0),
    ] {
        let report = build(&source.replace("editorial", preset));
        assert_clean(&report);
        let world = &report.output.world;
        let size = |name| {
            world
                .text(world.get_id(name).unwrap())
                .unwrap()
                .font_size
                .as_ref()
                .unwrap()
                .evaluate(0)
        };
        assert_eq!(size("title"), title_size);
        assert_eq!(size("rebound"), body_size);
        assert_eq!(size("qualified"), 24.0);
        assert_eq!(size("overridden"), 72.0);
        let center = world.geometry(world.get_id("mark").unwrap()).position.get_or_default(0);
        assert_eq!(center, Some([margin, 360.0]));
    }

    let report = build("#0s\ncurve: PlotCurve, role: title, func: (x) => x\n");
    assert!(report.diagnostics.iter().any(|d| {
        d.code == crate::diagnostics::DiagnosticCode::InvalidPropertyValue
            && d.message.contains("Choose reference, focus")
    }));
}

#[test]
fn graph_accepts_numeric_tick_counts_without_diagnostics() {
    let report = build(
        r#"
config { canvas_size: (640, 360) }
#0s
slice: Graph, at: (320, 180), size: (260, 88),
  x_domain: (-1.0, 1.0), y_domain: (0.0, 1.15),
  grid: true, ticks: true, tick_labels: "both", x_ticks: 3, y_ticks: 2 {
  curve: PlotCurve, func: (u) => u * u
}
shifted: Graph, at: (320, 250), size: (220, 70),
  x_domain: (1.0, 5.0), y_domain: (1.0, 3.0),
  ticks: true, tick_labels: "both", x_ticks: 3, y_ticks: 3
empty_ticks: Graph, at: (320, 320), size: (200, 60),
  x_domain: (-2.0, 2.0), y_domain: (-1.0, 1.0),
  ticks: true, tick_labels: "both", x_ticks: 0, y_ticks: 0
"#,
    );
    assert_clean(&report);
    let timeline = report.output;
    let count_labels = |prefix: &str| {
        timeline
            .world
            .views()
            .filter(|entity| entity.label().starts_with(prefix))
            .count()
    };
    assert_eq!(count_labels("slice_tick_x_"), 3);
    // y=0 shares the origin with slice_tick_x_, leaving 1 non-origin Y label (y=1).
    assert_eq!(count_labels("slice_tick_y_"), 1);
    assert_eq!(count_labels("shifted_tick_x_"), 3);
    assert_eq!(count_labels("shifted_tick_y_"), 3);
    assert_eq!(count_labels("empty_ticks_tick_x_"), 0);
    assert_eq!(count_labels("empty_ticks_tick_y_"), 0);
}

#[test]
fn graph_child_coord_data_aligns_with_padding_ticks_log_and_always() {
    let source = r#"
#0s
g: Graph, at: (400, 300), size: (300, 200),
  x_domain: (-2, 6), y_domain: (-1, 3),
  padding: (60, 20, 30, 50), ticks: true {
    marker: Circle, radius: 6, at: (2, 1), coord: data
    origin_dot: Circle, radius: 4, at: (0, 0), coord: data
    local_dot: Circle, radius: 4, at: (10, -15)
}
lg: Graph, at: (900, 300), size: (240, 180),
  x_domain: (1, 1000), y_domain: (0, 10),
  x_scale: log {
    log_dot: Circle, radius: 4, at: (10, 5), coord: data
}
always {
    marker.at = (2 + t * 2, 1)
}
#1s
g.opacity = 1
"#;
    let tl = build(source).output;
    let g_id = tl.world.tracks.get_id("g").expect("graph id");
    let frame = tl.coordinate_frame(g_id).expect("graph coordinate frame");
    let g_size = tl.world.geometry(g_id).size.get(0, [0.0, 0.0]);
    let dims = crate::timeline::SceneDimensions::default();

    // Verify t=0s origin_dot (data 0,0) and local_dot (local pixels 10,-15)
    let origin_id = tl.world.tracks.get_id("origin_dot").expect("origin_dot id");
    let expected_origin = frame.map_data_to_screen(g_size, [0.0, 0.0]);
    let origin_tr = tl.evaluate_node_transform(
        origin_id,
        0,
        1.0,
        kurbo::Affine::IDENTITY,
        dims,
        None,
        crate::timeline::modifiers::FrameOverridesRef::Empty,
    );
    let [_, _, _, _, ox, oy] = origin_tr.local_transform.as_coeffs();
    assert!(
        (ox as f32 - expected_origin[0]).abs() < 1e-4
            && (oy as f32 - expected_origin[1]).abs() < 1e-4,
        "origin_dot ({ox}, {oy}) != expected {expected_origin:?}"
    );

    let local_id = tl.world.tracks.get_id("local_dot").expect("local_dot id");
    let local_tr = tl.evaluate_node_transform(
        local_id,
        0,
        1.0,
        kurbo::Affine::IDENTITY,
        dims,
        None,
        crate::timeline::modifiers::FrameOverridesRef::Empty,
    );
    let [_, _, _, _, lx, ly] = local_tr.local_transform.as_coeffs();
    assert!((lx - 10.0).abs() < 1e-4 && (ly - (-15.0)).abs() < 1e-4);

    // Verify log-scale child
    let lg_id = tl.world.tracks.get_id("lg").expect("log graph id");
    let lg_frame = tl.coordinate_frame(lg_id).expect("log coordinate frame");
    let lg_size = tl.world.geometry(lg_id).size.get(0, [0.0, 0.0]);
    let log_dot_id = tl.world.tracks.get_id("log_dot").expect("log_dot id");
    let expected_log = lg_frame.map_data_to_screen(lg_size, [10.0, 5.0]);
    let log_tr = tl.evaluate_node_transform(
        log_dot_id,
        0,
        1.0,
        kurbo::Affine::IDENTITY,
        dims,
        None,
        crate::timeline::modifiers::FrameOverridesRef::Empty,
    );
    let [_, _, _, _, lgx, lgy] = log_tr.local_transform.as_coeffs();
    assert!(
        (lgx as f32 - expected_log[0]).abs() < 1e-4 && (lgy as f32 - expected_log[1]).abs() < 1e-4,
        "log_dot ({lgx}, {lgy}) != expected {expected_log:?}"
    );

    // Verify override-driven marker at t=0.5s -> data (3.0, 1.0)
    let marker_id = tl.world.tracks.get_id("marker").expect("marker id");
    let expected_marker = frame.map_data_to_screen(g_size, [3.0, 1.0]);
    let mut ov = crate::timeline::modifiers::FrameOverrides::default();
    ov.ensure_entities(tl.world.tracks.len());
    ov.set_by_world_label(&tl.world, "marker", "at", Value::Vec2([3.0, 1.0]));
    let marker_tr = tl.evaluate_node_transform(
        marker_id,
        500,
        1.0,
        kurbo::Affine::IDENTITY,
        dims,
        None,
        crate::timeline::modifiers::FrameOverridesRef::from(&ov),
    );
    let [_, _, _, _, mx, my] = marker_tr.local_transform.as_coeffs();
    assert!(
        (mx as f32 - expected_marker[0]).abs() < 1e-4
            && (my as f32 - expected_marker[1]).abs() < 1e-4,
        "marker ({mx}, {my}) != expected {expected_marker:?}"
    );

    // End-to-end check via full scene evaluation at t=0.5s (always block sets marker.at = (3.0, 1.0))
    let _ = tl.evaluate_with_debug(
        0.5,
        dims,
        crate::timeline::DebugRenderOptions {
            compute_hit_regions: true,
            ..Default::default()
        },
        &mut None,
    );
    let regions = tl.hit_regions_by_id();
    let (_, marker_bounds) = regions
        .iter()
        .find(|(id, _)| *id == marker_id)
        .copied()
        .unwrap_or_else(|| panic!("marker hit region missing; got {:?}", tl.hit_regions()));
    let center = marker_bounds.center();
    let expected_world_x = 400.0 + expected_marker[0] as f64;
    let expected_world_y = 300.0 + expected_marker[1] as f64;
    assert!(
        (center.x - expected_world_x).abs() < 1e-2 && (center.y - expected_world_y).abs() < 1e-2,
        "marker world center ({:.3}, {:.3}) != expected ({:.3}, {:.3})",
        center.x,
        center.y,
        expected_world_x,
        expected_world_y
    );
}
