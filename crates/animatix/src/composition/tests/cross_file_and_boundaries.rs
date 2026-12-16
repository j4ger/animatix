use super::helpers::*;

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
