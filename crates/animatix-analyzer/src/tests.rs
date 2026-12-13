use std::path::{Path, PathBuf};

use super::*;

/// The fixture almost every query test uses: one `Text` actor on line 2.
const TITLE_SOURCE: &str = r#"
# 0s
title: Text {
    content: "Hello",
}
"#;

/// The same actor plus an `always` block that references it.
const TITLE_WITH_ALWAYS_SOURCE: &str = r#"
# 0s
title: Text {
    content: "Hello",
}
always {
    title.content = "World"
}
"#;

fn messages_for_code(analyzer: &Analyzer, code: &str) -> Vec<String> {
    analyzer
        .diagnostics()
        .into_iter()
        .filter(|d| d.code.as_deref() == Some(code))
        .map(|d| d.message)
        .collect()
}

fn count_for_code(analyzer: &Analyzer, code: &str) -> usize {
    messages_for_code(analyzer, code).len()
}

fn symbol_named<'a>(symbols: &'a [DocumentSymbol], name: &str) -> &'a DocumentSymbol {
    symbols
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("missing document symbol {name}"))
}

fn sorted_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut names: Vec<&str> = names.into_iter().collect();
    names.sort();
    names
}

/// UTF-16 column of the character at `char_index` in `line`.
fn utf16_col(line: &str, char_index: usize) -> usize {
    line.chars().take(char_index).map(char::len_utf16).sum()
}

/// Character index of the first byte of `needle` in `text`.
fn char_index_of(text: &str, needle: &str) -> usize {
    let byte = text.find(needle).unwrap_or_else(|| panic!("missing {needle:?}"));
    text[..byte].chars().count()
}

#[test]
fn stage_param_assignment_is_not_checked_against_host_properties() {
    // `panel.pix.size` addresses an effect-stage parameter. The stage's
    // effect type (`Pixelate`) is unknown here (a plugin effect), and its
    // `size` (Num) must not be compared against the host `Filter.size`
    // (Vec2) — that produced false type-mismatch warnings.
    let source = r#"panel: Filter, size: (100, 200) {
  pix: Pixelate, size: 6
}
box: Rect, size: 42
#0s
fade_in(target: box, duration: 1s)
"#;
    let mismatches = messages_for_code(&Analyzer::new(source), "type-mismatch");
    assert!(
        !mismatches.iter().any(|m| m.contains("panel.size")),
        "stage parameter must not be validated against the host: {mismatches:?}"
    );
    assert!(
        mismatches.iter().any(|m| m.contains("Rect.size")),
        "a genuine host property mismatch must still be reported: {mismatches:?}"
    );
}

#[test]
fn analyzer_resolves_backdrop_effects_and_filter_properties() {
    let source = r#"card: Filter, size: (160, 100), corner_radius: 12 {
  frost: BackdropBlur, radius: 4
  grade: BackdropColorGrade, contrast: 1.2
}
#1s
card.frost.radius = 6
"#;
    let analyzer = Analyzer::new(source);
    assert!(analyzer.parse_errors().is_empty());
    for code in ["unknown-type", "unknown-property", "type-mismatch"] {
        assert!(messages_for_code(&analyzer, code).is_empty(), "{:?}", analyzer.diagnostics());
    }
    let symbols = analyzer.symbols();
    assert!(symbols.is_effect_type("BackdropBlur"));
    assert!(symbols.has_property("BackdropBlur", "radius"));
    assert!(symbols.has_property("BackdropColorGrade", "contrast"));
}

#[test]
fn analyzer_parses_valid_source() {
    let source = r#"
# 0s
title: Text {
    content: "Hello",
    position: (400, 300),
}
"#;
    let analyzer = Analyzer::new(source);
    assert!(analyzer.ast().is_some());
    assert!(analyzer.parse_errors().is_empty());
}

#[test]
fn analyzer_handles_parse_errors() {
    let source = "this is not valid @@@ syntax";
    let analyzer = Analyzer::new(source);
    assert!(!analyzer.parse_errors().is_empty());
}

#[test]
fn transform_is_known_actor_property() {
    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
a: Rect, size: (100, 100), transform: (1, 0.5, 0, 1, 0, 0), color: accent.primary, at: (200, 150)
"#;
    let analyzer = Analyzer::new(source);

    let unknown_properties = messages_for_code(&analyzer, "unknown-property");
    assert!(
        unknown_properties.is_empty(),
        "transform should be a known actor property: {unknown_properties:?}"
    );
}

#[test]
fn extension_manifest_suppresses_unknown_extension_symbols() {
    let source = "g: Gauge, level: 42";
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
    let analyzer = Analyzer::new(source).with_extension_manifest(manifest);

    assert!(analyzer.symbols().has_type("Gauge"));
    assert!(
        analyzer.symbols().has_property("Gauge", "level")
            && analyzer.symbols().has_property("Gauge", "opacity")
    );
    assert_eq!(
        count_for_code(&analyzer, "unknown-type"),
        0,
        "manifest primitive should suppress unknown-type"
    );
    assert_eq!(
        count_for_code(&analyzer, "unknown-property"),
        0,
        "manifest property should suppress unknown-property"
    );
}

#[test]
fn extension_manifest_powers_hover_and_completions() {
    let source = "g: Gauge, level: 42";
    let manifest = ExtensionManifest {
        primitives: vec![animatix_syntax::schema::PrimitiveDescriptor {
            type_name: "Gauge".into(),
            display_name: "Gauge Dial".into(),
            category: animatix_syntax::schema::PrimitiveCategory::Plot,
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
    let analyzer = Analyzer::new(source).with_extension_manifest(manifest);

    let type_hover = analyzer.hover_at(0, 3).expect("hover on Gauge");
    assert!(type_hover.contents.contains("Gauge Dial (Plots)"));

    let property_hover = analyzer.hover_at(0, 10).expect("hover on level");
    assert!(property_hover.contents.contains("Type: Num"));
    assert!(property_hover.contents.contains("Extensions: Gauge"));

    let completions = analyzer.completions_at(0, 3);
    let gauge = completions.iter().find(|item| item.label == "Gauge").expect("Gauge completion");
    assert_eq!(gauge.detail.as_deref(), Some("Plots"));
    assert_eq!(gauge.documentation.as_deref(), Some("Gauge Dial (Plots)"));
}

#[test]
fn extension_callable_descriptor_drives_argument_typechecking() {
    let descriptor = animatix_core::callable::CallableDescriptor {
        namespace: "demo".into(),
        name: "pulse".into(),
        params: vec![animatix_core::callable::CallableParam::required(
            "target",
            animatix_core::callable::CallableType::Actor,
        )],
        return_type: animatix_core::callable::CallableType::Timeline,
        phase: animatix_core::callable::CallablePhase::Build,
        help: "Pulse an actor.".into(),
        category: "Effects".into(),
    };
    let manifest = ExtensionManifest {
        callables: vec![descriptor],
        ..Default::default()
    };
    let analyzer = Analyzer::new("#0s\ndemo::pulse(5)\n").with_extension_manifest(manifest);

    let mismatches = messages_for_code(&analyzer, "type-mismatch");
    assert_eq!(mismatches.len(), 1, "extension signatures typecheck: {mismatches:?}");
    assert!(mismatches[0].contains("demo::pulse"));
}

#[test]
fn imported_public_function_signature_drives_namespace_call_typechecking() {
    let dir = tempfile::tempdir().expect("create temp dir");

    let library = dir.path().join("motion.amx");
    std::fs::write(
        &library,
        "pub fn blink(target: Actor) { return #{ fade_in(target: target, duration: 500ms) } }\n",
    )
    .expect("write library");
    let source = "import \"motion.amx\" as motion\n#0s\nmotion::blink(5)\n";
    let main = dir.path().join("main.amx");
    std::fs::write(&main, source).expect("write main source");

    let mut analyzer = Analyzer::new_with_path(source, Some(main));
    analyzer.merge_import_symbols();
    let mismatches = messages_for_code(&analyzer, "type-mismatch");
    assert_eq!(mismatches.len(), 1, "imported signatures typecheck: {mismatches:?}");
    assert!(mismatches[0].contains("motion::blink"));
}

#[test]
fn component_method_signature_drives_receiver_call_typechecking() {
    let source = r#"
pub component Button {
  pub fn pulse(amount: Num) {
    return #{ self.scale = amount [100ms] }
  }
}
button: Button
#0s
button.pulse(amount: "wrong")
"#;
    let analyzer = Analyzer::new(source);
    let mismatches = messages_for_code(&analyzer, "type-mismatch");
    assert_eq!(mismatches.len(), 1, "component methods share callable types: {mismatches:?}");
    assert!(mismatches[0].contains("pulse"));
}

#[test]
fn analyzer_extracts_symbols() {
    let source = r#"
# 0s
title: Text {
    content: "Hello",
}
btn: Button {
    text: "Click",
}
"#;
    let analyzer = Analyzer::new(source);
    let symbols = analyzer.symbols();

    assert!(symbols.labels.contains_key("title"));
    assert!(symbols.labels.contains_key("btn"));
    assert_eq!(symbols.labels["title"].ty.as_deref(), Some("Text"));
    assert_eq!(symbols.labels["btn"].ty.as_deref(), Some("Button"));
}

#[test]
fn analyzer_update_is_noop_on_same_source() {
    let source = "title: Text {}";
    let mut analyzer = Analyzer::new(source);
    let symbols_before = analyzer.symbols().labels.len();

    analyzer.update(source);
    assert_eq!(analyzer.symbols().labels.len(), symbols_before);
}

#[test]
fn analyzer_rebuilds_once_per_source_or_manifest_change() {
    let mut analyzer = Analyzer::new("title: Text {}");
    assert_eq!(analyzer.rebuild_count(), 1, "constructor rebuilds once");

    analyzer.update("title: Text {}");
    assert_eq!(analyzer.rebuild_count(), 1, "identical source is a no-op");

    // Re-applying the merged-but-equal manifest from the LSP keystroke path
    // must not trigger a second rebuild.
    analyzer.set_extension_manifest(ExtensionManifest::default());
    assert_eq!(analyzer.rebuild_count(), 1, "equal manifest is a no-op");

    analyzer.update_with_manifest("title: Text { content: \"hi\" }", ExtensionManifest::default());
    assert_eq!(analyzer.rebuild_count(), 2, "source change rebuilds once");

    analyzer.update_with_manifest("title: Text { content: \"hi\" }", ExtensionManifest::default());
    assert_eq!(analyzer.rebuild_count(), 2, "unchanged source + manifest is a no-op");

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
        ..Default::default()
    };
    analyzer.update_with_manifest("title: Text { content: \"hi\" }", manifest.clone());
    assert_eq!(analyzer.rebuild_count(), 3, "manifest-only change rebuilds once");

    analyzer.update_with_manifest("title: Text { content: \"bye\" }", manifest.clone());
    assert_eq!(analyzer.rebuild_count(), 4, "combined source + manifest change rebuilds once");

    let fresh =
        Analyzer::new_with_path_and_manifest("title: Text {}", None, ExtensionManifest::default());
    assert_eq!(fresh.rebuild_count(), 1, "new document constructor rebuilds once");
}

#[test]
fn large_source_spans_are_correct_and_rebuild_once() {
    let mut source = String::new();
    for i in 0..500 {
        source.push_str(&format!("actor{i}: Rect, size: (10, 10)\n"));
    }
    source.push_str("last: Text, content: \"😀\"\n");

    let mut analyzer = Analyzer::new(&source);
    assert_eq!(analyzer.rebuild_count(), 1);

    let info = &analyzer.symbols().labels["last"];
    assert_eq!((info.line, info.col), (501, 1));
    let span = info.span.expect("declaration span");
    assert_eq!((span.start_line, span.start_col), (501, 1));
    assert_eq!((span.end_line, span.end_col), (501, 5));

    // A trailing comment edit takes the comment/whitespace fast path (no rebuild).
    analyzer.update(&(source.clone() + "// eof\n"));
    assert_eq!(analyzer.rebuild_count(), 1);
    assert_eq!(analyzer.symbols().labels["last"].span.unwrap().start_line, 501);

    // A semantic edit rebuilds exactly once with a fresh index.
    analyzer.update(&(source + "extra: Rect, size: (10, 10)\n"));
    assert_eq!(analyzer.rebuild_count(), 2);
    assert_eq!(analyzer.symbols().labels["last"].span.unwrap().start_line, 501);
    assert_eq!(analyzer.symbols().labels["extra"].span.unwrap().start_line, 502);
}

#[test]
fn update_fast_path_handles_comments_lint_directives_and_type_errors() {
    let base = "title: Text, content: \"Hello\", font_size: 24\n";
    let mut analyzer = Analyzer::new(base);
    assert_eq!(analyzer.rebuild_count(), 1);
    assert!(messages_for_code(&analyzer, "type-mismatch").is_empty());

    // 1. Trailing comment and whitespace edits skip AST re-parse and symbol rebuild.
    let with_comment = format!("{base}// trailing note\n   \n");
    analyzer.update(&with_comment);
    assert_eq!(
        analyzer.rebuild_count(),
        1,
        "trailing comment/whitespace edit should skip rebuild"
    );
    assert_eq!(analyzer.source(), with_comment);
    assert!(analyzer.tokens.iter().any(|t| matches!(
        &t.kind,
        animatix_syntax::token::TokenKind::Comment(text) if text == " trailing note"
    )));

    // 2. Adding a `// lint-disable` directive must rebuild and suppress the warning.
    let with_unused = format!("{base}let unused_val = 1\n");
    analyzer.update(&with_unused);
    assert_eq!(analyzer.rebuild_count(), 2);
    assert!(
        !messages_for_code(&analyzer, "unused-label").is_empty(),
        "expected unused-label warning before lint-disable"
    );

    let with_lint_disable = format!("{with_unused}// lint-disable: unused-label\n");
    analyzer.update(&with_lint_disable);
    assert_eq!(analyzer.rebuild_count(), 3, "lint-disable comment must trigger a rebuild");
    assert!(
        messages_for_code(&analyzer, "unused-label").is_empty(),
        "lint-disable directive should suppress unused-label warning"
    );

    // 3. Adding a narration comment (`/// ...`) must rebuild.
    let with_narration = format!("{with_lint_disable}/// narrated cue\n");
    analyzer.update(&with_narration);
    assert_eq!(analyzer.rebuild_count(), 4, "narration comment must trigger a rebuild");

    // 4. Introducing a type error must rebuild and report the type mismatch.
    let with_type_err = "title: Text, content: \"Hello\", font_size: \"oops\"\n";
    analyzer.update(with_type_err);
    assert_eq!(analyzer.rebuild_count(), 5);
    assert!(
        !messages_for_code(&analyzer, "type-mismatch").is_empty(),
        "expected type-mismatch diagnostic after introducing type error"
    );

    // Fixing the type error clears the diagnostic.
    analyzer.update(base);
    assert_eq!(analyzer.rebuild_count(), 6);
    assert!(messages_for_code(&analyzer, "type-mismatch").is_empty());
}

#[test]
fn workspace_resolves_cross_file_symbols() {
    let mut workspace = Workspace::new();

    let lib_source = r#"
let accent = rgb(1, 0, 0)
btn: Button {
    text: "Click"
}
"#;
    let main_source = r#"
import "lib.amx"

title: Text {
    content: "Hello"
}
"#;

    workspace.add_file(PathBuf::from("/project/lib.amx"), lib_source);
    workspace.add_file(PathBuf::from("/project/main.amx"), main_source);

    let resolved = workspace.resolve_symbols(Path::new("/project/main.amx"));

    assert!(resolved.labels.contains_key("title"));
    assert!(resolved.labels.contains_key("accent"));
    assert!(resolved.labels.contains_key("btn"));
}

#[test]
fn analyzer_with_workspace_provides_cross_file_completions() {
    let mut workspace = Workspace::new();

    let lib_source = r#"
let shared_color = rgb(0, 1, 0)
"#;
    let main_source = r#"
import "lib.amx"

title: Text {
    content: "Hello"
}
"#;

    workspace.add_file(PathBuf::from("/project/lib.amx"), lib_source);
    workspace.add_file(PathBuf::from("/project/main.amx"), main_source);

    assert!(workspace.has_file(Path::new("/project/lib.amx")));

    let import_path = Workspace::resolve_import_path(Path::new("/project/main.amx"), "lib.amx");
    assert_eq!(import_path, PathBuf::from("/project/lib.amx"));

    let lib_symbols = workspace.file_symbols(Path::new("/project/lib.amx")).unwrap();
    assert!(lib_symbols.labels.contains_key("shared_color"), "lib should have shared_color ");

    let analyzer = Analyzer::new_with_path(main_source, Some(PathBuf::from("/project/main.amx")));

    let symbols = analyzer.symbols();
    assert!(symbols.labels.contains_key("title"), "main should have title from local source");

    let resolved = workspace.resolve_symbols(Path::new("/project/main.amx"));
    assert!(
        resolved.labels.contains_key("shared_color"),
        "workspace should resolve shared_color from import"
    );
}

#[test]
fn workspace_resolves_aliased_imports_to_namespaces() {
    let mut workspace = Workspace::new();

    let lib_source = r#"
pub let accent = rgb(1, 0, 0)
pub component Button(text: Str = "Click") {}
"#;
    let main_source = r#"
import "lib.amx" as lib

title: Text {
    content: "Hello"
}
"#;

    workspace.add_file(PathBuf::from("/project/lib.amx"), lib_source);
    workspace.add_file(PathBuf::from("/project/main.amx"), main_source);

    let resolved = workspace.resolve_symbols(Path::new("/project/main.amx"));

    // Local symbols should be in the global namespace
    assert!(resolved.labels.contains_key("title"));

    // Imported symbols should NOT be in the global namespace (aliased)
    assert!(!resolved.labels.contains_key("accent"));

    // Aliased imports expose only pub lets, pub components, pub types, scenes.
    let lib_ns = &resolved.namespaces["lib"];
    assert!(lib_ns.labels.contains_key("accent"));
    assert!(lib_ns.components.contains_key("Button"));
    assert!(!lib_ns.labels.contains_key("btn"));

    // Namespace-qualified lookup should work for exports only.
    assert!(resolved.resolve_namespaced_label("lib::accent").is_some());
    assert!(resolved.resolve_namespaced_component("lib::Button").is_some());
    assert!(resolved.resolve_namespaced_label("lib::btn").is_none());
    assert!(resolved.resolve_namespaced_label("lib::unknown").is_none());
}

#[test]
fn workspace_aliased_namespace_only_exposes_pub_symbols() {
    let mut workspace = Workspace::new();

    let lib_source = r#"
let private_value = 1
pub let shared_value = 2
component InternalCard {}
pub component ExternalCard {}
"#;
    let main_source = r#"
import "lib.amx" as lib

title: Text {
    content: "Hello"
}
"#;

    workspace.add_file(PathBuf::from("/project/lib.amx"), lib_source);
    workspace.add_file(PathBuf::from("/project/main.amx"), main_source);

    let resolved = workspace.resolve_symbols(Path::new("/project/main.amx"));
    let lib_ns = &resolved.namespaces["lib"];

    assert!(lib_ns.labels.contains_key("shared_value"));
    assert!(!lib_ns.labels.contains_key("private_value"));
    assert!(lib_ns.components.contains_key("ExternalCard"));
    assert!(!lib_ns.components.contains_key("InternalCard"));
}

#[test]
fn workspace_resolves_nested_namespace_depth() {
    let mut workspace = Workspace::new();

    let inner_source = r#"
pub let accent = rgb(1, 0, 0)
pub component InnerButton {
    frame: Rect
}
"#;
    let lib_source = r#"
import "inner.amx" as inner
"#;
    let main_source = r#"
import "lib.amx" as lib
"#;

    workspace.add_file(PathBuf::from("/project/inner.amx"), inner_source);
    workspace.add_file(PathBuf::from("/project/lib.amx"), lib_source);
    workspace.add_file(PathBuf::from("/project/main.amx"), main_source);

    let resolved = workspace.resolve_symbols(Path::new("/project/main.amx"));
    assert!(resolved.resolve_namespaced_label("lib::inner::accent").is_some());
    assert!(resolved.resolve_namespaced_component("lib::inner::InnerButton").is_some());
    assert!(resolved.resolve_namespaced_label("lib::inner::missing").is_none());
    let mut labels = resolved.namespace_labels("lib::inner");
    labels.sort();
    assert_eq!(labels, vec!["accent"], "component-internal labels should not be exported");
    assert_eq!(resolved.namespace_components("lib::inner"), vec!["InnerButton"]);
}

#[test]
fn workspace_import_path_resolution() {
    let base = Path::new("/project/src/main.amx");
    let resolved = Workspace::resolve_import_path(base, "../lib.amx");
    assert!(resolved.to_string_lossy().contains("lib.amx"));
    assert_eq!(
        Workspace::resolve_import_path(base, "utils.amx"),
        PathBuf::from("/project/src/utils.amx")
    );
}

// ── Hover tests ──

#[test]
fn hover_on_actor_label_returns_label_info() {
    let analyzer = Analyzer::new(TITLE_SOURCE);

    // "title" at line 2, col 0 (0-based, after leading newline)
    let info = analyzer.hover_at(2, 0);
    assert!(info.is_some());
    let info = info.unwrap();
    assert!(info.contents.contains("**Actor**"));
    assert!(info.contents.contains("title"));
    assert!(info.contents.contains("Text"));
    assert!(info.range.is_some());
}

#[test]
fn hover_on_type_returns_type_documentation() {
    let analyzer = Analyzer::new(TITLE_SOURCE);

    // "Text" at line 2, col 7
    let info = analyzer.hover_at(2, 7);
    assert!(info.is_some());
    let info = info.unwrap();
    assert!(info.contents.contains("**Type**"));
    assert!(info.contents.contains("Text"));
    assert!(info.contents.contains("element"));
}

#[test]
fn builtin_timeline_functions_are_in_the_catalog() {
    let analyzer = Analyzer::new(TITLE_SOURCE);
    let symbols = analyzer.symbols();
    assert!(symbols.has_function("fade_in"));
    assert!(symbols.has_function("move"));
    assert!(symbols.has_function("rotate"));
}

#[test]
fn hover_after_emoji_uses_utf16_columns() {
    // `z` sits after a non-BMP character on the same line. LSP reports its
    // position as UTF-16 code units (one more than the character column).
    let source = "title: Text, content: \"😀\" { z: Rect }\n";
    let char_index = char_index_of(source, "z: Rect");
    let col = utf16_col(source, char_index);
    assert_ne!(col, char_index, "fixture must have a non-BMP character before the cursor");

    let analyzer = Analyzer::new(source);
    let info = analyzer.hover_at(0, col).expect("hover on inline child label");
    assert!(info.contents.contains("**Actor**"));
    let range = info.range.expect("hover range");
    assert_eq!((range.0, range.1), (0, col));
}

// ── Go-to-definition tests ──

#[test]
fn definition_after_emoji_uses_utf16_columns() {
    let source = "title: Text, content: \"😀\" { z: Rect }\n";
    let char_index = char_index_of(source, "z: Rect");
    let col = utf16_col(source, char_index);
    assert_ne!(col, char_index, "fixture must have a non-BMP character before the cursor");

    let analyzer = Analyzer::new(source);
    let loc = analyzer.definition_at(None, 0, col).expect("definition of inline child");
    assert!(loc.file.is_none());
    assert_eq!((loc.line, loc.col), (0, col), "definition positions are UTF-16");
}

#[test]
fn definition_at_returns_location_for_label() {
    let analyzer = Analyzer::new(TITLE_WITH_ALWAYS_SOURCE);

    // Click on "title" in always block (line 6, col 4)
    let loc = analyzer.definition_at(None, 6, 4);
    assert!(loc.is_some());
    let loc = loc.unwrap();
    assert!(loc.file.is_none(), "definition in same file ");
    // Declaration "title:" on line 2 (0-based); Location is 0-based.
    assert_eq!(loc.line, 2);
    assert_eq!(loc.col, 0);
}

#[test]
fn definition_at_on_colon_returns_none() {
    let analyzer = Analyzer::new(TITLE_SOURCE);

    // Position on colon ':' at line 2, col 5
    let loc = analyzer.definition_at(None, 2, 5);
    assert!(loc.is_none());
}

#[test]
fn definition_at_out_of_bounds_returns_none() {
    let analyzer = Analyzer::new(TITLE_SOURCE);

    let loc = analyzer.definition_at(None, 999, 999);
    assert!(loc.is_none());
}

// ── Find references tests ──

#[test]
fn rename_and_references_after_emoji_use_utf16_columns() {
    let source = "title: Text, content: \"😀\" { z: Rect }\n";
    let char_index = char_index_of(source, "z: Rect");
    let col = utf16_col(source, char_index);

    let analyzer = Analyzer::new(source);
    let target = analyzer.rename_at(0, col).expect("inline child is renameable");
    assert_eq!((target.range.0, target.range.1), (0, col));

    let references = analyzer.find_references_at(0, col);
    assert!(
        references.iter().any(|&(line, start, _, _)| line == 0 && start == col),
        "reference ranges must be UTF-16: {references:?}"
    );
    assert!(references.contains(&target.range), "rename and reference ranges must agree");
}

#[test]
fn find_references_finds_all_occurrences() {
    let analyzer = Analyzer::new(TITLE_WITH_ALWAYS_SOURCE);

    let refs = analyzer.find_references("title");
    // At least 2: declaration (line 2) + reference (line 6)
    assert!(refs.len() >= 2, "expected >= 2 references for title, got {}", refs.len());

    for (sl, _sc, el, _ec) in &refs {
        assert!(*sl <= *el);
    }
}

#[test]
fn find_references_empty_for_unknown() {
    let analyzer = Analyzer::new(TITLE_SOURCE);

    let refs = analyzer.find_references("nonexistent");
    assert!(refs.is_empty());
}

#[test]
fn find_references_empty_for_empty_source() {
    let analyzer = Analyzer::new("");
    let refs = analyzer.find_references("anything");
    assert!(refs.is_empty());
}

#[test]
fn find_references_resolves_block_for_and_closure_shadowing() {
    let source = r#"let shared = 1
always {
    let shared = 2
    inner = shared
}
for shared in items {
    loop_ref = shared
}
let mapper = (shared) => shared
outer = shared
"#;
    let analyzer = Analyzer::new(source);

    let inner_block_refs = analyzer.find_references_at(3, 12);
    assert_eq!(
        inner_block_refs.len(),
        2,
        "inner block binding should include its declaration and reference: {inner_block_refs:?}"
    );
    assert_eq!(inner_block_refs[0].0, 2, "inner declaration line");
    assert_eq!(inner_block_refs[1].0, 3, "inner reference line");

    let for_refs = analyzer.find_references_at(6, 15);
    assert_eq!(
        for_refs.len(),
        2,
        "for binding should include its variable and body reference: {for_refs:?}"
    );
    assert_eq!(for_refs[0].0, 5, "for variable line");
    assert_eq!(for_refs[1].0, 6, "for body reference line");

    let closure_refs = analyzer.find_references_at(8, 15);
    assert_eq!(
        closure_refs.len(),
        2,
        "closure binding should include its parameter and body reference: {closure_refs:?}"
    );
    assert_eq!(closure_refs[0].0, 8, "closure parameter line");

    let outer_refs = analyzer.find_references_at(9, 8);
    assert_eq!(
        outer_refs.len(),
        2,
        "outer binding should include its declaration and final reference: {outer_refs:?}"
    );
    assert_eq!(outer_refs[0].0, 0, "outer declaration line");
    assert_eq!(outer_refs[1].0, 9, "outer reference line");
}

// ── Document symbols tests ──

#[test]
fn document_symbols_returns_outline() {
    let source = r#"
# 0s
title: Text {
    content: "Hello",
}
btn: Button {
    text: "Click",
}
"#;
    let analyzer = Analyzer::new(source);
    let symbols = analyzer.document_symbols();

    assert!(symbols.iter().any(|s| s.name == "title"));
    assert!(symbols.iter().any(|s| s.name == "btn"));

    let title_sym = symbol_named(&symbols, "title");
    assert_eq!(title_sym.kind, SymbolKind::Actor);
    assert_eq!(title_sym.detail.as_deref(), Some("Text"));

    // "title:" is declared on 0-based line 2, col 0.
    assert_eq!(title_sym.line, 2);
    assert_eq!(title_sym.col, 0);
}

#[test]
fn document_symbols_includes_labels() {
    let source = r#"
# 0s
title: Text {
    content: "Hello",
}
# 1s
btn: Button {
    text: "Click",
}
"#;
    let analyzer = Analyzer::new(source);
    let symbols = analyzer.document_symbols();

    // Should include labels
    assert!(symbols.iter().any(|s| s.name == "title"));
    assert!(symbols.iter().any(|s| s.name == "btn"));

    let title_sym = symbol_named(&symbols, "title");
    assert_eq!(title_sym.kind, SymbolKind::Actor);
}

#[test]
fn document_symbols_sorted_by_line() {
    let source = r#"
# 0s
z_actor: Text { content: "Z", }
a_actor: Text { content: "A", }
"#;
    let analyzer = Analyzer::new(source);
    let symbols = analyzer.document_symbols();

    for i in 1..symbols.len() {
        assert!(
            symbols[i - 1].line <= symbols[i].line,
            "sort order: {} (L{}) before {} (L{})",
            symbols[i - 1].name,
            symbols[i - 1].line,
            symbols[i].name,
            symbols[i].line,
        );
    }
}

// ── Completion position tests ──

#[test]
fn completion_after_emoji_uses_utf16_columns() {
    let source = "title: Text, content: \"😀\" { s }";
    let char_index = char_index_of(source, "{ s }") + 2;
    let col = utf16_col(source, char_index);
    assert_ne!(col, char_index, "fixture must have a non-BMP character before the cursor");

    let analyzer = Analyzer::new(source);
    let completions = analyzer.completions_at(0, col);
    assert!(
        completions.iter().any(|item| item.kind == CompletionKind::Property),
        "cursor before `s` must be in a property block (got {:?})",
        completions.iter().map(|item| &item.label).collect::<Vec<_>>()
    );
}

// ── Symbol at position tests ──

#[test]
fn symbol_at_returns_label_and_type_names() {
    let analyzer = Analyzer::new(TITLE_SOURCE);
    let cases = [("label_name", 2, 0, "title"), ("type_name", 2, 7, "Text")];

    for (case, line, col, expected) in cases {
        let sym = analyzer.symbol_at(line, col);
        assert_eq!(sym.as_deref(), Some(expected), "{case}");
    }
}

#[test]
fn symbol_at_on_colon_returns_none() {
    let analyzer = Analyzer::new(TITLE_SOURCE);

    // Position on colon at line 2, col 5
    let sym = analyzer.symbol_at(2, 5);
    assert!(sym.is_none());
}

#[test]
fn symbol_at_on_whitespace_returns_none() {
    let analyzer = Analyzer::new(TITLE_SOURCE);

    // Position on space between colon and Text at line 2, col 6
    let sym = analyzer.symbol_at(2, 6);
    assert!(sym.is_none());
}

#[test]
fn symbol_at_on_empty_source_returns_none() {
    let analyzer = Analyzer::new("");
    let sym = analyzer.symbol_at(0, 0);
    assert!(sym.is_none());
}

// ── Resolver equivalence with ModuleGraph ───────────────────────────

#[test]
fn workspace_and_module_graph_agree_on_aliased_exports() {
    let mut workspace = Workspace::new();
    let mut graph = animatix_syntax::module::ModuleGraph::new();

    let colors = "/project/colors.amx";
    let theme = "/project/theme.amx";
    let main = "/project/main.amx";

    for (path, source) in [
        (
            colors,
            r#"
pub let primary = (0.38, 0.78, 1.0, 1.0)
let hidden = 1
pub type Swatch = Bool | Str
pub component ColorCard(color: Color) { frame: Rect, color: color }
# SceneFromColors
#0s
box: Rect, size: (10, 10)
"#,
        ),
        (
            theme,
            r#"
import "./colors.amx" as colors
pub let accent = colors.primary
"#,
        ),
        (
            main,
            r#"
import "./theme.amx" as theme
title: Text { content: "Hello" }
"#,
        ),
    ] {
        workspace.add_file(std::path::PathBuf::from(path), source);
        graph.add_source(std::path::PathBuf::from(path), source.to_string());
    }

    let resolved = workspace.resolve_symbols(std::path::Path::new(main));
    let program = graph.load_program(std::path::Path::new(main)).expect("program loads");

    let ws_ns = resolved.namespaces.get("theme").expect("workspace theme namespace");
    let graph_ns = program.namespaces.get("theme").expect("graph theme namespace");

    assert_eq!(
        sorted_names(
            ws_ns
                .labels
                .iter()
                .filter(|(_, info)| info.is_pub)
                .map(|(name, _)| name.as_str())
        ),
        sorted_names(graph_ns.exports.keys().map(String::as_str)),
        "pub let export sets should agree"
    );
    assert_eq!(
        sorted_names(ws_ns.type_aliases.keys().map(String::as_str)),
        sorted_names(graph_ns.type_exports.keys().map(String::as_str)),
        "pub type export sets should agree"
    );
    assert_eq!(
        sorted_names(ws_ns.components.keys().map(String::as_str)),
        sorted_names(graph_ns.component_exports.keys().map(String::as_str)),
        "pub component export sets should agree"
    );
    assert_eq!(
        sorted_names(ws_ns.scenes.keys().map(String::as_str)),
        sorted_names(graph_ns.scenes.keys().map(String::as_str)),
        "scene export sets should agree"
    );
    assert_eq!(
        sorted_names(ws_ns.namespaces.keys().map(String::as_str)),
        sorted_names(graph_ns.namespaces.keys().map(String::as_str)),
        "nested namespace sets should agree"
    );
}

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
