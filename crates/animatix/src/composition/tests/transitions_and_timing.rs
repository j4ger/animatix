use super::helpers::*;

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
