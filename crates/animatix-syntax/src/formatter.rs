//! Configurable source formatter for `.amx` files.
//!
//! [`Formatter::format_source`](crate::formatter::Formatter::format_source)
//! preserves source comments when formatting parsed files.
//! [`Formatter::format`](crate::formatter::Formatter::format) serializes the AST alone.
//!
//! # Examples
//!
//! ```
//! use animatix_syntax::formatter::{FormatConfig, Formatter};
//! use animatix_syntax::parser::parse_source;
//!
//! let source = r#"#0s
//! title: Text, text: "Hello"
//! "#;
//!
//! let stmts = parse_source(source).0.unwrap();
//! let formatter = Formatter::default();
//! let formatted = formatter.format(&stmts);
//! ```

use crate::ast::*;
use crate::format_core;
use crate::token::{Token, TokenKind};
use crate::visit::AstFolder;

/// Configuration for the source formatter.
#[derive(Debug, Clone)]
pub struct FormatConfig {
    /// Number of spaces per indentation level. Default: 2.
    pub indent_size: usize,
    /// Number of blank lines between top-level statements. Default: 1.
    pub blank_lines_between_top_level: usize,
    /// Whether to add a trailing newline at the end of the file. Default: true.
    pub trailing_newline: bool,
}

impl Default for FormatConfig {
    fn default() -> Self {
        Self {
            indent_size: 2,
            blank_lines_between_top_level: 1,
            trailing_newline: true,
        }
    }
}

/// The source formatter.
///
/// Holds configuration and provides methods to format AST nodes or full files.
pub struct Formatter {
    config: FormatConfig,
}

impl Default for Formatter {
    fn default() -> Self {
        Self::new(FormatConfig::default())
    }
}

impl Formatter {
    /// Create a new formatter with the given configuration.
    pub fn new(config: FormatConfig) -> Self {
        Self { config }
    }

    /// Get the current configuration.
    pub fn config(&self) -> &FormatConfig {
        &self.config
    }

    /// Format a list of top-level statements.
    ///
    /// This is the AST-only entry point: it cannot emit comments that live only
    /// in the source text. Use [`format_source`](Self::format_source) when the
    /// original source is available (the CLI, GUI, and LSP all do).
    pub fn format(&self, stmts: &[Stmt]) -> String {
        if stmts.is_empty() {
            return String::new();
        }

        let separator = "\n".repeat(1 + self.config.blank_lines_between_top_level);
        let result: Vec<String> = stmts
            .iter()
            .map(|s| format_core::format_stmt_raw(s, 0, self.config.indent_size))
            .filter(|text| !text.is_empty())
            .collect();

        if result.is_empty() {
            return String::new();
        }

        let mut output = result.join(&separator);

        if self.config.trailing_newline && !output.ends_with('\n') {
            output.push('\n');
        }

        output
    }

    /// Format source text while preserving every `//` comment verbatim.
    ///
    /// `source` must be the text `stmts` was parsed from.
    pub fn format_source(&self, source: &str, stmts: &[Stmt]) -> String {
        // The AST serializer prints `Property::trailing_comment` itself, which
        // can swallow code when a commented property shares a line with later
        // properties. Strip every AST-carried comment and reinsert all comments
        // from the token stream instead, so there is exactly one source of truth.
        let without_comments = CommentScrubber.fold_stmts(stmts.to_vec());
        let formatted = self.format(&without_comments);

        let source_tokens = crate::token::tokenize(source);
        let has_code = source_tokens.iter().any(|t| !is_comment_token(t));
        if !has_code {
            return comment_only_file(source, self.config.trailing_newline);
        }

        let formatted = crate::formatter_multiline::preserve_multiline_breaks(
            source,
            &source_tokens,
            &formatted,
            self.config.indent_size,
        );
        reinsert_comments(source, &source_tokens, &formatted, self.config.indent_size)
    }
}

pub(crate) fn is_comment_token(token: &Token) -> bool {
    matches!(token.kind, TokenKind::Comment(_))
}

/// Preserve a file that contains only comments (the AST is empty, so there is
/// nothing to normalise). Indentation and blank lines are left verbatim.
fn comment_only_file(source: &str, trailing_newline: bool) -> String {
    let trimmed = source.trim_end_matches(['\n', '\r']);
    if trimmed.is_empty() {
        return String::new();
    }
    if trailing_newline {
        format!("{trimmed}\n")
    } else {
        trimmed.to_string()
    }
}

// Comment reinsertion

/// One comment from the source, positioned relative to the code tokens.
#[derive(Debug)]
struct SourceComment {
    /// Text after `//` (the tokenizer drops the leading slashes).
    text: String,
    /// Number of non-comment tokens that appear before this comment.
    code_before: usize,
    /// True when the comment shares a line with preceding code.
    trailing: bool,
    /// True when adjacent narration comments belong to separate paragraphs.
    narration_break: bool,
    /// Leading whitespace of the comment's source line, used as a fallback
    /// when the AST serializer emits a line without indentation (for example
    /// container inline children).
    source_indent: String,
}

/// A pending text insertion into the formatted document.
#[derive(Debug)]
struct CommentEdit {
    position: usize,
    trim_preceding_ws: bool,
    order: usize,
    text: String,
}

/// Reinsert every source comment into the formatted document.
fn reinsert_comments(
    source: &str,
    source_tokens: &[Token],
    formatted: &str,
    indent_size: usize,
) -> String {
    let source_code: Vec<&Token> = source_tokens.iter().filter(|t| !is_comment_token(t)).collect();
    if source_code.is_empty() {
        return formatted.to_string();
    }
    let formatted_tokens = crate::token::tokenize(formatted);
    let formatted_code: Vec<&Token> =
        formatted_tokens.iter().filter(|t| !is_comment_token(t)).collect();
    let mapping = align_code_tokens(&source_code, &formatted_code);

    let mut comments = Vec::new();
    let mut code_before = 0usize;
    let mut previous_narration = None;
    for token in source_tokens {
        match &token.kind {
            TokenKind::Comment(text) => {
                let line_start = source[..token.span.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
                let trailing =
                    source[line_start..token.span.start].chars().any(|ch| !ch.is_whitespace());
                let narration = !trailing
                    && text.starts_with('/')
                    && !text.starts_with("//")
                    && !text[1..].trim().is_empty();
                let narration_break = narration
                    && previous_narration.is_some_and(|(end, code)| {
                        code == code_before
                            && source[end..token.span.start]
                                .bytes()
                                .filter(|byte| *byte == b'\n')
                                .count()
                                > 1
                    });
                previous_narration = narration.then_some((token.span.end, code_before));
                comments.push(SourceComment {
                    text: text.clone(),
                    code_before,
                    trailing,
                    narration_break,
                    source_indent: leading_indent(source, line_start).to_string(),
                });
            },
            _ => code_before += 1,
        }
    }

    let mut edits = Vec::with_capacity(comments.len());
    for (order, comment) in comments.into_iter().enumerate() {
        let edit = if comment.trailing {
            trailing_comment_edit(
                formatted,
                &formatted_code,
                &mapping,
                &comment,
                order,
                indent_size,
            )
        } else {
            standalone_comment_edit(
                formatted,
                &formatted_code,
                &mapping,
                &comment,
                order,
                indent_size,
            )
        };
        if let Some(mut edit) = edit {
            if comment.narration_break {
                edit.text.insert(0, '\n');
            }
            edits.push(edit);
        }
    }

    apply_comment_edits(formatted, edits)
}

/// Build the edit for a trailing comment (one that follows code on its line).
fn trailing_comment_edit(
    formatted: &str,
    formatted_code: &[&Token],
    mapping: &[usize],
    comment: &SourceComment,
    order: usize,
    indent_size: usize,
) -> Option<CommentEdit> {
    let mut previous =
        previous_formatted_token(mapping, comment.code_before, formatted_code.len())?;
    if is_hex_color_call(&formatted_code[previous..]) {
        previous += 3;
    }
    let token = formatted_code[previous];
    let position = token.span.end;
    let (line_start, line_end) = line_bounds(formatted, position);
    let rest_of_line = &formatted[position..line_end];
    if rest_of_line.trim().is_empty() {
        Some(CommentEdit {
            position: line_end,
            trim_preceding_ws: false,
            order,
            text: format!("  //{}", comment.text),
        })
    } else {
        // The formatted line continues past this token (the AST collapsed a
        // multi-line declaration). Break the line so the `//` cannot swallow
        // the remaining code.
        let base = leading_indent(formatted, line_start).to_string();
        let continuation = format!("{base}{}", " ".repeat(indent_size));
        Some(CommentEdit {
            position,
            trim_preceding_ws: false,
            order,
            text: format!("  //{}\n{continuation}", comment.text),
        })
    }
}

/// Build the edit for a free-standing comment line.
fn standalone_comment_edit(
    formatted: &str,
    formatted_code: &[&Token],
    mapping: &[usize],
    comment: &SourceComment,
    order: usize,
    indent_size: usize,
) -> Option<CommentEdit> {
    let anchor = next_formatted_token(mapping, comment.code_before, formatted_code.len());
    if anchor >= formatted_code.len() {
        let indent = previous_non_empty_line_start(formatted, formatted.len())
            .map(|line_start| leading_indent(formatted, line_start).to_string())
            .unwrap_or_default();
        let mut text = String::new();
        if !formatted.is_empty() && !formatted.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!("{indent}//{}", comment.text));
        text.push('\n');
        return Some(CommentEdit {
            position: formatted.len(),
            trim_preceding_ws: false,
            order,
            text,
        });
    }

    let token = formatted_code[anchor];
    let (line_start, _) = line_bounds(formatted, token.span.start);
    if formatted[line_start..token.span.start].trim().is_empty() {
        let mut indent =
            if matches!(token.kind, TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket) {
                closing_delim_comment_indent(formatted, line_start, indent_size)
            } else {
                leading_indent(formatted, line_start).to_string()
            };
        if indent.is_empty() {
            indent = comment.source_indent.clone();
        }
        return Some(CommentEdit {
            position: line_start,
            trim_preceding_ws: false,
            order,
            text: format!("{indent}//{}\n", comment.text),
        });
    }

    // The anchor is mid-line: split before it so the comment stays on its own
    // line and the remaining code cannot be commented out.
    let base = leading_indent(formatted, line_start).to_string();
    let continuation = format!("{base}{}", " ".repeat(indent_size));
    Some(CommentEdit {
        position: token.span.start,
        trim_preceding_ws: true,
        order,
        text: format!("\n{continuation}//{}\n{continuation}", comment.text),
    })
}

/// Indentation for a comment inserted immediately before a closing delimiter.
fn closing_delim_comment_indent(formatted: &str, line_start: usize, indent_size: usize) -> String {
    let line_indent = leading_indent(formatted, line_start).to_string();
    if line_start == 0 {
        return " ".repeat(indent_size);
    }
    let mut search = line_start - 1;
    loop {
        let previous_start = formatted[..search].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let previous_line = formatted[previous_start..search].trim_end();
        if !previous_line.is_empty() {
            if previous_line.ends_with('{')
                || previous_line.ends_with('(')
                || previous_line.ends_with('[')
            {
                return format!("{line_indent}{}", " ".repeat(indent_size));
            }
            let previous_indent = leading_indent(formatted, previous_start);
            return if previous_indent.len() >= line_indent.len() {
                previous_indent.to_string()
            } else {
                line_indent
            };
        }
        if previous_start == 0 {
            break;
        }
        search = previous_start.saturating_sub(1);
    }
    line_indent
}

/// Apply edits in ascending position order. Edits at the same position keep
/// source order, which keeps consecutive comment lines consecutive.
fn apply_comment_edits(formatted: &str, mut edits: Vec<CommentEdit>) -> String {
    edits.sort_by_key(|edit| (edit.position, edit.order));
    let extra: usize = edits.iter().map(|edit| edit.text.len()).sum();
    let mut output = String::with_capacity(formatted.len() + extra);
    let mut cursor = 0usize;
    for edit in edits {
        if edit.position < cursor {
            continue;
        }
        output.push_str(&formatted[cursor..edit.position]);
        let mut text = edit.text.as_str();
        if edit.trim_preceding_ws {
            let trimmed_len = output.trim_end_matches([' ', '\t']).len();
            output.truncate(trimmed_len);
            if output.ends_with('\n')
                && let Some(stripped) = text.strip_prefix('\n')
            {
                text = stripped;
            }
        }
        output.push_str(text);
        cursor = edit.position;
    }
    output.push_str(&formatted[cursor..]);
    output
}

/// Map each source code token to its formatted counterpart. Equal token *kinds*
/// are aligned; when the serializer drops or introduces tokens, the nearest
/// match within a small window is used so later comments keep their anchors.
pub(crate) fn align_code_tokens(source: &[&Token], formatted: &[&Token]) -> Vec<usize> {
    let mut mapping = vec![formatted.len(); source.len()];
    let mut source_index = 0usize;
    let mut formatted_index = 0usize;
    while source_index < source.len() && formatted_index < formatted.len() {
        if same_token_kind(source[source_index], formatted[formatted_index]) {
            mapping[source_index] = formatted_index;
            source_index += 1;
            formatted_index += 1;
            continue;
        }
        if matches!(source[source_index].kind, TokenKind::HexColor(_))
            && is_hex_color_call(&formatted[formatted_index..])
        {
            mapping[source_index] = formatted_index;
            source_index += 1;
            formatted_index += 4;
            continue;
        }
        let source_ahead = (1usize..=8).find(|&skip| {
            source_index + skip < source.len()
                && same_token_kind(source[source_index + skip], formatted[formatted_index])
        });
        let formatted_ahead = (1usize..=8).find(|&skip| {
            formatted_index + skip < formatted.len()
                && same_token_kind(source[source_index], formatted[formatted_index + skip])
        });
        match (source_ahead, formatted_ahead) {
            (Some(source_skip), Some(formatted_skip)) if source_skip <= formatted_skip => {
                source_index += source_skip;
            },
            (Some(_), Some(formatted_skip)) => formatted_index += formatted_skip,
            (Some(source_skip), None) => source_index += source_skip,
            (None, Some(formatted_skip)) => formatted_index += formatted_skip,
            (None, None) => {
                source_index += 1;
                formatted_index += 1;
            },
        }
    }
    mapping
}

/// Compare token kinds without comparing literal values (formatting may
/// normalise `1.0` to `1` or raw strings to double-quoted strings while keeping
/// the token sequence aligned).
fn same_token_kind(left: &Token, right: &Token) -> bool {
    matches!(
        (&left.kind, &right.kind),
        (
            TokenKind::Str(_) | TokenKind::RawStr(_),
            TokenKind::Str(_) | TokenKind::RawStr(_)
        )
    ) || std::mem::discriminant(&left.kind) == std::mem::discriminant(&right.kind)
}

/// True when `tokens` starts with the 4-token `hex_color("...")` expansion of a
/// `#rrggbb` literal.
fn is_hex_color_call(tokens: &[&Token]) -> bool {
    matches!(
        tokens,
        [t0, t1, t2, t3, ..]
            if matches!(&t0.kind, TokenKind::Keyword(kw) if kw == "hex_color")
                && matches!(t1.kind, TokenKind::LParen)
                && matches!(t2.kind, TokenKind::Str(_))
                && matches!(t3.kind, TokenKind::RParen)
    )
}

/// The formatted token index for a source token, falling back to the next
/// aligned token when the serializer dropped the original.
fn next_formatted_token(mapping: &[usize], code_before: usize, formatted_len: usize) -> usize {
    mapping
        .iter()
        .skip(code_before)
        .copied()
        .find(|&index| index < formatted_len)
        .unwrap_or(formatted_len)
}

/// The previous formatted token index before a source position.
fn previous_formatted_token(
    mapping: &[usize],
    code_before: usize,
    formatted_len: usize,
) -> Option<usize> {
    mapping[..code_before.min(mapping.len())]
        .iter()
        .rev()
        .copied()
        .find(|&index| index < formatted_len)
}

/// Byte bounds of the line containing `position`.
fn line_bounds(text: &str, position: usize) -> (usize, usize) {
    let start = text[..position].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = text[position..].find('\n').map(|i| position + i).unwrap_or(text.len());
    (start, end)
}

/// Start offset of the last non-empty line before `before`.
fn previous_non_empty_line_start(text: &str, before: usize) -> Option<usize> {
    if before == 0 {
        return None;
    }
    let mut search = before.saturating_sub(1);
    loop {
        let line_start = text[..search].rfind('\n').map(|i| i + 1).unwrap_or(0);
        if !text[line_start..search].trim().is_empty() {
            return Some(line_start);
        }
        if line_start == 0 {
            return None;
        }
        search = line_start.saturating_sub(1);
    }
}

/// Leading spaces/tabs of the line beginning at `line_start`.
pub(crate) fn leading_indent(text: &str, line_start: usize) -> &str {
    let rest = &text[line_start..];
    let length = rest.bytes().take_while(|byte| *byte == b' ' || *byte == b'\t').count();
    &rest[..length]
}

/// Clear AST-carried property comments before reinserting them from tokens.
struct CommentScrubber;

impl AstFolder for CommentScrubber {
    fn fold_stmt(&mut self, mut stmt: Stmt) -> Stmt {
        if let Stmt::Keyframe {
            time: crate::ast::Time::SpeechMarker { marker, .. },
            ..
        } = &mut stmt
        {
            crate::narration::strip_implicit_anchor_text(marker);
        }
        crate::visit::walk_fold_stmt(self, stmt)
    }

    fn fold_property(&mut self, prop: Property) -> Property {
        Property {
            name: prop.name,
            value: self.fold_expr(prop.value),
            value_span: prop.value_span,
            trailing_comment: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::parse;

    #[test]
    fn format_empty_file() {
        let formatter = Formatter::default();
        let result = formatter.format(&[]);
        assert_eq!(result, "");
    }

    #[test]
    fn format_single_actor() {
        let stmts = parse(r#"title: Text, text: "Hello""#);
        let formatter = Formatter::default();
        let result = formatter.format(&stmts);
        assert_eq!(result.trim(), r#"title: Text, text: "Hello""#);
    }

    #[test]
    fn format_keyframe_with_body() {
        let stmts = parse("#0s\ntitle: Text, text: \"Hello\"");
        let formatter = Formatter::default();
        let result = formatter.format(&stmts);
        assert!(result.contains("#0s"));
        assert!(result.contains("title: Text, text: \"Hello\""));
    }

    #[test]
    fn format_container_with_children() {
        let stmts =
            parse("row: Row, gap: 8 {\n  a: Rect, size: (10, 10)\n  b: Rect, size: (20, 20)\n}");
        let formatter = Formatter::default();
        let result = formatter.format(&stmts);
        assert!(result.contains("row: Row, gap: 8"));
        assert!(result.contains("a: Rect, size: (10, 10)"));
        assert!(result.contains("b: Rect, size: (20, 20)"));
    }

    #[test]
    fn format_preserves_config() {
        let stmts = parse("config { canvas_size: (1280, 720) }");
        let formatter = Formatter::default();
        let result = formatter.format(&stmts);
        assert!(result.contains("config { canvas_size: (1280, 720) }"));
    }

    #[test]
    fn format_custom_indent() {
        let config = FormatConfig {
            indent_size: 4,
            ..Default::default()
        };
        let formatter = Formatter::new(config);
        let stmts = parse("sequence {\nfade_in(target: btn, duration: 1s)\n}");
        let result = formatter.format(&stmts);
        assert!(result.contains("    fade_in(target: btn, duration: 1s)"));
    }

    #[test]
    fn format_blank_lines_between_top_level() {
        let stmts = parse("#0s\ntitle: Text\n\n#1s\nfade_in(target: title, duration: 1s)");
        let formatter = Formatter::default();
        let result = formatter.format(&stmts);
        let lines: Vec<&str> = result.lines().collect();
        let blank_count = lines.iter().filter(|l| l.is_empty()).count();
        assert!(
            blank_count >= 1,
            "Expected at least 1 blank line, got {}: {}",
            blank_count,
            result
        );
    }

    #[test]
    fn format_trailing_newline() {
        let stmts = parse("title: Text, text: \"Hello\"");
        let formatter = Formatter::default();
        let result = formatter.format(&stmts);
        assert!(result.ends_with('\n'), "Expected trailing newline");
    }

    #[test]
    fn format_no_trailing_newline() {
        let config = FormatConfig {
            trailing_newline: false,
            ..Default::default()
        };
        let formatter = Formatter::new(config);
        let stmts = parse("title: Text, text: \"Hello\"");
        let result = formatter.format(&stmts);
        assert!(!result.ends_with('\n'), "Expected no trailing newline");
    }

    fn assert_idempotent(source: &str) {
        let stmts = parse(source);
        let formatter = Formatter::default();
        let first = formatter.format(&stmts);
        let stmts2 = parse(&first);
        let second = formatter.format(&stmts2);
        assert_eq!(
            first, second,
            "Formatter is not idempotent for:\n{}\n\nFirst pass:\n{}\n\nSecond pass:\n{}",
            source, first, second
        );
    }

    /// One leaf document (a single actor) and one container document keep the
    /// formatter's idempotency covered here; `tests/ast_format_coverage.rs`
    /// checks idempotency for every statement variant.
    #[test]
    fn idempotent_leaf_and_container() {
        assert_idempotent(r#"title: Text, text: "Hello""#);
        assert_idempotent(
            "sequence {\nfade_in(target: btn, duration: 1s)\nfade_in(target: title, duration: 500ms)\n}",
        );
    }

    #[test]
    fn nested_inline_for_items_use_one_indent_per_level() {
        let source = "#0s\nrow: Row {\nfor i in {0, 1} {\ntile[i]: Rect\n}\n}\n";
        let expected =
            "#0s\n  row: Row {\n    for i in {0, 1} {\n      tile[i]: Rect\n    }\n  }\n";
        let formatter = Formatter::default();
        let output = formatter.format_source(source, &parse(source));
        assert_eq!(output, expected);
        assert_eq!(formatter.format_source(&output, &parse(&output)), expected);
    }

    #[test]
    fn escaped_string_content_is_idempotent() {
        let source =
            r#"label: Text, text: "path=C:\\tmp\file, line\nnext, quote: \"hi\", token: \$name""#;
        let formatter = Formatter::default();
        let original = parse(source);
        let first = formatter.format_source(source, &original);
        let reparsed = parse(&first);

        fn text_value(stmts: &[Stmt]) -> &str {
            let Stmt::ActorDecl { props, .. } = &stmts[0] else {
                panic!("expected actor declaration");
            };
            let Expr::Str(value) = &props[0].value else {
                panic!("expected string property");
            };
            value
        }

        let expected = "path=C:\\tmp\\file, line\nnext, quote: \"hi\", token: \\$name";
        assert_eq!(text_value(&original), expected);
        assert_eq!(text_value(&reparsed), expected, "formatting must preserve raw escapes");
        assert_eq!(
            first,
            formatter.format_source(&first, &reparsed),
            "string escapes must not grow on a second pass"
        );
    }

    #[test]
    fn raw_multiline_code_and_math_payloads_survive_formatting() {
        let source = r###"script: Code, text: r#"let path = "C:\tmp";
// literal \n
"#
formula: Math, text: r"literal \$ currency"
"###;
        let formatter = Formatter::default();
        let original = parse(source);
        let output = formatter.format_source(source, &original);
        let body = |statements: &[Stmt]| {
            statements
                .iter()
                .map(|stmt| {
                    let Stmt::ActorDecl { props, .. } = stmt else {
                        panic!("expected an actor")
                    };
                    let Expr::Str(value) = &props[0].value else {
                        panic!("expected a string")
                    };
                    value.clone()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(body(&original), body(&parse(&output)));
        assert_eq!(body(&original)[0], "let path = \"C:\\tmp\";\n// literal \\n\n");
        assert_eq!(body(&original)[1], "literal \\$ currency");
    }

    #[test]
    fn comment_only_file_is_preserved_verbatim() {
        let source = "// first\n\n// second\n";
        let stmts = parse(source);
        assert_eq!(Formatter::default().format_source(source, &stmts), source);
    }

    fn assert_format_source_idempotent(source: &str, expected: &str) {
        let formatter = Formatter::default();
        let first = formatter.format_source(source, &parse(source));
        assert_eq!(first, expected, "unexpected first pass for:\n{source}");
        let second = formatter.format_source(&first, &parse(&first));
        assert_eq!(second, expected, "format_source is not idempotent for:\n{source}");
    }

    #[test]
    fn preserves_multiline_property_lists() {
        let source =
            "#0s\n  title: Text,\n    text: \"Hello\",\n    font_size: 48,\n    color: red\n";
        let expected =
            "#0s\n  title: Text,\n    text: \"Hello\",\n    font_size: 48,\n    color: red\n";
        assert_format_source_idempotent(source, expected);
    }

    #[test]
    fn preserves_multiline_modifier_blocks() {
        let source =
            "#1s\n  box: Rect,\n    color: blue [\n      2s,\n      ease: ease_out\n    ]\n";
        let expected =
            "#1s\n  box: Rect,\n    color: blue [\n      2s,\n      ease: ease_out\n    ]\n";
        assert_format_source_idempotent(source, expected);
    }

    #[test]
    fn preserves_multiline_calls_and_constructs() {
        let source = concat!(
            "config {\n",
            "  canvas_size: (1280, 720),\n",
            "  colorscheme: \"coral\"\n",
            "}\n\n",
            "let card = Outer {\n",
            "  inner: Inner {\n",
            "    radius: 12\n",
            "  }\n",
            "}\n\n",
            "#1s\n",
            "  fade_in(\n",
            "    target: card,\n",
            "    duration: 1s,\n",
            "    ease: ease_out\n",
            "  )\n",
        );
        assert_format_source_idempotent(source, source);
    }

    #[test]
    fn preserves_multiline_breaks_with_comments() {
        let source = concat!(
            "#1s\n",
            "  // animate entrance\n",
            "  fade_in(\n",
            "    target: btn,  // target actor\n",
            "    // timing override\n",
            "    duration: 1s\n",
            "    // end of args\n",
            "  ) [\n",
            "    delay: 0.5s,  // stagger\n",
            "    ease: ease_out\n",
            "  ]\n",
        );
        assert_format_source_idempotent(source, source);
    }

    #[test]
    fn keeps_single_line_declarations_single_line() {
        let source = "#0s\n  title: Text, text: \"Hello\", color: red\n";
        assert_format_source_idempotent(source, source);
    }

    #[test]
    fn hex_color_and_midline_comment_formatting_is_idempotent() {
        let source = concat!(
            "#0s\n",
            "  // section header\n",
            "  swatch: Rect((10, 10)), color: #183e3f, stroke: #fafaf0, opacity: 0\n",
            "  line: Line((0, 0), (1, 0)), stroke: #08668a, dash_pattern: {5, 5},\n",
            "  // trailing section\n",
            "  opacity: 0\n",
        );
        let formatter = Formatter::default();
        let first = formatter.format_source(source, &parse(source));
        assert!(
            first.lines().all(|line| !line.ends_with([' ', '\t'])),
            "formatted output must not leave trailing spaces:\n{first:?}"
        );
        let second = formatter.format_source(&first, &parse(&first));
        assert_eq!(first, second, "format_source is not idempotent:\n{first}");
    }
}
