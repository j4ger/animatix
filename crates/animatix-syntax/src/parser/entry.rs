//! Parse entry implementation: tokenize, run the grammar, and assemble
//! [`ParsedSource`].

use std::cell::RefCell;
use std::rc::Rc;

use chumsky::prelude::*;

use super::comments::attach_trailing_comments;
use super::error::ParseError;
use super::token_parser;
use crate::ast::Stmt;
use crate::diagnostics::Diagnostic;

/// Everything a parse produces, including the token stream.
///
/// The lexer runs once here; handing the tokens back lets a caller that also
/// needs them (the analyzer keeps a token stream for hover/completion/highlight
/// queries) avoid tokenizing the same source a second time.
pub struct ParsedSource {
    /// Parsed statements, absent when the source could not be parsed at all.
    pub ast: Option<Vec<Stmt>>,
    /// Structured parse errors.
    pub errors: Vec<ParseError>,
    /// Non-fatal parse-time warnings.
    pub warnings: Vec<Diagnostic>,
    /// Parser-recorded identifier occurrences.
    pub occurrences: Vec<crate::occurrence::Occurrence>,
    /// Source ranges of complete timing and cue headers.
    pub headers: Vec<crate::highlight::Header>,
    /// The token stream the parse consumed.
    pub tokens: Vec<crate::token::Token>,
    /// Lexical issues found while tokenizing.
    pub token_issues: Vec<crate::token::TokenIssue>,
}

pub(crate) fn parse_impl(source: &str, file: Option<crate::module::FileId>) -> ParsedSource {
    let warnings = Rc::new(RefCell::new(Vec::new()));
    let (tokens, token_issues) = crate::token::tokenize_with_issues(source);
    let spanned = token_parser::spanned_with_source(source, &tokens);
    let input = token_parser::as_input(&spanned);
    let ((ast, errors), occurrences, headers) = crate::occurrence::with_occurrences(|| {
        super::api::parser_with_source(source, file, Rc::clone(&warnings))
            .parse(input)
            .into_output_errors()
    });
    let mut ast = ast;
    if let Some(statements) = ast.as_mut() {
        attach_trailing_comments(statements, source, &tokens);
    }
    let owned_errors: Vec<ParseError> =
        errors.iter().map(|e| ParseError::from_rich_tokens(source, e)).collect();
    let owned_warnings = match Rc::try_unwrap(warnings) {
        Ok(cell) => cell.into_inner(),
        Err(_) => Vec::new(),
    };
    ParsedSource {
        ast,
        errors: owned_errors,
        warnings: owned_warnings,
        occurrences,
        headers,
        tokens,
        token_issues,
    }
}
