//! Declaration, import, block, function, and component statement parsers.

use chumsky::input::MapExtra;
use chumsky::prelude::*;

use super::super::common::{self, ExprParser, ParserExtra, StmtParser, StrInput};
use super::super::error::rule_error;
use super::super::stmt_types::TypeAnnotationParser;
use super::super::token_parser::*;
use super::{StmtBoxed, StmtCtx};
use crate::ast::*;
use crate::occurrence::OccurrenceKind;

pub(super) fn param_def_parser<'src>(
    expr: ExprParser<'src>,
    type_annotation: TypeAnnotationParser<'src>,
) -> StmtBoxed<'src, ParamDef> {
    common::ident_decl_occ(OccurrenceKind::Parameter)
        .clone()
        .then(
            colon()
                .ignore_then(type_annotation.clone().map(Some))
                .then(assign().ignore_then(expr.clone()).or_not())
                .map(|(ty, default)| (ty, default))
                .or(assign().ignore_then(expr.clone()).map(|e| (None, Some(e))))
                .or_not()
                .map(|opt| opt.unwrap_or((None, None))),
        )
        .map(|(name, (param_type, default))| ParamDef {
            name,
            param_type,
            default,
        })
        .boxed()
}

pub(super) fn let_decl_parser<'src>(
    expr: ExprParser<'src>,
    source: common::SourceIndex<'src>,
) -> StmtParser<'src> {
    keyword("pub")
        .or_not()
        .then(
            keyword("let")
                .ignore_then(common::ident_decl_occ(OccurrenceKind::Variable).clone())
                .then_ignore(assign())
                .then(expr),
        )
        .map_with(move |(pub_kw, (name, value)), extra| Stmt::LetDecl {
            is_pub: pub_kw.is_some(),
            name,
            value,
            span: common::source_span(&source, extra.span()),
        })
        .labelled("let declaration")
        .as_context()
        .boxed()
}

pub(super) fn return_stmt_parser<'src>(expr: ExprParser<'src>) -> StmtParser<'src> {
    keyword("return")
        .ignore_then(expr.or_not())
        .map(|value| Stmt::Return { value, span: None })
        .labelled("return statement")
        .as_context()
        .boxed()
}

pub(super) fn type_alias_parser<'src>(
    type_annotation: TypeAnnotationParser<'src>,
) -> StmtParser<'src> {
    keyword("pub")
        .or_not()
        .then(
            keyword("type")
                .ignore_then(common::ident_decl_occ(OccurrenceKind::TypeAlias).clone())
                .then_ignore(assign())
                .then(type_annotation),
        )
        .map(|(is_pub, (name, annotation))| Stmt::TypeAlias {
            is_pub: is_pub.is_some(),
            name,
            annotation,
            span: None,
        })
        .labelled("type alias")
        .as_context()
        .boxed()
}

pub(super) fn import_stmt_parser<'src>() -> StmtParser<'src> {
    keyword("import")
        .ignore_then(string())
        .then(
            keyword("as")
                .ignore_then(common::ident_decl_occ(OccurrenceKind::ImportAlias).clone())
                .or_not(),
        )
        .try_map(|(path, alias), span| {
            if alias.as_deref() == Some("std") {
                Err(rule_error(
                    span,
                    "diagnostic-parse-reserved-import",
                    "import alias `std` is reserved for the standard library",
                    None,
                ))
            } else {
                Ok(Stmt::Import {
                    path,
                    alias,
                    span: None,
                })
            }
        })
        .labelled("import")
        .as_context()
        .boxed()
}

pub(super) fn public_prop_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    let dot = punct(crate::token::TokenKind::Dot);
    keyword("pub")
        .ignore_then(common::ident().filter(|s: &String| s == "default").or_not())
        .then(
            common::ident()
                .filter(|s: &String| s == "self")
                .then_ignore(dot.clone())
                .then(common::ident().separated_by(dot).at_least(1).collect::<Vec<_>>()),
        )
        .then(keyword("as").ignore_then(common::ident()).or_not())
        .map_with(move |((default_kw, (root, rest)), alias), extra| {
            let mut segments = Vec::with_capacity(1 + rest.len());
            segments.push(TargetSegment::Static(root));
            for seg in rest {
                segments.push(TargetSegment::Static(seg));
            }
            let property = match segments.pop() {
                Some(TargetSegment::Static(p)) => p,
                _ => unreachable!("at_least(1) guarantees at least two segments"),
            };
            Stmt::PublicProp {
                is_default: default_kw.is_some(),
                target: segments,
                property,
                alias,
                owner: Vec::new(),
                span: common::source_span(&source, extra.span()),
            }
        })
        .labelled("public property")
        .as_context()
        .boxed()
}

pub(super) fn sequence_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    keyword("sequence")
        .ignore_then(common::scoped(
            ctx.stmt.clone().repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace()),
        ))
        .map(|body| Stmt::Sequence { body, span: None })
        .boxed()
}

pub(super) fn stagger_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    keyword("stagger")
        .ignore_then(ctx.modifiers.clone())
        .then(common::scoped(
            ctx.stmt.clone().repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace()),
        ))
        .map(|(modifiers, body)| Stmt::Stagger {
            modifiers,
            body,
            span: None,
        })
        .boxed()
}

pub(super) fn always_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let always_body =
        ctx.stmt.clone().repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace());
    keyword("always")
        .ignore_then(common::scoped(always_body))
        .map(|body| Stmt::Always { body, span: None })
        .labelled("always block")
        .as_context()
        .boxed()
}

fn fn_body_parser<'src>(ctx: &StmtCtx<'src>) -> StmtBoxed<'src, Vec<Stmt>> {
    let source = ctx.source.clone();
    // Function bodies can end in any expression; the final one is rewritten
    // as the function's inferred result below.
    choice((
        ctx.stmt.clone(),
        ctx.expr
            .clone()
            .map_with(
                move |expr, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                    let span = common::source_span(&source, extra.span());
                    Stmt::Expr {
                        expr,
                        modifiers: Vec::new(),
                        span,
                    }
                },
            )
            .boxed(),
    ))
    .boxed()
    .repeated()
    .collect::<Vec<_>>()
    .delimited_by(lbrace(), rbrace())
    // Expression statements are legal between statements, but the last
    // bare expression in a function body is its inferred return value.
    .map(|mut body| {
        if let Some(Stmt::Expr {
            expr,
            modifiers,
            span,
        }) = body.last().cloned()
        {
            let value = if modifiers.is_empty() {
                expr
            } else {
                crate::call_modifiers::merge_call_modifiers_best_effort(&expr, &modifiers)
            };
            body.pop();
            body.push(Stmt::Return {
                value: Some(value),
                span,
            });
        }
        body
    })
    .boxed()
}

pub(super) fn fn_decl_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let fn_body = fn_body_parser(ctx);
    keyword("pub")
        .or_not()
        .map(|p| p.is_some())
        .then_ignore(keyword("fn"))
        .then(common::ident_decl_occ(OccurrenceKind::Function).clone())
        .then(common::scoped(
            ctx.param_def
                .clone()
                .separated_by(comma())
                .collect::<Vec<_>>()
                .delimited_by(lparen(), rparen())
                .then(thin_arrow().ignore_then(ctx.type_annotation.clone()).or_not())
                .then(fn_body),
        ))
        .map(|((is_pub, name), ((params, return_type), body))| Stmt::FnDecl {
            is_pub,
            name,
            params,
            return_type,
            body,
            span: None,
        })
        .boxed()
}

pub(super) fn component_def_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    keyword("pub")
        .or_not()
        .map(|p| p.is_some())
        .then_ignore(keyword("component"))
        .then(common::ident_decl_occ(OccurrenceKind::Component).clone())
        .then(common::scoped(
            ctx.param_def
                .clone()
                .separated_by(comma())
                .collect::<Vec<_>>()
                .delimited_by(lparen(), rparen())
                .or_not()
                .map(|p| p.unwrap_or_default())
                .then(
                    ctx.stmt
                        .clone()
                        .repeated()
                        .collect::<Vec<_>>()
                        .delimited_by(lbrace(), rbrace())
                        .try_map(|body: Vec<Stmt>, span| {
                            for stmt in &body {
                                if matches!(stmt, Stmt::Import { .. }) {
                                    return Err(rule_error(
                                        span,
                                        "diagnostic-parse-component-import",
                                        "import statements are not allowed inside component bodies",
                                        None,
                                    ));
                                }
                            }
                            Ok(body)
                        }),
                ),
        ))
        .map(|((is_pub, name), (params, body))| {
            Stmt::ComponentDef(
                ComponentDef {
                    is_pub,
                    name,
                    params,
                    body,
                },
                None,
            )
        })
        .labelled("component definition")
        .as_context()
        .boxed()
}
