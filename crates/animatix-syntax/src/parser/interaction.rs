//! Contextual parsers for `pose` state machines and `on <event>(target) { ... }` handlers.
//!
//! Neither `pose` nor `on` is a reserved keyword; both are matched contextually
//! from `TokenKind::Ident` so existing identifiers named `pose` or `on` continue to parse.

use chumsky::prelude::*;

use super::common::{self, ExprParser, ParserExtra, StmtParser, StrInput};
use super::token_parser::*;
use crate::ast::{OnEventKind, PoseVariant, Stmt, TargetSegment};
use crate::occurrence::OccurrenceKind;

fn contextual_word<'src>(
    word: &'static str,
) -> impl Parser<'src, StrInput<'src>, (), ParserExtra<'src>> + Clone {
    common::ident().try_map(move |name, span| {
        if name == word {
            Ok(())
        } else {
            Err(chumsky::error::Rich::custom(span, format!("expected `{word}`")))
        }
    })
}

/// Parse `pose mode = idle { idle { ... } active { ... } }`.
pub(super) fn pose_decl_parser<'src>(
    stmt: StmtParser<'src>,
    source: common::SourceIndex<'src>,
) -> StmtParser<'src> {
    let variant_body = stmt.repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace());
    let variant_source = source.clone();
    let variant =
        common::ident()
            .then(variant_body)
            .map_with(move |(name, body), extra| PoseVariant {
                name,
                body,
                span: common::source_span(&variant_source, extra.span()),
            });

    contextual_word("pose")
        .ignore_then(common::ident().map_with(|name, extra| (name, extra.span())))
        .then_ignore(assign())
        .then(common::ident())
        .then(variant.repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace()))
        .map_with(move |(((name, name_span), initial), variants), extra| {
            crate::occurrence::record_declaration(
                OccurrenceKind::Variable,
                name.clone(),
                name_span,
            );
            Stmt::PoseDecl {
                name,
                initial,
                variants,
                span: common::source_span(&source, extra.span()),
            }
        })
        .labelled("pose declaration")
        .as_context()
        .boxed()
}

/// Parse `on click(target) { ... }`, `on pointer_enter(target) { ... }`,
/// or `on pointer_leave(target) { ... }`.
pub(super) fn on_event_parser<'src>(
    stmt: StmtParser<'src>,
    expr: ExprParser<'src>,
    source: common::SourceIndex<'src>,
) -> StmtParser<'src> {
    let event_kind = common::ident().try_map(|name, span| {
        OnEventKind::from_name(&name).ok_or_else(|| {
            chumsky::error::Rich::custom(
                span,
                format!("unknown event `{name}`; expected click, pointer_enter, or pointer_leave"),
            )
        })
    });
    let target = common::indexed_dotted_ident_with_meta(expr)
        .map(|segments| segments.into_iter().map(|(seg, _)| seg).collect::<Vec<TargetSegment>>())
        .delimited_by(lparen(), rparen());
    let body = stmt.repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace());

    contextual_word("on")
        .ignore_then(event_kind)
        .then(target)
        .then(body)
        .map_with(move |((event, target), body), extra| Stmt::OnEvent {
            event,
            target,
            body,
            span: common::source_span(&source, extra.span()),
        })
        .labelled("event handler")
        .as_context()
        .boxed()
}
