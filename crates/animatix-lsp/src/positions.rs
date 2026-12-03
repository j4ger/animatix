//! Position conversions shared by LSP response handlers.

use animatix_analyzer::Diagnostic as AnalyzerDiagnostic;
use animatix_syntax::token::LineIndex;
use tower_lsp::lsp_types::{Position, Range};

/// Convert an analyzer diagnostic's character-column range to LSP UTF-16 positions.
pub(crate) fn diagnostic_range(index: &LineIndex<'_>, diagnostic: &AnalyzerDiagnostic) -> Range {
    let start_byte = index.line_col_to_byte(diagnostic.line, diagnostic.col);
    let end_byte = index.line_col_to_byte(diagnostic.end_line, diagnostic.end_col);
    byte_range(index, start_byte, end_byte)
}

pub(crate) fn byte_range(index: &LineIndex<'_>, start_byte: usize, end_byte: usize) -> Range {
    let (start_line, start_col) = index.byte_to_line_col_utf16(start_byte);
    let (end_line, end_col) = index.byte_to_line_col_utf16(end_byte);
    Range::new(
        Position::new(start_line as u32, start_col as u32),
        Position::new(end_line as u32, end_col as u32),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix_analyzer::DiagnosticSeverity;

    fn diagnostic(col: usize, end_col: usize) -> AnalyzerDiagnostic {
        AnalyzerDiagnostic {
            severity: DiagnosticSeverity::Warning,
            line: 0,
            col,
            end_line: 0,
            end_col,
            message: String::new(),
            code: None,
            subject: None,
        }
    }

    #[test]
    fn emoji_columns_convert_to_utf16_and_keep_zero_width_ranges() {
        let source = "😀x";
        let index = LineIndex::new(source);

        assert_eq!(
            diagnostic_range(&index, &diagnostic(1, 2)),
            Range::new(Position::new(0, 2), Position::new(0, 3))
        );
        assert_eq!(
            diagnostic_range(&index, &diagnostic(1, 1)),
            Range::new(Position::new(0, 2), Position::new(0, 2))
        );
    }
}
