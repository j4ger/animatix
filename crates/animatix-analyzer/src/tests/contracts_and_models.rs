use super::helpers::*;

#[test]
fn workspace_and_module_graph_agree_on_direct_import_exports() {
    let mut workspace = Workspace::new();
    let mut graph = animatix_syntax::module::ModuleGraph::new();

    let lib = "/project/lib.amx";
    let main = "/project/main.amx";

    for (path, source) in [
        (
            lib,
            r#"
pub component PublicCard {}
component PrivateCard {}
# SceneInLib
#0s
box: Rect, size: (10, 10)
"#,
        ),
        (
            main,
            r#"
import "./lib.amx"
title: Text { content: "Hello" }
"#,
        ),
    ] {
        workspace.add_file(std::path::PathBuf::from(path), source);
        graph.add_source(std::path::PathBuf::from(path), source.to_string());
    }

    let resolved = workspace.resolve_symbols(std::path::Path::new(main));
    let program = graph.load_program(std::path::Path::new(main)).expect("program loads");

    assert_eq!(
        sorted_names(resolved.components.keys().map(String::as_str)),
        sorted_names(program.components.keys().map(String::as_str)),
        "direct imports should expose the same component set (pub-only)"
    );

    let ws_scenes = sorted_names(resolved.scenes.keys().map(String::as_str));
    let graph_scenes = sorted_names(
        program.namespaces.values().flat_map(|ns| ns.scenes.keys().map(String::as_str)),
    );
    // The direct import is flattened, so its scene is part of the loaded
    // statements rather than a namespace export. Compare by checking the
    // workspace scene set contains it and ModuleGraph still carries it.
    assert!(
        ws_scenes.contains(&"SceneInLib"),
        "workspace should include the direct-import scene"
    );
    assert_eq!(graph_scenes, Vec::<&str>::new(), "direct scene is not a namespace export");
}
#[test]
fn diagnostics_cache_returns_identical_results() {
    let source = "title: Text, text: \"hi\"\ntitle: Text, text: \"dup\"\n";
    let analyzer = Analyzer::new(source);
    let first = analyzer.diagnostics();
    let second = analyzer.diagnostics();
    assert_eq!(first.len(), second.len(), "cached call matches the first");
    for (a, b) in first.iter().zip(second.iter()) {
        assert_eq!(a.code, b.code);
        assert_eq!(a.line, b.line);
        assert_eq!(a.col, b.col);
        assert_eq!(a.message, b.message);
    }
    assert!(!first.is_empty(), "fixture must produce diagnostics");
}

#[test]
fn diagnostics_cache_invalidates_on_update() {
    let mut analyzer = Analyzer::new("title: Text, text: \"hi\"\n");
    assert_eq!(count_for_code(&analyzer, "duplicate-label"), 0);

    // Introducing a duplicate must show up on the next query.
    analyzer.update("title: Text, text: \"hi\"\ntitle: Text, text: \"dup\"\n");
    assert_eq!(
        count_for_code(&analyzer, "duplicate-label"),
        1,
        "cache must not serve the pre-edit result"
    );
}

#[test]
fn diagnostics_cache_is_keyed_by_lint_config() {
    let source = "title: Text, text: \"hi\"\n";
    let analyzer = Analyzer::new(source);
    let mut config = crate::LintConfig::default();
    let unfiltered = analyzer.diagnostics_with_config(&config).len();

    config.disabled.insert("unused-label".to_string());
    let filtered = analyzer.diagnostics_with_config(&config).len();
    assert!(filtered < unfiltered, "disabled code must drop from the result");

    // Asking again with the first config must not return the filtered set.
    let back = analyzer.diagnostics_with_config(&crate::LintConfig::default()).len();
    assert_eq!(back, unfiltered, "config change invalidates the cache");
}

#[test]
fn diagnostics_cache_invalidates_on_manifest_change() {
    let source = "g: Gauge, level: 42";
    let mut analyzer = Analyzer::new(source);
    assert_eq!(
        count_for_code(&analyzer, "unknown-type"),
        1,
        "Gauge is unknown without a manifest"
    );

    let manifest = ExtensionManifest {
        primitives: vec![animatix_syntax::schema::PrimitiveDescriptor {
            type_name: "Gauge".into(),
            display_name: "Gauge".into(),
            category: animatix_syntax::schema::PrimitiveCategory::Shape,
            icon_id: String::new(),
            advanced: false,
            capabilities: animatix_syntax::schema::PrimitiveCapabilities::default(),
            child_processing: animatix_syntax::schema::ChildProcessingKind::Generic,
            properties: Vec::new(),
        }],
        properties: vec![animatix_syntax::schema::PropertyDescriptor {
            id: None,
            name: "level".into(),
            actor_types: vec!["Gauge".into()],
            ty: animatix_syntax::typing::Type::Num,
            value_kind: animatix_syntax::schema::PropertyValueKind::F32,
            injectable: false,
            display_name: None,
            group: None,
            help: None,
        }],
        ..Default::default()
    };
    analyzer.set_extension_manifest(manifest);

    assert_eq!(
        count_for_code(&analyzer, "unknown-type"),
        0,
        "manifest change must invalidate the cache"
    );
}

#[test]
fn lint_config_fingerprint_is_order_independent() {
    let mut a = crate::LintConfig::default();
    a.disabled.insert("unused-label".to_string());
    a.disabled.insert("unknown-type".to_string());
    let mut b = crate::LintConfig::default();
    b.disabled.insert("unknown-type".to_string());
    b.disabled.insert("unused-label".to_string());
    assert_eq!(a.fingerprint(), b.fingerprint(), "set order must not matter");

    let mut c = crate::LintConfig::default();
    c.disabled.insert("unused-label".to_string());
    assert_ne!(a.fingerprint(), c.fingerprint(), "different codes differ");
    assert_ne!(crate::LintConfig::default().fingerprint(), c.fingerprint(),);
}

#[test]
fn spatial_diagnostics_use_instantiated_component_and_slot_domains() {
    let defs = r#"
component Badge() { badge: Group { ink: Text, text:"07" } }
component Assembly() { root: Group { deck: Plane { @slot } } }
component Unit() { root: Group { shell: Box3D, size:(8,8,8) { @front { body: Group { @slot } } } } }
"#;
    let ok = format!(
        "{defs}\n stage: Space3D {{ a: Assembly {{ @deck {{ good: Badge }} }} u: Unit {{ @body {{ good2: Badge }} }} }}"
    );
    assert!(messages_for_code(&Analyzer::new(&ok), "invalid-property-value").is_empty());
    let bad = format!("{defs}\n stage: Space3D {{ model: Badge }}");
    let errors = messages_for_code(&Analyzer::new(&bad), "invalid-property-value");
    assert!(
        errors.iter().any(|s| s.contains("model") && s.contains("2D artwork")),
        "{errors:?}"
    );
    let bad =
        format!("{defs}\n stage: Space3D {{ u: Unit {{ @body {{ x: Sphere, radius:3 }} }} }}");
    assert!(
        messages_for_code(&Analyzer::new(&bad), "invalid-property-value")
            .iter()
            .any(|s| s.contains("requires a Space3D"))
    );
}

#[test]
fn invalid_camera_and_model_dimensions_are_diagnosed() {
    let source = r#"
#0s
  stage: Space3D, view:ortho(pitch_deg:92) {
    group: Group {
      box: Box3D, size:(10,0,4), color:hex_color("fefefe40")
      ball: Sphere, radius:2
    }
  }
#1s
  ball.radius = -2
  group.at = (1,2)
"#;
    let errors = messages_for_code(&Analyzer::new(source), "invalid-property-value");
    for m in [
        "pitch",
        "positive model dimensions",
        "finite and positive",
        "Use xyz",
    ] {
        assert!(errors.iter().any(|msg| msg.contains(m)), "expected {m} in {errors:?}");
    }
    let authored = source.replace("ortho(pitch_deg:92)", "perspective(pitch_deg:0, distance:100)");
    assert!(
        !messages_for_code(&Analyzer::new(&authored), "invalid-property-value")
            .iter()
            .any(|s| s.contains("translucent"))
    );
}

#[test]
fn retired_projection_keys_offer_migrations_only_on_builtin_group() {
    let a = Analyzer::new(
        r#"component Dial(pitch_deg:Num) { root: Group }
#0s
  viewer: Dial, pitch_deg:10
  old: Group, pitch_deg:30
  old_plane: Group, plane_z:45"#,
    );
    let issues = messages_for_code(&a, "invalid-property-value");
    assert_eq!(
        issues.iter().filter(|d| d.contains("Migrate this Group")).count(),
        2,
        "{issues:?}"
    );
}

#[test]
fn spatial_checks_keep_imported_component_private_dependencies() {
    let dir = tempfile::tempdir().expect("create temp dir");

    std::fs::write(
        dir.path().join("kit.amx"),
        r#"component Inner() { part: Sphere, radius:4 }
pub component Remote() { root: Group { pin: Inner } }"#,
    )
    .unwrap();
    let path = dir.path().join("main.amx");
    let source =
        "import \"kit.amx\"\n#0s\n  good: Space3D { example: Remote }\n  invalid: Remote\n";
    std::fs::write(&path, source).unwrap();
    let mut analyzer = Analyzer::new_with_path(source, Some(path));
    analyzer.merge_import_symbols();
    let issues = messages_for_code(&analyzer, "invalid-property-value");
    assert_eq!(
        issues.iter().filter(|m| m.contains("requires a Space3D")).count(),
        1,
        "{issues:?}"
    );
    assert!(issues.iter().any(|m| m.contains("invalid (Remote)")));
    analyzer.update(&source.replace("  invalid: Remote", "  c: Space3D { valid: Remote }"));
    assert!(messages_for_code(&analyzer, "invalid-property-value").is_empty());
}

#[test]
fn qualified_spatial_assignment_uses_the_child_property_type() {
    let a = Analyzer::new(
        "let extent = (4,4)\ns: Space3D { g: Group { b: Box3D, size:(2,2,2) } }\n#1s\n  s.g.b.size = extent\n",
    );
    let mismatch = messages_for_code(&a, "type-mismatch");
    assert!(
        mismatch.iter().any(|m| m.contains("Vec3") && m.contains("Vec2")),
        "{mismatch:?}"
    );
}

#[test]
fn plot_contracts_depend_on_coordinate_space() {
    let source = r#"
stage: Space3D {
  axis: Arrow, from:(0,0,0), to:(1,1,1)
  path: PlotCurve, func:(u) => (u, u, u)
  mesh: SurfacePlot, func:(x, y) => x + y, x_domain:(-2, 2), y_domain:(-2, 2), resolution:65, shade:"flat"
  tag: Plane, mount:"camera" { flat: Line, from:(0,0), to:(1,1) }
}
canvas: Line, from:(0,0), to:(1,1)
let tip = stage.axis.from
let edge = canvas.from
#1s
  stage.axis.to = (2,3,4)
  canvas.to = (2,3)
  stage.axis.from = tip
  canvas.from = edge
  stage.path.func = (u) => (u, u, 2 * u)
  stage.mesh.func = (x, y) => null
  stage.mesh.func = (u, v) => (u, v, u * v)
"#;
    let analyzer = Analyzer::new(source);
    for (name, ty) in [
        ("tip", animatix_syntax::typing::Type::Vec3),
        ("edge", animatix_syntax::typing::Type::Vec2),
    ] {
        assert_eq!(analyzer.symbols().labels[name].inferred_type, Some(ty));
    }
    for code in [
        "type-mismatch",
        "invalid-property-value",
        "unknown-property",
        "unknown-type",
    ] {
        let messages = messages_for_code(&analyzer, code);
        assert!(messages.is_empty(), "unexpected {code}: {messages:?}");
    }
    let invalid_types = source
        .replace("axis: Arrow, from:(0,0,0)", "axis: Arrow, from:(0,0)")
        .replace("stage.axis.to = (2,3,4)", "stage.axis.to = (2,3)")
        .replace("canvas.to = (2,3)", "canvas.to = (2,3,4)")
        .replace("path: PlotCurve, func:(u) => (u, u, u)", "path: PlotCurve, func:(u) => (u, u)")
        .replace("mesh: SurfacePlot, func:(x, y) => x + y", "mesh: SurfacePlot, func:(x) => x");
    let invalid_types = invalid_types.replace("(u, v) => (u, v, u * v)", "(u, v) => (u, v)");
    let types = messages_for_code(&Analyzer::new(&invalid_types), "type-mismatch");
    assert_eq!(types.len(), 6, "{types:?}");
    let invalid_values = source
        .replace("axis: Arrow, from:(0,0,0), to:(1,1,1)", "axis: Arrow")
        .replace(
            "path: PlotCurve, func:(u) => (u, u, u)",
            "path: PlotCurve, kind:\"explicit\", t_domain:(3,2), tolerance:0, max_depth:7",
        )
        .replace("x_domain:(-2, 2)", "x_domain:(2,-2)")
        .replace("resolution:65", "resolution:66")
        .replace("mount:\"camera\"", "mount:\"orbit\"")
        .replace("flat: Line, from:(0,0), to:(1,1)", "flat: SurfacePlot, func:(u,v) => u + v");
    let values = messages_for_code(&Analyzer::new(&invalid_values), "invalid-property-value");
    for word in [
        "parametric",
        "t_domain",
        "tolerance",
        "max_depth",
        "domains",
        "resolution",
        "requires from",
        "requires to",
        "requires func",
        "Unknown Plane mount",
        "requires a Space3D",
    ] {
        assert!(
            values.iter().any(|message| message.contains(word)),
            "missing {word}: {values:?}"
        );
    }
}

#[test]
fn cylinder_dimensions_and_caps_use_the_model_and_surface_contracts() {
    let source = r#"
#0s
  stage: Space3D {
    roller: Cylinder, radius:10, height:26, xyz:(5,0,0), rotate_deg:(0,90,0), shade:"flat" {
      @top { mark: Line, from:(0,0), to:(3,4) }
      @bottom { label: Text, text:"B" }
    }
  }
  let cap = roller.face("top")
  let loc = roller.faces.bottom.center
#1s
  stage.roller.height = 38 [1s]
  stage.roller.radius = 12 [1s]
"#;
    let analyzer = Analyzer::new(source);
    for code in [
        "type-mismatch",
        "invalid-property-value",
        "unknown-property",
        "unknown-type",
    ] {
        let messages = messages_for_code(&analyzer, code);
        assert!(messages.is_empty(), "unexpected {code}: {messages:?}");
    }

    let invalid = source
        .replace("radius:10", "radius:-10")
        .replace("height:26, ", "")
        .replace("@bottom", "@front")
        .replace("stage.roller.height = 38", "stage.roller.height = 0")
        .replace("stage.roller.radius = 12", "stage.roller.radius = -12");
    let issues = messages_for_code(&Analyzer::new(&invalid), "invalid-property-value");
    for want in [
        "radius must be finite and positive",
        "requires height on first declaration",
        "expects @top and @bottom",
        "height must be finite and positive",
    ] {
        assert!(issues.iter().any(|msg| msg.contains(want)), "missing {want}: {issues:?}");
    }
    assert_eq!(issues.iter().filter(|m| m.contains("radius must")).count(), 2);
    let on_canvas = Analyzer::new("loose: Cylinder, radius:4, height:8");
    assert!(
        messages_for_code(&on_canvas, "invalid-property-value")
            .iter()
            .any(|m| m.contains("requires a Space3D parent"))
    );
}

#[test]
fn value_properties_and_operations_cannot_be_spelled_as_each_other() {
    let source = r#"
let phrase = " hi "
let words = {"one", "two"}
let clean = phrase.trim()
let string_bytes = clean.length
let list_size = words.length
let numbers = {-2, 1}
let magnitude = numbers.get(0).abs()
"#;
    let issues = |source: &str| messages_for_code(&Analyzer::new(source), "type-mismatch");
    assert!(issues(source).is_empty());
    for (before, after, expected) in [
        ("phrase.trim()", "phrase.trim", "method; call it with parentheses"),
        ("clean.length", "clean.length()", "property; read it without parentheses"),
        ("words.length", "words.length()", "property; read it without parentheses"),
    ] {
        let issues = issues(&source.replace(before, after));
        assert!(issues.iter().any(|issue| issue.contains(expected)), "{issues:?}");
    }
}

#[test]
fn section_plane_is_declared_in_model_coordinates_and_only_its_distance_animates() {
    let source = r#"
#0s
  stage: Space3D {
    part: Group, section_offset:-5, section_normal:(1,0,0) {
      ball: Sphere, radius:10
    }
  }
#1s
  part.section_offset = 8 [1s]
"#;
    let errors = |source: &str| messages_for_code(&Analyzer::new(source), "invalid-property-value");
    assert!(errors(source).is_empty(), "{:?}", errors(source));
    let siblings = r#"#0s
  stage: Space3D {
    left: Group { cut: Group, section_normal:(1,0,0) {} }
    right: Group { cut: Group, section_normal:(0,1,0) {} }
  }
"#;
    assert!(errors(siblings).is_empty(), "{:?}", errors(siblings));
    for (from, to, reason) in [
        ("section_normal:(1,0,0)", "section_normal:(0,0,0)", "nonzero"),
        (", section_normal:(1,0,0)", "", "section_normal"),
    ] {
        let messages = errors(&source.replace(from, to));
        assert!(messages.iter().any(|m| m.contains(reason)), "{messages:?}");
    }
    let animated_normal =
        errors(&source.replace("part.section_offset = 8", "part.section_normal = (0,1,0)"));
    assert!(animated_normal.is_empty(), "{animated_normal:?}");
}

#[test]
fn p0_conciseness_features_emit_no_false_warnings_and_detect_duplicates() {
    let source = r#"
config {
    canvas: (640, 360),
    bg: #202c39,
    ease: in_out,
    tail: 0.5s,
}

#0s
box: Rect, size: (100, 100), at: (100, 180), color: #4ecdc4
label: Text, text: "Hello {{world}}!", at: (320, 40)

#>0.5s [1.2s, in_out]
box.at = (320, 180)

#>
box.opacity = 0.5 [0.4s, out]
label.text = "Done {{ok}}"

#>-0.1s
box.scale = 1.2 [0.3s, in]
"#;
    let analyzer = Analyzer::new(source);
    let diagnostics = analyzer.diagnostics();
    assert!(
        diagnostics.is_empty(),
        "P0 features must produce no analyzer diagnostics, got: {diagnostics:?}"
    );

    // Duplicate actor labels inside `#>` blocks are still caught.
    let dup_source = r#"
#0s
a: Rect, size: (40, 40)
#>0.5s
a: Rect, size: (50, 50)
b: Rect, size: (20, 20)
b: Rect, size: (30, 30)
"#;
    let dup_analyzer = Analyzer::new(dup_source);
    let dup_msgs = messages_for_code(&dup_analyzer, "duplicate-label");
    assert!(
        !dup_msgs.is_empty(),
        "duplicate labels inside `#>` blocks must still be diagnosed, got: {:?}",
        dup_analyzer.diagnostics()
    );
}
