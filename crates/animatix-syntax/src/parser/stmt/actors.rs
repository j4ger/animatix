//! Actor declaration and shorthand (`Svg`, `Image`, `Callout`, `Math`, `Text`) parsers.

use chumsky::prelude::*;

use super::super::actor_args;
use super::super::common::{self, StmtParser};
use super::super::stmt_types::type_keyword;
use super::super::token_parser::*;
use super::StmtCtx;
use crate::ast::*;
use crate::occurrence::OccurrenceKind;

/// A labelled shape declaration (`Svg`, `Image`, `Callout`).
pub(super) fn shape_actor_parser<'src>(
    ctx: &StmtCtx<'src>,
    ty: &'static str,
    default_label: &'static str,
) -> StmtParser<'src> {
    ctx.ident
        .clone()
        .map_with(|name, extra| (name, extra.span()))
        .then_ignore(colon())
        .or_not()
        .then_ignore(type_keyword(ty))
        .then(ctx.block_props.clone())
        .map(move |(label, props)| Stmt::ActorDecl {
            is_pub: false,
            is_anonymous: false,
            label: label
                .map(|(name, span)| {
                    crate::occurrence::record_declaration(
                        OccurrenceKind::Label,
                        name.clone(),
                        span,
                    );
                    name
                })
                .unwrap_or_else(|| default_label.to_string()),
            array_index: None,
            ty: ty.to_string(),
            positional_args: vec![],
            props,
            modifiers: vec![],
            children: vec![],
            span: None,
        })
        .boxed()
}

/// `label: $$ … $$` shorthand for a `Math` actor.
pub(super) fn math_shorthand_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    ctx.ident
        .clone()
        .map_with(|name, extra| (name, extra.span()))
        .then_ignore(colon())
        .then(math())
        .then(ctx.modifiers.clone())
        .map_with(move |(((label, span), content), modifiers), extra| Stmt::ActorDecl {
            is_pub: false,
            is_anonymous: false,
            label: {
                crate::occurrence::record_declaration(OccurrenceKind::Label, label.clone(), span);
                label
            },
            array_index: None,
            ty: "Math".to_string(),
            positional_args: vec![],
            props: vec![Property {
                name: "text".to_string(),
                value: Expr::Str(content),
                value_span: None,
                trailing_comment: None,
            }],
            modifiers,
            children: vec![],
            span: common::source_span(&source, extra.span()),
        })
        .boxed()
}

/// `label: "…"` shorthand for a `Text` actor.
pub(super) fn text_shorthand_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    ctx.ident
        .clone()
        .map_with(|name, extra| (name, extra.span()))
        .then_ignore(colon())
        .then(common::interpolated_string_literal())
        .then(ctx.modifiers.clone())
        .map_with(move |(((label, span), text), modifiers), extra| Stmt::ActorDecl {
            is_pub: false,
            is_anonymous: false,
            label: {
                crate::occurrence::record_declaration(OccurrenceKind::Label, label.clone(), span);
                label
            },
            array_index: None,
            ty: "Text".to_string(),
            positional_args: vec![],
            props: vec![Property {
                name: "text".to_string(),
                value: text,
                value_span: None,
                trailing_comment: None,
            }],
            modifiers,
            children: vec![],
            span: common::source_span(&source, extra.span()),
        })
        .boxed()
}

pub(super) fn actor_decl_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    let label_expr = common::label_expr(ctx.expr.clone());
    let actor_type = common::ident_occ(OccurrenceKind::Type)
        .clone()
        .separated_by(colon_colon())
        .at_least(1)
        .collect::<Vec<_>>()
        .map(|parts| parts.join("::"));
    let actor_args = actor_args::actor_args(ctx.expr.clone());
    keyword("pub")
        .or_not()
        .map(|p| p.is_some())
        .then(label_expr)
        .then_ignore(colon())
        .then(actor_type)
        .then(actor_args)
        .then(
            comma()
                .ignore_then(ctx.property.clone().separated_by(comma()).collect::<Vec<_>>())
                .or_not()
                .map(|p: Option<Vec<Property>>| p.unwrap_or_default()),
        )
        .then(ctx.modifiers.clone())
        .then(
            ctx.inline_items
                .clone()
                .delimited_by(lbrace(), rbrace())
                .or_not()
                .map(|c| c.unwrap_or_default()),
        )
        .map_with(
            move |(
                (
                    (
                        (
                            ((is_pub, (label, array_index, label_span)), ty),
                            (positional_args, mut paren_props),
                        ),
                        mut trailing_props,
                    ),
                    mut modifiers,
                ),
                children,
            ),
                  extra| {
                crate::occurrence::record_declaration(
                    OccurrenceKind::Label,
                    label.clone(),
                    label_span,
                );
                lift_duration_suffix_from_actor_props(&mut trailing_props, &mut modifiers);
                paren_props.extend(trailing_props);
                Stmt::ActorDecl {
                    is_pub,
                    is_anonymous: false,
                    label,
                    array_index,
                    ty,
                    positional_args,
                    props: paren_props,
                    modifiers,
                    children,
                    span: common::source_span(&source, extra.span()),
                }
            },
        )
        .labelled("actor declaration")
        .as_context()
        .boxed()
}

/// Recover a duration modifier when the expression parser read the actor's
/// trailing `[duration]` as a postfix index on its final property value.
fn lift_duration_suffix_from_actor_props(props: &mut [Property], modifiers: &mut Vec<Modifier>) {
    let Some(property) = props.last_mut() else {
        return;
    };
    if let Expr::Index(base, index) = property.value.clone()
        && matches!(index.as_ref(), Expr::Duration(_))
    {
        property.value = *base;
        modifiers.insert(
            0,
            Modifier {
                name: None,
                value: *index,
            },
        );
    }
}
