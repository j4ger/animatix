use super::helpers::*;

#[test]
fn preparation_follows_nested_play_targets_and_collects_reachable_assets() {
    let source = r#"
import "./scene.amx" as demo
# Main
#0.1s
play demo::Intro
"#;
    let module = r#"
import "./inner.amx" as inner
# Intro
#0.1s
play demo::inner::Detail
"#;
    let nested = r#"
# Detail
#0.1s
pic: Image, source: "./used.png", size: (10, 10)

# Unused
#0.1s
bad: Image, source: unresolved_asset, size: (10, 10)
"#;
    let modules = [
        (PathBuf::from("scene.amx"), module.to_owned()),
        (PathBuf::from("inner.amx"), nested.to_owned()),
    ];
    let prepared =
        prepare_document(source, &modules, &[], Some("https://example.test/scenes/main.amx"));

    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert!(
        prepared.analysis.assets.iter().any(|asset| {
            asset.url == "https://example.test/scenes/used.png" && asset.kind == "image"
        }),
        "assets: {:?}",
        prepared.analysis.assets
    );
    assert!(
        !prepared
            .analysis
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "dynamic-asset"),
        "unplayed nested scene diagnostics: {:?}",
        prepared.analysis.diagnostics
    );
}

#[test]
fn preparation_rejects_dynamic_asset_and_unknown_actor() {
    let url = Some("https://example.test/scenes/demo.amx");
    let dynamic = prepare_document(
        "#0.1s\npic: Image, source: unknown_source, size: (10, 10)\n",
        &[],
        &[],
        url,
    );
    assert!(!dynamic.analysis.ok);
    assert!(
        dynamic.analysis.diagnostics.iter().any(|d| d.code == "dynamic-asset"),
        "{:?}",
        dynamic.analysis.diagnostics
    );
    let unknown = prepare_document("#0.1s\nx: ImaginaryActor, at: (10, 10)\n", &[], &[], url);
    assert!(!unknown.analysis.ok);
    assert!(
        unknown.analysis.diagnostics.iter().any(|d| d.code == "unknown-actor-type"),
        "{:?}",
        unknown.analysis.diagnostics
    );
}

#[test]
fn preparation_resolves_font_weight_names_before_selecting_faces() {
    for (name, weight) in [
        ("thin", 100.0),
        ("medium", 500.0),
        ("semibold", 600.0),
        ("extrabold", 800.0),
    ] {
        let source = format!("#0.1s\nlabel: Text, text: \"Hello\", font_weight: {name}\n");
        let prepared = prepare_document(&source, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert!(
            prepared.analysis.fonts.weights.contains(&weight),
            "{name}: {:?}",
            prepared.analysis.fonts.weights
        );
    }
}

#[test]
fn preparation_omits_default_400_weight_only_when_pure_text_declares_static_weight() {
    let bold_only = "#0.1s\n\
title: Text(\"Hello\"), font_weight: 700\n\
cnt: Counter, value: 0, font_weight: 700\n";
    let prepared = prepare_document(bold_only, &[], &[], None);
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert_eq!(prepared.analysis.fonts.weights, vec![700.0]);

    let implicit = "#0.1s\ntitle: Text(\"Hello\")\n";
    let prepared = prepare_document(implicit, &[], &[], None);
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert!(prepared.analysis.fonts.weights.contains(&400.0));

    let dynamic = "let w = 700\n#0.1s\ntitle: Text(\"Hello\"), font_weight: w + 0\n";
    let prepared = prepare_document(dynamic, &[], &[], None);
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert!(prepared.analysis.fonts.weights.contains(&700.0));
    assert!(!prepared.analysis.fonts.weights.contains(&400.0));

    let deferred =
        "let w = 700\n#0.1s\ntitle: Text(\"Hello\"), font_weight: if t > 0 { w } else { 400 }\n";
    let prepared = prepare_document(deferred, &[], &[], None);
    assert!(prepared.analysis.fonts.weights.contains(&400.0));

    let composite = "#0.1s\ncall: Callout { label: \"Note\", font_weight: 700 }\n";
    let prepared = prepare_document(composite, &[], &[], None);
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert!(prepared.analysis.fonts.weights.contains(&400.0));
    assert!(prepared.analysis.fonts.weights.contains(&700.0));

    let keyframed = "#0s\ntitle: Text(\"Hello\"), font_weight: 700\n#1s\ntitle.font_weight = 400\n";
    let prepared = prepare_document(keyframed, &[], &[], None);
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert!(prepared.analysis.fonts.weights.contains(&700.0));
    assert!(prepared.analysis.fonts.weights.contains(&400.0));
}

#[test]
fn expansion_limit_survives_syntax_cache_without_duplicate_host_errors() {
    let source = "component Loop() { root: Loop }\ninstance: Loop\n";
    let first = prepare_document(source, &[], &[], None);
    let second = prepare_document(source, &[], &[], None);
    assert!(Arc::ptr_eq(&first.syntax, &second.syntax));
    for prepared in [&first, &second] {
        assert!(!prepared.analysis.ok);
        let count = prepared
            .analysis
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.code == "component-expansion-depth-exceeded"
                    && diagnostic.message.contains("guarded depth budget")
            })
            .count();
        assert_eq!(count, 1);
        let built =
            build_prepared(prepared, Arc::new(FontContext::new()), BuildQuality::Draft, None);
        assert!(!built.result.ok);
        assert!(built.target.is_none());
        assert_eq!(built.result.diagnostics, prepared.analysis.diagnostics);
    }
}

#[test]
fn reachable_imported_scene_expansion_failure_blocks_preparation_and_cache_hit() {
    let source = "import \"./broken.amx\" as broken\n# Intro\nplay broken::Demo\n";
    let modules = [(
        PathBuf::from("broken.amx"),
        "component Loop() { root: Loop }\n# Demo\ninstance: Loop\n".to_string(),
    )];
    let first = prepare_document(source, &modules, &[], None);
    let second = prepare_document(source, &modules, &[], None);
    assert!(Arc::ptr_eq(&first.syntax, &second.syntax));
    for prepared in [&first, &second] {
        assert!(!prepared.analysis.ok, "{:?}", prepared.analysis);
        assert_eq!(
            prepared
                .analysis
                .diagnostics
                .iter()
                .filter(|diagnostic| { diagnostic.message.contains("guarded depth budget") })
                .count(),
            1
        );
        let built =
            build_prepared(prepared, Arc::new(FontContext::new()), BuildQuality::Draft, None);
        assert!(!built.result.ok);
        assert!(built.target.is_none());
    }
}

#[test]
fn cached_expansion_error_cannot_be_bypassed_by_editing_public_analysis() {
    let source = "component Loop() { root: Loop }\ninstance: Loop\n";
    let mut prepared = prepare_document(source, &[], &[], None);
    assert!(prepared.syntax.is_err());
    prepared.analysis.ok = true;
    prepared.analysis.diagnostics.clear();
    let built = build_prepared(&prepared, Arc::new(FontContext::new()), BuildQuality::Draft, None);
    assert!(!built.result.ok);
    assert!(built.target.is_none());
    assert_eq!(
        built
            .result
            .diagnostics
            .iter()
            .filter(|diagnostic| { diagnostic.code == "component-expansion-depth-exceeded" })
            .count(),
        1
    );
}

#[test]
fn composition_markers_and_pause_points_share_the_evaluation_clock() {
    for (duration, header, boundary) in [("0.001", "11ms", 0.012), ("0.0005", "5ms", 0.0055)] {
        let source = format!(
            "# Lead\nconfig {{ duration: {duration} }}\n#0s\na: Rect\n\
             # Body\nconfig {{ duration: 2 }}\n#0s\nb: Rect\n#{header}\n#pause\nb.opacity = 0"
        );
        let doc = build_document_with_modules(
            &source,
            &[],
            Arc::new(FontContext::new()),
            BuildQuality::Draft,
            None,
        );
        assert!(doc.result.ok, "{:?}", doc.result.diagnostics);
        assert!(doc.result.markers.iter().any(|m| m.kind == "keyframe" && m.t == boundary));
        assert_eq!(doc.result.pause_points, [boundary]);
    }
}

#[cfg(feature = "image-decode")]
#[test]
fn web_resource_origins_match_native_component_resolution() {
    let source = include_str!("../../../../animatix/tests/fixtures/resource-origin/main.amx");
    let modules = [
        (
            PathBuf::from("parts/tile.amx"),
            include_str!("../../../../animatix/tests/fixtures/resource-origin/parts/tile.amx")
                .to_owned(),
        ),
        (
            PathBuf::from("parts/deeper/inner.amx"),
            include_str!(
                "../../../../animatix/tests/fixtures/resource-origin/parts/deeper/inner.amx"
            )
            .to_owned(),
        ),
    ];
    let base = "https://example.test/project";
    let prepared = prepare_document(source, &modules, &[], Some(&format!("{base}/entry.amx")));
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert!(prepared.analysis.fonts.text.contains("./icon.png"));
    let mut cache = animatix::timeline::assets::AssetCache::new();
    for (path, bytes) in [
        (
            "icon.png",
            include_bytes!("../../../../animatix/tests/fixtures/resource-origin/icon.png")
                .as_slice(),
        ),
        (
            "parts/icon.png",
            include_bytes!("../../../../animatix/tests/fixtures/resource-origin/parts/icon.png")
                .as_slice(),
        ),
    ] {
        let url = format!("{base}/{path}");
        assert!(prepared.analysis.assets.iter().any(|asset| asset.url == url));
        cache.insert_image_bytes(&url, bytes).unwrap();
    }
    assert_eq!(prepared.analysis.assets.len(), 2);
    let actual = build_prepared(
        &prepared,
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        Some(Arc::new(cache)),
    );
    assert!(actual.result.ok, "{:?}", actual.result.diagnostics);
    let Some(BuildTarget::SingleScene(timeline)) = actual.target else {
        panic!("expected a single scene");
    };
    let usage: std::collections::HashMap<_, _> = timeline.asset_usage().collect();
    let labels = |path: &str| {
        usage[&format!("{base}/{path}")]
            .iter()
            .map(|label| label.split('.').next().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels("icon.png"), ["direct", "first", "forwarded", "second"]);
    assert_eq!(labels("parts/icon.png"), ["defaulted", "internal"]);
}

#[test]
fn messages_fetch_both_catalogs_for_a_localized_composition() {
    use animatix::timeline::assets::AssetCache;

    let source = r#"
copy: FluentResources, source: "labels/wheel.ftl"
# Intro
config {duration: 1}
#0s
headline: Text, text: copy.heading
#1s
play End [cut, 0s]
# End
config {duration: 1}
#0s
caption: Text, text: copy.result(count: 2)
"#;
    let vars = [("locale".into(), r#""zh-Hans""#.into())];
    let prepared = prepare_document(source, &[], &vars, Some("https://host.test/demo/main.amx"));
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    let sources = [
        (
            "https://host.test/demo/locales/zh-Hans/labels/wheel.ftl".to_string(),
            "heading = 车轮\nresult = { $count } 帧".to_string(),
        ),
        (
            "https://host.test/demo/locales/en/labels/wheel.ftl".to_string(),
            "heading = Wheel\nresult = { $count } frames".to_string(),
        ),
    ];
    let prepared = prepared.with_transcript_sources(&sources).unwrap();
    assert!(prepared.analysis.fonts.text.contains("车轮"));
    let mut cache = AssetCache::new();
    for (id, source) in sources {
        cache.insert_text_source(&id, source);
    }
    let built = build_prepared(
        &prepared,
        Arc::new(FontContext::new()),
        BuildQuality::Production,
        Some(Arc::new(cache)),
    );
    assert!(
        built.result.diagnostics.iter().all(|d| d.severity != "error"),
        "{:?}",
        built.result.diagnostics
    );
}

#[test]
fn batched_missing_imports_report_all_siblings_in_round_one_while_preserving_chained_rounds() {
    let source = r#"
import "./a.amx" as a
import "./b.amx" as b
import "./c.amx"
import "./d.amx" as d
#0.1s
dot: Ellipse, size: (10, 10)
"#;
    // Round 1: all four top-level missing imports appear together in order.
    let round1 = prepare_document(source, &[], &[], Some("https://host.test/scenes/main.amx"));
    assert!(!round1.analysis.ok);
    assert_eq!(round1.analysis.missing_imports, ["a.amx", "b.amx", "c.amx", "d.amx"]);
    assert_eq!(
        round1.analysis.diagnostics.iter().filter(|d| d.code == "module-error").count(),
        4
    );

    // Chained imports resolve round-by-round (main -> mod_a -> mod_b).
    let chained = "import \"./mod_a.amx\" as a\n";
    let mod_a = "import \"./mod_b.amx\" as b\n\npub let x = 1\n";
    let mod_b = "pub let y = 2\n";
    let r1 = prepare_document(chained, &[], &[], None);
    assert_eq!(r1.analysis.missing_imports, ["mod_a.amx"]);
    let r2 = prepare_document(chained, &[(PathBuf::from("mod_a.amx"), mod_a.into())], &[], None);
    assert_eq!(r2.analysis.missing_imports, ["mod_b.amx"]);
    let r3 = prepare_document(
        chained,
        &[
            (PathBuf::from("mod_a.amx"), mod_a.into()),
            (PathBuf::from("mod_b.amx"), mod_b.into()),
        ],
        &[],
        None,
    );
    assert!(r3.analysis.ok, "{:?}", r3.analysis.diagnostics);
    assert!(r3.analysis.missing_imports.is_empty());
}

#[test]
fn fluent_localized_scene_keeps_fonts_static_and_strips_ftl_comment_cjk() {
    let source = r#"
copy: FluentResources, source: "labels.ftl"
let count = 2
let badge = if count == 1 { copy.single } else { copy.plural(count: count) }
#0s
title: Text(copy.kicker)
count_badge: Text(badge)
readout: Text("")
always {
  let speed = clamp(t * 1.5, 0, 4)
  readout.text = if speed < 0.1 {
    copy.slow
  } else {
    format("{} {:.1} m/s", copy.label, speed)
  }
}
"#;
    let en_ftl = "\
# 注释：不要拉取中文字体
kicker = OPTICAL BENCH
single = 1 harmonic
plural = { $count } harmonics
slow = <0.1 m/s
label = Speed
";
    let zh_ftl = "\
# 中文注释
kicker = 光学实验台
single = 1 阶谐波
plural = { $count } 阶谐波
slow = <0.1 m/s
label = 速度
";
    let base = "https://host.test/demo/main.amx";

    // Default EN locale: static fonts, and EN .ftl comment CJK characters are stripped.
    let en_prepared = prepare_document(source, &[], &[], Some(base));
    assert!(en_prepared.analysis.ok, "{:?}", en_prepared.analysis.diagnostics);
    assert!(!en_prepared.analysis.fonts.dynamic, "{:?}", en_prepared.analysis.fonts);
    let en_resolved = en_prepared
        .with_transcript_sources(&[(
            "https://host.test/demo/locales/en/labels.ftl".into(),
            en_ftl.into(),
        )])
        .unwrap();
    assert!(!en_resolved.analysis.fonts.dynamic);
    assert!(en_resolved.analysis.fonts.text.contains("OPTICAL BENCH"));
    assert!(!en_resolved.analysis.fonts.text.contains("中文字体"));

    // ZH locale: static fonts, and ZH .ftl translated CJK characters are included.
    let vars = [("locale".into(), r#""zh-Hans""#.into())];
    let zh_prepared = prepare_document(source, &[], &vars, Some(base));
    assert!(zh_prepared.analysis.ok, "{:?}", zh_prepared.analysis.diagnostics);
    assert!(!zh_prepared.analysis.fonts.dynamic, "{:?}", zh_prepared.analysis.fonts);
    let zh_resolved = zh_prepared
        .with_transcript_sources(&[
            ("https://host.test/demo/locales/zh-Hans/labels.ftl".into(), zh_ftl.into()),
            ("https://host.test/demo/locales/en/labels.ftl".into(), en_ftl.into()),
        ])
        .unwrap();
    assert!(!zh_resolved.analysis.fonts.dynamic);
    assert!(zh_resolved.analysis.fonts.text.contains("光学实验台"));
    assert!(!zh_resolved.analysis.fonts.text.contains("中文字体"));
    assert!(!zh_resolved.analysis.fonts.text.contains("中文注释"));
}

#[test]
fn single_and_imported_fluent_scenes_have_static_font_requirements() {
    let single_src = r#"
copy: FluentResources, source: "single.ftl"
config { canvas: (640, 360), duration: 2 }
let speed = 12
#0s
  heading: Text(copy.title), at: (320, 120)
  metric: Text(copy.rate(value: speed)), at: (320, 200)
"#;
    let single_en = "title = Constant Motion
rate = { $value } m/s
";
    let single_zh = "title = 匀速运动
rate = { $value } 米/秒
";

    let imported_entry = r#"
import "parts/labels.amx" as labels
copy: FluentResources, source: "banner.ftl"
config { canvas: (640, 360), duration: 2 }
#0s
  panel: labels::Banner(title: copy.banner(count: 4)), at: (320, 180)
"#;
    let imported_mods = [(
        PathBuf::from("parts/labels.amx"),
        r#"
pub component Banner(title: String = "") {
  caption: Text(title), at: (0, 0)
}
"#
        .to_owned(),
    )];
    let banner_en = "banner = { $count } spokes
";
    let banner_zh = "banner = { $count } 根辐条
";

    let base = "https://host.test/scenes";
    let zh_vars = [("locale".into(), r#""zh-Hans""#.into())];

    for (name, src, mods, ftls_en, ftls_zh) in [
        (
            "single-fluent",
            single_src,
            &[][..],
            vec![(format!("{base}/locales/en/single.ftl"), single_en.to_owned())],
            vec![
                (format!("{base}/locales/zh-Hans/single.ftl"), single_zh.to_owned()),
                (format!("{base}/locales/en/single.ftl"), single_en.to_owned()),
            ],
        ),
        (
            "imported-fluent",
            imported_entry,
            &imported_mods[..],
            vec![(format!("{base}/locales/en/banner.ftl"), banner_en.to_owned())],
            vec![
                (format!("{base}/locales/zh-Hans/banner.ftl"), banner_zh.to_owned()),
                (format!("{base}/locales/en/banner.ftl"), banner_en.to_owned()),
            ],
        ),
    ] {
        let url = format!("{base}/{name}.amx");
        let en = prepare_document(src, mods, &[], Some(&url))
            .with_transcript_sources(&ftls_en)
            .unwrap();
        assert!(en.analysis.ok, "{name} EN: {:?}", en.analysis.diagnostics);
        assert!(!en.analysis.fonts.dynamic, "{name} EN fonts: {:?}", en.analysis.fonts);

        let zh = prepare_document(src, mods, &zh_vars, Some(&url))
            .with_transcript_sources(&ftls_zh)
            .unwrap();
        assert!(zh.analysis.ok, "{name} ZH: {:?}", zh.analysis.diagnostics);
        assert!(!zh.analysis.fonts.dynamic, "{name} ZH fonts: {:?}", zh.analysis.fonts);
    }
}

#[test]
fn batched_missing_imports_deduplicate_diamond_and_cyclic_graphs() {
    // Diamond DAG: `shared.amx` is imported by entry, a, and b; `only_a.amx` is imported by a.
    let diamond_entry =
        "import \"./a.amx\" as a\nimport \"./b.amx\" as b\nimport \"./shared.amx\"\n";
    let diamond_a = "import \"./b.amx\" as b\nimport \"./shared.amx\"\nimport \"./only_a.amx\"\n";
    let diamond_b = "import \"./shared.amx\"\n";
    let prepared = prepare_document(
        diamond_entry,
        &[
            (PathBuf::from("a.amx"), diamond_a.into()),
            (PathBuf::from("b.amx"), diamond_b.into()),
        ],
        &[],
        None,
    );
    assert!(!prepared.analysis.ok);
    assert_eq!(prepared.analysis.missing_imports, ["shared.amx", "only_a.amx"]);

    // Cycle reached during missing-import traversal terminates via visited guard.
    let cycle_entry = "import \"./first.amx\"\nimport \"./a.amx\" as a\n";
    let cycle_a = "import \"./b.amx\" as b\nimport \"./second.amx\"\n";
    let cycle_b = "import \"./a.amx\" as a\nimport \"./second.amx\"\n";
    let cyclic = prepare_document(
        cycle_entry,
        &[
            (PathBuf::from("a.amx"), cycle_a.into()),
            (PathBuf::from("b.amx"), cycle_b.into()),
        ],
        &[],
        None,
    );
    assert!(!cyclic.analysis.ok);
    assert_eq!(cyclic.analysis.missing_imports, ["first.amx", "second.amx"]);
}

#[test]
fn unknown_format_and_fluent_arguments_still_mark_fonts_dynamic() {
    for source in [
        "#0s\nlet dyn_str = unknown_var\nlabel: Text, text: format(\"hi {}\", dyn_str)\n",
        "#0s\nlet dyn_str = unknown_var\nlabel: Text, text: format(\"hi {:.1}\", dyn_str)\n",
        "copy: FluentResources, source: \"labels.ftl\"\n#0s\nlabel: Text, text: copy.plural(count: unknown_var)\n",
        "let msg = \"static\"\n#1s\nlet msg = unknown_var\nlabel: Text, text: msg\n",
    ] {
        let prepared = prepare_document(source, &[], &[], None);
        assert!(prepared.analysis.fonts.dynamic, "expected dynamic=true for:\n{source}");
    }
}
