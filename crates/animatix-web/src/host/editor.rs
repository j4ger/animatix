//! Static source diagnostics independent of resource preparation and rendering.

use std::path::{Path, PathBuf};

use animatix_analyzer::{Analyzer, DiagnosticSeverity};
use animatix_syntax::token::LineIndex;

use crate::dto::DiagnosticDto;

pub fn editor_diagnostics(source: &str, modules: &[(PathBuf, String)]) -> Vec<DiagnosticDto> {
    let mut analyzer = Analyzer::new(source);
    if !modules.is_empty() {
        let entry = Path::new(super::ENTRY_PATH);
        let resolved = super::resolve_supplied_modules(entry, source, modules);
        analyzer.merge_source_imports(entry, &resolved);
    }
    let index = LineIndex::new(source);
    analyzer
        .diagnostics()
        .into_iter()
        .map(|diagnostic| {
            let code = diagnostic.code.as_deref().unwrap_or_default();
            let start = index.line_col_to_byte(diagnostic.line, diagnostic.col);
            let end = index.line_col_to_byte(diagnostic.end_line, diagnostic.end_col);
            DiagnosticDto {
                severity: match diagnostic.severity {
                    DiagnosticSeverity::Error => "error",
                    DiagnosticSeverity::Warning => "warning",
                    DiagnosticSeverity::Info => "info",
                    DiagnosticSeverity::Hint => "hint",
                }
                .into(),
                phase: if code == animatix_syntax::diagnostics::PARSE_ERROR_CODE {
                    "parse"
                } else {
                    "build"
                },
                file: None,
                end_line: Some(diagnostic.end_line + 1),
                end_column: Some(diagnostic.end_col + 1),
                scene: None,
                previous_declaration: None,
                code: code.into(),
                message: diagnostic.message,
                localized: Vec::new(),
                subject: diagnostic.subject.as_deref().map(str::to_owned),
                line: Some(diagnostic.line + 1),
                column: Some(diagnostic.col + 1),
                span: (end > start
                    && source.is_char_boundary(start)
                    && source.is_char_boundary(end))
                .then_some([start, end]),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_imports_remain_available_after_a_broken_draft_line() {
        let modules = [(PathBuf::from("parts/colors.amx"), "pub let primary = 20\n".into())];
        let source =
            "import \"parts/colors.amx\"\n#0s\n@@@ garbage @@@\nbox: Rect, size: (primary, 10)\n";
        let unloaded = editor_diagnostics(source, &[]);
        assert!(unloaded.iter().any(|d| d.code == "unresolved-variable" && d.subject.as_deref() == Some("primary")), "{unloaded:?}");
        let loaded = editor_diagnostics(source, &modules);
        assert!(loaded.iter().any(|d| d.code == "parse-error"), "{loaded:?}");
        assert!(!loaded.iter().any(|d| d.subject.as_deref() == Some("primary")), "{loaded:?}");
    }

    #[test]
    fn studio_corpus_reports_unknown_callable_after_parse_error() {
        let source = include_str!(
            "../../../animatix-analyzer/tests/broken_corpus/15_recovery_downstream.amx"
        );
        let diagnostics = editor_diagnostics(source, &[]);
        assert!(diagnostics.iter().any(|d| d.code == "parse-error" && d.line == Some(5)));
        assert!(diagnostics.iter().any(|d| d.code == "unknown-callable" && d.line == Some(8)));
    }
}
