use std::collections::HashMap;

use animatix_syntax::module::ModuleGraph;
use animatix_syntax::parser::parse_source;

use super::*;
use crate::test_support::temp_dir;
use crate::timeline::camera::CAMERA_TARGET;
use tempfile::TempDir;

// Fixtures

/// Parse `source` and build through the canonical composition path.
fn build_composition(source: &str) -> BuildReport<Composition> {
    let parsed = parse_source(source).0.expect("source parses");
    Composition::build_test(&parsed, &HashMap::new())
}

/// [`BuildTarget`] dispatch, for tests that care which mode was produced.
fn build_target(source: &str) -> BuildReport<BuildTarget> {
    let parsed = parse_source(source).0.expect("source parses");
    BuildTarget::build_test(&parsed, &HashMap::new())
}

fn assert_no_errors<T>(report: &BuildReport<T>) {
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "errors: {errors:?}");
}

fn has_code<T>(report: &BuildReport<T>, code: DiagnosticCode) -> bool {
    report.diagnostics.iter().any(|d| d.code == code)
}

fn scene<'a>(comp: &'a Composition, name: &str) -> &'a CompositionScene {
    comp.scenes.get(name).unwrap_or_else(|| panic!("scene `{name}`"))
}

fn assert_track(scene: &CompositionScene, label: &str) {
    assert!(
        scene.timeline.world.tracks.contains_key(label),
        "{}: `{label}` track must exist",
        scene.name
    );
}

fn assert_root(scene: &CompositionScene, label: &str) {
    let id = scene
        .timeline
        .get_entity_id(label)
        .unwrap_or_else(|| panic!("`{label}` entity"));
    assert!(scene.timeline.world.is_root(id), "{}: `{label}` must be re-rooted", scene.name);
}

fn assert_actor_type(scene: &CompositionScene, label: &str, ty: &str) {
    assert_track(scene, label);
    let id = scene.timeline.world.tracks.get_id(label).unwrap();
    assert_eq!(
        scene.timeline.world.actor_type(id),
        ty,
        "{}: carried `{label}` must stay {ty}",
        scene.name
    );
}

/// Stage `scenes.amx` and an importing `main.amx` with `play_line`.
fn build_cross_file(
    tag: &str,
    scenes: &str,
    play_line: &str,
) -> (TempDir, BuildReport<Composition>) {
    let dir = temp_dir(tag);
    let scenes_file = dir.path().join("scenes.amx");
    let main_file = dir.path().join("main.amx");
    std::fs::write(&scenes_file, scenes).unwrap();
    std::fs::write(
        &main_file,
        format!(
            "import \"{}\" as scenes\n\n# Intro\n#0s\ntitle: Text, text: \"Welcome\"\n{play_line}\n",
            scenes_file.display()
        ),
    )
    .unwrap();
    let mut graph = ModuleGraph::new();
    let program = graph.load_program(&main_file).unwrap();
    let expanded = program.expand_components().expect("component expansion");
    (
        dir,
        Composition::build_with_options(
            &expanded.statements,
            &program.namespaces,
            crate::timeline::BuildOptions::default()
                .with_function_context(&program.function_context)
                .with_expanded(&expanded),
        ),
    )
}

#[test]
fn reparent_of_a_carried_actor_reports_its_prior_scene_declaration() {
    let (dir, report) = build_cross_file(
        "carry-reparent",
        "# Later\n#0s\nholder: Group {\n  title: Text\n}\n",
        "#1s\npersist(target: title)\nplay scenes::Later",
    );
    assert_no_errors(&report);
    let warning = report
        .diagnostics
        .iter()
        .find(|d| d.code == DiagnosticCode::DuplicateLabel)
        .unwrap();
    assert_eq!(warning.location.path.as_ref().unwrap(), &dir.path().join("scenes.amx"));
    assert_eq!(warning.location.line, Some(4));
    let previous = warning.previous_declaration.as_ref().unwrap();
    assert_eq!(previous.path.as_ref().unwrap(), &dir.path().join("main.amx"));
    assert_eq!(previous.line, Some(5));
}

/// The 500 ms window before `intro_dur` is where a `play` transition overlaps
/// backwards into the outgoing scene.
fn blend_in_window(comp: &Composition, intro_dur: f64) -> TransitionBlend {
    (0..40)
        .find_map(|step| {
            let t = intro_dur - 0.45 + f64::from(step) * 0.01;
            comp.evaluate(t).2.filter(|b| b.progress > 0.0 && b.progress < 1.0)
        })
        .expect("a 500ms fade must open a blend window")
}

// Scene graph

#[test]
fn named_scenes_keep_lets_from_flattened_imports() {
    let dir = temp_dir("scene_component_prelude");
    let entry = dir.path().join("main.amx");
    std::fs::write(
        dir.path().join("dots.amx"),
        r#"let count = 2
pub component Dots {
    for i in range(0, count) {
        let offset = count + i
        dot[i]: Ellipse, at:(offset, 12)
    }
}"#,
    )
    .unwrap();
    std::fs::write(
        &entry,
        "import \"dots.amx\"\n# First\n#0s\npair: Dots\nplay Second [cut, 0s]\n# Second\n#0s\nagain: Dots\n",
    )
    .unwrap();
    let program = ModuleGraph::new().load_program(&entry).unwrap();
    let expanded = program.expand_components().unwrap();
    let report = Composition::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert_no_errors(&report);
    assert_track(scene(&report.output, "First"), "pair.dot__1");
    assert_track(scene(&report.output, "Second"), "again.dot__1");
}

#[test]
fn test_no_scenes_returns_empty_composition() {
    let report = build_composition("#0s\ntitle: Text, text: \"Hello\"\n");
    assert!(!report.output.has_scenes());
    assert_eq!(report.output.global_duration_s, 0.0);
}

#[test]
fn test_two_scenes_implicit_order() {
    let report = build_composition(concat!(
        "# Intro\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
        "#1s\n",
        "title.opacity = 1\n",
        "\n",
        "# Diagram\n",
        "#0s\n",
        "graph: Rect, size: (400, 400)\n",
        "#2s\n",
        "graph.opacity = 1\n",
    ));
    assert!(report.diagnostics.is_empty(), "diagnostics: {:?}", report.diagnostics);
    let comp = &report.output;
    assert!(comp.has_scenes());
    assert_eq!(comp.scenes.len(), 2);
    assert_eq!(comp.declaration_order, vec!["Intro", "Diagram"]);
    assert!(comp.global_duration_s > 0.0);
}

#[test]
fn test_scene_with_config() {
    let report = build_composition(concat!(
        "# Intro\n",
        "config { colorscheme: \"default-dark\" }\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
    ));
    assert!(report.diagnostics.is_empty());
    let intro = scene(&report.output, "Intro");
    assert_eq!(intro.config.len(), 1);
    assert_eq!(intro.config[0].name, "colorscheme");
}

#[test]
fn test_scene_with_play() {
    let report = build_composition(concat!(
        "# Intro\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
        "#1s\n",
        "title.opacity = 1\n",
        "play Diagram [fade, 300ms]\n",
        "\n",
        "# Diagram\n",
        "#0s\n",
        "graph: Rect, size: (400, 400)\n",
        "#2s\n",
        "graph.opacity = 1\n",
    ));
    let comp = &report.output;
    let edge = comp.edges.get("Intro").expect("Intro edge");
    assert_eq!(edge.to_scene, "Diagram");
    assert_eq!(edge.transition.id, "fade");
    assert_eq!(edge.transition.duration_ms, 300);

    // With a 300ms transition, Diagram should overlap by 0.3s.
    assert!(comp.scene_start_times["Intro"] < comp.scene_start_times["Diagram"]);
}

#[test]
fn standalone_play_marker_is_compared_to_the_resolved_outgoing_duration() {
    for (marker, expected) in [("#1s", true), ("#6s", false), ("#1s\na.opacity = 0", false)] {
        let source =
            format!("# A\nconfig {{ duration:6 }}\n#0s\na:Rect\n{marker}\nplay B\n# B\nb:Rect");
        let report = build_composition(&source);
        assert_no_errors(&report);
        assert_eq!(report.output.scene_start_times["B"], 6.0);
        assert_eq!(
            has_code(&report, DiagnosticCode::PlayMarkerOutsideSceneEnd),
            expected,
            "{marker}"
        );
    }
    for (marker, warn) in [(2.0, true), (2.5, false), (3.0, false)] {
        let source = format!(
            "# A\nconfig {{duration:3}}\n#{marker}s\nplay B [wipe_left,500ms]\n# B\nconfig {{duration:2}}"
        );
        let report = build_composition(&source);
        assert_no_errors(&report);
        assert_eq!(report.output.scene_start_times["B"], 2.5);
        assert_eq!(has_code(&report, DiagnosticCode::PlayMarkerOutsideSceneEnd), warn);
    }

    let inferred = build_composition("# A\n#4s\nplay B\n# B\nb:Rect");
    assert_eq!(inferred.output.scene_start_times["B"], 4.0);
    assert!(!has_code(&inferred, DiagnosticCode::PlayMarkerOutsideSceneEnd));

    let carried = build_composition(
        "# A\n#0s\nbadge:Rect\n#1s\npersist(target:badge)\nplay B\n# B\n#4s\nplay C\n# C\n#0s\ndot:Ellipse",
    );
    assert_no_errors(&carried);
    assert_eq!(carried.output.scene_start_times["C"], 5.0);
    assert!(!has_code(&carried, DiagnosticCode::PlayMarkerOutsideSceneEnd));
}

/// Diagnostic fixtures: keep each source so failures name the input.
#[test]
fn composition_reports_build_diagnostics() {
    let cases: &[(&str, &str, DiagnosticCode)] = &[
        (
            "play target missing",
            "# Intro\n#0s\ntitle: Text, text: \"Welcome\"\nplay MissingScene\n",
            DiagnosticCode::PlayTargetNotFound,
        ),
        (
            "qualified play target needs a namespace alias",
            "# Intro\n#0s\ntitle: Text, text: \"Welcome\"\nplay module::SceneName\n",
            DiagnosticCode::PlayTargetNotFound,
        ),
        (
            "duplicate scene name",
            "# Intro\n#0s\ntitle: Text, text: \"Welcome\"\n# Intro\n#0s\ntitle: Text, text: \"Again\"\n",
            DiagnosticCode::DuplicateSceneName,
        ),
        (
            "persist(target: in a single-scene composition)",
            "# OnlyScene\n#0s\nbadge: Ellipse, at: (50, 50), size: (30, 30)\n#1s\npersist(target: badge)\n",
            DiagnosticCode::PersistTargetNotCarried,
        ),
        (
            "persist(target: in the last scene)",
            "# SceneA\n#0s\ntitle: Text, text: \"Hello\", at: (100, 100)\n#1s\npersist(target: title)\nplay SceneB\n\n# SceneB\n#0s\n#1s\n",
            DiagnosticCode::PersistTargetNotCarried,
        ),
        (
            "persist(target: after remove)",
            "# SceneA\n#0s\nbadge: Ellipse, at: (50, 50), size: (30, 30)\n#1s\nremove(target: badge)\n#2s\npersist(target: badge)\n\n# SceneB\n#0s\n",
            DiagnosticCode::PersistAfterRemove,
        ),
    ];
    for (label, source, code) in cases {
        let report = build_composition(source);
        assert!(
            has_code(&report, *code),
            "{label}: expected {code:?}, got {:?}",
            report.diagnostics
        );
    }
}

#[test]
fn test_qualified_play_target_uses_namespace_alias() {
    let parsed = parse_source(concat!(
        "# Intro\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
        "play module::SceneName [fade, 300ms]\n",
    ))
    .0
    .unwrap();
    let mut namespaces = HashMap::new();
    let mut namespace = Namespace::default();
    namespace.scenes.insert(
        "SceneName".into(),
        crate::module::SceneData {
            name: "SceneName".into(),
            config: vec![],
            body: vec![Stmt::Keyframe {
                cue_group: None,
                time: crate::ast::Time::Seconds(1.0),
                modifiers: vec![],
                body: vec![],
                span: None,
            }],
            file_prelude: vec![],
            span: None,
            definition_path: Default::default(),
        },
    );
    namespaces.insert("module".to_string(), namespace);

    let report = Composition::build_test(&parsed, &namespaces);
    assert_eq!(report.output.edges.get("Intro").unwrap().to_scene, "module::SceneName");
    assert!(
        !has_code(&report, DiagnosticCode::PlayTargetNotFound),
        "a namespaced alias must resolve the play target"
    );
}

#[test]
fn test_global_time_mapping() {
    let report = build_composition(concat!(
        "# Intro\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
        "#1s\n",
        "title.opacity = 1\n",
        "play Diagram [fade, 300ms]\n",
        "\n",
        "# Diagram\n",
        "#0s\n",
        "graph: Text, text: \"Graph\"\n",
        "#2s\n",
        "graph.opacity = 1\n",
    ));
    let comp = &report.output;

    let (name, local, blend) = comp.evaluate(0.0);
    assert_eq!(name, "Intro");
    assert_eq!(local, 0.0);
    assert!(blend.is_none());

    let intro_dur = scene(comp, "Intro").duration_s;
    assert_eq!(comp.evaluate(intro_dur + 0.1).0, "Diagram");
}

#[test]
fn test_local_time_for_scene() {
    let comp = build_composition(concat!(
        "# Intro\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
        "#1s\n",
        "title.opacity = 1\n",
        "\n",
        "# Diagram\n",
        "#0s\n",
        "graph: Text, text: \"Graph\"\n",
    ))
    .output;

    assert_eq!(comp.local_time_for_scene("Intro", 0.5), Some(0.5));

    let intro_dur = scene(&comp, "Intro").duration_s;
    assert_eq!(comp.local_time_for_scene("Intro", intro_dur + 0.1), None);
}

#[test]
fn test_single_scene_no_scenes_parsed() {
    // Single-scene file — no # SceneName declarations.
    let (parsed, _) = parse_source(concat!(
        "config { canvas_size: (1280, 720) }\n",
        "#0s\n",
        "title: Text, text: \"Hello\"\n",
        "#1s\n",
        "fade_in(target: title, duration: 500ms)\n",
    ));
    let parsed = parsed.unwrap();
    let has_scenes = parsed.iter().any(|s| matches!(s, Stmt::Scene { .. }));
    assert!(!has_scenes, "Single-scene file should not produce Stmt::Scene");
}

#[test]
fn test_multiple_play_targets_error() {
    let report = build_composition(concat!(
        "# Intro\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
        "play Diagram\n",
        "play Outro\n",
        "\n",
        "# Diagram\n",
        "#0s\n",
        "graph: Rect, size: (400, 400)\n",
        "\n",
        "# Outro\n",
        "#0s\n",
        "bye: Text, text: \"Bye\"\n",
    ));
    assert!(
        has_code(&report, DiagnosticCode::MultiplePlayTargets),
        "Expected MultiplePlayTargets error"
    );
    // The first play target should still be used.
    assert_eq!(report.output.edges.get("Intro").unwrap().to_scene, "Diagram");
}

#[test]
fn test_orphan_scene_warning() {
    let report = build_composition(concat!(
        "# Intro\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
        "play Diagram\n",
        "\n",
        "# Diagram\n",
        "#0s\n",
        "graph: Rect, size: (400, 400)\n",
        "\n",
        "# Orphan\n",
        "#0s\n",
        "solo: Text, text: \"Alone\"\n",
    ));
    assert!(has_code(&report, DiagnosticCode::OrphanScene), "Expected OrphanScene warning");
    // An orphan is still appended to the walk order.
    assert!(report.output.scenes.contains_key("Orphan"));
}

#[test]
fn an_authored_transition_ease_reaches_the_blend() {
    let comp = build_composition(concat!(
        "# Intro\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
        "#1s\n",
        "play Diagram [fade, 500ms, ease: ease_in]\n",
        "\n",
        "# Diagram\n",
        "#0s\n",
        "graph: Text, text: \"Graph\"\n",
    ))
    .output;
    let blend = blend_in_window(&comp, scene(&comp, "Intro").duration_s);

    assert_eq!(
        blend.easing,
        crate::easing::Easing::EaseIn,
        "the authored `ease:` never reached the blend — the parser dropped it"
    );
    // ease-in is t^2, so the composited progress must sit behind the raw one.
    assert!(
        (blend.eased_progress - blend.progress * blend.progress).abs() < 1e-3,
        "eased progress {} is not ease_in of {}",
        blend.eased_progress,
        blend.progress
    );
    assert!(
        blend.eased_progress < blend.progress,
        "ease_in must lag the raw ramp: {} vs {}",
        blend.eased_progress,
        blend.progress
    );
}

#[test]
fn a_transition_without_an_eased_authored_stays_linear() {
    let comp = build_composition(concat!(
        "# Intro\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
        "#1s\n",
        "play Diagram [fade, 500ms]\n",
        "\n",
        "# Diagram\n",
        "#0s\n",
        "graph: Text, text: \"Graph\"\n",
    ))
    .output;
    let blend = blend_in_window(&comp, scene(&comp, "Intro").duration_s);

    assert_eq!(blend.easing, crate::easing::Easing::Linear);
    assert!(
        (blend.eased_progress - blend.progress).abs() < 1e-6,
        "linear must not bend progress: {} vs {}",
        blend.eased_progress,
        blend.progress
    );
}

#[test]
fn test_scene_config_resolution_warning() {
    let report = build_composition(concat!(
        "config { canvas_size: (1280, 720) }\n",
        "\n",
        "# Intro\n",
        "config { canvas_size: (1920, 1080) }\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
        "\n",
        "# Diagram\n",
        "#0s\n",
        "graph: Rect, size: (400, 400)\n",
    ));
    let has_resolution_warning = report.diagnostics.iter().any(|d| {
        d.code == DiagnosticCode::InvalidConfigValue
            && d.message.contains("canvas_size")
            && d.message.contains("composition-scoped")
    });
    assert!(has_resolution_warning, "Expected resolution scene-config warning");
    // The prelude resolution is used, not the scene one; the build still succeeds.
    assert!(report.output.has_scenes());
}

#[test]
fn test_scene_config_colorscheme_no_warning() {
    let report = build_composition(concat!(
        "# Intro\n",
        "config { colorscheme: \"editorial-dark\" }\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
    ));
    // colorscheme is scene-scoped — no warning expected.
    let has_config_warning = report.diagnostics.iter().any(|d| {
        d.code == DiagnosticCode::InvalidConfigValue && d.message.contains("composition-scoped")
    });
    assert!(!has_config_warning, "colorscheme should not trigger composition-scoped warning");
}

#[test]
fn test_cross_file_scene_basic() {
    let (_dir, report) = build_cross_file(
        "basic",
        "# FadeIn\n#0s\nlabel: Text, text: \"Fade In Scene\"\nfade_in(target: label, duration: 500ms)\n",
        "play scenes::FadeIn [fade, 300ms]",
    );
    assert!(report.diagnostics.is_empty(), "diagnostics: {:?}", report.diagnostics);
    let comp = &report.output;

    assert!(comp.scenes.contains_key("Intro"));
    assert!(
        comp.scenes.contains_key("scenes::FadeIn"),
        "Cross-file scene 'scenes::FadeIn' not found. Scenes: {:?}",
        comp.scenes.keys().collect::<Vec<_>>()
    );

    let edge = comp.edges.get("Intro").unwrap();
    assert_eq!(edge.to_scene, "scenes::FadeIn");
    assert_eq!(edge.transition.id, "fade");
    assert_eq!(edge.transition.duration_ms, 300);
}

#[test]
fn test_cross_file_scene_resolves_computed_markers_before_play() {
    let scenes_source = r#"
let hold = 700ms
# TimedScene
#(hold)
  label: Text, text: "Timed"
#+(hold)
play scenes::Target
# Target
#0s
"#;
    let (_dir, report) =
        build_cross_file("computed-play", scenes_source, "play scenes::TimedScene");
    assert_no_errors(&report);

    let timed = scene(&report.output, "scenes::TimedScene");
    assert_eq!(
        report.output.edges.get("scenes::TimedScene").unwrap().to_scene,
        "scenes::Target"
    );

    let parsed = parse_source(scenes_source).0.expect("scene source parses");
    let body = parsed
        .iter()
        .find_map(|stmt| match stmt {
            Stmt::Scene { name, body, .. } if name == "TimedScene" => Some(body),
            _ => None,
        })
        .expect("TimedScene should be grouped from its source");
    let marker_spans = body
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::Keyframe {
                time: crate::ast::Time::Expression(_),
                span: Some(span),
                ..
            }
            | Stmt::RelativeKeyframe {
                offset: crate::ast::Time::Expression(_),
                span: Some(span),
                ..
            } => Some(*span),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(marker_spans.len(), 2, "absolute and relative computed markers are retained");
    assert!(
        (timed.timeline.marker_time(marker_spans[0]).unwrap() - 700.0).abs() < 1e-6,
        "the absolute marker resolves from the imported scene's lexical duration"
    );
    assert!(
        (timed.timeline.marker_time(marker_spans[1]).unwrap() - 1400.0).abs() < 1e-6,
        "the relative marker resolves against the previous imported scene marker"
    );
}

#[test]
fn test_cross_file_scene_not_found() {
    let (_dir, report) = build_cross_file(
        "notfound",
        "# ExistingScene\n#0s\nlabel: Text, text: \"Hi\"\n",
        "play scenes::NonExistent",
    );
    assert!(
        has_code(&report, DiagnosticCode::PlayTargetNotFound),
        "Expected PlayTargetNotFound diagnostic. Diagnostics: {:?}",
        report.diagnostics
    );
}

#[test]
fn test_cross_file_scene_duration_preserved() {
    let (_dir, report) = build_cross_file(
        "duration",
        "# TimedScene\nconfig { duration: 5.0 }\n#0s\nlabel: Text, text: \"Timed\"\n",
        "play scenes::TimedScene",
    );
    assert!(report.diagnostics.is_empty(), "diagnostics: {:?}", report.diagnostics);

    let timed_scene = scene(&report.output, "scenes::TimedScene");
    assert_eq!(timed_scene.explicit_duration_s, Some(5.0));
    assert_eq!(timed_scene.duration_s, 5.0);
}

// Scene persistence carry tests

/// Carry registers `title` as both a track and a root in SceneB.
#[test]
fn test_persist_basic_carry() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "title: Text, text: \"Hello\", at: (100, 100)\n",
        "#1s\n",
        "persist(target: title)\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
    ));
    assert_no_errors(&report);

    let scene_a = scene(&report.output, "SceneA");
    assert!(
        scene_a.timeline.persistence_flag("title"),
        "SceneA persistence flag for title must be true"
    );

    let scene_b = scene(&report.output, "SceneB");
    assert_track(scene_b, "title");
    assert_root(scene_b, "title");
}

#[test]
fn a_carried_chart_starts_with_the_dataset_and_captions_visible_at_exit() {
    let report = build_composition(
        r#"
# Before
config { duration: 3 }
#0s
chart: BarChart, data: {("A", 10), ("B", 20)}
#1s
chart.data = {("C", 45), ("B", 30)} [800ms]
persist(target: chart)
# After
config { duration: 3 }
#1s
chart.data = {("B", 50), ("C", 10)} [800ms]
"#,
    );
    assert_no_errors(&report);
    let after = &scene(&report.output, "After").timeline;
    let id = after.get_entity_id("chart").unwrap();
    let expected = vec![("C".to_string(), 45.0), ("B".to_string(), 30.0)];
    assert_eq!(after.world.bar_data(id), expected);
    let changes = after.world.bar_data_transitions(id);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].from, expected);
    for (i, key) in [(0, "C"), (1, "B")] {
        let caption = after.get_entity_id(&format!("chart_bar_label_{i}")).unwrap();
        let text = after.world.text_or_default(caption);
        assert_eq!(text.text_content.as_ref().unwrap().evaluate(0), key);
    }
    assert!(after.get_entity_id("chart_bar_label_2").is_none());
}

/// Carry with assignment: SceneB modifies the carried actor's property.
#[test]
fn test_persist_carry_then_assign() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "title: Text, text: \"Hello\", at: (100, 100)\n",
        "#1s\n",
        "persist(target: title)\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "title.opacity = 1\n",
    ));
    assert_no_errors(&report);
    assert_track(scene(&report.output, "SceneB"), "title");
    assert!(
        !has_code(&report, DiagnosticCode::UnsupportedActionTarget),
        "carry assignment must not emit UnsupportedActionTarget"
    );
}

/// Chain persistence: badge carried A → B → C without re-persist in B or C.
#[test]
fn test_persist_chain() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "badge: Ellipse, at: (50, 50), size: (30, 30)\n",
        "#1s\n",
        "persist(target: badge)\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "\n",
        "# SceneC\n",
        "#0s\n",
    ));
    assert_no_errors(&report);

    let scene_b = scene(&report.output, "SceneB");
    assert_track(scene_b, "badge");
    assert!(
        scene_b.timeline.persistence_flag("badge"),
        "chain: SceneB persistence flag for badge must remain true"
    );
    assert_track(scene(&report.output, "SceneC"), "badge");
}

/// Remove breaks the chain: badge removed in B must not appear in C.
#[test]
fn test_remove_breaks_chain() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "badge: Ellipse, at: (50, 50), size: (30, 30)\n",
        "#1s\n",
        "persist(target: badge)\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "remove(target: badge)\n",
        "\n",
        "# SceneC\n",
        "#0s\n",
    ));
    assert_no_errors(&report);

    // badge must be present in SceneB (it was carried, then removed).
    let scene_b = scene(&report.output, "SceneB");
    assert_track(scene_b, "badge");
    assert_eq!(
        scene_b
            .timeline
            .entity("badge")
            .and_then(|entity| entity.persistence())
            .map(|component| component.persistent),
        Some(false),
        "SceneB persistence flag for badge must be false after remove"
    );

    assert!(
        !scene(&report.output, "SceneC").timeline.world.tracks.contains_key("badge"),
        "SceneC must NOT have badge (chain broken by remove in SceneB)"
    );
}

/// Carry preserves the subtree and its layout metadata without re-rooting children.
#[test]
fn test_persist_container_subtree() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "row: Row, anchor: scene.center {\n",
        "    child: Text, text: \"Hi\"\n",
        "}\n",
        "#1s\n",
        "persist(target: row)\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
    ));
    assert_no_errors(&report);

    let scene_b = scene(&report.output, "SceneB");
    assert_track(scene_b, "row");
    assert_root(scene_b, "row");

    assert_track(scene_b, "child");
    let row_id = scene_b.timeline.get_entity_id("row").expect("row entity");
    let child_id = scene_b.timeline.get_entity_id("child").expect("child entity");
    assert_eq!(
        scene_b.timeline.world.hierarchy(child_id).parent,
        Some(row_id),
        "child must stay under row (not re-rooted)"
    );

    assert!(
        scene_b.timeline.container_layout("row").is_some(),
        "SceneB: container_layout must carry `row`"
    );
}

/// Persist in a truly single-scene file (no `# SceneName` markers) must emit
/// `PersistTargetNotCarried` because there is no successor scene.
#[test]
fn test_persist_in_single_scene_file_warns() {
    let report = build_target(
        "#0s\ntitle: Text, text: \"Hello\", at: (320, 180)\n#1s\npersist(target: title)\n",
    );
    assert!(
        has_code(&report, DiagnosticCode::PersistTargetNotCarried),
        "persist(target: in a single-scene file should emit PersistTargetNotCarried: {:?})",
        report.diagnostics
    );
}

/// Auto-color slot must be preserved when an actor is carried across scenes.
#[test]
fn test_auto_color_slot_preserved_across_carry() {
    let report = build_composition(concat!(
        "config { colorscheme: \"default-dark\" }\n",
        "\n",
        "# SceneA\n",
        "#0s\n",
        "circle: Ellipse, at: (200, 200), size: (60, 60), color: auto\n",
        "#1s\n",
        "persist(target: circle)\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
    ));
    assert_no_errors(&report);

    let comp = &report.output;
    let slot_a = scene(comp, "SceneA")
        .timeline
        .auto_color_slot("circle")
        .expect("SceneA: circle should have an auto_color slot");
    let scene_b = scene(comp, "SceneB");
    assert_track(scene_b, "circle");
    let slot_b = scene_b
        .timeline
        .auto_color_slot("circle")
        .expect("SceneB: circle auto_color slot must be carried");
    assert_eq!(slot_a, slot_b, "auto_color slot must be the same in both scenes");
}

/// `PlotCurve` carries its identity and `procedural_plot` to the next scene.
#[test]
fn test_plot_curve_carry() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "g: Graph, at: (640, 360), size: (400, 300) {\n",
        "    curve: PlotCurve, kind: \"cartesian\", func: (x) => x * x\n",
        "}\n",
        "#1s\n",
        "persist(target: g)\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
    ));
    assert_no_errors(&report);

    let scene_b = scene(&report.output, "SceneB");
    assert_actor_type(scene_b, "curve", "PlotCurve");
    let curve_track = scene_b.timeline.world.tracks.get_id("curve").unwrap();
    assert!(
        scene_b.timeline.world.procedural_plot(curve_track).is_some(),
        "carried PlotCurve track must retain procedural_plot"
    );
}

/// `Svg` and `Image` carry their identity to the next scene.
#[test]
fn test_media_actor_identity_carries() {
    // The Svg inline path needs no file loading; the Image file-loading
    // diagnostics are expected — only the carried identity is asserted.
    let cases = [
        (
            "icon",
            "icon: Svg, at: (200, 200), size: (100, 100), src: \"M10 10 L20 20\"",
            "Svg",
        ),
        (
            "pic",
            "pic: Image, at: (300, 200), size: (200, 150), src: \"placeholder.png\"",
            "Image",
        ),
    ];
    for (label, decl, ty) in cases {
        let source =
            format!("# SceneA\n#0s\n{decl}\n#1s\npersist(target: {label})\n\n# SceneB\n#0s\n");
        let report = build_composition(&source);
        assert_actor_type(scene(&report.output, "SceneB"), label, ty);
    }
}

#[test]
fn insertion_sort_tracks_original_indices_and_preserves_play_duration() {
    // Repeated swaps must follow original actor identities after reordering.
    // Keep this regression self-contained so removing content cannot skip it.
    let source = r#"
config { dynamic_layout: true }

component Bars(values: List<Num>) {
  row: Row, gap: 20 {
    for value, i in values {
      bar[i]: Rect, size: (40, value * 20)
    }
  }
}

fn insertion_sort(bars: Actor, values: List<Num>) { #{
  let order = {0, 1, 2, 3}
  for key in {1, 2, 3} [step: 1200ms] {
    for j in {0, 1, 2} [step: 300ms] {
      if j < key && values[order[key - j]] < values[order[key - j - 1]] {
        swap(bars.bar[order[key - j]], bars.bar[order[key - j - 1]], duration: 300ms)
        let order = list_swap(order, key - j, key - j - 1)
      }
    }
  }
} }

# Title
#0s
title: Rect, size: (40, 40)
#2.2s
play Steps [fade, 400ms]

# Steps
#0s
bars: Bars, values: {4, 1, 3, 2}
insertion_sort(bars, {4, 1, 3, 2})
#4s
play Result [fade, 400ms]

# Result
#0s
result: Rect, size: (40, 40)
"#;
    let dir = temp_dir("insertion-sort");
    let entry = dir.path().join("main.amx");
    std::fs::write(&entry, source).expect("write fixture");
    let mut graph = ModuleGraph::new();
    let program = graph.load_program(&entry).expect("load fixture");
    let expanded = program.expand_components().expect("component expansion");
    let report = Composition::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        report.diagnostics.is_empty(),
        "insertion sort must build cleanly: {:?}",
        report.diagnostics
    );
    let comp = report.output;
    let steps = &comp.scenes["Steps"].timeline;
    let track = &steps.child_order("bars.row").expect("bars child orders").track;
    let last = *track.keyframes.keys().max().expect("last keyframe");
    let final_order = steps.get_child_order("bars.row", last);
    // bar3 has value 2 and bar2 has value 3, so this order is [1,2,3,4].
    assert_eq!(
        final_order,
        vec!["bars.bar__1", "bars.bar__3", "bars.bar__2", "bars.bar__0"],
        "insertion sort must leave values 1,2,3,4 left to right"
    );
    // Scenes must run long enough for their plays to fire.
    assert!(comp.scenes["Steps"].duration_s >= 4.0, "Steps scene too short");
    assert!(comp.scenes["Title"].duration_s >= 2.0, "Title scene too short");
}

#[test]
fn test_zero_duration_scene_does_not_collapse_composition() {
    // A declaration-only target has no inferred duration. Assigning it zero
    // would clamp the global clock at the play stamp and truncate outgoing actions.
    let report = build_composition(concat!(
        "# Scene1\n",
        "#0s\n",
        "a: Rect, width: 100, height: 100\n",
        "#0.2s\n",
        "fade_in(target: a, duration: 400ms)\n",
        "play Scene2 [fade, 400ms]\n",
        "\n",
        "# Scene2\n",
        "#0s\n",
        "b: Rect, width: 100, height: 100\n",
    ));
    assert!(
        report.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        report.diagnostics
    );
    let comp = &report.output;

    // Scene2 must be long enough for the 400ms incoming transition.
    let scene2 = scene(comp, "Scene2");
    assert!(
        scene2.duration_s >= 0.4,
        "Scene2 duration {} must cover the 400ms transition",
        scene2.duration_s
    );

    // Global time 0.5s must fall inside the composition, not be clamped.
    assert!(
        comp.global_duration_s >= 0.5,
        "global duration {} too short; composition clamps early",
        comp.global_duration_s
    );

    // At global 0.5s we should be in the transition, with Scene1 still running
    // at local time >= 0.5s so the fade-in can complete.
    let (active, local, blend) = comp.evaluate(0.5);
    assert_eq!(active, "Scene1");
    assert!(local >= 0.5, "Scene1 local time {} should not be clamped to play time", local);
    assert!(blend.is_some(), "expected transition blend at t=0.5s");
}

/// The summary follows playback order, including starts, durations and play edges.
#[test]
fn test_summary_reports_playback_order_and_edges() {
    let report = build_target(concat!(
        "# A\n",
        "a: Text, text: \"A\", at: (100, 100)\n",
        "#2s\n",
        "play B [fade, 400ms]\n",
        "# B\n",
        "b: Text, text: \"B\", at: (200, 100)\n",
    ));
    let BuildTarget::MultiScene(comp) = report.output else {
        panic!("expected MultiScene");
    };
    let summary = comp.summary();

    let names: Vec<&str> = summary.scenes.iter().map(|(n, ..)| n.as_str()).collect();
    assert_eq!(names, vec!["A", "B"], "playback order must follow start times");

    let (a_name, a_start, a_dur, _) = &summary.scenes[0];
    assert_eq!(a_name, "A");
    assert!((a_start - 0.0).abs() < 1e-9);
    assert!(*a_dur >= 2.0, "scene A must cover its #2s play marker");

    assert_eq!(summary.edges.len(), 1);
    let (from, to, id, ms) = &summary.edges[0];
    assert_eq!((from.as_str(), to.as_str(), id.as_str(), *ms), ("A", "B", "fade", 400));

    assert!(summary.total_duration_s >= 2.0);
}

#[test]
fn sidecar_cues_follow_scene_offsets_during_transition_overlap() {
    let report = build_target(
        r#"
# Intro
config { duration: 2 }
#0s
subs: Captions {
  a: Cue, text: "intro", start: 0.2, end: 3
}
#2s
play End [fade, 500ms]
# End
config { duration: 1 }
#0s
subs: Captions {
  a: Cue, text: "end", start: 0, end: 0.5
}
"#,
    );
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let BuildTarget::MultiScene(composition) = &report.output else {
        panic!("expected composition")
    };
    let cues = report.output.subtitle_cues(Some("subs"));
    assert_eq!(cues.len(), 2);
    let offset = composition.scene_start_times["End"];
    assert_eq!((&*cues[0].text, cues[0].end_s), ("intro", 2.0));
    assert_eq!((&*cues[1].text, cues[1].start_s, cues[1].end_s), ("end", offset, offset + 0.5));
}

/// An import before config used to leave `Scene.config` empty. Verify duration
/// at the composition boundary: web playback wraps there and would otherwise
/// restart at the earlier, keyframe-inferred duration.
#[test]
fn a_scene_config_written_after_an_import_still_sets_the_scene_duration() {
    let report = build_composition(concat!(
        "# Intro\n",
        "import \"./lib/tokens.amx\" as tk\n",
        "config { canvas_size: (400, 300), duration: 4 }\n",
        "title: Text, text: \"Welcome\"\n",
        "#0s\n",
        "title.opacity = 0\n",
        "#1s\n",
        "title.opacity = 1\n",
    ));
    assert_eq!(
        scene(&report.output, "Intro").duration_s,
        4.0,
        "the scene ran on inferred keyframe span rather than its authored duration; \
         diagnostics: {:?}",
        report.diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

/// `persist camera` hands the scene camera's axes to the next scene, so a
/// push-in that ends at a scene boundary does not snap back to identity.
#[test]
fn persist_camera_carries_the_transform() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "a: Rect, size: (100, 100), at: (200, 200), color: (1, 0, 0, 1)\n",
        "#0.5s\n",
        "camera.zoom = 1.6\n",
        "camera.at = (40, -20) [500ms]\n",
        "persist(target: camera)\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "b: Rect, size: (100, 100), at: (200, 200), color: (0, 1, 0, 1)\n",
    ));
    assert_no_errors(&report);

    let scene_a = scene(&report.output, "SceneA");
    assert!(
        scene_a.timeline.persistence_flag(CAMERA_TARGET),
        "SceneA must record the camera as persistent"
    );
    // 500 ms starts the 500 ms pan and still reads identity. Carry snapshots
    // the outgoing scene's end, not the tween's start.
    let boundary_ms = (scene_a.timeline.duration_seconds() * 1000.0) as u64;
    let (pan_a, zoom_a, _) = scene_a.timeline.camera.values_at(boundary_ms);
    assert_eq!(zoom_a, 1.6, "source zoom at its boundary");
    assert_eq!(pan_a, [40.0, -20.0], "source pan at its boundary");
    let bag = scene_a.timeline.compute_carry_bag(boundary_ms, true);
    assert!(bag.camera.is_some(), "the bag must carry the camera");

    let scene_b = scene(&report.output, "SceneB");
    assert!(
        scene_b.timeline.camera.is_authored(),
        "the carried camera must count as authored in the receiving scene"
    );
    let (pan, zoom, spin) = scene_b.timeline.camera.values_at(0);
    assert_eq!(zoom, zoom_a, "zoom carries");
    assert_eq!(pan, pan_a, "the pan carries as the source scene left it");
    assert_eq!(spin, 0.0, "an untouched axis stays identity");
}

/// Camera handoff is opt-in; unmarked scenes start at identity.
#[test]
fn a_scene_without_persist_camera_starts_at_identity() {
    let report = build_composition("# SceneA\n#0s\ncamera.zoom = 2.0\n\n# SceneB\n#0s\n");
    let scene_b = scene(&report.output, "SceneB");
    assert!(!scene_b.timeline.camera.is_authored());
    assert_eq!(scene_b.timeline.camera.values_at(0), ([0.0, 0.0], 1.0, 0.0));
}

/// Camera carry is sticky: a second boundary must not snap back to identity.
#[test]
fn a_carried_camera_keeps_being_carried_until_it_is_removed() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "camera.zoom = 1.8\n",
        "persist(target: camera)\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "b: Rect, size: (100, 100), at: (200, 200), color: (0, 1, 0, 1)\n",
        "\n",
        "# SceneC\n",
        "#0s\n",
        "c: Rect, size: (100, 100), at: (200, 200), color: (0, 0, 1, 1)\n",
    ));
    let zoom_of = |name: &str| scene(&report.output, name).timeline.camera.values_at(0).1;
    assert_eq!(zoom_of("SceneB"), 1.8, "the first boundary carries");
    assert_eq!(zoom_of("SceneC"), 1.8, "the carry must survive a scene that never mentions it");
}

/// `remove camera` stops the next carry without undoing the received transform.
#[test]
fn remove_camera_stops_the_carry_without_fading_anything() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "camera.zoom = 1.8\n",
        "persist(target: camera)\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "remove(target: camera)\n",
        "\n",
        "# SceneC\n",
        "#0s\n",
    ));
    assert_no_errors(&report);

    let scene_b = scene(&report.output, "SceneB");
    assert_eq!(
        scene_b.timeline.camera.values_at(0).1,
        1.8,
        "the receiving scene keeps the push"
    );
    assert!(
        !scene_b.timeline.persistence_flag(CAMERA_TARGET),
        "`remove camera` clears the flag"
    );
    let scene_c = scene(&report.output, "SceneC");
    assert!(!scene_c.timeline.camera.is_authored(), "the chain stops here");
    assert_eq!(scene_c.timeline.camera.values_at(0), ([0.0, 0.0], 1.0, 0.0));
}

#[test]
fn test_composition_step_pause_points() {
    let report = build_target(concat!(
        "# SceneA\n",
        "config { duration: 1.0 }\n",
        "#0s\n",
        "a: Text, text: \"A0\", at: (100, 100)\n",
        "#step 1\n",
        "#500ms\n",
        "#pause\n",
        "# SceneB\n",
        "config { duration: 1.0 }\n",
        "#0s\n",
        "b: Text, text: \"B0\", at: (200, 200)\n",
        "#step 2\n",
        "#500ms\n",
        "#pause\n",
    ));
    let BuildTarget::MultiScene(comp) = &report.output else {
        panic!("expected MultiScene");
    };

    // SceneB's local pauses at 0 and 500 ms are offset by SceneA's 1 s duration.
    assert_eq!(comp.pause_points_s(), &[0.0, 0.5, 1.0, 1.5]);
    assert_eq!(report.output.pause_points_s().collect::<Vec<_>>(), &[0.0, 0.5, 1.0, 1.5]);

    assert_eq!(report.output.step_next(0.0), Some(0.5));
    assert_eq!(report.output.step_next(0.5), Some(1.0));
    assert_eq!(report.output.step_next(1.0), Some(1.5));
    assert_eq!(report.output.step_next(1.5), None);

    assert_eq!(report.output.step_prev(1.5), Some(1.0));
    assert_eq!(report.output.step_prev(1.0), Some(0.5));
    assert_eq!(report.output.step_prev(0.5), Some(0.0));
    assert_eq!(report.output.step_prev(0.0), None);
}

#[test]
fn cross_file_component_limit_reports_error_and_omits_failed_scene() {
    let (_dir, report) = build_cross_file(
        "component-depth",
        "component Loop() { root: Loop }\n# Broken\ninstance: Loop\n",
        "play scenes::Broken",
    );
    assert!(
        report.diagnostics.iter().any(|diagnostic| {
            diagnostic.is_error() && diagnostic.message.contains("guarded depth budget")
        }),
        "{:?}",
        report.diagnostics
    );
    assert!(!report.output.scenes.contains_key("scenes::Broken"));
}

#[test]
fn build_target_keeps_imported_expansion_error_source_path() {
    use animatix_syntax::module::SourceAccess;
    use std::path::{Path, PathBuf};
    let main = PathBuf::from("/virtual/main.amx");
    let library = PathBuf::from("/virtual/broken.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(
        main.clone(),
        "import \"./broken.amx\" as broken\n# Intro\nplay broken::Demo\n",
    );
    graph.upsert_source(
        library.clone(),
        "component Loop() { root: Loop }\n# Demo\ninstance: Loop\n",
    );
    let program = graph.load_program(Path::new(&main)).unwrap();
    let expansion = program.expand_components().expect("component expansion");
    let report = BuildTarget::build_with_options(
        &expansion.statements,
        &program.namespaces,
        Some(&main),
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expansion),
    );
    let errors = report
        .diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.is_error() && diagnostic.message.contains("guarded depth budget")
        })
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 1, "{:?}", report.diagnostics);
    assert_eq!(errors[0].location.path.as_ref(), Some(&library));
}

#[test]
fn composition_keeps_identical_expansion_errors_from_two_imported_files() {
    use animatix_syntax::module::SourceAccess;
    use std::path::PathBuf;
    let main = PathBuf::from("/virtual/main.amx");
    let a = PathBuf::from("/virtual/a.amx");
    let b = PathBuf::from("/virtual/b.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(
        main.clone(),
        "import \"./a.amx\" as a\nimport \"./b.amx\" as b\n# Intro\nplay a::Demo\n# Other\nplay b::Demo\n",
    );
    let source = "component Loop() { root: Loop }\n# Demo\ninstance: Loop\n";
    graph.upsert_source(a.clone(), source);
    graph.upsert_source(b.clone(), source);
    let program = graph.load_program(&main).unwrap();
    let expansion = program.expand_components().expect("component expansion");
    let report = BuildTarget::build_with_options(
        &expansion.statements,
        &program.namespaces,
        Some(&main),
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expansion),
    );
    let errors = report
        .diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.is_error() && diagnostic.message.contains("guarded depth budget")
        })
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 2, "{:?}", report.diagnostics);
    for path in [&a, &b] {
        assert!(errors.iter().any(|diagnostic| diagnostic.location.path.as_ref() == Some(path)));
    }
}

#[test]
fn fractional_placement_keeps_pause_navigation_on_the_evaluated_boundary() {
    let report = build_target(concat!(
        "# Lead\nconfig { duration: 0.0005 }\n#0s\na: Rect\n",
        "# Body\nconfig { duration: 2 }\n#0s\nb: Rect\n#5ms\n#pause\nb.opacity = 0",
    ));
    let BuildTarget::MultiScene(comp) = &report.output else {
        panic!("expected MultiScene");
    };
    let t = 0.0055_f64;
    assert_eq!(report.output.step_next(t.next_down()), Some(t));
    assert_eq!(report.output.step_prev(t.next_up()), Some(t));
    assert_eq!(report.output.step_next(t), None);
    assert_eq!(comp.evaluate(t).1, 0.005);
    assert!(comp.evaluate(t.next_down()).1 < 0.005);
}

#[test]
fn consecutive_submillisecond_cuts_use_half_open_scene_intervals() {
    let report = build_target(concat!(
        "# Zulu\nconfig { duration: 0.0005 }\n#0s\na: Rect\n",
        "# Lima\nconfig { duration: 0.00025 }\n#0s\nb: Rect\n",
        "# Alpha\nconfig { duration: 1 }\n#0s\nc: Rect",
    ));
    let BuildTarget::MultiScene(comp) = &report.output else {
        panic!("expected MultiScene");
    };
    let boundary = comp.scene_start_times["Alpha"];
    assert_eq!(comp.evaluate(boundary.next_down()).0, "Lima");
    assert_eq!(comp.evaluate(boundary).0, "Alpha");
    assert_eq!(comp.evaluate(boundary.next_up()).0, "Alpha");
    assert!(comp.evaluate(boundary).2.is_none());
    assert!(comp.local_time_for_scene("Lima", boundary).is_none());
}
