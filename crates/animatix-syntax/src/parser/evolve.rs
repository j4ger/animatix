//! Parsers for `evolve` simulation blocks and `state` / `pub state` declarations.

use chumsky::prelude::*;

use super::common::{self, ExprParser, ModifiersParser, StmtParser};
use super::token_parser::*;
use crate::ast::Stmt;
use crate::occurrence::OccurrenceKind;

/// Parse `state x = expr` or `pub state x = expr`.
///
/// Placement rules (must appear at the top of an `evolve` block) are enforced
/// during typechecking so misplaced declarations produce clear diagnostics
/// rather than raw syntax errors.
pub(super) fn state_decl_parser<'src>(
    expr: ExprParser<'src>,
    source: common::SourceIndex<'src>,
) -> StmtParser<'src> {
    keyword("pub")
        .or_not()
        .then_ignore(keyword("state"))
        .then(common::ident().map_with(|name, extra| (name, extra.span())))
        .then_ignore(assign())
        .then(expr)
        .map_with(move |((pub_kw, (name, name_span)), value), extra| {
            let is_pub = pub_kw.is_some();
            if is_pub {
                crate::occurrence::record_exported_declaration(
                    OccurrenceKind::Variable,
                    name.clone(),
                    name_span,
                );
            } else {
                crate::occurrence::record_declaration(
                    OccurrenceKind::Variable,
                    name.clone(),
                    name_span,
                );
            }
            Stmt::StateDecl {
                is_pub,
                name,
                value,
                span: common::source_span(&source, extra.span()),
            }
        })
        .labelled("state declaration")
        .as_context()
        .boxed()
}

/// Parse `evolve [modifiers...] { body... }` or `evolve { body... }`.
pub(super) fn evolve_parser<'src>(
    stmt: StmtParser<'src>,
    modifiers: ModifiersParser<'src>,
    source: common::SourceIndex<'src>,
) -> StmtParser<'src> {
    let body = stmt.repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace());
    keyword("evolve")
        .ignore_then(modifiers)
        .then(common::scoped_export_boundary(body))
        .map_with(move |(modifiers, body), extra| Stmt::Evolve {
            modifiers,
            body,
            span: common::source_span(&source, extra.span()),
        })
        .labelled("evolve block")
        .as_context()
        .boxed()
}
