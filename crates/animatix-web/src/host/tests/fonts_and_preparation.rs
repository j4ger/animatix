use super::helpers::*;

#[test]
fn load_result_exposes_single_scene_runtime_input_names_only() {
    let source = r#"
config { runtime_inputs: { "phase", gain } }
#0s
dot: Ellipse, size: (24, 24), at: (20, 20)
"#;
    let doc = build_document(source, Arc::new(FontContext::new()), BuildQuality::Draft);
    assert!(doc.result.ok, "build diagnostics: {:?}", doc.result.diagnostics);
    assert_eq!(doc.result.runtime_inputs, vec!["gain", "phase"]);

    let multi = build_document_with_modules(
        MULTISCENE,
        &example_modules(),
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(multi.result.ok, "build diagnostics: {:?}", multi.result.diagnostics);
    assert!(multi.result.runtime_inputs.is_empty());
}

#[test]
fn missing_import_is_reported_as_a_fetch_key_not_read_from_disk() {
    let doc = build_document(
        "import \"../lib/nonexistent.amx\" as ghost\n",
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
    );
    assert!(!doc.result.ok);
    assert!(doc.target.is_none(), "an unsupplied import builds no document");
    assert!(
        doc.result.diagnostics.iter().any(|d| d.message.contains("nonexistent.amx")),
        "the diagnostic names the missing module: {:?}",
        doc.result.diagnostics
    );
}

/// The shell-side import protocol: a load that stops on an unsupplied
/// import reports the resolved key in `missing_imports`; registering the
/// fetched text under that key and retrying eventually closes the graph —
/// including transitively (a supplied module importing another module).
#[test]
fn missing_imports_close_the_graph_through_the_retry_protocol() {
    let entry = "import \"./mods/greet.amx\" as greet\n";
    let greet = "import \"./word.amx\" as word\n\nexport component Hello { }\n";
    let word = "export component Word { }\n";

    // Round 1: nothing supplied — the entry's own import is missing.
    let doc = build_document(entry, Arc::new(FontContext::new()), BuildQuality::Draft);
    assert!(!doc.result.ok);
    assert_eq!(doc.result.missing_imports, ["mods/greet.amx".to_string()]);

    // Round 2: greet.amx supplied — its own import surfaces next.
    let modules = vec![(PathBuf::from("mods/greet.amx"), greet.to_string())];
    let doc = build_document_with_modules(
        entry,
        &modules,
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(!doc.result.ok);
    assert_eq!(doc.result.missing_imports, ["mods/word.amx".to_string()]);

    // Round 3: closure — the graph loads.
    let modules = vec![
        (PathBuf::from("mods/greet.amx"), greet.to_string()),
        (PathBuf::from("mods/word.amx"), word.to_string()),
    ];
    let doc = build_document_with_modules(
        entry,
        &modules,
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(doc.result.ok, "the closed graph must build: {:?}", doc.result.diagnostics);
    assert!(doc.result.missing_imports.is_empty());
}

// The web player's contract predates the shared `BuildTarget` entry point: a
// persisted actor in a single-scene document simply resets between loops, and
// the player never surfaced `PersistTargetNotCarried`. Keep that quiet — the
// embed renders this diagnostic list as user-facing output, so a refactor must
// not start talking about a successor scene the player does not have.
#[test]
fn single_scene_persist_target_stays_unwarned() {
    let doc = build_document(
        "config { theme: \"studio\", canvas_size: (320, 180) }\n#0s\nbadge: Ellipse, size: (30, 30), at: (60, 60)\nfade_in(target: badge, duration: 100ms)\n#1s\npersist(target: badge)\n",
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
    );
    assert!(doc.result.ok, "diagnostics: {:?}", doc.result.diagnostics);
    assert!(matches!(doc.target, Some(BuildTarget::SingleScene(_))));
    assert!(
        !doc.result.diagnostics.iter().any(|d| d.code == "persist-target-not-carried"),
        "single-scene web documents keep persisted actors quiet, got {:?}",
        doc.result.diagnostics
    );
}

// ── build-time variable overrides: the CLI's `--set`, driven from a page ─────

/// The web vars channel *is* the CLI's `--set NAME=VALUE`: an override shadows
/// the scene's own `let` default and reaches the build environment.
#[test]
fn vars_shadow_the_authored_let_defaults() {
    const SOURCE: &str = r#"
config { theme: "studio", canvas_size: (640, 360), duration: 1.0 }

let amp = 200
let label = "default"

#0s
dot: Ellipse, size: (amp, amp), at: (320, 180)
fade_in(target: dot, duration: 100ms)
"#;
    let vars = vec![
        ("amp".to_string(), "320".to_string()),
        ("label".to_string(), "'overridden'".to_string()),
    ];
    let doc = build_document_with_vars(
        SOURCE,
        &[],
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
        &vars,
    );
    assert!(doc.result.ok, "the overrides must build: {:?}", doc.result.diagnostics);
    let Some(BuildTarget::SingleScene(timeline)) = &doc.target else {
        panic!("expected a single-scene document");
    };
    assert_eq!(timeline.env().get("amp"), Some(animatix::timeline::Value::Num(320.0)));
    assert_eq!(
        timeline.env().get("label"),
        Some(animatix::timeline::Value::Str("overridden".to_string())),
        "a single-quoted literal reaches the environment as its text"
    );

    // The same source with no overrides keeps the authored defaults, so an
    // empty var list is exactly the pre-existing behaviour.
    let doc = build_document(SOURCE, Arc::new(FontContext::new()), BuildQuality::Draft);
    assert!(doc.result.ok, "diagnostics: {:?}", doc.result.diagnostics);
    let Some(BuildTarget::SingleScene(timeline)) = &doc.target else {
        panic!("expected a single-scene document");
    };
    assert_eq!(timeline.env().get("amp"), Some(animatix::timeline::Value::Num(200.0)));
}

/// What [`vars::string_expr`] renders must survive the engine's parser as the
/// same text — the round-trip the quote-picking rule exists for. The DSL's
/// literals are raw (an escape pair is skipped, never interpreted), so this is
/// the assertion that keeps a page's string from reaching the scene corrupted.
#[test]
fn a_rendered_string_var_round_trips_through_the_engine_parser() {
    for input in [
        "Q3 Revenue",
        "say \"hi\"",
        "it's fine",
        "",
        "unicode ✓",
        "#ff8666",
    ] {
        let Some(literal) = vars::string_expr(input) else {
            panic!("'{input}' must render as a literal");
        };
        let doc = build_document_with_vars(
            "#0s\ndot: Ellipse, size: (30, 30), at: (60, 60)\n",
            &[],
            Arc::new(FontContext::new()),
            BuildQuality::Draft,
            None,
            &[("label".to_string(), literal)],
        );
        assert!(doc.result.ok, "'{input}' must build: {:?}", doc.result.diagnostics);
        let Some(BuildTarget::SingleScene(timeline)) = &doc.target else {
            panic!("'{input}': expected a single-scene document");
        };
        assert_eq!(
            timeline.env().get("label"),
            Some(animatix::timeline::Value::Str(input.to_string())),
            "'{input}' must reach the build environment unchanged"
        );
    }
}

/// A value the engine cannot parse comes back as a build *diagnostic*: the web
/// channel has no exit code to fail with, and a slider feeding garbage must not
/// take the player down (nor panic).
#[test]
fn an_unparseable_var_is_a_diagnostic_not_a_panic() {
    const SOURCE: &str = "config { canvas_size: (320, 180) }\n#0s\ndot: Ellipse, size: (30, 30)\n";
    let doc = build_document_with_vars(
        SOURCE,
        &[],
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
        &[
            ("amp".to_string(), "200 +".to_string()),
            ("9bad".to_string(), "1".to_string()),
        ],
    );
    assert!(!doc.result.ok, "a bad override must fail the build");
    assert!(doc.target.is_none(), "a failed build installs no document");
    let messages: Vec<&str> = doc.result.diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert!(
        messages
            .iter()
            .any(|m| m.contains("amp") && m.contains("not a valid expression")),
        "the unparseable value is reported: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m.contains("9bad") && m.contains("not a valid identifier")),
        "the invalid name is reported by the engine's one parser: {messages:?}"
    );
}

/// Build-time variable overrides propagate to multi-scene compositions without
/// emitting a `vars-not-applied` warning.
#[test]
fn vars_on_a_composition_apply_without_warning() {
    let doc = build_document_with_vars(
        MULTISCENE,
        &example_modules(),
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
        &[("amp".to_string(), "320".to_string())],
    );
    assert!(
        doc.result.ok,
        "vars on a composition should succeed: {:?}",
        doc.result.diagnostics
    );
    assert!(
        !doc.result.diagnostics.iter().any(|d| d.code == "vars-not-applied"),
        "multi-scene vars must not emit vars-not-applied: {:?}",
        doc.result.diagnostics
    );

    let doc = build_document_with_modules(
        MULTISCENE,
        &example_modules(),
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
    );
    assert!(
        !doc.result.diagnostics.iter().any(|d| d.code == "vars-not-applied"),
        "with nothing overridden there is nothing to report: {:?}",
        doc.result.diagnostics
    );
}

/// The boundary's whole rendering rule: JSON scalars become expression text, and
/// the shapes the DSL's raw literals cannot hold are refused — so the caller logs
/// the drop instead of handing the engine text that means something else.
#[test]
fn var_values_render_as_animatix_expression_text() {
    assert_eq!(vars::number_expr(320.0).as_deref(), Some("320"));
    assert_eq!(vars::number_expr(0.5).as_deref(), Some("0.5"));
    assert_eq!(vars::number_expr(-12.25).as_deref(), Some("-12.25"));
    assert_eq!(vars::number_expr(1e21).as_deref(), Some("1000000000000000000000"));
    assert_eq!(vars::number_expr(f64::NAN), None);
    assert_eq!(vars::number_expr(f64::INFINITY), None);

    assert_eq!(vars::string_expr("Q3 Revenue").as_deref(), Some("\"Q3 Revenue\""));
    assert_eq!(vars::string_expr("say \"hi\"").as_deref(), Some("'say \"hi\"'"));
    assert_eq!(vars::string_expr("").as_deref(), Some("\"\""));
    assert_eq!(vars::string_expr("both 'quotes' and \"doubles\""), None);
    assert_eq!(vars::string_expr("back\\slash"), None);
    assert_eq!(vars::string_expr("two\nlines"), None);
    assert_eq!(vars::string_expr("tab\there"), None);
}

#[test]
fn preparation_reuses_syntax_and_recomputes_variable_resources() {
    let source = r#"
let label = "before"
#0.1s
caption: Text, text: label, at: (100, 100)
"#;
    let first = prepare_document(
        source,
        &[],
        &[("label".into(), "\"first\"".into())],
        Some("https://example.test/scenes/demo.amx"),
    );
    let second = prepare_document(
        source,
        &[],
        &[("label".into(), "\"second\"".into())],
        Some("https://example.test/scenes/demo.amx"),
    );
    assert!(first.analysis.ok, "{:?}", first.analysis.diagnostics);
    assert!(second.analysis.ok, "{:?}", second.analysis.diagnostics);
    assert!(Arc::ptr_eq(&first.syntax, &second.syntax));
    assert!(first.analysis.fonts.text.contains("first"));
    assert!(second.analysis.fonts.text.contains("second"));
}

#[test]
fn preparation_discovers_imports_and_resolves_relative_assets() {
    let source = "import \"./component.amx\" as part\n#0.1s\npic: Image, source: \"./shared.png\", size: (10, 10)\n";
    let url = Some("https://example.test/scenes/demo.amx");
    let missing = prepare_document(source, &[], &[], url);
    assert!(!missing.analysis.ok);
    assert_eq!(missing.analysis.missing_imports, ["component.amx"]);
    let modules = [(PathBuf::from("component.amx"), "export component Empty { }".to_owned())];
    let prepared = prepare_document(source, &modules, &[], url);
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert!(prepared.analysis.assets.iter().any(|asset| asset.url
        == "https://example.test/scenes/shared.png"
        && asset.kind == "image"));
}

#[test]
fn preparation_resolves_video_sources_in_imported_components() {
    let source = r#"
import "./media/clip.amx" as media
# Main
#0s
play media::Intro
"#;
    let module = r#"
pub component Clip(title: Str) {
  panel: Group {
    recording: Video, source: "./recording.mp4"
  }
}

# Intro
#0s
clip: Clip, title: "Demo"
"#;
    let prepared = prepare_document(
        source,
        &[(PathBuf::from("media/clip.amx"), module.to_owned())],
        &[],
        Some("https://example.test/scenes/demo.amx"),
    );
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    let assets = prepared.analysis.assets;
    assert_eq!(assets.len(), 1, "{assets:?}");
    assert_eq!(assets[0].kind, "video");
    assert_eq!(assets[0].id, "https://example.test/scenes/media/recording.mp4");
}

#[test]
fn preparation_expands_exported_components_in_imported_scenes_for_resources() {
    let source = r#"
import "./scene.amx" as demo
# Main
#0.1s
play demo::Intro
"#;
    let module = r#"
pub component Card(title: Str) {
  image: Image, source: "./card.png", size: (10, 10)
  heading: Text, text: title, font_family: "Open Sans"
}

# Intro
#0.1s
card: Card, title: "Imported title"
"#;
    let url = Some("https://example.test/scenes/main.amx");
    let modules = [(PathBuf::from("scene.amx"), module.to_owned())];
    let prepared = prepare_document(source, &modules, &[], url);

    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert!(
        prepared.analysis.assets.iter().any(|asset| {
            asset.url == "https://example.test/scenes/card.png" && asset.kind == "image"
        }),
        "assets: {:?}",
        prepared.analysis.assets
    );
    assert!(
        prepared.analysis.fonts.text.contains("Imported title"),
        "fonts: {:?}",
        prepared.analysis.fonts
    );
    assert!(
        prepared.analysis.fonts.families.iter().any(|family| family == "Open Sans"),
        "fonts: {:?}",
        prepared.analysis.fonts
    );
}

#[test]
fn font_requirements_request_math_and_code_families_without_optional_capabilities() {
    let plain = prepare_document("#0.1s\nlabel: Text, text: \"plain\"\n", &[], &[], None);
    assert_eq!(plain.analysis.required_features, 0);
    assert_eq!(plain.analysis.fonts.families, vec!["Open Sans".to_string()]);
    assert!(!plain.analysis.fonts.dynamic);

    let math = prepare_document("#0.1s\nformula: Math, text: \"y = @x{x}^2\"\n", &[], &[], None);
    assert!(math.analysis.ok, "{:?}", math.analysis.diagnostics);
    assert_eq!(math.analysis.required_features, 0);
    assert!(math.analysis.fonts.families.contains(&"Fira Math".to_string()));
    assert!(math.analysis.fonts.families.contains(&"Open Sans".to_string()));
    assert!(!math.analysis.fonts.dynamic, "{:?}", math.analysis.fonts);

    let code = prepare_document("#0.1s\nsnippet: Code, text: \"let x = 1;\"\n", &[], &[], None);
    assert!(code.analysis.ok, "{:?}", code.analysis.diagnostics);
    assert_eq!(code.analysis.required_features, 0);
    assert!(code.analysis.fonts.families.contains(&"DejaVu Sans Mono".to_string()));
    assert!(!code.analysis.fonts.dynamic, "{:?}", code.analysis.fonts);
}

#[test]
fn font_requirements_mark_dynamic_expressions_but_keep_literal_text_static() {
    for actor in ["Text", "Math", "Code"] {
        let source = format!("#0.1s\nlabel: {actor}, text: \"literal source\"\n");
        let prepared = prepare_document(&source, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert!(!prepared.analysis.fonts.dynamic, "{actor}: {:?}", prepared.analysis.fonts);
    }

    let dynamic = prepare_document(
        "#0.1s\nlet suffix = \"!\"\nlabel: Text, text: \"hi\" + suffix\n",
        &[],
        &[],
        None,
    );
    assert!(dynamic.analysis.ok, "{:?}", dynamic.analysis.diagnostics);
    assert!(dynamic.analysis.fonts.dynamic, "{:?}", dynamic.analysis.fonts);
}

#[test]
fn retired_typst_primitives_fail_prepared_analysis() {
    for actor in ["Typst", "Equation", "Fragment"] {
        let source = format!("#0.1s\nold: {actor}, text: \"x^2\"\n");
        let prepared = prepare_document(&source, &[], &[], None);
        assert!(!prepared.analysis.ok, "{actor} should not validate");
        assert!(
            prepared.analysis.diagnostics.iter().any(|d| d.code == "unknown-actor-type"),
            "{actor}: {:?}",
            prepared.analysis.diagnostics
        );
    }
}

#[test]
fn preparation_collects_nonstandard_rendered_text_declarations_and_assignments() {
    let source = r#"
#0.1s
counter: Counter, prefix: "第", suffix: "页"
note: Callout, label: "提示"
legend: Legend, title: "图例"
series: Line, from: (0, 0), to: (1, 1), legend: "收入_ß"
series___q1__: Line, from: (1, 1), to: (2, 2)
ß: Line, from: (2, 2), to: (3, 3)
plot: Graph, tick_labels: both
counter.prefix = "计"
note.label = "说明"
legend.title = "指标"
series.legend = "利润"
"#;
    let prepared = prepare_document(source, &[], &[], None);

    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    let text = &prepared.analysis.fonts.text;
    for expected in [
        "第",
        "页",
        "提示",
        "图例",
        "收入_ß",
        "计",
        "说明",
        "指标",
        "利润",
        "Series Q1",
        "SS",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in {text:?}");
    }
    assert!(!text.contains("both"), "tick-label mode is not rendered text: {text:?}");
    assert!(!prepared.analysis.fonts.dynamic, "fonts: {:?}", prepared.analysis.fonts);
}

#[test]
fn preparation_does_not_fetch_unrendered_legend_labels_or_modes() {
    let source = r#"
#0.1s
shape: Rect, size: (10, 10), legend: "未展示"
secret_label: Rect, size: (10, 10)
hidden: Rect, size: (10, 10), legend: false
plot: Graph, tick_labels: auto
"#;
    let prepared = prepare_document(source, &[], &[], None);

    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert!(!prepared.analysis.fonts.text.contains("未展示"));
    assert!(!prepared.analysis.fonts.text.contains("Secret Label"));
    assert!(!prepared.analysis.fonts.text.contains("auto"));
    assert!(!prepared.analysis.fonts.dynamic, "fonts: {:?}", prepared.analysis.fonts);
}

#[test]
fn preparation_ignores_unplayed_imported_scenes_with_dynamic_assets() {
    let source = r#"
import "./scene.amx" as demo
# Main
#0.1s
caption: Text, text: "No imported scene is played"
"#;
    let module = r#"
# Unused
#0.1s
pic: Image, source: unresolved_asset, size: (10, 10)
"#;
    let prepared = prepare_document(
        source,
        &[(PathBuf::from("scene.amx"), module.to_owned())],
        &[],
        Some("https://example.test/scenes/main.amx"),
    );

    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    assert!(prepared.analysis.assets.is_empty(), "{:?}", prepared.analysis.assets);
    assert!(
        !prepared
            .analysis
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "dynamic-asset"),
        "unplayed scene diagnostics: {:?}",
        prepared.analysis.diagnostics
    );
}

#[test]
fn work_input_schema_and_structured_inputs_work_across_single_and_multi_scene() {
    let multi = r#"
config {
  inputs: {
    title(type: str, default: "Hello"),
    mode(type: enum, options: {"fast", "slow"}, default: "fast"),
    bars(type: int, default: 2, min: 1, max: 6),
    meta(type: object, default: Object { region: "US" })
  }
}
# Intro
#0s
h: Text, text: format("{} {}", title, meta.region)

# Outro
#0s
for i in range(0, bars) {
  b[i]: Rect, size: (20, 20), at: (40 + i * 30, 40)
}
"#;
    let doc = build_document(multi, Arc::new(FontContext::new()), BuildQuality::Draft);
    assert!(doc.result.ok, "diagnostics: {:?}", doc.result.diagnostics);
    assert_eq!(doc.result.input_schema.len(), 4);
    assert_eq!(doc.result.input_schema[0].name, "title");
    assert_eq!(doc.result.input_schema[1].options, vec!["fast", "slow"]);
    assert_eq!(doc.result.input_schema[2].min, Some(1.0));
    assert_eq!(doc.result.input_schema[2].max, Some(6.0));

    let mut overrides = std::collections::BTreeMap::new();
    overrides.insert("title".into(), animatix::timeline::Value::Str("Back\\slash\nLine".into()));
    overrides.insert("bars".into(), animatix::timeline::Value::Num(4.0));
    let mut fields = std::collections::HashMap::new();
    fields.insert("region".into(), animatix::timeline::Value::Str("APAC".into()));
    overrides.insert(
        "meta".into(),
        animatix::timeline::Value::Object("Object".into(), std::sync::Arc::new(fields)),
    );
    let custom = crate::host::build_document_with_inputs_and_cache(
        multi,
        &[],
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
        &[],
        &overrides,
        None,
    );
    assert!(custom.result.ok, "diagnostics: {:?}", custom.result.diagnostics);

    // Out-of-bounds override is rejected via unified contract
    let mut bad = std::collections::BTreeMap::new();
    bad.insert("bars".into(), animatix::timeline::Value::Num(99.0));
    let failed = crate::host::build_document_with_inputs_and_cache(
        multi,
        &[],
        Arc::new(FontContext::new()),
        BuildQuality::Draft,
        None,
        &[],
        &bad,
        None,
    );
    assert!(!failed.result.ok);
    assert!(
        failed
            .result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("bars") && d.message.contains("outside [1, 6]")),
        "expected bounds diagnostic: {:?}",
        failed.result.diagnostics
    );
}

#[test]
fn preflight_preparation_validates_input_values_against_schema_and_falls_back_safely() {
    let entry = r#"
import "./sub.amx" as sub
config {
  inputs: {
    bars(type: int, default: 2, min: 1, max: 5),
    banner(type: str, default: "./default.png"),
    title(type: str, default: "DefaultTitle")
  }
}
# Intro
#0s
hero: Image, source: banner, size: (40, 40)
lbl: Text, text: title
for i in range(0, bars) {
  cell[i]: Text, text: format("C{}", i)
}
#1s
play sub::Tail
"#;
    let sub = r#"
# Tail
#0s
sub_lbl: Text, text: title
"#;
    let modules = [(PathBuf::from("sub.amx"), sub.to_owned())];
    let url = Some("https://example.test/scenes/main.amx");

    // Out-of-bounds `bars`, wrong-type `banner`, and undeclared `rogue` fall back safely to
    // declared defaults during preflight resource analysis, while valid `--set` overrides win.
    let mut bad_inputs = std::collections::BTreeMap::new();
    bad_inputs.insert("bars".into(), animatix::timeline::Value::Num(500_000.0));
    bad_inputs.insert("banner".into(), animatix::timeline::Value::Num(42.0));
    bad_inputs.insert("title".into(), animatix::timeline::Value::Str("FromInputs".into()));
    bad_inputs.insert("rogue".into(), animatix::timeline::Value::Str("RogueText".into()));

    let vars = [("title".to_owned(), r#""FromVars""#.to_owned())];
    let prepared =
        crate::host::prepare_document_with_inputs(entry, &modules, &vars, &bad_inputs, url);
    assert!(
        prepared.analysis.ok,
        "preflight diagnostics: {:?}",
        prepared.analysis.diagnostics
    );
    assert_eq!(prepared.analysis.assets.len(), 1);
    assert_eq!(prepared.analysis.assets[0].url, "https://example.test/scenes/default.png");
    assert!(prepared.analysis.fonts.text.contains("FromVars"));
    assert!(!prepared.analysis.fonts.text.contains("FromInputs"));
    assert!(prepared.analysis.fonts.text.contains("C1"));
    assert!(!prepared.analysis.fonts.text.contains("C2"));
}
