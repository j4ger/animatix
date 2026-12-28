use super::helpers::*;

#[test]
fn test_scene_config_theme_no_warning() {
    let report = build_composition(concat!(
        "# Intro\n",
        "config { theme: \"studio\" }\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
    ));
    // theme is scene-scoped — no warning expected.
    let has_config_warning = report.diagnostics.iter().any(|d| {
        d.code == DiagnosticCode::InvalidConfigValue && d.message.contains("composition-scoped")
    });
    assert!(!has_config_warning, "theme should not trigger composition-scoped warning");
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
        "config { theme: \"studio\" }\n",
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

// Timed top-level `play` & `PlayInsideKeyframe` tests

#[test]
fn timed_play_early_cut_clamps_cues_pauses_and_carry_exit() {
    let source = concat!(
        "# SceneA\n",
        "config { duration: 6 }\n",
        "#0s\n",
        "dot: Ellipse, at: (100, 100), size: (40, 40)\n",
        "subs: Captions {\n",
        "  a: Cue, text: \"Intro line\", start: 0, end: 5\n",
        "}\n",
        "#1s\n",
        "dot.at = (200, 100) [1s]\n",
        "#pause\n",
        "persist(target: dot)\n",
        "#4s\n",
        "dot.at = (500, 100) [1s]\n",
        "#pause\n",
        "#2s\n",
        "play SceneB\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "label: Text, text: \"Next\"\n",
        "#1s\n",
        "#pause\n",
    );
    let report = build_target(source);
    assert_no_errors(&report);
    let BuildTarget::MultiScene(ref comp) = report.output else {
        panic!("expected multi-scene composition");
    };
    assert_eq!(comp.scene_start_times["SceneB"], 2.0);
    assert_eq!(scene(comp, "SceneA").duration_s, 2.0);
    assert_eq!(comp.scheduled_cut_limits.get("SceneA"), Some(&2.0));

    // Pause at 4s in SceneA is after the 2s cut and must be dropped; 1s in SceneA and 1s in SceneB remain.
    assert_eq!(comp.pause_points_s(), &[1.0, 3.0]);

    // Outgoing subtitle cue is clamped to the 2s cut limit.
    let cues = report.output.subtitle_cues(None);
    assert_eq!(cues.len(), 1);
    assert!(cues[0].end_s <= 2.0 + 1e-6, "cue end should clamp to 2s cut: {:?}", cues[0]);

    // Carried dot in SceneB reflects SceneA at t=2s (x=200), not t=5s (x=500).
    let scene_b = scene(comp, "SceneB");
    let dot_id = scene_b.timeline.get_entity_id("dot").expect("carried dot");
    let pos = scene_b
        .timeline
        .world
        .geometry(dot_id)
        .position
        .as_ref()
        .expect("carried dot position")
        .evaluate(0);
    assert!((pos[0] - 200.0).abs() < 1.0, "expected carried x~200 at 2s cut, got {}", pos[0]);
}

#[test]
fn timed_play_hold_extension_and_transition_window() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "title: Text, text: \"Hold\"\n",
        "#1s\n",
        "title.opacity = 1\n",
        "#3s\n",
        "play SceneB [fade, 500ms]\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "body: Text, text: \"After\"\n",
        "#2s\n",
        "body.opacity = 1\n",
    ));
    assert_no_errors(&report);
    let comp = &report.output;
    assert_eq!(comp.scene_start_times["SceneB"], 3.0);
    assert!((scene(comp, "SceneA").duration_s - 3.5).abs() < 1e-6);

    // Blend is active during [3.0, 3.5).
    let (_, _, blend) = comp.evaluate(3.25);
    let blend = blend.expect("fade transition should be active at 3.25s");
    assert_eq!(blend.from_scene, "SceneA");
    assert_eq!(blend.to_scene, "SceneB");
    assert!((blend.progress - 0.5).abs() < 1e-6);
}

#[test]
fn timed_play_overlapping_transition_window_warns() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "a: Rect\n",
        "#2s\n",
        "play SceneB [fade, 1s]\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "b: Rect\n",
        "#0.5s\n",
        "play SceneC [fade, 500ms]\n",
        "\n",
        "# SceneC\n",
        "#0s\n",
        "c: Rect\n",
    ));
    assert_no_errors(&report);
    assert!(
        has_code(&report, DiagnosticCode::PlayMarkerOutsideSceneEnd),
        "overlapping incoming/outgoing transitions should warn: {:?}",
        report.diagnostics
    );
}

#[test]
fn timed_play_negative_relative_end_marker_is_compile_error() {
    let report = build_composition(concat!(
        "# SceneA\n",
        "#0s\n",
        "a: Rect, opacity: 0\n",
        "#1s\n",
        "a.opacity = 1 [2s]\n",
        "#>-1s\n",
        "play SceneB\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "b: Rect\n",
    ));
    let err = report
        .diagnostics
        .iter()
        .find(|d| d.code == DiagnosticCode::PlayMarkerOutsideSceneEnd && d.is_error());
    assert!(
        err.is_some(),
        "negative relative-end marker before play must be a compile error: {:?}",
        report.diagnostics
    );
}

#[test]
fn play_inside_keyframe_is_compile_error_with_guidance() {
    let ast = vec![
        Stmt::Scene {
            name: "SceneA".to_string(),
            config: vec![],
            body: vec![Stmt::Keyframe {
                cue_group: None,
                time: crate::ast::Time::Seconds(2.0),
                modifiers: vec![],
                body: vec![Stmt::Play {
                    scene_name: "SceneB".to_string(),
                    transition: None,
                    span: None,
                }],
                span: None,
            }],
            span: None,
        },
        Stmt::Scene {
            name: "SceneB".to_string(),
            config: vec![],
            body: vec![],
            span: None,
        },
    ];
    let report = Composition::build_test(&ast, &HashMap::new());
    let err = report
        .diagnostics
        .iter()
        .find(|d| d.code == DiagnosticCode::PlayInsideKeyframe && d.is_error())
        .expect("PlayInsideKeyframe must be a compile error");
    assert!(
        err.message.contains("#<time>") && err.message.contains("top-level `play`"),
        "error message should guide authors to standalone `#<time>` + top-level `play`: {}",
        err.message
    );
}

#[test]
fn timed_play_respects_scene_bpm_and_expression_markers() {
    let report = build_composition(concat!(
        "let cut_at = 2.5s\n",
        "# SceneA\n",
        "config { bpm: 60 }\n",
        "#0s\n",
        "a: Rect\n",
        "#2b\n",
        "play SceneB\n",
        "\n",
        "# SceneB\n",
        "#0s\n",
        "b: Rect\n",
        "#(cut_at)\n",
        "play SceneC\n",
        "\n",
        "# SceneC\n",
        "#0s\n",
        "c: Rect\n",
    ));
    assert_no_errors(&report);
    // At 60 BPM, 2 beats = 2.0s.
    assert!((report.output.scene_start_times["SceneB"] - 2.0).abs() < 1e-6);
    // SceneB cuts at cut_at = 2.5s -> SceneC starts at 4.5s.
    assert!((report.output.scene_start_times["SceneC"] - 4.5).abs() < 1e-6);
}

#[test]
fn top_level_config_transition_applies_to_bare_play_and_explicit_play_overrides() {
    let report = build_composition(concat!(
        "config { transition: dip, transition_duration: 500ms }\n",
        "# SceneA\n",
        "config { duration: 3s }\n",
        "#0s\n",
        "a: Rect\n",
        "play SceneB\n",
        "\n",
        "# SceneB\n",
        "config { duration: 3s }\n",
        "#0s\n",
        "b: Rect\n",
        "play SceneC [cut]\n",
        "\n",
        "# SceneC\n",
        "config { duration: 2s }\n",
        "#0s\n",
        "c: Rect\n",
    ));
    assert_no_errors(&report);
    let edge_ab = &report.output.edges["SceneA"];
    assert_eq!(edge_ab.transition.id, "dip");
    assert_eq!(edge_ab.transition.duration_ms, 500);
    let edge_bc = &report.output.edges["SceneB"];
    assert_eq!(edge_bc.transition.id, "cut");
    assert_eq!(edge_bc.transition.duration_ms, 0);
}
