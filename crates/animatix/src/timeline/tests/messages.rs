use crate::composition::BuildTarget;
use crate::timeline::BuildOptions;
use crate::timeline::assets::AssetCache;
use std::sync::Arc;

use super::support::text_at;

const SCENE: &str = r#"
copy: FluentResources, source: "copy.ftl"
units: FluentResources, source: "units.ftl"

component Title(content: Str) {
    label: Text, text: content
}

# Opening
config {duration: 1}
#0s
title: Title, content: copy.center
caption: Text, text: copy["follow-dot"]
#1s
play Ending [cut, 0s]

# Ending
config {duration: 1}
#0s
caption: Text, text: copy.result(turn: 33, back: 12)
rate: Text, text: units["frame-rate"](fps: 12)
#0.5s
caption.text = copy["history.hint"]
"#;

fn build(source: &str, locale: Option<&str>) -> crate::diagnostics::BuildReport<BuildTarget> {
    let mut graph = animatix_syntax::module::ModuleGraph::new();
    let program = graph
        .load_program_with_source(std::path::Path::new("wheel.amx"), Some(source))
        .unwrap();
    let expanded = program.expand_components().unwrap();
    let mut assets = AssetCache::new();
    assets.insert_text_source(
        "locales/en/copy.ftl",
        "center = Watch the wheel
follow-dot = Follow the dot
result = A { $turn }° turn looks { $back }° backward
history =
    .hint = Previous frame
",
    );
    assets.insert_text_source(
        "locales/zh-Hans/copy.ftl",
        "center = 看车轮
follow-dot = 盯住橙点
result = 看似后退 { $back }°，实际前进 { $turn }°
",
    );
    assets.insert_text_source("locales/en/units.ftl", "frame-rate = { $fps } fps");
    assets.insert_text_source("locales/zh-Hans/units.ftl", "frame-rate = { $fps } 帧 / 秒");
    let defines: Vec<_> = locale
        .into_iter()
        .map(|locale| ("locale".into(), format!("{locale:?}")))
        .collect();
    BuildTarget::build_with_options(
        &expanded.statements,
        &program.namespaces,
        None,
        BuildOptions::default()
            .with_asset_cache(Arc::new(assets))
            .with_expanded(&expanded)
            .with_function_context(&program.function_context)
            .with_defines(&defines),
    )
}

#[test]
fn message_members_and_named_arguments_follow_the_document_locale() {
    for (locale, title, heading, result, rate) in [
        (
            None,
            "Watch the wheel",
            "Follow the dot",
            "A 33° turn looks 12° backward",
            "12 fps",
        ),
        (
            Some("zh-Hans"),
            "看车轮",
            "盯住橙点",
            "看似后退 12°，实际前进 33°",
            "12 帧 / 秒",
        ),
    ] {
        let report = build(SCENE, locale);
        assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
        let BuildTarget::MultiScene(composition) = report.output else {
            panic!("composition")
        };
        let opening = &composition.scenes["Opening"].timeline;
        let ending = &composition.scenes["Ending"].timeline;
        assert_eq!(text_at(opening, "title.label", 0), title);
        assert_eq!(text_at(opening, "caption", 0), heading);
        assert_eq!(text_at(ending, "caption", 0), result);
        assert_eq!(text_at(ending, "rate", 0), rate);
        assert_eq!(text_at(ending, "caption", 500), "Previous frame");
        assert_eq!(
            report.diagnostics.iter().any(|d| d.message.contains("has no 'history.hint'")),
            locale.is_some()
        );
        assert!(opening.entity("copy").is_none());
    }
}

#[test]
fn message_errors_name_the_resource_and_key() {
    for (source, expected) in [
        (SCENE.replace("copy.center", "copy.misspelled"), "unknown message 'misspelled'"),
        (SCENE.replace("back: 12", "typo: 12"), "cannot format 'result'"),
        (SCENE.replace("copy.ftl", "missing.ftl"), "missing.ftl"),
        (SCENE.replace("copy.ftl", "../copy.ftl"), "expects a relative .ftl path"),
    ] {
        let report = build(&source, None);
        assert!(
            report.diagnostics.iter().any(|d| d.is_error() && d.message.contains(expected)),
            "expected {expected}: {:?}",
            report.diagnostics
        );
    }
}
