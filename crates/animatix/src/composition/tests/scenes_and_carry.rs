use super::helpers::*;

#[test]
fn reparent_of_a_carried_actor_reports_its_prior_scene_declaration() {
    let (dir, report) = build_cross_file(
        "carry-reparent",
        "# Later\n#0s\nholder: Group {\n  title: Text\n}\n",
        "#1s\npersist(target: title)\nplay scenes::Later",
    );
    let error = report
        .diagnostics
        .iter()
        .find(|d| d.code == DiagnosticCode::DuplicateLabel)
        .unwrap();
    assert_eq!(error.severity, animatix_syntax::diagnostics::DiagnosticSeverity::Error);
    assert_eq!(error.location.path.as_ref().unwrap(), &dir.path().join("scenes.amx"));
    assert_eq!(error.location.line, Some(4));
    let previous = error.previous_declaration.as_ref().unwrap();
    assert_eq!(previous.path.as_ref().unwrap(), &dir.path().join("main.amx"));
    assert_eq!(previous.line, Some(5));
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
        "config { theme: \"studio\" }\n",
        "#0s\n",
        "title: Text, text: \"Welcome\"\n",
    ));
    assert!(report.diagnostics.is_empty());
    let intro = scene(&report.output, "Intro");
    assert_eq!(intro.config.len(), 1);
    assert_eq!(intro.config[0].name, "theme");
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
fn standalone_play_marker_schedules_the_outgoing_scene_transition() {
    for (marker, expected_start) in [("#1s", 1.0), ("#6s", 6.0), ("#1s\na.opacity = 0", 6.0)] {
        let source =
            format!("# A\nconfig {{ duration:6 }}\n#0s\na:Rect\n{marker}\nplay B\n# B\nb:Rect");
        let report = build_composition(&source);
        assert_no_errors(&report);
        assert_eq!(report.output.scene_start_times["B"], expected_start, "{marker}");
        assert!(
            !has_code(&report, DiagnosticCode::PlayMarkerOutsideSceneEnd),
            "{marker}: {:?}",
            report.diagnostics
        );
    }
    for (marker, expected_start, expected_duration) in
        [(2.0, 2.0, 2.5), (2.5, 2.5, 3.0), (3.0, 2.5, 3.0)]
    {
        let source = format!(
            "# A\nconfig {{duration:3}}\n#{marker}s\nplay B [wipe_left,500ms]\n# B\nconfig {{duration:2}}"
        );
        let report = build_composition(&source);
        assert_no_errors(&report);
        assert_eq!(report.output.scene_start_times["B"], expected_start, "marker={marker}");
        assert!((scene(&report.output, "A").duration_s - expected_duration).abs() < 1e-6);
        assert!(!has_code(&report, DiagnosticCode::PlayMarkerOutsideSceneEnd));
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
fn multi_scene_defines_propagate_to_all_scenes_and_shadow_defaults() {
    let source = concat!(
        "let title = \"Default\"\n",
        "\n",
        "# One\n",
        "#0s\n",
        "banner: Text, text: title\n",
        "\n",
        "# Two\n",
        "#0s\n",
        "banner: Text, text: title\n",
    );
    let parsed = parse_source(source).0.expect("source parses");
    let defines = vec![("title".to_string(), "\"Q1 Override\"".to_string())];
    let report = BuildTarget::build_with_options(
        &parsed,
        &std::collections::HashMap::new(),
        None,
        crate::timeline::BuildOptions::default().with_defines(&defines),
    );
    assert_no_errors(&report);
    let BuildTarget::MultiScene(comp) = &report.output else {
        panic!("expected multi-scene composition");
    };
    for name in ["One", "Two"] {
        let env_val = scene(comp, name).timeline.env.get("title");
        assert_eq!(
            env_val,
            Some(crate::timeline::Value::Str("Q1 Override".to_string())),
            "scene {name} should see the overridden title"
        );
    }
}

#[test]
fn multi_scene_defines_survive_carry_rebuild() {
    let source = concat!(
        "let gain = 1.0\n",
        "\n",
        "# First\n",
        "#0s\n",
        "dot: Ellipse, size: (20, 20)\n",
        "#1s\n",
        "persist(target: dot)\n",
        "play Second [cut, 0s]\n",
        "\n",
        "# Second\n",
        "#0s\n",
        "label: Text, text: \"Carried\"\n",
        "#1s\n",
        "label.opacity = 1\n",
    );
    let parsed = parse_source(source).0.expect("source parses");
    let defines = vec![("gain".to_string(), "2.5".to_string())];
    let report = BuildTarget::build_with_options(
        &parsed,
        &std::collections::HashMap::new(),
        None,
        crate::timeline::BuildOptions::default().with_defines(&defines),
    );
    assert_no_errors(&report);
    let BuildTarget::MultiScene(comp) = &report.output else {
        panic!("expected multi-scene composition");
    };
    assert_eq!(
        scene(comp, "First").timeline.env.get("gain"),
        Some(crate::timeline::Value::Num(2.5))
    );
    assert_eq!(
        scene(comp, "Second").timeline.env.get("gain"),
        Some(crate::timeline::Value::Num(2.5))
    );
    // Confirm carry rebuild actually ran and preserved the carried actor.
    assert_track(scene(comp, "Second"), "dot");
}

#[test]
fn multi_scene_local_lets_stay_isolated_per_scene() {
    let source = concat!(
        "# Alpha\n",
        "#0s\n",
        "let local_only = 42\n",
        "title: Text, text: \"Alpha\"\n",
        "\n",
        "# Beta\n",
        "#0s\n",
        "title: Text, text: \"Beta\"\n",
    );
    let parsed = parse_source(source).0.expect("source parses");
    let defines = vec![("shared".to_string(), "99".to_string())];
    let report = BuildTarget::build_with_options(
        &parsed,
        &std::collections::HashMap::new(),
        None,
        crate::timeline::BuildOptions::default().with_defines(&defines),
    );
    assert_no_errors(&report);
    let BuildTarget::MultiScene(comp) = &report.output else {
        panic!("expected multi-scene composition");
    };
    assert_eq!(
        scene(comp, "Alpha").timeline.env.get("local_only"),
        Some(crate::timeline::Value::Num(42.0))
    );
    assert_eq!(scene(comp, "Beta").timeline.env.get("local_only"), None);
    assert_eq!(
        scene(comp, "Alpha").timeline.env.get("shared"),
        Some(crate::timeline::Value::Num(99.0))
    );
    assert_eq!(
        scene(comp, "Beta").timeline.env.get("shared"),
        Some(crate::timeline::Value::Num(99.0))
    );
}
