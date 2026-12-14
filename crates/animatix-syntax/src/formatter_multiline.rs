//! Multiline break preservation for [`Formatter::format_source`](crate::formatter::Formatter::format_source).
//!
//! `format_core` serializes property lists, modifier blocks (`[...]`), call
//! arguments (`(...)`), and construct/config/collection braces (`{...}`) onto a
//! single line. When the original source intentionally broke any of those
//! constructs across lines, this pass re-introduces the line breaks with
//! canonical indentation before comments are reinserted.

use crate::formatter::{align_code_tokens, is_comment_token, leading_indent};
use crate::token::{Token, TokenKind};

/// A replacement of the horizontal whitespace between two adjacent tokens on
/// the same formatted line with a newline and canonical indentation.
struct BreakEdit {
    start: usize,
    end: usize,
    indent: String,
}

/// Re-introduce intentional multiline breaks from `source` into `formatted`.
///
/// Only horizontal gaps between adjacent code tokens on the same formatted line
/// are split, so the token sequence of `formatted` is unchanged and comment
/// reinsertion can align against it directly.
pub(crate) fn preserve_multiline_breaks(
    source: &str,
    source_tokens: &[Token],
    formatted: &str,
    indent_size: usize,
) -> String {
    let source_code: Vec<&Token> =
        source_tokens.iter().filter(|token| !is_comment_token(token)).collect();
    if source_code.is_empty() {
        return formatted.to_string();
    }

    let formatted_tokens = crate::token::tokenize(formatted);
    let formatted_code: Vec<&Token> =
        formatted_tokens.iter().filter(|token| !is_comment_token(token)).collect();
    if formatted_code.len() < 2 {
        return formatted.to_string();
    }

    let mapping = align_code_tokens(&source_code, &formatted_code);
    let mut fmt_to_src = vec![None; formatted_code.len()];
    for (src_idx, &fmt_idx) in mapping.iter().enumerate() {
        if fmt_idx < formatted_code.len() && fmt_to_src[fmt_idx].is_none() {
            fmt_to_src[fmt_idx] = Some(src_idx);
        }
    }

    let edits = collect_break_edits(
        source,
        &source_code,
        formatted,
        &formatted_code,
        &fmt_to_src,
        indent_size,
    );
    if edits.is_empty() {
        return formatted.to_string();
    }

    apply_break_edits(formatted, &edits)
}

fn collect_break_edits(
    source: &str,
    source_code: &[&Token],
    formatted: &str,
    formatted_code: &[&Token],
    fmt_to_src: &[Option<usize>],
    indent_size: usize,
) -> Vec<BreakEdit> {
    let mut edits = Vec::new();
    let mut base_indent = line_indent_at(formatted, formatted_code[0].span.start);
    let mut depth = 0usize;
    let mut top_level_cont = 0usize;

    for i in 0..formatted_code.len() - 1 {
        let left = formatted_code[i];
        let right = formatted_code[i + 1];

        if formatted[left.span.end..right.span.start].contains('\n') {
            base_indent = line_indent_at(formatted, right.span.start);
            depth = 0;
            top_level_cont = 0;
            continue;
        }

        if is_open_delim(&left.kind) {
            depth += 1;
        } else if is_close_delim(&left.kind) {
            depth = depth.saturating_sub(1);
        }

        let (Some(src_left_idx), Some(src_right_idx)) = (fmt_to_src[i], fmt_to_src[i + 1]) else {
            continue;
        };
        let src_left = source_code[src_left_idx];
        let src_right = source_code[src_right_idx];
        if src_left.span.end > src_right.span.start
            || !source[src_left.span.end..src_right.span.start].contains('\n')
        {
            continue;
        }

        if !should_preserve_break(&left.kind, &right.kind) {
            continue;
        }

        let break_depth = if is_close_delim(&right.kind) {
            depth.saturating_sub(1)
        } else {
            if depth == 0 {
                top_level_cont = 1;
            }
            depth
        };

        let extra = " ".repeat((top_level_cont + break_depth) * indent_size);
        edits.push(BreakEdit {
            start: left.span.end,
            end: right.span.start,
            indent: format!("{base_indent}{extra}"),
        });
    }

    edits
}

fn apply_break_edits(formatted: &str, edits: &[BreakEdit]) -> String {
    let extra: usize = edits.iter().map(|edit| 1 + edit.indent.len()).sum();
    let mut output = String::with_capacity(formatted.len() + extra);
    let mut cursor = 0usize;
    for edit in edits {
        output.push_str(&formatted[cursor..edit.start]);
        output.push('\n');
        output.push_str(&edit.indent);
        cursor = edit.end;
    }
    output.push_str(&formatted[cursor..]);
    output
}

fn line_indent_at(text: &str, position: usize) -> &str {
    let line_start = text[..position].rfind('\n').map(|idx| idx + 1).unwrap_or(0);
    leading_indent(text, line_start)
}

fn should_preserve_break(left: &TokenKind, right: &TokenKind) -> bool {
    if is_empty_delim_pair(left, right) {
        return false;
    }
    matches!(left, TokenKind::Comma) || is_open_delim(left) || is_close_delim(right)
}

fn is_open_delim(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace)
}

fn is_close_delim(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace)
}

fn is_empty_delim_pair(left: &TokenKind, right: &TokenKind) -> bool {
    matches!(
        (left, right),
        (TokenKind::LParen, TokenKind::RParen)
            | (TokenKind::LBracket, TokenKind::RBracket)
            | (TokenKind::LBrace, TokenKind::RBrace)
    )
}
