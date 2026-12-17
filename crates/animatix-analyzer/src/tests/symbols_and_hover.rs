use super::helpers::*;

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
fn evolve_state_and_pub_state_support_hover_definition_and_document_symbols() {
    let source = "evolve [dt: 0.01, sample_rate: 60] {
  pub state theta = 0.5
  state omega = 0.0
  omega += -9.8 * sin(prev(theta)) * dt + elapsed * 0.0 + t * 0.0
  theta += omega * dt
}
let out = theta
";
    let analyzer = Analyzer::new(source);

    // 1. Document symbols include exported `pub state theta` with inferred type detail.
    let symbols = analyzer.document_symbols();
    let theta_sym = symbols
        .iter()
        .find(|sym| sym.name == "theta")
        .expect("pub state theta should appear in document_symbols");
    assert_eq!(theta_sym.kind, SymbolKind::Variable);
    assert_eq!(theta_sym.line, 1);
    assert_eq!(theta_sym.col, 12);
    assert_eq!(theta_sym.detail.as_deref(), Some("pub state: Num"));

    // 2. Hover on `pub state theta` both inside and outside evolve.
    let theta_outer_hover = analyzer.hover_at(6, 10).expect("hover on outer theta");
    assert!(theta_outer_hover.contents.contains("**State variable**"));
    assert!(theta_outer_hover.contents.contains("theta"));
    assert!(theta_outer_hover.contents.contains("Num"));

    // 3. Hover on private `state omega` inside evolve.
    let omega_col = source.lines().nth(4).unwrap().find("omega").unwrap();
    let omega_hover = analyzer.hover_at(4, omega_col).expect("hover on private state omega");
    assert!(omega_hover.contents.contains("**State variable**"));
    assert!(omega_hover.contents.contains("omega"));

    // 4. Hover on evolve modifier (`sample_rate`) and built-in inputs (`prev`, `dt`, `elapsed`, `t`).
    let sr_col = source.lines().next().unwrap().find("sample_rate").unwrap();
    let sr_hover = analyzer.hover_at(0, sr_col).expect("hover on sample_rate modifier");
    assert!(sr_hover.contents.contains("Evolve modifier"));

    let line3 = source.lines().nth(3).unwrap();
    for (needle, expected) in [
        ("prev", "previous simulation step"),
        ("dt", "step size"),
        ("elapsed", "elapsed"),
        ("t *", "timeline time"),
    ] {
        let col = line3.find(needle).unwrap();
        let info = analyzer.hover_at(3, col).unwrap_or_else(|| panic!("hover on `{needle}`"));
        assert!(
            info.contents.contains(expected),
            "expected `{expected}` in hover for `{needle}`, got: {}",
            info.contents
        );
    }

    // 5. Go-to-definition on `pub state theta` from outside evolve and inside `prev(theta)`.
    let theta_def_outer = analyzer.definition_at(None, 6, 10).expect("definition of outer theta");
    assert_eq!((theta_def_outer.line, theta_def_outer.col), (1, 12));

    let prev_theta_col = line3.find("theta").unwrap();
    let theta_def_inner = analyzer
        .definition_at(None, 3, prev_theta_col)
        .expect("definition of inner theta");
    assert_eq!((theta_def_inner.line, theta_def_inner.col), (1, 12));

    // 6. Go-to-definition on private `state omega` from its usage inside evolve.
    let omega_def =
        analyzer.definition_at(None, 4, omega_col).expect("definition of private omega");
    assert_eq!((omega_def.line, omega_def.col), (2, 8));
}
