use animatix_syntax::diagnostics::{
    Diagnostic, DiagnosticCode, DiagnosticPhase, format_diagnostic, format_diagnostic_with_source,
};
use clap::ValueEnum;

/// Output format for diagnostic reporting.
#[derive(Clone, Copy, ValueEnum, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    /// Human-readable text output
    Text,
    /// Structured JSON output
    Json,
}

/// Report module-load failures through the same stdout schema as semantic
/// diagnostics. Entry source text turns parse spans into full ranges.
pub fn module_error_diagnostics(
    err: &animatix_syntax::module::ModuleError,
    source: &str,
) -> Vec<Diagnostic> {
    use animatix_syntax::module::ModuleError;

    match err {
        ModuleError::ParseErrors(errors) => errors
            .iter()
            .map(|error| {
                let diagnostic = error.to_diagnostic();
                // A complete range requires the source alongside the byte span.
                let span = error.span.clone();
                let end = animatix_syntax::ast::Span::from_range(source, span);
                diagnostic.with_end_location(end.end_line, end.end_col)
            })
            .collect(),
        other => vec![Diagnostic::error(
            DiagnosticCode::ParseError,
            DiagnosticPhase::Parse,
            other.to_string(),
        )],
    }
}

/// Report one file and exit with status 1 on errors. JSON combines build and
/// semantic diagnostics in one stdout report.
pub fn emit_check_report(
    file_label: &str,
    source: &str,
    diagnostics: Vec<Diagnostic>,
    semantic: Vec<animatix_analyzer::Diagnostic>,
    format: &OutputFormat,
) {
    let has_error =
        diagnostics.iter().any(|d| d.is_error()) || semantic.iter().any(|d| d.is_error());

    match format {
        OutputFormat::Json => {
            if diagnostics.is_empty() && semantic.is_empty() {
                println!(r#"{{"passed":true}}"#);
            } else {
                // Keep JSON passed and the exit status in sync: warnings pass.
                let errors: Vec<serde_json::Value> = diagnostics
                    .iter()
                    .map(diagnostic_to_json)
                    .chain(semantic.iter().map(semantic_diagnostic_to_json))
                    .collect();
                let report = serde_json::json!({
                    "passed": !has_error,
                    "errors": errors,
                });
                println!("{report}");
            }
        },
        OutputFormat::Text => {
            if diagnostics.is_empty() && semantic.is_empty() {
                println!("{file_label}: OK (no diagnostics)");
            } else {
                for diag in &diagnostics {
                    let formatted = if diag
                        .location
                        .path
                        .as_deref()
                        .is_some_and(|path| path != std::path::Path::new(file_label))
                    {
                        format_diagnostic(diag)
                    } else {
                        format_diagnostic_with_source(diag, source)
                    };
                    println!("{formatted}");
                }
                let (shown, folded) = fold_hints(&semantic);
                for diag in shown {
                    println!("{}:{}", file_label, diag);
                }
                if folded > 0 {
                    println!("{file_label}: {folded} hint(s) folded — --format json lists them");
                }
            }
        },
    }

    if has_error {
        std::process::exit(1);
    }
}

/// Fold low-priority hints (e.g. an unreferenced actor still renders) from
/// text reports. Keep their count and leave JSON complete.
pub fn fold_hints(
    diagnostics: &[animatix_analyzer::Diagnostic],
) -> (Vec<&animatix_analyzer::Diagnostic>, usize) {
    let shown: Vec<&animatix_analyzer::Diagnostic> = diagnostics
        .iter()
        .filter(|d| d.severity != animatix_analyzer::DiagnosticSeverity::Hint)
        .collect();
    (shown.clone(), diagnostics.len() - shown.len())
}

/// Resolve actor declarations for spanless track-table diagnostics, such as
/// `never-revealed`.
pub fn resolve_build_diagnostic_positions(
    diagnostics: &mut [Diagnostic],
    analyzer: &animatix_analyzer::Analyzer,
) {
    for diagnostic in diagnostics.iter_mut() {
        if diagnostic.location.line.is_some() {
            continue;
        }
        let Some(label) = build_diagnostic_actor(diagnostic) else {
            continue;
        };
        let Some((line, col, end_line, end_col)) = analyzer.declaration_range(label.as_ref())
        else {
            continue;
        };
        // Diagnostics are 1-based on this side; the analyzer reports 0-based.
        diagnostic.location.line = Some(line + 1);
        diagnostic.location.column = Some(col + 1);
        diagnostic.location.end_line = Some(end_line + 1);
        diagnostic.location.end_col = Some(end_col + 1);
    }
}

/// Actor label for build diagnostics. Older producers still encode it
/// in the canonical message.
pub(crate) fn build_diagnostic_actor(diagnostic: &Diagnostic) -> Option<std::borrow::Cow<'_, str>> {
    if diagnostic.presentation.as_ref().is_some_and(|message| message.actor_subject()) {
        return diagnostic.location.subject.as_deref().map(std::borrow::Cow::Borrowed);
    }
    backticked_label(&diagnostic.message).map(std::borrow::Cow::Owned)
}

/// Extract the first `` `label` `` from a diagnostic message.
pub fn backticked_label(message: &str) -> Option<String> {
    let start = message.find('`')? + 1;
    let rest = &message[start..];
    let end = rest.find('`')?;
    let label = &rest[..end];
    (!label.is_empty() && !label.contains(' ')).then(|| label.to_string())
}

/// Shared diagnostic JSON schema; `phase` distinguishes build and analyzer.
pub fn diagnostic_to_json(d: &Diagnostic) -> serde_json::Value {
    let mut value = serde_json::json!({
        "line": d.location.line,
        "col": d.location.column,
        "end_line": d.location.end_line,
        "end_col": d.location.end_col,
        "message": d.message,
        "code": d.code.to_string(),
        "severity": d.severity.to_string(),
        "phase": d.phase.to_string(),
    });
    if let Some(path) = &d.location.path {
        value["file"] = serde_json::json!(path);
    }
    if let Some(scene) = &d.scene {
        value["scene"] = serde_json::json!(scene);
    }
    if let Some(previous) = &d.previous_declaration {
        value["previous_declaration"] = serde_json::json!({
            "file": previous.path,
            "line": previous.line,
            "col": previous.column,
            "end_line": previous.end_line,
            "end_col": previous.end_col,
        });
    }
    value
}

/// Semantic diagnostics use the same keys as [`diagnostic_to_json`].
pub fn semantic_diagnostic_to_json(d: &animatix_analyzer::Diagnostic) -> serde_json::Value {
    serde_json::json!({
        "line": d.line,
        "col": d.col,
        "end_line": d.end_line,
        "end_col": d.end_col,
        "message": d.message,
        "code": d.code.as_deref(),
        "severity": format!("{:?}", d.severity).to_lowercase(),
        "phase": "build",
    })
}
