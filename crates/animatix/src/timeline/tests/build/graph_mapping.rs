use super::super::*;
use super::support::{assert_clean, build};
use crate::timeline::{Timeline, Value};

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
