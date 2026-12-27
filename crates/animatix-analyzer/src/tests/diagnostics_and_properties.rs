use super::helpers::*;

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
config { theme: "studio", canvas_size: (640, 360) }
a: Rect, size: (100, 100), transform: (1, 0.5, 0, 1, 0, 0), color: theme.color.accent, at: (200, 150)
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
fn trailing_trivia_fast_path_rebuilds_for_unclosed_math_and_token_extensions() {
    // Unclosed `$$` absorbs trailing text into the math token and must rebuild.
    let mut analyzer = Analyzer::new("eq: Math, content: $$ x + y");
    assert_eq!(analyzer.rebuild_count(), 1);
    analyzer.update(
        "eq: Math, content: $$ x + y
// trailing
",
    );
    assert_eq!(analyzer.rebuild_count(), 2, "unclosed math must not skip rebuild");

    // Token-extending edits at EOF must rebuild.
    let mut analyzer = Analyzer::new("box: Rect");
    assert_eq!(analyzer.rebuild_count(), 1);
    analyzer.update("box: Rect2");
    assert_eq!(analyzer.rebuild_count(), 2, "token-extending edit must rebuild");

    // Multiple trailing ordinary comments stay on the fast path and keep line_starts accurate.
    let mut analyzer = Analyzer::new(
        "box: Rect
",
    );
    assert_eq!(analyzer.rebuild_count(), 1);
    analyzer.update(
        "box: Rect
// a
// b
",
    );
    assert_eq!(
        analyzer.rebuild_count(),
        1,
        "trailing ordinary comments should stay on fast path"
    );
    assert_eq!(analyzer.line_starts, vec![0, 10, 15, 20]);
}

#[test]
fn analyzer_rejects_quoted_strings_on_enum_properties_and_accepts_bare_literals() {
    let valid_src = r#"
#0s
title: Text, text: "Hi", text_align: left, font_style: italic, overflow: ellipsis
card: Rect, size: (100, 60), blend: color_dodge, line_cap: round, line_join: bevel
plot: Graph, x_scale: log, y_scale: linear, tick_labels: both

#1s
card.blend = screen
card.line_cap = square
"#;
    let valid = Analyzer::new(valid_src);
    let valid_diags = valid.diagnostics();
    let valid_errors: Vec<_> = valid_diags
        .iter()
        .filter(|d| matches!(d.severity, DiagnosticSeverity::Error))
        .collect();
    assert!(
        valid_errors.is_empty(),
        "bare enum literals should not produce analyzer errors: {valid_errors:?}"
    );
    let unresolved: Vec<_> = valid_diags
        .iter()
        .filter(|d| d.code.as_deref() == Some("unresolved-variable"))
        .collect();
    assert!(
        unresolved.is_empty(),
        "bare enum literals should not trigger unresolved-variable warnings: {unresolved:?}"
    );

    let invalid_src = r#"
#0s
title: Text, text: "Hi", text_align: "left"
card: Rect, size: (100, 60), blend: "color-dodge"
plot: Graph, x_scale: "log"

#1s
card.line_cap = "round"
"#;
    let invalid = Analyzer::new(invalid_src);
    let errors: Vec<_> = invalid
        .diagnostics()
        .into_iter()
        .filter(|d| matches!(d.severity, DiagnosticSeverity::Error))
        .collect();
    assert!(
        errors
            .iter()
            .any(|d| d.message.contains("text_align") && d.message.contains("`left`")),
        "expected string-rejection error suggesting `left` for text_align: {errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|d| d.message.contains("blend") && d.message.contains("`color_dodge`")),
        "expected string-rejection error suggesting `color_dodge` for blend: {errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|d| d.message.contains("x_scale") && d.message.contains("`log`")),
        "expected string-rejection error suggesting `log` for x_scale: {errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|d| d.message.contains("line_cap") && d.message.contains("`round`")),
        "expected string-rejection error suggesting `round` for line_cap assignment: {errors:?}"
    );
}

#[test]
fn analyzer_enforces_strict_property_types_and_duration_literals() {
    let valid_src = r#"
#0s
title: Text, text: "Strict", role: title, font_weight: bold, split_stagger: 50ms
stage: Space3D, view: iso {
    cube: Box3D, size: (1, 1, 1)
}
hm: Heatmap, func: (x, y) => x, x_domain: (-1, 1), y_domain: (-1, 1), palette: viridis, color_domain: symmetric
bars: BarChart, data: {("A", 10), ("B", 20)}, bar_width: auto, gap: auto, bar_colors: auto
sparks: Emitter, lifetime: 2s
"#;
    let valid = Analyzer::new(valid_src);
    let valid_errors: Vec<_> = valid
        .diagnostics()
        .into_iter()
        .filter(|d| matches!(d.severity, DiagnosticSeverity::Error))
        .collect();
    assert!(
        valid_errors.is_empty(),
        "valid strict property literals should not produce errors: {valid_errors:?}"
    );

    let invalid_src = r#"
#0s
title: Text, text: "Strict", role: "title", font_weight: "bold", split_stagger: 0.05
stage: Space3D, view: "iso" {
    cube: Box3D, size: (1, 1, 1)
}
hm: Heatmap, func: (x, y) => x, x_domain: (-1, 1), y_domain: (-1, 1), palette: "viridis", color_domain: "symmetric"
bars: BarChart, data: {("A", 10), ("B", 20)}, bar_width: "auto"
sparks: Emitter, lifetime: 2.0
"#;
    let invalid = Analyzer::new(invalid_src);
    let errors: Vec<_> = invalid
        .diagnostics()
        .into_iter()
        .filter(|d| matches!(d.severity, DiagnosticSeverity::Error))
        .collect();
    for (prop, suggestion) in [
        ("role", "`title`"),
        ("font_weight", "`bold`"),
        ("view", "`iso`"),
        ("palette", "`viridis`"),
        ("color_domain", "`symmetric`"),
        ("bar_width", "`auto`"),
        ("split_stagger", "`50ms`"),
        ("lifetime", "`2s`"),
    ] {
        assert!(
            errors
                .iter()
                .any(|d| d.message.contains(prop) && d.message.contains(suggestion)),
            "expected strict error for {prop} suggesting {suggestion}: {errors:?}"
        );
    }
}

#[test]
fn callable_enum_completions_and_strict_diagnostics() {
    let src = "#0s\n  eq: Math(\"x^2\")\n#1s\n  highlight(eq, blend: )\n";
    let analyzer = Analyzer::new(src);
    let col = "  highlight(eq, blend: ".len();
    let completions = analyzer.completions_at(3, col);
    let labels: Vec<&str> = completions.iter().map(|c| c.label.as_str()).collect();
    for expected in ["normal", "screen", "multiply", "color_dodge", "luminosity"] {
        assert!(
            labels.contains(&expected),
            "expected `{expected}` in highlight blend completions, got: {labels:?}"
        );
    }

    let union_src = "#0s\n  t: Text(\"hi\")\n#1s\n  reveal_in(t, mask: )\n";
    let union_analyzer = Analyzer::new(union_src);
    let union_col = "  reveal_in(t, mask: ".len();
    let union_labels: Vec<String> = union_analyzer
        .completions_at(3, union_col)
        .into_iter()
        .map(|c| c.label)
        .collect();
    assert!(union_labels.iter().any(|l| l == "baseline"), "{union_labels:?}");
    assert!(union_labels.iter().any(|l| l == "true"), "{union_labels:?}");
    assert!(union_labels.iter().any(|l| l == "false"), "{union_labels:?}");
    assert!(
        !union_labels.iter().any(|l| l == "null"),
        "Union(Bool|Enum) must not offer null: {union_labels:?}"
    );

    let bad = Analyzer::new("#0s\n  eq: Math(\"x^2\")\n#1s\n  highlight(eq, blend: \"screen\")\n");
    let errors: Vec<_> = bad
        .diagnostics()
        .into_iter()
        .filter(|d| matches!(d.severity, DiagnosticSeverity::Error))
        .collect();
    assert!(
        errors.iter().any(|d| d.message.contains("`screen`")),
        "expected analyzer error suggesting `screen` for highlight blend string literal, got: {errors:?}"
    );
}

#[test]
fn direct_and_aliased_imports_typecheck_components_functions_aliases_and_complete_methods() {
    let ui_lib = r#"
pub type Tone = Enum(warm, cool)
pub let bad_size = "not_a_vec2"

pub component Card(tone: Tone = warm, width: Num = 120) {
  plate: Rect((width, 60))
  pub fn pulse(amount: Num, mode: Tone = cool) {
    return #{ self.plate.scale = amount [120ms] }
  }
}

pub fn blink(target: Actor, times: Num = 1) {
  return #{ fade_in(target: target, duration: 250ms) }
}
"#;

    let bad_main = r#"import "ui.amx"
import "std/fx"
#0s
bg: Backdrop(999)
card: Card(tone: "invalid"), width: "bad"
box_bad: Rect, color: bad_size
#1s
card.pulse(amount: "wrong")
blink(42)
"#;
    let entry = std::path::Path::new("/virtual/main.amx");
    let modules = vec![(std::path::PathBuf::from("/virtual/ui.amx"), ui_lib.to_string())];
    let mut analyzer = Analyzer::new(bad_main);
    analyzer.merge_source_imports(entry, &modules);

    let errors: Vec<String> = analyzer
        .diagnostics()
        .into_iter()
        .filter(|d| matches!(d.severity, DiagnosticSeverity::Error))
        .map(|d| format!("{:?}: {}", d.code, d.message))
        .collect();
    assert!(
        errors.iter().any(|m| m.contains("Backdrop") || m.contains("dot_grid")),
        "direct-imported std/fx::Backdrop must reject invalid enum arg: {errors:?}"
    );
    assert!(
        errors.iter().any(|m| m.contains("tone") || m.contains("warm")),
        "direct-imported Card(tone: ...) using imported type alias must typecheck: {errors:?}"
    );
    assert!(
        errors.iter().any(|m| m.contains("width")),
        "direct-imported Card property width: Str must fail typecheck: {errors:?}"
    );
    assert!(
        errors.iter().any(|m| m.contains("color") && m.contains("Color")),
        "direct-imported pub let bad_size: Str must fail Rect.color typecheck: {errors:?}"
    );
    assert!(
        errors.iter().any(|m| m.contains("pulse")),
        "direct-imported component method call card.pulse(amount: Str) must fail typecheck: {errors:?}"
    );
    assert!(
        errors.iter().any(|m| m.contains("blink")),
        "direct-imported pub fn blink(42) must fail typecheck: {errors:?}"
    );

    // Valid usage + member/argument completions for both direct and aliased imports:
    let base_prefix = "import \"ui.amx\"\nimport \"ui.amx\" as ui\npub let local_temp = 1\n#0s\nc: Card(warm)\nac: ui::Card(cool)\n#1s\n";
    analyzer.update(&format!("{base_prefix}c.\n"));
    analyzer.merge_source_imports(entry, &modules);

    let c_methods: Vec<String> =
        analyzer.completions_at(7, 2).into_iter().map(|i| i.label).collect();
    assert!(
        c_methods.iter().any(|l| l == "pulse"),
        "expected `pulse` in direct-imported component receiver completions: {c_methods:?}"
    );

    analyzer.update(&format!("{base_prefix}ac.\n"));
    let ac_methods: Vec<String> =
        analyzer.completions_at(7, 3).into_iter().map(|i| i.label).collect();
    assert!(
        ac_methods.iter().any(|l| l == "pulse"),
        "expected `pulse` in aliased-imported component receiver completions: {ac_methods:?}"
    );

    analyzer.update(&format!("{base_prefix}c.pulse(mode: )\n"));
    let col_direct_arg = "c.pulse(mode: ".len();
    let direct_arg_items: Vec<String> = analyzer
        .completions_at(7, col_direct_arg)
        .into_iter()
        .map(|i| i.label)
        .collect();
    assert!(
        direct_arg_items.iter().any(|l| l == "warm")
            && direct_arg_items.iter().any(|l| l == "cool"),
        "expected enum completions for direct-imported component method param: {direct_arg_items:?}"
    );

    analyzer.update(&format!("{base_prefix}ac.pulse(mode: )\n"));
    let col_aliased_arg = "ac.pulse(mode: ".len();
    let aliased_arg_items: Vec<String> = analyzer
        .completions_at(7, col_aliased_arg)
        .into_iter()
        .map(|i| i.label)
        .collect();
    assert!(
        aliased_arg_items.iter().any(|l| l == "warm")
            && aliased_arg_items.iter().any(|l| l == "cool"),
        "expected enum completions for aliased-imported component method param: {aliased_arg_items:?}"
    );

    // Removing a local symbol via `update()` must not resurrect it from cached `import_symbols`.
    analyzer.update("import \"ui.amx\"\n#0s\nc: Card(warm)\n");
    assert!(
        !analyzer.symbols().labels.contains_key("local_temp"),
        "deleted local symbol must not linger in cached import_symbols"
    );
    let clean_errors: Vec<_> = analyzer
        .diagnostics()
        .into_iter()
        .filter(|d| matches!(d.severity, DiagnosticSeverity::Error))
        .collect();
    assert!(
        clean_errors.is_empty(),
        "valid direct-imported Card should have 0 errors: {clean_errors:?}"
    );
}
