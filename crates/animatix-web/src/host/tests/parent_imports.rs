use std::path::Path;

use super::helpers::*;
use crate::host::{
    ENTRY_PATH, display_module_path, editor_diagnostics, resolve_entry_identity,
    resolve_supplied_modules,
};

#[test]
fn entry_identity_anchors_hierarchical_urls_and_preserves_directoryless_embeds() {
    assert_eq!(resolve_entry_identity(None), PathBuf::from(ENTRY_PATH));
    assert_eq!(resolve_entry_identity(Some("")), PathBuf::from(ENTRY_PATH));
    assert_eq!(resolve_entry_identity(Some("fig1.amx")), PathBuf::from(ENTRY_PATH));
    assert_eq!(
        resolve_entry_identity(Some("https://example.com/fig1.amx")),
        PathBuf::from(ENTRY_PATH)
    );

    assert_eq!(
        resolve_entry_identity(Some("https://example.com/blog/scenes/fig1.amx")),
        PathBuf::from("/blog/scenes/fig1.amx")
    );
    assert_eq!(
        resolve_entry_identity(Some("https://example.com/blog/a/../scenes/fig1.amx?v=2#top")),
        PathBuf::from("/blog/scenes/fig1.amx")
    );
    assert_eq!(
        resolve_entry_identity(Some("https://example.com/blog/scenes/")),
        PathBuf::from("/blog/scenes/main.amx")
    );
    assert_eq!(
        resolve_entry_identity(Some("scenes/fig1.amx")),
        PathBuf::from("scenes/fig1.amx")
    );
    assert_eq!(
        resolve_entry_identity(Some("/blog/scenes/fig1.amx")),
        PathBuf::from("/blog/scenes/fig1.amx")
    );
}

#[test]
fn display_module_path_formats_relative_to_entry_and_hides_entry_itself() {
    let anchored = Path::new("/blog/scenes/fig1.amx");
    assert_eq!(display_module_path(anchored, anchored), None);
    assert_eq!(
        display_module_path(anchored, Path::new("/blog/shared/theme.amx")).as_deref(),
        Some("../shared/theme.amx")
    );
    assert_eq!(
        display_module_path(anchored, Path::new("/blog/scenes/helper.amx")).as_deref(),
        Some("helper.amx")
    );

    let relative_entry = Path::new("scenes/fig1.amx");
    assert_eq!(display_module_path(relative_entry, relative_entry), None);
    assert_eq!(
        display_module_path(relative_entry, Path::new("shared/theme.amx")).as_deref(),
        Some("../shared/theme.amx")
    );

    let directoryless = Path::new(ENTRY_PATH);
    assert_eq!(display_module_path(directoryless, directoryless), None);
    assert_eq!(
        display_module_path(directoryless, Path::new("../shared/theme.amx")).as_deref(),
        Some("../shared/theme.amx")
    );
}

#[test]
fn parent_relative_colorscheme_extends_and_exports_bind_across_supplied_key_forms() {
    let entry_source = r#"
import "../shared/theme.amx"

config { colorscheme: "tide", canvas_size: (320, 180) }
#0s
badge: Badge, width: pill_width, at: (160, 90)
"#;
    let theme_source = r#"
import "./base.amx"

pub let tide = Colorscheme {
  extends: "ink",
  accent.primary: (0.22, 0.74, 0.98, 1)
}
pub let pill_width = 120
pub component Badge(width: Num) {
  frame: Rect, size: (width, 40), color: accent.primary
}
"#;
    let base_source = r#"
pub let ink = Colorscheme {
  extends: "editorial-dark",
  scene.background: (0.031, 0.035, 0.051, 1),
  accent.primary: (0.98, 0.745, 0.22, 1)
}
"#;

    let url = Some("https://example.com/blog/scenes/fig1.amx");

    // Round 1: missing top-level parent-relative import is reported relative to entry dir.
    let round1 = prepare_document(entry_source, &[], &[], url);
    assert!(!round1.analysis.ok);
    assert_eq!(round1.analysis.missing_imports, ["../shared/theme.amx"]);

    // Round 2: supplying theme reveals transitive sibling import relative to entry dir.
    let round2 = prepare_document(
        entry_source,
        &[(PathBuf::from("../shared/theme.amx"), theme_source.to_owned())],
        &[],
        url,
    );
    assert!(!round2.analysis.ok);
    assert_eq!(round2.analysis.missing_imports, ["../shared/base.amx"]);

    // Round 3: all three supplied-key styles bind cleanly through prepare, build, and editor.
    let key_variants: [(&str, [(&str, &str); 2]); 3] = [
        (
            "entry-relative",
            [
                ("../shared/theme.amx", theme_source),
                ("../shared/base.amx", base_source),
            ],
        ),
        (
            "parent-stripped",
            [
                ("shared/theme.amx", theme_source),
                ("shared/base.amx", base_source),
            ],
        ),
        (
            "rooted-path",
            [
                ("/blog/shared/theme.amx", theme_source),
                ("/blog/shared/base.amx", base_source),
            ],
        ),
    ];

    for (label, pairs) in key_variants {
        let modules: Vec<(PathBuf, String)> = pairs
            .iter()
            .map(|(path, src)| (PathBuf::from(path), (*src).to_owned()))
            .collect();

        let prepared = prepare_document(entry_source, &modules, &[], url);
        assert!(prepared.analysis.ok, "{label} prepare: {:?}", prepared.analysis.diagnostics);
        assert!(prepared.analysis.missing_imports.is_empty(), "{label} missing imports");

        let built =
            build_prepared(&prepared, Arc::new(FontContext::new()), BuildQuality::Draft, None);
        assert!(built.result.ok, "{label} build: {:?}", built.result.diagnostics);
        assert!(built.target.is_some(), "{label} target missing");

        let editor = editor_diagnostics(entry_source, &modules);
        assert!(
            !editor.iter().any(|d| d.severity == "error"),
            "{label} editor diagnostics: {editor:?}"
        );
    }
}

#[test]
fn sibling_directory_roundtrip_collapses_back_to_entry_directory() {
    let entry_source = r#"
import "../shared/theme.amx"

config { colorscheme: "ink", canvas_size: (320, 180) }
#0s
dot: Rect, size: (helper_size, 20), color: accent.primary, at: (160, 90)
"#;
    let theme_source = r#"
import "../scenes/helper.amx"

pub let ink = Colorscheme {
  extends: "editorial-dark",
  accent.primary: (0.22, 0.74, 0.98, 1)
}
pub let helper_size = base_size + 10
"#;
    let helper_source = "pub let base_size = 50\n";

    let url = Some("https://example.com/blog/scenes/fig1.amx");

    // Supplying theme alone asks for `helper.amx` (collapsed back into entry dir, not `../scenes/helper.amx`).
    let partial = prepare_document(
        entry_source,
        &[(PathBuf::from("../shared/theme.amx"), theme_source.to_owned())],
        &[],
        url,
    );
    assert!(!partial.analysis.ok);
    assert_eq!(partial.analysis.missing_imports, ["helper.amx"]);

    let modules = [
        (PathBuf::from("../shared/theme.amx"), theme_source.to_owned()),
        (PathBuf::from("helper.amx"), helper_source.to_owned()),
    ];
    let prepared = prepare_document(entry_source, &modules, &[], url);
    assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
    let built = build_prepared(&prepared, Arc::new(FontContext::new()), BuildQuality::Draft, None);
    assert!(built.result.ok, "{:?}", built.result.diagnostics);
}

#[test]
fn diagnostics_report_parent_relative_file_and_omit_entry_file() {
    let url = Some("https://example.com/blog/scenes/fig1.amx");

    // Error inside entry document has file: None.
    let broken_entry = "#0s\nghost: UnknownActor, at: (10, 10)\n";
    let entry_prepared = prepare_document(broken_entry, &[], &[], url);
    assert!(!entry_prepared.analysis.ok);
    assert!(
        entry_prepared.analysis.diagnostics.iter().all(|d| d.file.is_none()),
        "entry diagnostics should omit file: {:?}",
        entry_prepared.analysis.diagnostics
    );

    // Parse error inside `../shared/theme.amx` carries `file: Some("../shared/theme.amx")`.
    let importer = "import \"../shared/theme.amx\"\n#0s\nbox: Rect\n";
    let broken_theme = "pub let broken = @@@\n";
    let imported_prepared = prepare_document(
        importer,
        &[(PathBuf::from("../shared/theme.amx"), broken_theme.to_owned())],
        &[],
        url,
    );
    assert!(!imported_prepared.analysis.ok);
    assert!(
        imported_prepared
            .analysis
            .diagnostics
            .iter()
            .any(|d| d.file.as_deref() == Some("../shared/theme.amx")),
        "expected ../shared/theme.amx diagnostic file: {:?}",
        imported_prepared.analysis.diagnostics
    );
}

#[test]
fn resolve_supplied_modules_handles_relative_source_url_and_cycles() {
    let entry = resolve_entry_identity(Some("scenes/fig1.amx"));
    assert_eq!(entry, PathBuf::from("scenes/fig1.amx"));

    let entry_source = "import \"../shared/a.amx\"\n";
    let mod_a = "import \"./b.amx\"\npub let x = 1\n";
    let mod_b = "import \"./a.amx\"\npub let y = 2\n";
    let resolved = resolve_supplied_modules(
        &entry,
        entry_source,
        &[
            (PathBuf::from("../shared/a.amx"), mod_a.to_owned()),
            (PathBuf::from("../shared/b.amx"), mod_b.to_owned()),
        ],
    );
    assert!(resolved.iter().any(|(p, _)| p == Path::new("shared/a.amx")), "{resolved:?}");
    assert!(resolved.iter().any(|(p, _)| p == Path::new("shared/b.amx")), "{resolved:?}");
}
