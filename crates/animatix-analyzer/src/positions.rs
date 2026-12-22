//! Position enrichment: declaration positions recorded by the parser, plus
//! the source range of a declaration for consumers that hold only a subject name.

use animatix_syntax::ast::{ByteSpan, Span};
use animatix_syntax::token::{LineIndex, Token, TokenKind};

use crate::Analyzer;
use crate::fixes;
use crate::symbol_table::SymbolTable;

/// Zero-copy view over precomputed line-start byte offsets in `source`.
///
/// Avoids cloning `Vec<usize>` or rescanning `source` on hot analyzer queries,
/// with an ASCII fast path where byte offset == char column == UTF-16 column.
#[derive(Clone, Copy)]
pub(crate) struct LineStartsRef<'a> {
    source: &'a str,
    line_starts: &'a [usize],
}

impl<'a> LineStartsRef<'a> {
    pub(crate) fn new(source: &'a str, line_starts: &'a [usize]) -> Self {
        Self {
            source,
            line_starts,
        }
    }

    pub(crate) fn source(self) -> &'a str {
        self.source
    }

    /// Convert a byte offset to a 0-based `(line, character_col)` pair.
    pub(crate) fn byte_to_line_col(self, byte: usize) -> (usize, usize) {
        let byte = self.source.floor_char_boundary(byte.min(self.source.len()));
        let line = self.line_starts.partition_point(|&start| start <= byte).saturating_sub(1);
        let start = self.line_starts.get(line).copied().unwrap_or(0);
        let slice = &self.source[start..byte];
        let col = if slice.is_ascii() {
            slice.len()
        } else {
            slice.chars().count()
        };
        (line, col)
    }

    /// Convert a byte offset to a 0-based `(line, utf16_col)` pair.
    pub(crate) fn byte_to_line_col_utf16(self, byte: usize) -> (usize, usize) {
        let byte = self.source.floor_char_boundary(byte.min(self.source.len()));
        let line = self.line_starts.partition_point(|&start| start <= byte).saturating_sub(1);
        let start = self.line_starts.get(line).copied().unwrap_or(0);
        let slice = &self.source[start..byte];
        let col = if slice.is_ascii() {
            slice.len()
        } else {
            slice.encode_utf16().count()
        };
        (line, col)
    }

    /// Convert a 0-based `(line, utf16_col)` position to a byte offset.
    pub(crate) fn line_col_to_byte_utf16(self, line: usize, col: usize) -> usize {
        let Some(start) = self.line_starts.get(line).copied() else {
            return self.source.len();
        };
        let line_end = self
            .line_starts
            .get(line + 1)
            .copied()
            .map(|next| next.saturating_sub(1))
            .unwrap_or(self.source.len());
        let line_slice = &self.source[start..line_end];
        if line_slice.is_ascii() {
            return start + col.min(line_slice.len());
        }
        let mut offset = start;
        let mut units = 0usize;
        for ch in line_slice.chars() {
            if units >= col {
                break;
            }
            units += ch.len_utf16();
            offset += ch.len_utf8();
        }
        offset
    }

    /// Convert a byte span to the AST's 1-based character-column [`Span`].
    pub(crate) fn span_from_byte_span(self, span: ByteSpan) -> Span {
        let (start_line, start_col) = self.byte_to_line_col(span.start);
        let (end_line, end_col) = self.byte_to_line_col(span.end);
        Span::new(start_line + 1, start_col + 1, end_line + 1, end_col + 1)
    }

    /// Convert a byte span to a 0-based character-column range.
    pub(crate) fn byte_range_to_line_col(self, span: ByteSpan) -> (usize, usize, usize, usize) {
        let (start_line, start_col) = self.byte_to_line_col(span.start);
        let (end_line, end_col) = self.byte_to_line_col(span.end);
        (start_line, start_col, end_line, end_col)
    }

    /// Convert a UTF-8 byte span to its zero-based LSP UTF-16 range.
    pub(crate) fn utf16_range(self, span: ByteSpan) -> (usize, usize, usize, usize) {
        let (start_line, start_col) = self.byte_to_line_col_utf16(span.start);
        let (end_line, end_col) = self.byte_to_line_col_utf16(span.end);
        (start_line, start_col, end_line, end_col)
    }
}

/// Recompute line-start byte offsets into an existing buffer, reusing capacity.
pub(crate) fn recompute_line_starts(line_starts: &mut Vec<usize>, source: &str) {
    line_starts.clear();
    line_starts.push(0);
    for (idx, b) in source.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(idx + 1);
        }
    }
}

/// Binary-search for the token whose byte span contains `byte`.
pub(crate) fn token_at_byte(tokens: &[Token], byte: usize) -> Option<&Token> {
    let idx = tokens.partition_point(|token| token.span.start <= byte).checked_sub(1)?;
    let token = &tokens[idx];
    (token.span.start <= byte && byte < token.span.end).then_some(token)
}

/// Binary-search for the first token whose `span.start == start`.
pub(crate) fn token_index_at_start(tokens: &[Token], start: usize) -> Option<usize> {
    let idx = tokens.partition_point(|token| token.span.start < start);
    tokens.get(idx).is_some_and(|token| token.span.start == start).then_some(idx)
}

impl Analyzer {
    /// Populate symbol table entries with declaration positions recorded by
    /// the parser, so declarations are distinguished from references.
    pub(super) fn enrich_positions(
        occurrences: &[animatix_syntax::occurrence::Occurrence],
        tokens: &[Token],
        index: LineStartsRef<'_>,
        table: &mut SymbolTable,
    ) {
        use animatix_syntax::occurrence::OccurrenceKind;

        for occ in occurrences {
            if !occ.declaration {
                continue;
            }
            // Span columns are character columns (the GUI's editor
            // coordinates), while the symbol-table `line`/`col` fields feed
            // LSP-facing queries and must count UTF-16 code units.
            let span = index.span_from_byte_span(occ.span);
            let (line, col) = index.byte_to_line_col_utf16(occ.span.start);
            let line = line + 1;
            let col = col + 1;
            match occ.kind {
                OccurrenceKind::Label | OccurrenceKind::Variable => {
                    if let Some(info) = table.labels.get_mut(&occ.name)
                        && info.line == 0
                        && info.col == 0
                    {
                        info.line = line;
                        info.col = col;
                        info.span = Some(span);
                    }
                },
                OccurrenceKind::Component => {
                    if let Some(info) = table.components.get_mut(&occ.name)
                        && info.line == 0
                        && info.col == 0
                    {
                        info.line = line;
                        info.col = col;
                        info.span = Some(span);
                    }
                },
                OccurrenceKind::Scene => {
                    if let Some(info) = table.scenes.get_mut(&occ.name)
                        && info.line == 0
                        && info.col == 0
                    {
                        info.line = line;
                        info.col = col;
                        info.span = Some(span);
                    }
                },
                _ => {},
            }
        }

        // Import spans come from the string literal path token, not an
        // identifier occurrence, so resolve them from the token stream.
        if !table.imports.is_empty() {
            for token in tokens {
                if let TokenKind::Str(path) | TokenKind::RawStr(path) = &token.kind {
                    let span = index.span_from_byte_span(token.span);
                    for info in &mut table.imports {
                        if &info.path == path && info.span.is_none() {
                            info.span = Some(span);
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Source range of the declaration of `name`, as 0-based
    /// `(line, col, end_line, end_col)`.
    ///
    /// Matches inline children too, so a diagnostic naming an actor inside a
    /// container still resolves. Build-layer diagnostics carry only a subject
    /// label; this is how a consumer gives them a position.
    pub fn declaration_range(&self, name: &str) -> Option<(usize, usize, usize, usize)> {
        let byte = fixes::first_declaration_byte(&self.occurrences, name)?;
        let end_byte = self
            .occurrences
            .iter()
            .find(|o| o.declaration && o.name == name && o.span.start == byte)
            .map(|o| o.span.end)
            .unwrap_or(byte);
        let index = LineStartsRef::new(&self.source, &self.line_starts);
        let start = index.byte_to_line_col(byte);
        let end = index.byte_to_line_col(end_byte);
        Some((start.0, start.1, end.0, end.1))
    }
}

/// Convert a UTF-8 byte span to its zero-based LSP range.
pub(crate) fn utf16_range_from_index(
    index: &LineIndex<'_>,
    span: ByteSpan,
) -> (usize, usize, usize, usize) {
    let (start_line, start_col) = index.byte_to_line_col_utf16(span.start);
    let (end_line, end_col) = index.byte_to_line_col_utf16(span.end);
    (start_line, start_col, end_line, end_col)
}
