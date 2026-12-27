//! Parsers for `evolve` simulation blocks, `state` / `pub state` declarations,
//! and scoped higher-order integrator blocks (`rk4 { ... }` and `verlet (q: v, ...) { ... }`).

use chumsky::prelude::*;

use super::common::{self, ExprParser, ModifiersParser, ParserExtra, StmtParser, StrInput};
use super::token_parser::*;
use crate::ast::{IntegrateStmt, IntegratorKind, Stmt, VerletPair};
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

fn integrate_stmt_parser<'src>(
    expr: ExprParser<'src>,
    source: common::SourceIndex<'src>,
) -> Boxed<'src, 'src, StrInput<'src>, IntegrateStmt, ParserExtra<'src>> {
    recursive(move |istmt| {
        let let_decl = {
            let src = source.clone();
            keyword("let")
                .ignore_then(common::ident().map_with(|name, extra| (name, extra.span())))
                .then_ignore(assign())
                .then(expr.clone())
                .map_with(move |((name, name_span), value), extra| {
                    crate::occurrence::record_declaration(
                        OccurrenceKind::Variable,
                        name.clone(),
                        name_span,
                    );
                    IntegrateStmt::LetDecl {
                        name,
                        value,
                        span: common::source_span(&src, extra.span()),
                    }
                })
                .labelled("integrator let declaration")
                .boxed()
        };

        let deriv_assign = {
            let src = source.clone();
            contextual_word("d")
                .ignore_then(common::ident().delimited_by(lparen(), rparen()))
                .then_ignore(assign())
                .then(expr.clone())
                .map_with(move |(target, value), extra| IntegrateStmt::DerivAssign {
                    target,
                    value,
                    span: common::source_span(&src, extra.span()),
                })
                .labelled("derivative assignment `d(state) = expr`")
                .boxed()
        };

        let block_body =
            istmt.clone().repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace());

        let conditional = {
            let expr_c = expr.clone();
            let src = source.clone();
            recursive(move |cond| {
                let else_branch = choice((cond.map(|s| vec![s]), block_body.clone()));
                keyword("if")
                    .ignore_then(expr_c.clone())
                    .then(block_body.clone())
                    .then(keyword("else").ignore_then(else_branch).or_not())
                    .map_with(move |((condition, then_branch), else_branch), extra| {
                        IntegrateStmt::Conditional {
                            condition,
                            then_branch,
                            else_branch,
                            span: common::source_span(&src, extra.span()),
                        }
                    })
            })
            .labelled("integrator if statement")
            .boxed()
        };

        choice((let_decl, conditional, deriv_assign)).boxed()
    })
    .boxed()
}

fn integrate_block_parser<'src>(
    expr: ExprParser<'src>,
    source: common::SourceIndex<'src>,
) -> StmtParser<'src> {
    let body = integrate_stmt_parser(expr, source.clone())
        .repeated()
        .collect::<Vec<_>>()
        .delimited_by(lbrace(), rbrace())
        .boxed();

    let rk4_block = {
        let src = source.clone();
        contextual_word("rk4")
            .ignore_then(body.clone())
            .map_with(move |body, extra| Stmt::Integrate {
                kind: IntegratorKind::Rk4,
                pairs: Vec::new(),
                body,
                span: common::source_span(&src, extra.span()),
            })
            .labelled("rk4 integrator block")
            .boxed()
    };

    let pair_src = source.clone();
    let verlet_pair = common::ident().then_ignore(colon()).then(common::ident()).map_with(
        move |(position, velocity), extra| VerletPair {
            position,
            velocity,
            span: common::source_span(&pair_src, extra.span()),
        },
    );

    let verlet_pairs = verlet_pair
        .separated_by(comma())
        .at_least(1)
        .allow_trailing()
        .collect::<Vec<_>>()
        .delimited_by(lparen(), rparen());

    let verlet_block = {
        let src = source;
        contextual_word("verlet")
            .ignore_then(verlet_pairs)
            .then(body)
            .map_with(move |(pairs, body), extra| Stmt::Integrate {
                kind: IntegratorKind::Verlet,
                pairs,
                body,
                span: common::source_span(&src, extra.span()),
            })
            .labelled("verlet integrator block")
            .boxed()
    };

    choice((rk4_block, verlet_block)).boxed()
}

/// Parse `evolve [modifiers...] { body... }` or `evolve { body... }`.
pub(super) fn evolve_parser<'src>(
    stmt: StmtParser<'src>,
    expr: ExprParser<'src>,
    modifiers: ModifiersParser<'src>,
    source: common::SourceIndex<'src>,
) -> StmtParser<'src> {
    let integrate = integrate_block_parser(expr, source.clone());
    let evolve_item = choice((integrate, stmt));
    let body = evolve_item.repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace());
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
