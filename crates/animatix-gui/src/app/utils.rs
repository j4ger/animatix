pub mod text;

#[cfg(test)]
use animatix_syntax::diagnostics::diagnostics_summary_by_phase;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
#[cfg(test)]
use egui::Color32;

#[cfg(test)]
use crate::app::design_tokens::semantic::status::{DIAGNOSTIC_ERROR, DIAGNOSTIC_WARNING};

#[cfg(test)]
pub(super) fn diagnostics_summary_color(diagnostics: &[Diagnostic]) -> Color32 {
    if diagnostics.iter().any(|diagnostic| {
        diagnostic.severity == animatix_syntax::diagnostics::DiagnosticSeverity::Error
    }) {
        DIAGNOSTIC_ERROR
    } else {
        DIAGNOSTIC_WARNING
    }
}

pub(super) fn has_source_load_failure(diagnostics: &[Diagnostic]) -> bool {
    diagnostics.iter().any(|diagnostic| {
        diagnostic.phase == DiagnosticPhase::Parse
            && diagnostic.severity == animatix_syntax::diagnostics::DiagnosticSeverity::Error
            && (diagnostic.code == DiagnosticCode::SourceLoadFailure
                || diagnostic.code == DiagnosticCode::ParseError)
    })
}

#[cfg(test)]
pub(super) fn primary_diagnostic_phase(diagnostics: &[Diagnostic]) -> Option<DiagnosticPhase> {
    let summaries = diagnostics_summary_by_phase(diagnostics);

    summaries
        .iter()
        .find(|summary| summary.errors > 0)
        .or_else(|| summaries.first())
        .map(|summary| summary.phase)
}

/// Return a banner message for the first diagnostic.
///
/// Priority:
/// 1. First error message (any phase) — actual diagnostic text, truncated.
/// 2. First warning message (any phase) — actual diagnostic text, truncated.
/// 3. Static phase description as a last resort.
#[cfg(test)]
pub(super) fn diagnostics_banner_message(
    diagnostics: &[Diagnostic],
    language: crate::app::i18n::Language,
) -> Option<String> {
    if diagnostics.is_empty() {
        return None;
    }

    // Show the first error or warning message directly, regardless of phase.
    let first_message = diagnostics
        .iter()
        .find(|d| d.severity == animatix_syntax::diagnostics::DiagnosticSeverity::Error)
        .or_else(|| diagnostics.first());

    if let Some(err) = first_message {
        let msg = crate::app::components::diagnostics::diagnostic_message(language, err);
        let first_line = msg.lines().next().unwrap_or(&msg);
        if let Some((end, _)) = first_line.char_indices().nth(80) {
            return Some(format!("{}...", &first_line[..end]));
        }
        return Some(first_line.to_string());
    }

    None
}
