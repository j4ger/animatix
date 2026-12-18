//! P0 property, plot inheritance, heterogeneous array, and parameterized `canvas_size` contracts.

use super::support::*;
use crate::diagnostics::DiagnosticCode;
use crate::timeline::property_engine::PropertyValue;
use crate::timeline::property_registry::lookup_property;

#[test]
fn size_readback_returns_full_dimensions_while_storage_stays_half_size() {
    let source = r#"
#0s
box: Rect, at: (200, 200), size: (240, 120)
let full_sz = box.size
let full_w = box.size.x
let full_h = box.size.y
marker: Rect, at: (full_w, full_h), size: full_sz
always {
    follower.at = (box.size.x, box.size.y)
}
follower: Ellipse, at: (0, 0), size: (20, 20)
"#;
    let tl = build_clean(source);
    let box_id = tl.get_entity_id("box").expect("box");
    // Internal track storage remains half-extents for GUI/rendering compatibility.
    assert_eq!(
        tl.world
            .read_property_value_or_default(box_id, lookup_property("size").unwrap(), 0),
        PropertyValue::Vec2([120.0, 60.0])
    );

    // Build-time reads observe full (240, 120).
    let marker_id = tl.get_entity_id("marker").expect("marker");
    let marker_pos = tl
        .world
        .geometry(marker_id)
        .position
        .as_ref()
        .expect("marker position track")
        .evaluate(0);
    assert!((marker_pos[0] - 240.0).abs() < 1e-3);
    assert!((marker_pos[1] - 120.0).abs() < 1e-3);
    assert_eq!(
        tl.world
            .read_property_value_or_default(marker_id, lookup_property("size").unwrap(), 0),
        PropertyValue::Vec2([120.0, 60.0])
    );

    // Frame-time `always` reads also observe full (240, 120).
    use crate::timeline::modifier_runtime::ir::execute_modifier_ir;
    use crate::timeline::modifiers::ModifierOverrides;
    let mut overrides = ModifierOverrides::default();
    let mut env = tl.build_frame_env(
        0,
        crate::timeline::SceneDimensions {
            width: 1280,
            height: 720,
        },
        &std::collections::HashMap::new(),
    );
    for program in &tl.modifier_programs {
        execute_modifier_ir(program, &mut env, &mut overrides).expect("modifier execution");
    }
    let follower_at = overrides
        .get("follower")
        .and_then(|props| props.get("at"))
        .expect("follower.at override");
    assert_eq!(follower_at, &crate::timeline::Value::Vec2([240.0, 120.0]));
}

#[test]
fn graph_children_inherit_host_dimensions_and_domains_without_500_fallback() {
    let source = r#"
#0s
g: Graph, at: (640, 360), size: (640, 320), x_domain: (-2, 4), y_domain: (-1, 3) {
    curve: PlotCurve, kind: "cartesian", func: (x) => x
    vf: VectorField, func: (x, y) => (1, 0), density: 4
    hm: Heatmap, func: (x, y) => x + y, resolution: 4
    cs: ContourSet, func: (x, y) => x * x + y * y, levels: {1, 2}, resolution: 8
    bc: BarChart, data: {("A", 1), ("B", 2)}
}
"#;
    let tl = build_clean(source);

    // PlotCurve stores full size in ProceduralPlot.p_size.
    let curve_id = tl.get_entity_id("curve").expect("curve");
    let curve_plot = tl.world.procedural_plot(curve_id).expect("curve procedural plot");
    assert_eq!(curve_plot.p_x_domain, [-2.0, 4.0]);
    assert_eq!(curve_plot.p_y_domain, [-1.0, 3.0]);
    assert_eq!(curve_plot.p_size, [640.0, 320.0]);

    // Field plots store half-size in ProceduralPlot.p_size (320, 160 -> 640x320 full).
    for label in ["vf", "hm", "cs"] {
        let id = tl.get_entity_id(label).expect(label);
        let plot = tl.world.procedural_plot(id).expect("field procedural plot");
        assert_eq!(plot.p_x_domain, [-2.0, 4.0], "{label} x_domain");
        assert_eq!(plot.p_y_domain, [-1.0, 3.0], "{label} y_domain");
        assert_eq!(plot.p_size, [320.0, 160.0], "{label} half size");
    }

    // Hosted BarChart inherits host size on its geometry track too.
    let bc_id = tl.get_entity_id("bc").expect("bc");
    assert_eq!(
        tl.world
            .read_property_value_or_default(bc_id, lookup_property("size").unwrap(), 0),
        PropertyValue::Vec2([320.0, 160.0])
    );
}

#[test]
fn plot_sampling_floors_warn_and_clamp_to_two() {
    let source = r#"
#0s
g: Graph, at: (640, 360), size: (400, 300), x_domain: (-2, 2), y_domain: (-2, 2) {
    vf: VectorField, func: (x, y) => (1, 0), density: 1
    hm: Heatmap, func: (x, y) => x + y, resolution: 1
}
"#;
    let report = build(source);
    let warnings: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == DiagnosticCode::InvalidPropertyValue && !d.is_error())
        .collect();
    assert!(
        warnings.iter().any(|d| d.message.contains("density")),
        "expected density floor warning, got: {:?}",
        report.diagnostics
    );
    assert!(
        warnings.iter().any(|d| d.message.contains("resolution")),
        "expected resolution floor warning, got: {:?}",
        report.diagnostics
    );

    let vf_id = report.output.get_entity_id("vf").expect("vf");
    assert_eq!(report.output.world.procedural_plot(vf_id).unwrap().density, 2);
    let hm_id = report.output.get_entity_id("hm").expect("hm");
    assert_eq!(report.output.world.procedural_plot(hm_id).unwrap().resolution, 2);
}

#[test]
fn heterogeneous_array_diagnoses_inapplicable_properties_across_all_write_forms() {
    let source = r#"
#0s
item[0]: Rect, size: (100, 100)
item[1]: Text, text: "hello"

#1s
item[0].font_size = 24
for i in range(0, 2) {
    item[i].corner_radius = 6
}
item[*].text = "bad_wildcard"
item[0..=1].letter_spacing = 2
item[*].opacity = 0.5

always {
    item[0].text = "bad_always_static"
    item[i].corner_radius = 8
}
"#;
    let report = build(source);
    let inapplicable: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == DiagnosticCode::InapplicableProperty)
        .collect();

    // Expect diagnostics for:
    // 1. static index: item__0.text
    // 2. runtime loop index: item__1.corner_radius
    // 3. wildcard broadcast: item__0.text
    // 4. slice broadcast: item__1.corner_radius
    // 5. always static: item__0.text
    // 6. always indexed: item__1.corner_radius
    assert!(
        inapplicable.len() >= 6,
        "expected >= 6 InapplicableProperty warnings, got {}: {:?}",
        inapplicable.len(),
        inapplicable
    );
    assert!(
        inapplicable.iter().all(|d| !d.message.contains("opacity")),
        "shared `opacity` property must not trigger InapplicableProperty: {:?}",
        inapplicable
    );
}

#[test]
fn parameterized_canvas_size_expressions_evaluate_in_timeline_and_inputs() {
    let source = r#"
let W = 1280
config { canvas_size: (W, W * 9 / 16) }
#0s
box: Rect, at: (scene_width / 2, scene_height / 2), size: (100, 100)
"#;
    let tl = build_clean(source);
    assert_eq!(tl.configured_canvas_size(), Some((1280, 720)));
    let box_id = tl.get_entity_id("box").expect("box");
    let pos = tl
        .world
        .geometry(box_id)
        .position
        .as_ref()
        .expect("box position track")
        .evaluate(0);
    assert!((pos[0] - 640.0).abs() < 1e-3);
    assert!((pos[1] - 360.0).abs() < 1e-3);

    // Input preparation uses the same canvas_size evaluation.
    let ast = parse(source);
    let (env, diags) = crate::timeline::build::prepare_input_environment(
        &ast,
        &std::collections::HashMap::new(),
        &[],
        None,
        None,
    );
    assert!(diags.is_empty(), "prepare_input_environment diagnostics: {diags:?}");
    assert_eq!(env.get("scene_width"), Some(crate::timeline::Value::Num(1280.0)));
    assert_eq!(env.get("scene_height"), Some(crate::timeline::Value::Num(720.0)));

    // Non-integer computed canvas_size produces InvalidConfigValue error.
    let bad = build("let W = 100\nconfig { canvas_size: (W, W / 3) }\n#0s\na: Rect\n");
    assert!(
        bad.diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::InvalidConfigValue && d.is_error()),
        "non-integer canvas_size must error: {:?}",
        bad.diagnostics
    );
}
