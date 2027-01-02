//! Integration tests for actor constructors, aliases, direct assignments, and coordinates:
//! - Positional constructors, `Circle` alias, `Ellipse.radius`, `src`/`url` and
//!   `extent`/`size` aliases, and `resource_paths` binding.
//! - Direct primary-property assignments (`actor = expr`, `sorted[0]`,
//!   `always { sorted[i] = ... }`), `pub default`, and target diagnostics.
//! - Per-axis `%` coordinates, parent-container `%` normalization,
//!   `anchor: center`, `at: center`, and shadowable `w`/`h`/`center`.

use std::collections::BTreeMap;
use std::path::Path;

use animatix_syntax::diagnostics::DiagnosticCode;
use animatix_syntax::module::ModuleGraph;

use super::support::{
    build_clean, build_ignoring_warnings, build_with_modules, property_value, text_at,
};
use super::*;
use crate::timeline::{PropertyValue, SceneDimensions, Value};

#[test]
fn prd_example_a_space3d_tube_and_percent_text_build_cleanly() {
    let source = r#"
let helix = (t) => (cos(t), sin(t), t)
let pitch = 15

#0s
scene_3d: Space3D, anchor: center, view: ortho(0, 0) {
  wire: Tube(helix, (0, 3 * tau / 2)), radius: 5, color: #f9b980
}

angle: Text("View elevation  {pitch}°"), at: (50%, 85%), font_size: 22, color: #c4d2df
"#;
    let timeline = build_clean(source);
    assert_eq!(text_at(&timeline, "angle", 0), "View elevation  15°");

    let pos_3d = timeline
        .resolve_actor_world_position("scene_3d", 0, [1280.0, 720.0])
        .expect("scene_3d position");
    assert!(
        (pos_3d[0] - 640.0).abs() < 1e-3 && (pos_3d[1] - 360.0).abs() < 1e-3,
        "got {pos_3d:?}"
    );

    let pos_angle = timeline
        .resolve_actor_world_position("angle", 0, [1280.0, 720.0])
        .expect("angle position");
    assert!(
        (pos_angle[0] - 640.0).abs() < 1e-3 && (pos_angle[1] - 612.0).abs() < 1e-3,
        "expected (640, 612) for (50%, 85%), got {pos_angle:?}"
    );
}

#[test]
fn circle_alias_and_ellipse_radius_build_and_animate_identically() {
    let source = r#"
#0s
c_pos: Circle(18), at: (100, 100)
c_named: Circle, radius: 18, at: (200, 100)
e_rad: Ellipse, radius: 18, at: (300, 100)
e_size: Ellipse, size: (36, 36), at: (400, 100)

#0.5s
c_pos.radius = 24 [0.5s]
always {
  e_size.radius = 30
}
"#;
    let timeline = build_clean(source);
    let read_size = |label: &str, ms: u64| -> [f32; 2] {
        let id = timeline.world.get_id(label).expect(label);
        timeline.world.geometry(id).size.get(ms, [0.0, 0.0])
    };
    assert_eq!(read_size("c_pos", 0), [18.0, 18.0]);
    assert_eq!(read_size("c_named", 0), [18.0, 18.0]);
    assert_eq!(read_size("e_rad", 0), [18.0, 18.0]);
    assert_eq!(read_size("e_size", 0), [18.0, 18.0]);

    // Animated `.radius` assignment interpolates `[18, 18]` -> `[24, 24]`.
    assert_eq!(read_size("c_pos", 750), [21.0, 21.0]);
    assert_eq!(read_size("c_pos", 1000), [24.0, 24.0]);

    // Frame modifier `always { e_size.radius = 30 }` under #0.5s overrides half-size at t >= 0.5s to `[30, 30]` (diameter 60).
    let mut filter_backend = None;
    let program = timeline.evaluate_program_with_debug(
        0.5,
        SceneDimensions::default(),
        DebugRenderOptions::default(),
        &mut filter_backend,
    );
    let e_size_bounds = program.precise_bounds.get("e_size").expect("e_size bounds");
    assert!(
        (e_size_bounds.width() - 60.0).abs() < 1.0 && (e_size_bounds.height() - 60.0).abs() < 1.0,
        "expected diameter 60x60 for radius 30, got {e_size_bounds:?}"
    );
}

/// needs the `image-decode` feature: it writes real PNGs through the `image` crate
#[cfg(feature = "image-decode")]
#[test]
fn positional_constructors_and_src_extent_aliases_work_including_resource_paths() {
    let temp = crate::test_support::temp_dir("p1-positional-media");
    let assets_dir = temp.path().join("assets");
    std::fs::create_dir_all(&assets_dir).unwrap();
    let png_a = assets_dir.join("a.png");
    let png_b = assets_dir.join("b.png");
    let png_updated = assets_dir.join("updated.png");
    let svg_c = assets_dir.join("c.svg");
    let rgba = ::image::RgbaImage::from_raw(4, 4, vec![255; 64]).unwrap();
    rgba.save(&png_a).unwrap();
    rgba.save(&png_b).unwrap();
    rgba.save(&png_updated).unwrap();
    std::fs::write(
        &svg_c,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><rect x="0" y="0" width="24" height="24"/></svg>"#,
    )
    .unwrap();

    let source = r#"
pub component Pill(title: Str, bg: Color = #224466) {
  pub default self.label.text
  box: Rect, extent: (120, 40), color: bg
  label: Text(title)
}

#0s
empty: Rect()
mixed: Rect((100, 40), color: #ff0000)
img_pos: Image("assets/a.png")
img_src: Image, src: "assets/b.png"
badge: Svg("assets/c.svg")
pill: Pill("Ready")

#1s
mixed.extent = (200, 80) [0.5s]
img_pos = "assets/updated.png"
"#;
    // Resolve relative resource paths through `resource_paths::load`, then expand & build cleanly.
    let mut graph =
        ModuleGraph::new().with_source_access(animatix_syntax::module::SourceAccess::SourcesOnly);
    let entry = temp.path().join("main.amx");
    let (raw, mapped) = crate::resource_paths::load(&mut graph, &entry, Some(source), None)
        .expect("resource_paths::load");
    let resolved_program = mapped.expect("resource-bearing scene should map resource paths");
    let _ = raw;
    let expanded = resolved_program.expand_components().expect("expand");
    let res_report = Timeline::build_with_options(
        &expanded.statements,
        &resolved_program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&resolved_program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        res_report.diagnostics.iter().all(|d| !d.is_error()),
        "resource_paths build errors: {:?}",
        res_report.diagnostics
    );
    let timeline = res_report.output;

    let mixed_id = timeline.world.get_id("mixed").unwrap();
    assert_eq!(timeline.world.geometry(mixed_id).size.get(0, [0.0, 0.0]), [50.0, 20.0]);
    assert_eq!(timeline.world.geometry(mixed_id).size.get(1500, [0.0, 0.0]), [100.0, 40.0]);
    assert_eq!(text_at(&timeline, "pill.label", 0), "Ready");

    let assets_for = |label: &str| -> Vec<String> {
        let mut paths: Vec<String> =
            timeline.asset_cache().assets_for(label).map(|p| (*p).clone()).collect();
        paths.sort();
        paths
    };
    let png_a_str = png_a.display().to_string();
    let png_b_str = png_b.display().to_string();
    let png_updated_str = png_updated.display().to_string();
    let svg_c_str = svg_c.display().to_string();

    let mut expected_img_pos = vec![png_a_str, png_updated_str];
    expected_img_pos.sort();
    assert_eq!(assets_for("img_pos"), expected_img_pos);
    assert_eq!(assets_for("img_src"), vec![png_b_str]);
    assert_eq!(assets_for("badge"), vec![svg_c_str]);
}

#[test]
fn direct_assignments_and_pub_default_work_in_keyframes_and_always() {
    let source = r#"
pub component Card(value: Str = "0") {
  pub default self.digit.text as label
  digit: Text(value), font_size: 20
}

#0s
caption: Text("Old")
formula: Math("x")
score: Counter(0)
sorted: Row {
  sorted[0]: Card("1")
  sorted[1]: Card("2")
}
card: Card("3")
let k = 1

#0.5s
caption = "New"
formula = $$ E = mc^2 $$
score = 100 [0.8s, out]
sorted[0] = "9"
card.label = "7"

always {
  let x = 2
  x = x + 1
  sorted[k] = format("{floor(x)}")
}
"#;
    let report = build_with_modules(source);
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let timeline = report.output;

    assert_eq!(text_at(&timeline, "caption", 500), "New");
    assert_eq!(text_at(&timeline, "formula", 500), "E = mc^2");
    assert_eq!(text_at(&timeline, "sorted__0.digit", 500), "9");
    assert_eq!(text_at(&timeline, "card.digit", 500), "7");

    let score_val = property_value(&timeline, "score", "value", 1300);
    assert_eq!(score_val, Some(PropertyValue::F32(100.0)));

    // Verify `always { sorted[k] = ... }` + local `let x = 2; x = x + 1` evaluates to "3".
    let mut overrides = crate::timeline::FrameOverrides::new();
    let mut eval_env = timeline.build_frame_env(500, SceneDimensions::default(), &overrides);
    for prog in &timeline.modifier_programs {
        timeline
            .apply_modifier_program(
                prog,
                500,
                SceneDimensions::default(),
                &mut eval_env,
                &mut overrides,
            )
            .expect("modifier program executes cleanly");
    }
    assert_eq!(
        overrides.get_value(&timeline, "sorted__1.digit", "text"),
        Some(&Value::Str("3".to_string()))
    );
}

#[test]
fn direct_assignment_errors_on_unsupported_targets_and_duplicate_or_missing_pub_default() {
    // 1. Built-ins with value_prop: None give exact PRD R3.3 error wording.
    for (source, label) in [
        ("#0s\nbox: Rect((100, 40))\n#1s\nbox = \"x\"", "box"),
        ("#0s\ndot: Circle(18)\n#1s\ndot = 20", "dot"),
        ("#0s\nseg: Line((0, 0), (10, 10))\n#1s\nseg = (1, 1)", "seg"),
        ("#0s\ngrp: Group { Text(\"hi\") }\n#1s\ngrp = \"x\"", "grp"),
    ] {
        let (_, diags) = build_ignoring_warnings(source);
        let expected = format!(
            "{label} does not support direct assignment; specify a property like {label}.at or {label}.size"
        );
        assert!(
            diags.iter().any(|d| d.is_error()
                && d.code == DiagnosticCode::InvalidAssignmentTarget
                && d.message == expected),
            "expected exact error `{expected}` for `{source}`, got: {diags:?}"
        );
    }

    // 2. Single `pub self...` without `default` MUST NOT implicitly enable direct assignment.
    let single_pub_no_default = r#"
pub component Cell(value: Str = "0") {
  pub self.digit.text
  digit: Text(value)
}
#0s
c: Cell("7")
#1s
c = "9"
"#;
    let report = build_with_modules(single_pub_no_default);
    assert!(
        report.diagnostics.iter().any(|d| {
            d.is_error()
                && d.code == DiagnosticCode::InvalidAssignmentTarget
                && d.message.contains("pub default")
        }),
        "expected PRD component direct-assign error when `pub default` is absent, got: {:?}",
        report.diagnostics
    );

    // 3. Duplicate `pub default` produces an error.
    let dup_default = r#"
pub component Bad() {
  pub default self.a.text
  pub default self.b.text
  a: Text("a")
  b: Text("b")
}
#0s
bad: Bad()
"#;
    let mut modules = ModuleGraph::new();
    let program = modules
        .load_program_with_source(Path::new("virtual:///dup_default_rt.amx"), Some(dup_default))
        .expect("load");
    let expanded_err = program.expand_components().expect_err("duplicate `pub default` must error");
    assert!(
        expanded_err.to_string().contains("pub default"),
        "expected `pub default` error, got: {expanded_err}"
    );
}

#[test]
fn percent_coords_parent_normalization_and_shadowable_canvas_builtins() {
    let source = r#"
config { canvas: (1000, 600) }

#0s
mixed_y: Circle(10), at: (50%, 100)
mixed_x: Circle(10), at: (120, 85%)
affine_pos: Circle(10), at: (50% + 20, 85% - 10)
center_dot: Circle(10), at: center
scene_dot: Circle(10), at: scene.center
anchored_box: Rect((40, 20)), anchor: center
wh_box: Rect, size: (w * 0.5, h * 0.25), at: center

panel: Rect, size: (400, 200), at: (640, 360) {
  child_pct: Circle(8), at: (25%, 50%)
}

grp: Group {
  unbounded_pct: Circle(8), at: (50%, 85%)
}
"#;
    let timeline = build_clean(source);
    let pos = |label: &str| {
        timeline.resolve_actor_world_position(label, 0, [1000.0, 600.0]).expect(label)
    };
    assert_eq!(pos("mixed_y"), [500.0, 100.0]);
    assert_eq!(pos("mixed_x"), [120.0, 510.0]);
    assert_eq!(pos("affine_pos"), [520.0, 500.0]);
    assert_eq!(pos("center_dot"), [500.0, 300.0]);
    assert_eq!(pos("scene_dot"), [500.0, 300.0]);
    assert_eq!(pos("anchored_box"), [500.0, 300.0]);
    assert_eq!(pos("wh_box"), [500.0, 300.0]);
    let wh_id = timeline.world.get_id("wh_box").unwrap();
    assert_eq!(timeline.world.geometry(wh_id).size.get(0, [0.0, 0.0]), [250.0, 75.0]);

    // Sized parent container (`Rect` 400x200 at (640, 360)) normalizes `(25%, 50%)` to `(640 - 100, 360)`.
    assert_eq!(pos("child_pct"), [540.0, 360.0]);
    // Unsized `Group` falls back to scene coordinates `(50% * 1000, 85% * 600) = (500, 510)`.
    assert_eq!(pos("unbounded_pct"), [500.0, 510.0]);

    // Shadowing `w`, `h`, `center` via `let` AND `runtime_inputs`.
    let shadowed_let = r#"
let w = 200
let h = 100
let center = (111, 222)
#0s
box: Rect, size: (w, h), at: center
"#;
    let tl_let = build_clean(shadowed_let);
    let box_id = tl_let.world.get_id("box").unwrap();
    assert_eq!(tl_let.world.geometry(box_id).size.get(0, [0.0, 0.0]), [100.0, 50.0]);
    assert_eq!(
        tl_let.resolve_actor_world_position("box", 0, [1000.0, 600.0]),
        Some([111.0, 222.0])
    );

    let shadowed_runtime_inputs = r#"
config { runtime_inputs: {"w", "h", "center"} }
#0s
box: Circle(10), at: (10, 10)
always {
  box.at = (center + w * 0.1, h * 0.25)
}
"#;
    let tl_ri = build_clean(shadowed_runtime_inputs);
    let ri = tl_ri
        .validate_runtime_inputs(&BTreeMap::from([
            ("w".to_string(), 100.0),
            ("h".to_string(), 200.0),
            ("center".to_string(), 300.0),
        ]))
        .expect("runtime inputs validate");
    let mut filter_backend = None;
    let frame = tl_ri
        .evaluate_program_with_inputs(
            0.0,
            SceneDimensions::default(),
            DebugRenderOptions::default(),
            &mut filter_backend,
            &ri,
        )
        .expect("evaluate with runtime inputs");
    let box_pos = frame
        .items
        .iter()
        .find(|item| item.label == "box")
        .expect("box item")
        .transform
        .translation();
    assert!(
        (box_pos.x - 310.0).abs() < 1e-3 && (box_pos.y - 50.0).abs() < 1e-3,
        "expected runtime inputs (310, 50), got {box_pos:?}"
    );

    // Component parameter `center` shadows built-in `center` inside the component only.
    let shadowed_param = r#"
config { canvas: (800, 600) }
pub component Shifted(center: Vec2) {
  dot: Circle(10), at: center
}
#0s
s: Shifted((11, 22))
outer: Circle(10), at: center
"#;
    let rep_param = build_with_modules(shadowed_param);
    assert!(
        rep_param.diagnostics.iter().all(|d| !d.is_error()),
        "{:?}",
        rep_param.diagnostics
    );
    assert_eq!(
        rep_param.output.resolve_actor_world_position("s.dot", 0, [800.0, 600.0]),
        Some([11.0, 22.0])
    );
    assert_eq!(
        rep_param.output.resolve_actor_world_position("outer", 0, [800.0, 600.0]),
        Some([400.0, 300.0])
    );
}

#[test]
fn resource_paths_skips_mapping_without_resource_sinks_even_with_component_defaults() {
    let entry = std::path::Path::new("/virtual/main.amx");
    let web_url = url::Url::parse("https://example.test/scenes/main.amx").unwrap();

    let plain = r#"
import "std/layout"
pub component Banner(eyebrow: Str = "", title: Str = "Hello") {
  t: Text(title)
}
#0s
b: Banner(eyebrow: "DEMO")
"#;
    let mut graph =
        ModuleGraph::new().with_source_access(animatix_syntax::module::SourceAccess::SourcesOnly);
    let (_, mapped) = crate::resource_paths::load(&mut graph, entry, Some(plain), Some(&web_url))
        .expect("plain scene loads");
    assert!(mapped.is_none(), "std/layout defaults without resource sinks must skip mapping");

    let cases = [
        (
            "component forwarding into Image",
            "pub component Card(p: Str = \"a.png\") {\n  img: Image, src: p\n}\n#0s\nc: Card\n",
        ),
        ("Svg positional", "#0s\nicon: Svg(\"icon.svg\")\n"),
        ("Code source on web", "#0s\nc: Code, source: \"demo.rs\"\n"),
        (
            "font_files on web",
            "config { font_files: {\"font.ttf\"} }\n#0s\nt: Text(\"Hi\")\n",
        ),
        ("source assignment", "#0s\nx: Rect\n#1s\nx.source = \"next.png\"\n"),
        ("FluentResources", "#0s\nloc: FluentResources, source: \"en.ftl\"\n"),
    ];
    for (name, src) in cases {
        let mut graph = ModuleGraph::new()
            .with_source_access(animatix_syntax::module::SourceAccess::SourcesOnly);
        let (_, mapped) = crate::resource_paths::load(&mut graph, entry, Some(src), Some(&web_url))
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        assert!(mapped.is_some(), "{name} must run resource path mapping");
    }
}
