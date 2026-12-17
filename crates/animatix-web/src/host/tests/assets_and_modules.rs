use super::helpers::*;

#[cfg(feature = "image-decode")]
#[test]
fn mesh_scene_prepares_and_builds_with_fetched_assets() {
    use animatix::timeline::assets::AssetCache;

    let source = r#"
        #0s
        space: Space3D {
            fruit: Mesh3D, source:"avocado.glb", texture:"contours.png", unit_scale:500
        }
    "#;
    let prepared =
        super::super::prepare_document(source, &[], &[], Some("https://example.com/demo.amx"));
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    let assets: Vec<_> = prepared
        .analysis
        .assets
        .iter()
        .map(|asset| (asset.kind.as_str(), asset.url.as_str()))
        .collect();
    assert_eq!(
        assets,
        [
            ("model", "https://example.com/avocado.glb"),
            ("image", "https://example.com/contours.png"),
        ]
    );

    let mut cache = AssetCache::new();
    cache
        .insert_model_bytes(
            assets[0].1,
            include_bytes!("../../../../../examples/spatial/mesh-assets/avocado.glb"),
        )
        .unwrap();
    cache
        .insert_image_bytes(
            assets[1].1,
            include_bytes!("../../../../../examples/spatial/mesh-assets/contours.png"),
        )
        .unwrap();
    let built = super::super::build_prepared(
        &prepared,
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        Some(Arc::new(cache)),
    );
    assert!(built.result.ok, "{:?}", built.result.diagnostics);
}

/// A web build that pre-seeds the asset cache must satisfy an `Image`
/// actor's build-time load from memory: the sandbox has no filesystem, so
/// without the pre-seed this same scene fails with `MediaLoadFailure`.
#[cfg(feature = "image-decode")]
#[test]
fn preseeded_asset_cache_satisfies_build_time_loads() {
    let png: &[u8] = include_bytes!("../../../../animatix/benches/fixtures/amx/assets/checker.png");
    let mut cache = animatix::timeline::assets::AssetCache::new();
    cache.insert_image_bytes("dot.png", png).expect("checker.png decodes");

    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0.1s
pic: Image, url: "dot.png", size: (400, 240), at: (320, 180)
fade_in(target: pic, duration: 300ms)
"#;
    let built = super::super::build_document_with_assets(
        source,
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        Some(Arc::new(cache)),
    );

    assert!(
        built.result.ok,
        "the pre-seeded asset must satisfy the build: {:?}",
        built.result.diagnostics
    );
    assert!(
        !built.result.diagnostics.iter().any(|d| d.code == "media-load-failure"),
        "no media-load failure may remain: {:?}",
        built.result.diagnostics
    );
}

/// Same for an `Svg` actor: the pre-registered source must satisfy the
/// build-time parse.
#[cfg(feature = "svg")]
#[test]
fn preseeded_svg_source_satisfies_build_time_parse() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="80"><circle cx="40" cy="40" r="30" fill="tomato"/></svg>"#;
    let mut cache = animatix::timeline::assets::AssetCache::new();
    cache.insert_svg_source("mark.svg", svg).expect("the inline svg parses");

    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0.1s
pic: Svg, url: "mark.svg", size: (300, 300), at: (320, 180)
fade_in(target: pic, duration: 300ms)
"#;
    let built = super::super::build_document_with_assets(
        source,
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        Some(Arc::new(cache)),
    );

    assert!(
        built.result.ok,
        "the pre-seeded svg must satisfy the build: {:?}",
        built.result.diagnostics
    );
}

#[test]
fn legacy_library_names_are_not_implicit_and_supplied_sources_win() {
    for key in ["../lib/palette.amx", "../../web/demos/lib/palette.amx"] {
        let source = format!("import \"{key}\" as palette\n");
        let missing = prepare_document(&source, &[], &[], None);
        assert!(!missing.analysis.ok);
        assert_eq!(missing.analysis.missing_imports, [key]);
        let modules = vec![(PathBuf::from(key), "pub let primary = rgb(1, 0, 0)".to_string())];
        let supplied = prepare_document(&source, &modules, &[], None);
        assert!(supplied.analysis.ok, "{:?}", supplied.analysis.diagnostics);
        assert!(supplied.analysis.missing_imports.is_empty());
        // Rechecking the same source without modules must not reuse that cache.
        assert!(!prepare_document(&source, &[], &[], None).analysis.ok);
    }
}

#[test]
fn builds_example_with_explicit_modules_without_errors() {
    let doc = build_document_with_modules(
        HELLO,
        &example_modules(),
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(doc.result.ok, "diagnostics: {:?}", doc.result.diagnostics);
    assert!(doc.result.diagnostics.is_empty());
    assert!(matches!(doc.target, Some(BuildTarget::SingleScene(_))));
    assert!(doc.result.duration_s >= MIN_DURATION_S);
    assert!(doc.result.width > 0 && doc.result.height > 0);
}

#[test]
fn builds_animation_example_with_duration() {
    let doc = build_document_with_modules(
        MOTION,
        &example_modules(),
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(doc.result.ok, "diagnostics: {:?}", doc.result.diagnostics);
    assert!(
        doc.result.duration_s > MIN_DURATION_S,
        "timed example should have real duration"
    );
}

#[test]
fn builds_multiscene_example_as_composition() {
    let doc = build_document_with_modules(
        MULTISCENE,
        &example_modules(),
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(doc.result.ok, "diagnostics: {:?}", doc.result.diagnostics);
    assert!(matches!(doc.target, Some(BuildTarget::MultiScene(_))));
}

#[test]
fn parse_failure_reports_diagnostics_without_target() {
    let doc = build_document(
        "actor this is not valid amx {{{",
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
    );
    assert!(!doc.result.ok);
    assert!(doc.target.is_none());
    assert!(doc.result.diagnostics.iter().any(|d| d.severity == "error"));
}

// A *build* that produced error diagnostics still parses, so it used to
// hand the shell a half-built target. The embed installs whatever target
// it is given, so a typo in the live editor blanked the figure it was told
// to keep — `ok == false` must mean "no document to install".
#[test]
fn build_failure_reports_diagnostics_without_target() {
    let doc = build_document(
        "config { colorscheme: \"editorial-dark\", canvas_size: (320, 180) }\nghost: DoesNotExist, size: (10, 10)\nseen: Rect, size: (10, 10), color: accent.primary, at: (20, 20)\n#0.1s\nfade_in(target: seen, duration: 100ms)\n",
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
    );
    assert!(!doc.result.ok);
    assert!(
        doc.result
            .diagnostics
            .iter()
            .any(|d| d.severity == "error" && d.code == "unknown-actor-type"),
        "expected the unknown-actor-type error, got {:?}",
        doc.result.diagnostics
    );
    assert!(
        doc.target.is_none(),
        "a failed build must not hand the shell a document to install"
    );
    // The reported extent still describes what the build saw, so the shell
    // can say where it stopped.
    assert!(doc.result.width > 0 && doc.result.height > 0);
}

// The gate is on errors only. Warnings are ordinary — every shipped demo
// scene has some — and must keep the document installable.
#[test]
fn warnings_still_yield_a_document() {
    let doc = build_document(
        "config { colorscheme: \"editorial-dark\", canvas_size: (320, 180) }\nghost: Rect, size: (10, 10), color: accent.primary, at: (20, 20)\nseen: Rect, size: (10, 10), color: accent.success, at: (60, 20)\n#0.1s\nfade_in(target: seen, duration: 100ms)\n",
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
    );
    assert!(doc.result.ok, "diagnostics: {:?}", doc.result.diagnostics);
    assert!(
        doc.result.diagnostics.iter().any(|d| d.severity == "warning"),
        "the fixture should exercise the warning path: {:?}",
        doc.result.diagnostics
    );
    assert!(matches!(doc.target, Some(BuildTarget::SingleScene(_))));
}

#[test]
fn frozen_attention_workload_builds_with_supplied_modules() {
    const ROOT: &str =
        include_str!("../../../../animatix/examples/web_present_driver/fixtures/attention.amx");
    let modules = [
        (
            "lib/theme.amx",
            include_str!("../../../../animatix/examples/web_present_driver/fixtures/lib/theme.amx"),
        ),
        (
            "lib/stage.amx",
            include_str!("../../../../animatix/examples/web_present_driver/fixtures/lib/stage.amx"),
        ),
        (
            "lib/components.amx",
            include_str!(
                "../../../../animatix/examples/web_present_driver/fixtures/lib/components.amx"
            ),
        ),
    ]
    .map(|(key, source)| (PathBuf::from(key), source.to_owned()));
    let doc = build_document_with_modules(
        ROOT,
        &modules,
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(doc.result.ok, "diagnostics: {:?}", doc.result.diagnostics);
    assert!(doc.result.diagnostics.is_empty());
    assert!(doc.result.duration_s > MIN_DURATION_S);
}

/// The scrubber's landmarks: single-scene documents report their
/// scene-level keyframe times, compositions report scene starts and
/// transition windows.
#[test]
fn load_result_markers_expose_timeline_landmarks() {
    const MARKERS: &str = include_str!("../../../tests/fixtures/timeline_markers.amx");
    let doc = build_document_with_modules(
        MARKERS,
        &[],
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(doc.result.ok, "marker fixture should build: {:?}", doc.result.diagnostics);
    let ts: Vec<f64> = doc
        .result
        .markers
        .iter()
        .filter(|m| m.kind == "keyframe")
        .map(|m| m.t)
        .collect();
    for expected in [0.1, 1.1, 2.1, 3.0, 4.4, 5.2] {
        assert!(
            ts.iter().any(|t| (t - expected).abs() < 1e-3),
            "fixture keyframes must include {expected}s: {ts:?}"
        );
    }
    assert!(
        doc.result.markers.iter().all(|m| m.dur == 0.0),
        "single-scene markers are points: {:?}",
        doc.result.markers
    );

    let doc = build_document_with_modules(
        MULTISCENE,
        &example_modules(),
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(doc.result.ok);
    let kinds: Vec<&str> = doc.result.markers.iter().map(|m| m.kind.as_str()).collect();
    assert!(
        kinds.contains(&"scene"),
        "a composition must mark scene starts: {:?}",
        doc.result.markers
    );
    // Sorted, and all markers inside the document's duration.
    let ts: Vec<f64> = doc.result.markers.iter().map(|m| m.t).collect();
    let mut sorted = ts.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(ts, sorted);
    assert!(ts.iter().all(|t| *t >= 0.0 && *t <= doc.result.duration_s + 1e-6));
    let _ = kinds;
}

#[test]
fn authored_lines_use_resolved_times_and_exclude_local_plans() {
    let source = "fn show() -> Timeline { return #{\n#1s\nlocal: Rect\n} }\n#0s\norb: Rect\n#+2s\norb.opacity = 0.5\n#2s\norb.opacity = 1";
    let doc = build_document_with_modules(
        source,
        &[],
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(doc.result.ok, "{:?}", doc.result.diagnostics);
    let lines: Vec<_> = doc
        .result
        .markers
        .iter()
        .filter_map(|m| m.line.map(|line| (line, m.t)))
        .collect();
    assert_eq!(lines, [(5, 0.0), (7, 2.0), (9, 2.0)]);
}

#[test]
fn syntax_errors_are_navigable_only_in_their_source_document() {
    let source = "#0s\nx: Text, text: \"中文🎬";
    let prepared = prepare_document(source, &[], &[], None);
    assert!(!prepared.analysis.ok);
    let diagnostic = prepared
        .analysis
        .diagnostics
        .iter()
        .find(|d| d.message.contains("unterminated string"))
        .unwrap();
    assert_eq!(
        (diagnostic.line, diagnostic.column, diagnostic.span),
        (Some(2), Some(16), Some([source.find('"').unwrap(), source.len()]))
    );
    assert_eq!((diagnostic.phase, diagnostic.file.as_deref()), ("parse", None));
    assert!(
        diagnostic
            .localized
            .iter()
            .any(|item| item.locale == "zh-Hans" && item.message.contains("结束引号"))
    );
    let modules = [(PathBuf::from("bad.amx"), source.to_owned())];
    let imported = prepare_document("import \"bad.amx\"\n#0s", &modules, &[], None);
    assert!(!imported.analysis.ok);
    assert!(imported.analysis.diagnostics.iter().any(|d| d.phase == "parse"
        && d.file.as_deref() == Some("bad.amx")
        && d.line == Some(2)
        && d.column == Some(16)));
}

#[test]
fn build_warning_preserves_the_authored_inline_label_location() {
    let source = "#0s\na: Row {\n    art: Rect, size: (10, 10)\n}\nb: Row {\n    art: Rect, size: (10, 10)\n}";
    let doc = build_document(source, Arc::new(FontContext::new()), BuildQuality::Draft);
    assert!(!doc.result.ok, "{:?}", doc.result.diagnostics);
    let warning = doc.result.diagnostics.iter().find(|d| d.code == "duplicate-label").unwrap();
    assert_eq!(
        (
            warning.phase,
            warning.severity.as_str(),
            warning.file.as_deref(),
            warning.line,
            warning.column
        ),
        ("build", "error", None, Some(6), Some(5)),
    );
    assert!(
        warning
            .localized
            .iter()
            .any(|item| item.locale == "zh-Hans" && item.message.contains("原容器"))
    );
}

#[test]
fn reparent_warning_keeps_each_declarations_module_after_slot_expansion() {
    // The first declaration belongs to the template; its conflicting sibling
    // comes from the caller's slot fill. Both expand to galaxy.disk.
    let library = "pub component Galaxy() {\n  left: Group {\n    disk: Rect\n  }\n  right: Group { @slot }\n}\n";
    let source = "import \"parts.amx\"\n# Local\n#0s\ngalaxy: Galaxy {\n  @right {\n    disk: Rect\n  }\n}\n";
    let modules = [(PathBuf::from("parts.amx"), library.to_owned())];
    let doc = build_document_with_modules(
        source,
        &modules,
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(!doc.result.ok, "{:?}", doc.result.diagnostics);
    let warnings: Vec<_> =
        doc.result.diagnostics.iter().filter(|d| d.code == "duplicate-label").collect();
    assert_eq!(warnings.len(), 1, "{:?}", doc.result.diagnostics);
    let warning = warnings[0];
    assert_eq!(warning.severity.as_str(), "error");
    assert_eq!(warning.subject.as_deref(), Some("galaxy.disk"));
    assert_eq!(warning.scene.as_deref(), Some("Local"));
    assert_eq!(
        (warning.file.as_deref(), warning.line, warning.column, warning.end_column),
        (None, Some(6), Some(5), Some(9))
    );
    let previous = warning.previous_declaration.as_ref().unwrap();
    assert_eq!(
        (previous.file.as_deref(), previous.line, previous.column, previous.end_column),
        (Some("parts.amx"), Some(3), Some(5), Some(9))
    );
    assert!(
        warning
            .localized
            .iter()
            .any(|m| m.locale == "zh-Hans" && m.message.contains("galaxy.disk"))
    );
}

#[test]
fn reparent_only_warns_on_actual_parent_changes() {
    let source = "component Galaxy() { disk: Rect }\n# One\n#0s\nleft: Galaxy\nright: Galaxy\n#1s\nleft: Galaxy\nleft.disk.opacity = 1\n#2s\nplay Two\n# Two\n#0s\nleft: Galaxy\n";
    let built = build_document(source, Arc::new(FontContext::new()), BuildQuality::Draft);
    assert!(built.result.ok, "{:?}", built.result.diagnostics);
    assert!(built.result.diagnostics.iter().all(|d| d.code != "duplicate-label"));
}

#[test]
fn load_result_exposes_step_pause_points_and_markers() {
    let source = r#"
#0s
t: Text, text: "Step 0", at: (10, 10)
#step 1
#500ms
#pause
#1s
#step 2
"#;
    let doc = build_document(source, Arc::new(FontContext::new()), BuildQuality::Draft);
    assert!(doc.result.ok, "build diagnostics: {:?}", doc.result.diagnostics);
    assert_eq!(doc.result.pause_points, vec![0.0, 0.5, 1.0]);

    let step_markers: Vec<f64> =
        doc.result.markers.iter().filter(|m| m.kind == "step").map(|m| m.t).collect();
    assert_eq!(step_markers, vec![0.0, 0.5, 1.0]);
}

#[test]
fn named_cues_use_the_effective_time_and_keep_the_build_clock_for_actions() {
    let mut cache = animatix::timeline::assets::AssetCache::new();
    cache.insert_transcript_text("words.json", r#"{"markers":{"intro":1.5},"segments":[]}"#);
    let cache = Arc::new(cache);
    for (headers, time) in [("#1s\n#voice@intro", 1.5), ("#voice@missing\n#1s", 1.0)] {
        let source = format!(
            r#"
config {{ bpm: 60 }}
let beat = 1s
#0s
voice: Audio, source: "voice.wav", transcript: "words.json"
card: Rect, size: (20, 20), opacity: 1
{headers}
#cue:start
#cue:alias
  card.opacity = 0.5
#8s
#cue:out_of_range
#6s
#+500ms
#cue:relative
  card.opacity = 1
#(beat / 2)
#cue:computed
#cue:overwritten
#4b
#cue:beat
#1s
#cue:overwritten
"#
        );
        let doc = build_document_with_assets(
            &source,
            Arc::new(FontContext::new()),
            BuildQuality::Draft,
            Some(cache.clone()),
        );
        assert!(doc.result.ok, "{:?}", doc.result.diagnostics);
        assert_eq!(doc.result.duration_s, time + 0.5);
        let cues: Vec<_> = doc
            .result
            .markers
            .iter()
            .filter_map(|m| m.id.as_deref().map(|id| (id, m.t)))
            .collect();
        assert!(cues.contains(&("start", time)) && cues.contains(&("alias", time)), "{cues:?}");
        assert!(cues.contains(&("relative", time + 0.5)), "{cues:?}");
        assert!(cues.contains(&("computed", 0.5)), "{cues:?}");
        assert_eq!(cues.iter().filter(|(name, _)| *name == "overwritten").count(), 1);
        assert!(cues.contains(&("overwritten", 1.0)));
        assert!(doc.result.markers.iter().all(|m| m.t <= time + 0.5));
        assert!(doc.result.diagnostics.iter().any(|d| d.message.contains("Cue 'out_of_range'")));
        assert!(doc.result.diagnostics.iter().any(|d| d.message.contains("Cue 'beat' at 4s")));
    }
}

#[test]
fn named_cues_in_compositions_are_qualified_and_offset() {
    let source = r#"
#First
config { duration: 3 }
#1s
#cue:start
play Second
#Second
config { duration: 2 }
#500ms
#cue:start
#cue:alias
"#;
    let doc = build_document(source, Arc::new(FontContext::new()), BuildQuality::Draft);
    assert!(doc.result.ok, "{:?}", doc.result.diagnostics);
    let cues: Vec<_> = doc
        .result
        .markers
        .iter()
        .filter_map(|m| m.id.as_deref().map(|id| (id, m.t, m.dur)))
        .collect();
    assert_eq!(
        cues,
        [
            ("First::start", 1.0, 0.0),
            ("Second::alias", 3.5, 0.0),
            ("Second::start", 3.5, 0.0)
        ]
    );
}
