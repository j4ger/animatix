//! Golden-file regression suite over deliberately broken `.amx` samples.
//!
//! Each `tests/broken_corpus/<case>.amx` ships with a `<case>.expected.json`
//! golden pinning the diagnostics the analyzer must produce (code, severity,
//! 0-based line/col). The corpus is the regression net for diagnostics-layer
//! work: a fix that changes what broken source reports must update the
//! corresponding golden in the same commit, so every behavior change is
//! reviewed instead of silent.
//!
//! Regenerate a golden after a deliberate change by pasting the `actual`
//! block from the assertion message.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use animatix_analyzer::Analyzer;
use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Clone, serde::Serialize)]
struct ExpectedDiagnostic {
    code: String,
    severity: String,
    line: usize,
    col: usize,
}

#[derive(Debug, Deserialize)]
struct ExpectedFile {
    diagnostics: Vec<ExpectedDiagnostic>,
}

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/broken_corpus")
}

fn actual_diagnostics(source: &str) -> BTreeSet<ExpectedDiagnostic> {
    let diagnostics = Analyzer::new(source).diagnostics();
    diagnostics
        .into_iter()
        .map(|d| ExpectedDiagnostic {
            code: d.code.map(|c| c.to_string()).unwrap_or_default(),
            severity: match d.severity {
                animatix_analyzer::DiagnosticSeverity::Error => "error".into(),
                animatix_analyzer::DiagnosticSeverity::Warning => "warning".into(),
                animatix_analyzer::DiagnosticSeverity::Info => "info".into(),
                animatix_analyzer::DiagnosticSeverity::Hint => "hint".into(),
            },
            line: d.line,
            col: d.col,
        })
        .collect()
}

#[test]
fn broken_corpus_matches_goldens() {
    let dir = corpus_dir();
    let mut cases: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("corpus directory exists")
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            (path.extension().is_some_and(|ext| ext == "amx")).then_some(path)
        })
        .collect();
    cases.sort();

    assert!(!cases.is_empty(), "corpus must not be empty: {}", dir.display());

    for amx_path in cases {
        let source = fs::read_to_string(&amx_path).expect("read corpus source");
        let golden_path = amx_path.with_extension("expected.json");
        let expected: ExpectedFile = serde_json::from_str(
            &fs::read_to_string(&golden_path)
                .unwrap_or_else(|err| panic!("missing golden {}: {err}", golden_path.display())),
        )
        .expect("golden parses");

        let actual = actual_diagnostics(&source);
        let expected_set: BTreeSet<ExpectedDiagnostic> = expected.diagnostics.into_iter().collect();

        assert_eq!(
            actual,
            expected_set,
            "diagnostics drifted for {}\nactual = {}",
            amx_path.display(),
            serde_json::to_string_pretty(&actual).expect("serialize actual"),
        );
    }
}

/// Every public scene must parse without errors and analyze without panicking.
#[test]
fn repo_content_parses_clean() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut checked = 0usize;
    let mut failures = Vec::new();

    for rel in ["../../examples"] {
        for entry in walkdir::WalkDir::new(root.join(rel)) {
            let entry = entry.expect("walk the public scene directory");
            let path = entry.path();
            if !entry.file_type().is_file() || path.extension().is_none_or(|ext| ext != "amx") {
                continue;
            }
            let source = fs::read_to_string(path).expect("read repo content");
            let analyzer = Analyzer::new(&source);
            checked += 1;
            for error in analyzer.parse_errors() {
                failures.push(format!(
                    "{}:{}:{}: {}",
                    path.display(),
                    error.line,
                    error.column,
                    error.message
                ));
            }
        }
    }

    assert!(checked > 0, "no public scenes to analyze");
    assert!(
        failures.is_empty(),
        "shipped content must parse cleanly:\n{}",
        failures.join("\n")
    );
}

#[test]
fn skill_templates_and_reference_scenes_analyze_cleanly() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let mut checked = 0usize;
    let mut failures = Vec::new();

    for rel in [
        ".agents/skills/animatix-scene/assets",
        "examples/reference",
        "examples/comparisons/manim",
        "examples/learn/custom-theme",
    ] {
        for entry in walkdir::WalkDir::new(repo_root.join(rel)) {
            let entry = entry.expect("walk directory");
            let path = entry.path();
            if !entry.file_type().is_file() || path.extension().is_none_or(|ext| ext != "amx") {
                continue;
            }
            let source = fs::read_to_string(path).expect("read amx source");
            let mut analyzer = Analyzer::new_with_path(&source, Some(path.to_path_buf()));
            analyzer.merge_import_symbols();
            let config = animatix_analyzer::LintConfig::from_source(&source);
            checked += 1;
            for d in analyzer.diagnostics_with_config(&config) {
                if matches!(
                    d.severity,
                    animatix_analyzer::DiagnosticSeverity::Error
                        | animatix_analyzer::DiagnosticSeverity::Warning
                ) {
                    failures.push(format!(
                        "{}:{}:{}: {:?} [{:?}] {}",
                        path.display(),
                        d.line + 1,
                        d.col + 1,
                        d.severity,
                        d.code,
                        d.message
                    ));
                }
            }
        }
    }

    assert!(checked >= 20, "expected >= 20 skill/reference scenes, got {checked}");
    assert!(
        failures.is_empty(),
        "skill templates and reference scenes must analyze without errors or warnings:\n{}",
        failures.join("\n")
    );
}
