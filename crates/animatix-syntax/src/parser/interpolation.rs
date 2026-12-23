//! String interpolation lowering for double-quoted `.amx` string literals.
//!
//! Regular double-quoted strings (`"..."`) support `{expr}` and `{expr:spec}`
//! interpolation as well as `{{`/`}}` literal brace escapes, lowering to
//! `format(template, arg1, ...)` calls when one or more interpolations appear.
//! Single-quoted (`'...'`) and raw (`r"..."`, `r#"..."#`) strings arrive as
//! [`TokenKind::RawStr`](crate::token::TokenKind::RawStr) and bypass this pass.

use std::cell::RefCell;
use std::rc::Rc;

use chumsky::prelude::*;

use crate::ast::{CallArgument, Expr};

use super::token_parser;

enum Piece<'a> {
    Literal(&'a str),
    LiteralChar(char),
    Interp { expr: Expr, spec: Option<&'a str> },
}

/// Lower a double-quoted string payload to either `Expr::Str` or a `format(...)` call.
pub(crate) fn lower_interpolated_string(raw: &str) -> Expr {
    if !raw.contains('{') && !raw.contains('}') {
        return Expr::Str(raw.to_owned());
    }

    let pieces = scan_pieces(raw);
    let has_interp = pieces.iter().any(|p| matches!(p, Piece::Interp { .. }));
    if !has_interp {
        let mut out = String::with_capacity(raw.len());
        for piece in pieces {
            match piece {
                Piece::Literal(s) => out.push_str(s),
                Piece::LiteralChar(c) => out.push(c),
                Piece::Interp { .. } => {},
            }
        }
        return Expr::Str(out);
    }

    let mut template = String::with_capacity(raw.len() + 8);
    let mut args = Vec::new();
    for piece in pieces {
        match piece {
            Piece::Literal(s) => push_escaped_template(&mut template, s),
            Piece::LiteralChar('{') => template.push_str("{{"),
            Piece::LiteralChar('}') => template.push_str("}}"),
            Piece::LiteralChar(c) => template.push(c),
            Piece::Interp { expr, spec } => {
                match spec {
                    Some(spec) => {
                        template.push_str("{:");
                        template.push_str(spec);
                        template.push('}');
                    },
                    None => template.push_str("{}"),
                }
                args.push(CallArgument::positional(expr));
            },
        }
    }

    let mut call_args = Vec::with_capacity(args.len() + 1);
    call_args.push(CallArgument::positional(Expr::Str(template)));
    call_args.extend(args);
    Expr::Call(Box::new(Expr::Ident("format".to_string())), call_args)
}

/// Whether parsing `raw` as a double-quoted string would alter it (either via
/// interpolation or `{{`/`}}` unescaping). Used by the formatter so literal
/// `Expr::Str` values that contain `{expr}` or `{{`/`}}` serialize with raw
/// single-quoted syntax and round-trip losslessly.
pub(crate) fn would_transform_double_quoted(raw: &str) -> bool {
    if !raw.contains('{') && !raw.contains('}') {
        return false;
    }
    lower_interpolated_string(raw) != Expr::Str(raw.to_owned())
}

fn push_escaped_template(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '{' => out.push_str("{{"),
            '}' => out.push_str("}}"),
            other => out.push(other),
        }
    }
}

fn scan_pieces(raw: &str) -> Vec<Piece<'_>> {
    let bytes = raw.as_bytes();
    let mut pieces = Vec::new();
    let mut i = 0;
    let mut lit_start = 0;

    while i < bytes.len() {
        match bytes[i] {
            b'@' => {
                if let Some((open, close)) = scan_math_tagged_group(raw, i) {
                    let inner_pieces = scan_pieces(&raw[open + 1..close]);
                    let inner_has_transform = inner_pieces
                        .iter()
                        .any(|p| matches!(p, Piece::Interp { .. } | Piece::LiteralChar(_)));
                    if inner_has_transform {
                        pieces.push(Piece::Literal(&raw[lit_start..open + 1]));
                        pieces.extend(inner_pieces);
                        pieces.push(Piece::Literal(&raw[close..close + 1]));
                        i = close + 1;
                        lit_start = i;
                    } else {
                        i = close + 1;
                    }
                    continue;
                }
                i += 1;
            },
            b'{' => {
                if bytes.get(i + 1) == Some(&b'{') {
                    if i > lit_start {
                        pieces.push(Piece::Literal(&raw[lit_start..i]));
                    }
                    pieces.push(Piece::LiteralChar('{'));
                    i += 2;
                    lit_start = i;
                    continue;
                }
                if let Some(close) = find_matching_brace(raw, i) {
                    let inner = &raw[i + 1..close];
                    if let Some((expr, spec)) = try_parse_interpolation(inner) {
                        if i > lit_start {
                            pieces.push(Piece::Literal(&raw[lit_start..i]));
                        }
                        pieces.push(Piece::Interp { expr, spec });
                        i = close + 1;
                        lit_start = i;
                        continue;
                    }
                    // Not a valid interpolation (e.g. `{}`, `{:.2}`, or code
                    // snippet `{ state += 1; }`): keep the brace group literal.
                    i = close + 1;
                    continue;
                }
                i += 1;
            },
            b'}' => {
                if bytes.get(i + 1) == Some(&b'}') {
                    if i > lit_start {
                        pieces.push(Piece::Literal(&raw[lit_start..i]));
                    }
                    pieces.push(Piece::LiteralChar('}'));
                    i += 2;
                    lit_start = i;
                    continue;
                }
                i += 1;
            },
            _ => i += 1,
        }
    }

    if lit_start < bytes.len() {
        pieces.push(Piece::Literal(&raw[lit_start..]));
    }
    pieces
}

/// If `raw[at..]` starts with an AsciiMath named-term group `@ident{...}`,
/// return the `(open_brace, close_brace)` byte offsets of its outer braces.
fn scan_math_tagged_group(raw: &str, at: usize) -> Option<(usize, usize)> {
    let bytes = raw.as_bytes();
    if bytes.get(at) != Some(&b'@') {
        return None;
    }
    let mut j = at + 1;
    while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
        j += 1;
    }
    if j == at + 1 || bytes.get(j) != Some(&b'{') {
        return None;
    }
    let close = find_matching_brace(raw, j)?;
    Some((j, close))
}

/// Find the `}` matching the `{` at `open`, tracking nested braces and skipping
/// quoted / raw string literals inside expressions.
fn find_matching_brace(raw: &str, open: usize) -> Option<usize> {
    let bytes = raw.as_bytes();
    let mut depth = 1usize;
    let mut i = open + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                i = skip_quoted(bytes, i);
            },
            b'r' if raw_string_hashes(bytes, i).is_some() => {
                i = skip_raw_string(raw, i);
            },
            b'{' => {
                depth += 1;
                i += 1;
            },
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            },
            _ => i += 1,
        }
    }
    None
}

fn skip_quoted(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn raw_string_hashes(bytes: &[u8], at: usize) -> Option<usize> {
    let hashes = bytes[at + 1..].iter().take_while(|&&b| b == b'#').count();
    (bytes.get(at + 1 + hashes) == Some(&b'"')).then_some(hashes)
}

fn skip_raw_string(raw: &str, at: usize) -> usize {
    let bytes = raw.as_bytes();
    let Some(hashes) = raw_string_hashes(bytes, at) else {
        return at + 1;
    };
    let start = at + hashes + 2;
    let delimiter = format!("\"{}", "#".repeat(hashes));
    match raw[start..].find(&delimiter) {
        Some(len) => start + len + delimiter.len(),
        None => raw.len(),
    }
}

fn try_parse_interpolation(inner: &str) -> Option<(Expr, Option<&str>)> {
    let trimmed = inner.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return None;
    }
    let (expr_src, spec) = split_format_spec(trimmed);
    let expr = parse_expr_from_str(expr_src)?;
    Some((expr, spec))
}

/// Split an optional trailing `:.\d+f?` format specifier at delimiter depth 0.
fn split_format_spec(inner: &str) -> (&str, Option<&str>) {
    let bytes = inner.as_bytes();
    let mut brace = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut i = 0;
    let mut candidate: Option<usize> = None;

    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                i = skip_quoted(bytes, i);
                continue;
            },
            b'r' if raw_string_hashes(bytes, i).is_some() => {
                i = skip_raw_string(inner, i);
                continue;
            },
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b':' if brace == 0 && paren == 0 && bracket == 0 => {
                let prev_is_colon = i > 0 && bytes[i - 1] == b':';
                let next_is_colon = bytes.get(i + 1) == Some(&b':');
                if !prev_is_colon && !next_is_colon {
                    candidate = Some(i);
                }
            },
            _ => {},
        }
        i += 1;
    }

    if let Some(colon) = candidate {
        let spec = inner[colon + 1..].trim();
        if is_format_spec(spec) {
            return (inner[..colon].trim(), Some(spec));
        }
    }
    (inner, None)
}

fn is_format_spec(spec: &str) -> bool {
    animatix_core::format::FormatArgSpec::parse(spec).is_ok()
}

/// Parse one standalone AMX expression from a string slice in an isolated
/// occurrence frame, returning `Some(expr)` only when the entire slice lexes
/// and parses with zero issues or errors.
pub(crate) fn parse_expr_from_str(src: &str) -> Option<Expr> {
    let src = src.trim();
    if src.is_empty() {
        return None;
    }
    let (tokens, token_issues) = crate::token::tokenize_expr_with_issues(src);
    if !token_issues.is_empty() {
        return None;
    }
    let spanned = token_parser::spanned(&tokens);
    if spanned.is_empty() {
        return None;
    }
    let input = token_parser::as_input(&spanned);
    let warnings = Rc::new(RefCell::new(Vec::new()));
    let ((output, errors), _, _) = crate::occurrence::with_occurrences(|| {
        super::expr::parser(warnings, None)
            .then_ignore(end())
            .parse(input)
            .into_output_errors()
    });
    if errors.is_empty() { output } else { None }
}
