//! Zero-regex, state-machine syntax highlighter for `Code` blocks.

use super::languages::{
    LangKind, backtick_quote_spec, highlight_diff_line, lex_language_token, parse_language,
};
use super::palette::HighlightRole;

/// Highlight `code` line by line for `language`.
///
/// Returns `None` when `language` is empty or unrecognized so callers can log
/// a warning and fall back to plain un-highlighted spans.
pub fn highlight_code_lines(
    code: &str,
    language: &str,
) -> Option<Vec<Vec<(String, HighlightRole)>>> {
    let kind = parse_language(language)?;
    let mut state = LexerState::Normal;
    let lines = code
        .split('\n')
        .map(|line| highlight_single_line(line, kind, &mut state))
        .collect();
    Some(lines)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LexerState {
    Normal,
    BlockComment {
        depth: usize,
        nested: bool,
    },
    RawString {
        hashes: usize,
    },
    BacktickString,
    TripleString {
        quote: u8,
        allow_escapes: bool,
        interp: bool,
    },
    HtmlComment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InterpMode {
    None,
    DollarBrace,
    ShellDouble,
    RustFormat,
    PythonFormat,
    RubyHashBrace,
    SwiftParen,
}

#[derive(Clone, Copy)]
pub(super) struct QuoteSpec {
    pub quote: u8,
    pub allow_escapes: bool,
    pub interp: InterpMode,
    pub multiline: bool,
}

impl QuoteSpec {
    pub(super) const fn new(
        quote: u8,
        allow_escapes: bool,
        interp: InterpMode,
        multiline: bool,
    ) -> Self {
        Self {
            quote,
            allow_escapes,
            interp,
            multiline,
        }
    }

    pub(super) const fn simple(quote: u8, allow_escapes: bool) -> Self {
        Self::new(quote, allow_escapes, InterpMode::None, false)
    }
}

pub(super) struct LineBuilder {
    pub spans: Vec<(String, HighlightRole)>,
}

impl LineBuilder {
    fn new() -> Self {
        Self { spans: Vec::new() }
    }

    pub(super) fn push(&mut self, text: &str, role: HighlightRole) {
        if text.is_empty() {
            return;
        }
        if let Some((last_text, last_role)) = self.spans.last_mut()
            && *last_role == role
        {
            last_text.push_str(text);
            return;
        }
        self.spans.push((text.to_string(), role));
    }

    pub(super) fn emit(
        &mut self,
        line: &str,
        start: usize,
        end: usize,
        role: HighlightRole,
    ) -> usize {
        self.push(&line[start..end], role);
        end
    }
}

fn highlight_single_line(
    line: &str,
    kind: LangKind,
    state: &mut LexerState,
) -> Vec<(String, HighlightRole)> {
    if kind == LangKind::Diff {
        return highlight_diff_line(line);
    }
    let mut out = LineBuilder::new();
    let mut i = resume_multiline_state(line, kind, state, &mut out);
    while i < line.len() {
        i = lex_language_token(line, i, kind, state, &mut out);
    }
    out.spans
}

fn resume_multiline_state(
    line: &str,
    kind: LangKind,
    state: &mut LexerState,
    out: &mut LineBuilder,
) -> usize {
    let (ni, next_state) = match *state {
        LexerState::Normal => return 0,
        LexerState::BlockComment { depth, nested } => {
            scan_block_comment(line, 0, depth, nested, out)
        },
        LexerState::RawString { hashes } => scan_raw_string_body(line, 0, hashes, out),
        LexerState::BacktickString => {
            scan_quoted_string(line, 0, 0, backtick_quote_spec(kind), HighlightRole::String, out)
        },
        LexerState::TripleString {
            quote,
            allow_escapes,
            interp,
        } => scan_triple_string_body(line, 0, quote, allow_escapes, interp, out),
        LexerState::HtmlComment => scan_html_comment(line, 0, out),
    };
    *state = next_state;
    ni
}

// ── Shared scanning helpers ──────────────────────────────────────────────────

pub(super) fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

pub(super) fn next_char_end(s: &str, i: usize) -> usize {
    if i >= s.len() {
        s.len()
    } else if s.as_bytes()[i] < 0x80 {
        i + 1
    } else {
        i + s[i..].chars().next().map_or(1, char::len_utf8)
    }
}

pub(super) fn scan_ident(s: &str, start: usize) -> usize {
    let bytes = s.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    i
}

pub(super) fn scan_dashed_ident(bytes: &[u8], mut i: usize, allow_colon: bool) -> usize {
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric()
            || matches!(bytes[i], b'-' | b'_')
            || (allow_colon && bytes[i] == b':'))
    {
        i += 1;
    }
    i
}

pub(super) fn skip_hspace(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

fn skip_generic_args(bytes: &[u8], start: usize) -> usize {
    let mut i = if bytes[start..].starts_with(b"::<") {
        start + 2
    } else if bytes.get(start) == Some(&b'<') {
        start
    } else {
        return start;
    };
    let mut depth = 1usize;
    i += 1;
    while i < bytes.len() {
        match bytes[i] {
            b'<' => depth += 1,
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return skip_hspace(bytes, i + 1);
                }
            },
            b'&' if bytes.get(i + 1) != Some(&b'&') => {},
            b if b.is_ascii_alphanumeric() || b"_:, \t'()[]".contains(&b) => {},
            _ => return start,
        }
        i += 1;
    }
    start
}

pub(super) fn is_call_ahead(bytes: &[u8], after_ident: usize, allow_bang: bool) -> bool {
    let k = skip_generic_args(bytes, skip_hspace(bytes, after_ident));
    k < bytes.len()
        && (bytes[k] == b'('
            || (allow_bang
                && bytes[k] == b'!'
                && matches!(bytes.get(k + 1), Some(b'(' | b'[' | b'{'))))
}

pub(super) fn can_start_dot_number(bytes: &[u8], i: usize) -> bool {
    bytes[i] == b'.'
        && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
        && (i == 0
            || !matches!(
                bytes[i - 1],
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' | b')' | b']'
            ))
}

fn scan_digits_with(bytes: &[u8], mut i: usize, pred: fn(&u8) -> bool) -> usize {
    while i < bytes.len() && (pred(&bytes[i]) || bytes[i] == b'_') {
        i += 1;
    }
    i
}

pub(super) fn scan_number(
    line: &str,
    start: usize,
    allow_suffix: bool,
    allow_percent: bool,
) -> usize {
    let bytes = line.as_bytes();
    let mut i = start;
    if bytes[i] == b'0' && matches!(bytes.get(i + 1), Some(b'x' | b'X' | b'b' | b'B' | b'o' | b'O'))
    {
        let pred: fn(&u8) -> bool = match bytes[i + 1].to_ascii_lowercase() {
            b'x' => u8::is_ascii_hexdigit,
            b'b' => |b| matches!(b, b'0' | b'1'),
            _ => |b| matches!(b, b'0'..=b'7'),
        };
        i = scan_digits_with(bytes, i + 2, pred);
    } else {
        i = scan_digits_with(bytes, i + usize::from(bytes[i] == b'.'), u8::is_ascii_digit);
        if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            i = scan_digits_with(bytes, i + 1, u8::is_ascii_digit);
        }
        if matches!(bytes.get(i), Some(b'e' | b'E')) {
            let exp = i + 1 + usize::from(matches!(bytes.get(i + 1), Some(b'+' | b'-')));
            if bytes.get(exp).is_some_and(u8::is_ascii_digit) {
                i = scan_digits_with(bytes, exp, u8::is_ascii_digit);
            }
        }
    }
    if allow_percent && bytes.get(i) == Some(&b'%') {
        return i + 1;
    }
    if allow_suffix && bytes.get(i).copied().is_some_and(is_ident_start) {
        return scan_ident(line, i);
    }
    i
}

pub(super) fn scan_escape(line: &str, backslash: usize) -> usize {
    let bytes = line.as_bytes();
    let next = backslash + 1;
    if next >= bytes.len() {
        return bytes.len();
    }
    match bytes[next] {
        b'x' if bytes.get(next + 1).is_some_and(u8::is_ascii_hexdigit)
            && bytes.get(next + 2).is_some_and(u8::is_ascii_hexdigit) =>
        {
            next + 3
        },
        b'u' if bytes.get(next + 1) == Some(&b'{') => {
            let mut k = next + 2;
            while k < bytes.len() && bytes[k].is_ascii_hexdigit() {
                k += 1;
            }
            if bytes.get(k) == Some(&b'}') {
                k + 1
            } else {
                next + 1
            }
        },
        b'u' => (next + 1..bytes.len().min(next + 5))
            .take_while(|&k| bytes[k].is_ascii_hexdigit())
            .last()
            .map_or(next + 1, |k| k + 1),
        _ => next_char_end(line, next),
    }
}

pub(super) fn find_balanced_delimiter(
    line: &str,
    open: usize,
    open_ch: u8,
    close_ch: u8,
) -> Option<usize> {
    let bytes = line.as_bytes();
    let (mut depth, mut i, mut quote) = (1usize, open + 1, None);
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i = next_char_end(line, i + 1);
                continue;
            }
            if b == q {
                quote = None;
            }
        } else if matches!(b, b'"' | b'\'') {
            quote = Some(b);
        } else if b == open_ch {
            depth += 1;
        } else if b == close_ch {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i = next_char_end(line, i);
    }
    None
}

fn rust_format_placeholder(line: &str, open_brace: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = open_brace + 1;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.')) {
        i += 1;
    }
    if bytes.get(i) == Some(&b'}') {
        return Some(i);
    }
    if bytes.get(i) == Some(&b':') {
        i += 1;
        while i < bytes.len() {
            match bytes[i] {
                b'}' => return Some(i),
                b'"' | b'\\' | b'{' | b'\n' => return None,
                _ => i = next_char_end(line, i),
            }
        }
    }
    None
}

pub(super) fn start_block_comment(
    line: &str,
    i: usize,
    nested: bool,
    state: &mut LexerState,
    out: &mut LineBuilder,
) -> usize {
    out.push("/*", HighlightRole::Comment);
    let (ni, ns) = scan_block_comment(line, i + 2, 1, nested, out);
    *state = ns;
    ni
}

fn scan_block_comment(
    line: &str,
    start: usize,
    mut depth: usize,
    nested: bool,
    out: &mut LineBuilder,
) -> (usize, LexerState) {
    let bytes = line.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        if nested && bytes[i..].starts_with(b"/*") {
            depth += 1;
            i += 2;
        } else if bytes[i..].starts_with(b"*/") {
            depth = depth.saturating_sub(1);
            i += 2;
            if depth == 0 {
                return (out.emit(line, start, i, HighlightRole::Comment), LexerState::Normal);
            }
        } else {
            i = next_char_end(line, i);
        }
    }
    out.push(&line[start..], HighlightRole::Comment);
    (line.len(), LexerState::BlockComment { depth, nested })
}

pub(super) fn scan_raw_string_body(
    line: &str,
    start: usize,
    hashes: usize,
    out: &mut LineBuilder,
) -> (usize, LexerState) {
    let bytes = line.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'"'
            && bytes[i + 1..].iter().take(hashes).filter(|b| **b == b'#').count() == hashes
        {
            return (
                out.emit(line, start, i + 1 + hashes, HighlightRole::String),
                LexerState::Normal,
            );
        }
        i = next_char_end(line, i);
    }
    out.push(&line[start..], HighlightRole::String);
    (line.len(), LexerState::RawString { hashes })
}

pub(super) fn scan_quoted_string(
    line: &str,
    start: usize,
    open_len: usize,
    spec: QuoteSpec,
    base_role: HighlightRole,
    out: &mut LineBuilder,
) -> (usize, LexerState) {
    let bytes = line.as_bytes();
    let (mut i, mut seg) = (start + open_len, start);
    while i < bytes.len() {
        if bytes[i] == spec.quote {
            return (out.emit(line, seg, i + 1, base_role), LexerState::Normal);
        }
        if spec.allow_escapes && bytes[i] == b'\\' {
            if spec.interp == InterpMode::SwiftParen
                && bytes.get(i + 1) == Some(&b'(')
                && let Some(close) = find_balanced_delimiter(line, i + 1, b'(', b')')
            {
                out.push(&line[seg..i], base_role);
                seg = out.emit(line, i, close + 1, HighlightRole::Interpolation);
                i = seg;
                continue;
            }
            out.push(&line[seg..i], base_role);
            seg = out.emit(line, i, scan_escape(line, i), HighlightRole::Escape);
            i = seg;
            continue;
        }
        if let Some((next_i, role)) = try_string_interp(line, i, spec.interp) {
            out.push(&line[seg..i], base_role);
            seg = out.emit(line, i, next_i, role);
            i = seg;
            continue;
        }
        i = next_char_end(line, i);
    }
    out.push(&line[seg..], base_role);
    let next_state = if spec.multiline {
        LexerState::BacktickString
    } else {
        LexerState::Normal
    };
    (line.len(), next_state)
}

pub(super) fn scan_triple_string_body(
    line: &str,
    start: usize,
    quote: u8,
    allow_escapes: bool,
    interp: bool,
    out: &mut LineBuilder,
) -> (usize, LexerState) {
    let bytes = line.as_bytes();
    let (mut i, mut seg) = (start, start);
    while i < bytes.len() {
        if bytes[i] == quote && bytes.get(i + 1) == Some(&quote) && bytes.get(i + 2) == Some(&quote)
        {
            return (out.emit(line, seg, i + 3, HighlightRole::String), LexerState::Normal);
        }
        if bytes[i] == b'\\' {
            if allow_escapes {
                out.push(&line[seg..i], HighlightRole::String);
                seg = out.emit(line, i, scan_escape(line, i), HighlightRole::Escape);
                i = seg;
            } else {
                i = next_char_end(line, i + 1);
            }
            continue;
        }
        if interp && let Some((ni, role)) = try_string_interp(line, i, InterpMode::PythonFormat) {
            out.push(&line[seg..i], HighlightRole::String);
            seg = out.emit(line, i, ni, role);
            i = seg;
            continue;
        }
        i = next_char_end(line, i);
    }
    out.push(&line[seg..], HighlightRole::String);
    (
        line.len(),
        LexerState::TripleString {
            quote,
            allow_escapes,
            interp,
        },
    )
}

fn try_string_interp(line: &str, i: usize, mode: InterpMode) -> Option<(usize, HighlightRole)> {
    let bytes = line.as_bytes();
    match mode {
        InterpMode::DollarBrace | InterpMode::ShellDouble if bytes[i..].starts_with(b"${") => {
            find_balanced_delimiter(line, i + 1, b'{', b'}')
                .map(|c| (c + 1, HighlightRole::Interpolation))
        },
        InterpMode::ShellDouble if bytes[i] == b'$' => {
            scan_shell_dollar(line, i).map(|end| (end, HighlightRole::Interpolation))
        },
        InterpMode::RubyHashBrace if bytes[i..].starts_with(b"#{") => {
            find_balanced_delimiter(line, i + 1, b'{', b'}')
                .map(|c| (c + 1, HighlightRole::Interpolation))
        },
        InterpMode::PythonFormat | InterpMode::RustFormat
            if bytes[i..].starts_with(b"{{") || bytes[i..].starts_with(b"}}") =>
        {
            Some((i + 2, HighlightRole::Escape))
        },
        InterpMode::PythonFormat if bytes[i] == b'{' => {
            find_balanced_delimiter(line, i, b'{', b'}')
                .map(|c| (c + 1, HighlightRole::Interpolation))
        },
        InterpMode::RustFormat if bytes[i] == b'{' => {
            rust_format_placeholder(line, i).map(|c| (c + 1, HighlightRole::Interpolation))
        },
        _ => None,
    }
}

pub(super) fn scan_shell_dollar(line: &str, dollar: usize) -> Option<usize> {
    let next = line.as_bytes().get(dollar + 1).copied()?;
    if is_ident_start(next) {
        Some(scan_ident(line, dollar + 1))
    } else if next.is_ascii_digit() || b"?@*#$!".contains(&next) {
        Some(dollar + 2)
    } else {
        None
    }
}

pub(super) fn scan_html_comment(
    line: &str,
    start: usize,
    out: &mut LineBuilder,
) -> (usize, LexerState) {
    if let Some(off) = line[start..].find("-->") {
        (
            out.emit(line, start, start + off + 3, HighlightRole::Comment),
            LexerState::Normal,
        )
    } else {
        out.push(&line[start..], HighlightRole::Comment);
        (line.len(), LexerState::HtmlComment)
    }
}
