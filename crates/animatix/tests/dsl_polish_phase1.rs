//! Regression and contract tests for DSL Polish Phase 1:
//! - `std/fx::FlowStream` `rad_to_deg` arrowhead rotation
//! - `World::read_property_value_or_default` on 3D `Color` properties & 2D `Ellipse.radius`
//! - 3D `Cylinder.height` per-frame `always` override
//! - 2D `width` / `height` full symmetry (declaration, keyframe assignments, `always`)
//! - 3D silent-degradation diagnostics (`Box3D` face artwork + bevel/pattern, `Space3D` > 4 lights)

use std::path::Path;

use animatix::timeline::property_registry::lookup_property;
use animatix::timeline::{DebugRenderOptions, PropertyValue, SceneDimensions, Timeline};
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode};
use animatix_syntax::module::{ModuleGraph, SourceAccess};

const DIMS: SceneDimensions = SceneDimensions {
    width: 1280,
    height: 720,
};

fn build_report(source: &str) -> (Timeline, Vec<Diagnostic>) {
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    let entry = Path::new("virtual:///dsl_polish_phase1.amx");
    graph.upsert_source(entry.to_path_buf(), source.to_string());
    let mut program = graph.load_program(entry).expect("fixture should parse and load");
    let type_diagnostics = program.typecheck();
    assert!(type_diagnostics.is_empty(), "type diagnostics: {type_diagnostics:?}");
    let expanded = program.expand_components().expect("component expansion");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        animatix::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    (report.output, report.diagnostics)
}

fn build_clean(source: &str) -> Timeline {
    let (timeline, diagnostics) = build_report(source);
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
    timeline
}

#[test]
fn flow_stream_cone_rotation_points_along_axis_directions() {
    let timeline = build_clean(
        r#"
import "std/fx"
#0s
stage: Space3D {
  fx_x: FlowStream(points: {(0, 0, 0), (100, 0, 0)}, arrow_at: {0.5})
  fx_y: FlowStream(points: {(0, 0, 0), (0, 100, 0)}, arrow_at: {0.5})
  fx_z: FlowStream(points: {(0, 0, 0), (0, 0, 100)}, arrow_at: {0.5})
}
"#,
    );
    let rot_schema = lookup_property("rotate_deg").expect("rotate_deg schema");
    let world = timeline.world();

    let read_rot = |prefix: &str| -> [f32; 3] {
        let id = world
            .get_id(&format!("stage.{prefix}.arrow__0"))
            .or_else(|| world.get_id(&format!("{prefix}.arrow__0")))
            .unwrap_or_else(|| panic!("missing FlowStream cone for {prefix}"));
        match world.read_property_value_or_default(id, rot_schema, 0) {
            PropertyValue::Vec3(v) => v,
            other => panic!("expected Vec3 rotate_deg, got {other:?}"),
        }
    };

    let rx = read_rot("fx_x");
    assert!(
        (rx[0]).abs() < 1e-3 && (rx[1] - 90.0).abs() < 1e-2 && rx[2].abs() < 1e-2,
        "fx_x={rx:?}"
    );

    let ry = read_rot("fx_y");
    assert!(
        (ry[0]).abs() < 1e-3 && (ry[1] - 90.0).abs() < 1e-2 && (ry[2] - 90.0).abs() < 1e-2,
        "fx_y={ry:?}"
    );

    let rz = read_rot("fx_z");
    assert!(rz[0].abs() < 1e-3 && rz[1].abs() < 1e-2, "fx_z={rz:?}");
}

#[test]
fn read_property_value_handles_3d_colors_and_2d_ellipse_radius() {
    let timeline = build_clean(
        r#"
#0s
c: Circle(42), at: (200, 200)
e: Ellipse((80, 50)), at: (400, 200)
stage: Space3D,
  fog_color: rgba(0.1, 0.2, 0.3, 1.0),
  section_normal: (0, 0, -1),
  section_cap_color: rgba(0.8, 0.4, 0.2, 1.0),
  point_light_1_color: rgba(0.5, 0.6, 0.7, 1.0),
  point_light_1_radius: 150,
  point_light_1_intensity: 1.5 {
  orb: Sphere(25)
}
"#,
    );
    let world = timeline.world();
    let stage_id = world.get_id("stage").expect("stage");
    for (prop, expected) in [
        ("fog_color", [0.1f32, 0.2, 0.3, 1.0]),
        ("section_cap_color", [0.8, 0.4, 0.2, 1.0]),
        ("point_light_1_color", [0.5, 0.6, 0.7, 1.0]),
    ] {
        let schema = lookup_property(prop).unwrap();
        match world.read_property_value_or_default(stage_id, schema, 0) {
            PropertyValue::Vec4(actual) => {
                for i in 0..4 {
                    assert!(
                        (actual[i] - expected[i]).abs() < 1e-3,
                        "{prop}[{i}] expected {}, got {}",
                        expected[i],
                        actual[i]
                    );
                }
            },
            other => panic!("expected Vec4 for {prop}, got {other:?}"),
        }
    }

    let radius_schema = lookup_property("radius").unwrap();
    let c_id = world.get_id("c").expect("circle");
    assert_eq!(
        world.read_property_value_or_default(c_id, radius_schema, 0),
        PropertyValue::F32(42.0)
    );

    let e_id = world.get_id("e").expect("ellipse");
    // Ellipse((80, 50)) stores half-extents [40, 25]; scalar radius returns min(rx, ry) = 25.
    assert_eq!(
        world.read_property_value_or_default(e_id, radius_schema, 0),
        PropertyValue::F32(25.0)
    );
}

#[test]
fn cylinder_height_always_override_has_no_warning() {
    let (timeline, diagnostics) = build_report(
        r#"
config { duration: 1s }
#0s
stage: Space3D {
  cyl: Cylinder(20, 40)
}
always {
  stage.cyl.height = 40 + 20 * t
}
"#,
    );
    assert!(
        diagnostics.is_empty(),
        "Cylinder.height always override must not emit AlwaysWriteNotAnimatable: {diagnostics:?}"
    );
    let _ = timeline.evaluate(0.5, DIMS);
}

#[test]
fn width_and_height_symmetry_across_decl_keyframes_and_always() {
    let timeline = build_clean(
        r#"
config { duration: 2s }
#0s
box_a: Rect, width: 160, height: 60, at: (300, 200)
box_b: Rect((100, 50)), at: (600, 200)
g: Graph, size: (300, 200), at: (900, 300) {
  curve: PlotCurve(x => x, (-1, 1)), width: 3
}
#0.5s
box_a.width = 240 [0.5s, linear]
box_a.height += 40 [0.5s, linear]
always {
  box_b.width = 180
  box_b.height = 90
}
"#,
    );
    let world = timeline.world();
    let width_schema = lookup_property("width").unwrap();
    let height_schema = lookup_property("height").unwrap();
    let stroke_w_schema = lookup_property("stroke_width").unwrap();

    let box_a = world.get_id("box_a").unwrap();
    assert_eq!(
        world.read_property_value_or_default(box_a, width_schema, 0),
        PropertyValue::F32(160.0)
    );
    assert_eq!(
        world.read_property_value_or_default(box_a, height_schema, 0),
        PropertyValue::F32(60.0)
    );
    // Declaring `width: 160` on Rect must NOT clobber `stroke_width` to 160!
    assert_eq!(
        world.read_property_value_or_default(box_a, stroke_w_schema, 0),
        PropertyValue::F32(0.0)
    );
    // After keyframe animation completes at 1.0s: width = 240, height = 60 + 40 = 100
    assert_eq!(
        world.read_property_value_or_default(box_a, width_schema, 1000),
        PropertyValue::F32(240.0)
    );
    assert_eq!(
        world.read_property_value_or_default(box_a, height_schema, 1000),
        PropertyValue::F32(100.0)
    );

    // Legacy `PlotCurve, width: 3` continues to configure `stroke_width = 3`
    let curve = world.get_id("g.curve").or_else(|| world.get_id("curve")).unwrap();
    assert_eq!(
        world.read_property_value_or_default(curve, stroke_w_schema, 0),
        PropertyValue::F32(3.0)
    );

    // `always` override on `box_b.width` / `box_b.height` updates evaluated bounds cleanly
    let mut backend = None;
    let program = timeline.evaluate_program_with_debug(
        0.5,
        DIMS,
        DebugRenderOptions::default(),
        &mut backend,
    );
    let bounds = *program.precise_bounds.get("box_b").expect("box_b bounds");
    let eval_w = bounds.x1 - bounds.x0;
    let eval_h = bounds.y1 - bounds.y0;
    assert!((eval_w - 180.0).abs() < 1.0, "expected box_b width ~180, got {eval_w}");
    assert!((eval_h - 90.0).abs() < 1.0, "expected box_b height ~90, got {eval_h}");
}

#[test]
fn warns_on_box3d_face_slots_with_bevel_or_pattern_and_space3d_over_4_lights() {
    let (_, diagnostics) = build_report(
        r#"
#0s
stage: Space3D,
  point_light_1_pos: (0, 0, 80),
  point_light_1_radius: 200,
  point_light_1_intensity: 1.0 {
  b: Box3D((80, 80, 80)), bevel: 6, surface_pattern: brushed {
    @top {
      lbl: Text("TOP")
    }
  }
  l1: PointLight, radius: 120, intensity: 1.0
  l2: PointLight, radius: 120, intensity: 1.0
  l3: SpotLight, radius: 150, intensity: 1.0
  l4: SpotLight, radius: 150, intensity: 1.0
}
"#,
    );
    assert!(
        diagnostics.iter().any(|d| {
            d.code == DiagnosticCode::InapplicableProperty
                && d.message.contains("Box3D `b` combines face slot artwork")
        }),
        "expected Box3D face+bevel/pattern warning, got: {diagnostics:?}"
    );
    assert!(
        diagnostics.iter().any(|d| {
            d.code == DiagnosticCode::InapplicableProperty
                && d.message.contains("Space3D `stage` activates 5 local lights")
        }),
        "expected Space3D >4 local lights warning, got: {diagnostics:?}"
    );
}
