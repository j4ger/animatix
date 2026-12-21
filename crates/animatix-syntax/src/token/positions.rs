use super::*;

/// Convert a 0-based line/character-column position to a byte offset in
/// `source`.
///
/// Columns count Unicode scalar values, which is what editor widgets and the
/// GUI use. LSP positions count UTF-16 code units instead; use
/// [`line_col_to_byte_utf16`] at that boundary.
pub fn line_col_to_byte(source: &str, line: usize, col: usize) -> usize {
    let mut current_line = 0usize;
    let mut current_col = 0usize;
    let mut byte_offset = 0usize;
    for ch in source.chars() {
        if current_line == line && current_col >= col {
            return byte_offset;
        }
        if ch == '\n' {
            current_line += 1;
            current_col = 0;
        } else {
            current_col += 1;
        }
        byte_offset += ch.len_utf8();
    }
    source.len()
}

/// Convert a 0-based line/UTF-16-column position to a byte offset in `source`.
///
/// LSP `Position::character` counts UTF-16 code units, so a non-BMP character
/// (for example an emoji) contributes two columns even though it is one
/// Unicode scalar value. A column that falls inside a surrogate pair resolves
/// to the byte offset after that character.
pub fn line_col_to_byte_utf16(source: &str, line: usize, col: usize) -> usize {
    // Delegate so the free function and [`LineIndex`] cannot drift on
    // surrogate pairs or out-of-range columns.
    LineIndex::new(source).line_col_to_byte_utf16(line, col)
}

/// Convert a byte offset to a 0-based (line, character-column) pair.
pub fn byte_to_line_col(source: &str, byte: usize) -> (usize, usize) {
    let mut line = 0usize;
    let mut col = 0usize;
    for (i, ch) in source.char_indices() {
        if i >= byte {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Return the token whose byte range contains `byte`, if any.
pub fn token_at_byte(tokens: &[Token], byte: usize) -> Option<&Token> {
    tokens.iter().find(|t| t.span.start <= byte && byte < t.span.end)
}

/// Precomputed line starts for fast byte/position conversion.
pub struct LineIndex<'a> {
    source: &'a str,
    line_starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    /// Compute line-start byte offsets for `source`.
    pub fn compute_line_starts(source: &str) -> Vec<usize> {
        let mut line_starts = vec![0usize];
        for (idx, b) in source.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        line_starts
    }

    /// Build a line index for `source`.
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            line_starts: Self::compute_line_starts(source),
        }
    }

    /// Build a line index from previously computed `line_starts`.
    pub fn from_line_starts(source: &'a str, line_starts: Vec<usize>) -> Self {
        Self {
            source,
            line_starts,
        }
    }

    /// Return the precomputed line-start byte offsets.
    pub fn line_starts(&self) -> &[usize] {
        &self.line_starts
    }

    /// Convert a 0-based (line, character-column) position to a byte offset.
    ///
    /// Columns count Unicode scalar values; use
    /// [`LineIndex::line_col_to_byte_utf16`] for LSP positions.
    pub fn line_col_to_byte(&self, line: usize, col: usize) -> usize {
        let Some(start) = self.line_starts.get(line).copied() else {
            return self.source.len();
        };
        let mut offset = start;
        for _ in 0..col {
            let Some(ch) = self.source[offset..].chars().next() else {
                break;
            };
            if ch == '\n' {
                break;
            }
            offset += ch.len_utf8();
        }
        offset
    }

    /// Convert a 0-based (line, UTF-16 column) position to a byte offset.
    ///
    /// LSP positions count UTF-16 code units, so non-BMP characters use two
    /// columns. A column inside a surrogate pair resolves to the byte offset
    /// after that character.
    pub fn line_col_to_byte_utf16(&self, line: usize, col: usize) -> usize {
        let Some(start) = self.line_starts.get(line).copied() else {
            return self.source.len();
        };
        let mut offset = start;
        let mut units = 0usize;
        for ch in self.source[start..].chars() {
            if ch == '\n' || units >= col {
                break;
            }
            units += ch.len_utf16();
            offset += ch.len_utf8();
        }
        offset
    }

    /// Convert a byte offset to a 0-based (line, character-column) pair.
    pub fn byte_to_line_col(&self, byte: usize) -> (usize, usize) {
        let byte = self.source.floor_char_boundary(byte.min(self.source.len()));
        let line = self.line_starts.partition_point(|&start| start <= byte).saturating_sub(1);
        let start = self.line_starts.get(line).copied().unwrap_or(0);
        let col = self.source[start..byte].chars().count();
        (line, col)
    }

    /// Convert a byte offset to a 0-based (line, UTF-16 column) pair.
    ///
    /// LSP positions use UTF-16 code units, so this variant is used at the LSP
    /// boundary rather than the char-counting [`LineIndex::byte_to_line_col`].
    pub fn byte_to_line_col_utf16(&self, byte: usize) -> (usize, usize) {
        let byte = self.source.floor_char_boundary(byte.min(self.source.len()));
        let line = self.line_starts.partition_point(|&start| start <= byte).saturating_sub(1);
        let start = self.line_starts.get(line).copied().unwrap_or(0);
        let col = self.source[start..byte].encode_utf16().count();
        (line, col)
    }
}

#[cfg(test)]
mod line_index_utf8_tests {
    use super::LineIndex;

    #[test]
    fn line_index_snaps_mid_utf8_byte_offsets_without_panicking() {
        let source = "a开b
😀c";
        let index = LineIndex::new(source);
        // '开' occupies bytes 1..4; mid-char offsets 2 and 3 snap to byte 1 (col 1).
        assert_eq!(index.byte_to_line_col(2), (0, 1));
        assert_eq!(index.byte_to_line_col_utf16(3), (0, 1));
        // '😀' occupies bytes 6..10 on line 1; mid-char offset 8 snaps to byte 6 (col 0).
        assert_eq!(index.byte_to_line_col(8), (1, 0));
        assert_eq!(index.byte_to_line_col_utf16(8), (1, 0));
    }
}
