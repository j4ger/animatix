//! Positional and named argument parser for actor constructor calls
//! (`Type(pos..., named: val)`).

use chumsky::input::MapExtra;
use chumsky::prelude::*;

use super::common::{self, ExprParser, IdentParser, ParserExtra, StrInput};
use super::error::rule_error;
use super::token_parser::*;
use crate::ast::{ByteSpan, Expr, PositionalArg, Property};
use crate::easing::parse_easing_expr;
use crate::occurrence::OccurrenceKind;
use crate::token::TokenKind;

enum ActorArg {
    Positional(PositionalArg),
    Named(Property),
}

pub(crate) type ActorArgsParser<'src> =
    Boxed<'src, 'src, StrInput<'src>, (Vec<PositionalArg>, Vec<Property>), ParserExtra<'src>>;

/// Parse an optional `(pos..., named: val)` argument list on an actor
/// declaration. Records [`OccurrenceKind::Property`] for named keys only after
/// `:` commits so positional expressions never leak property occurrences.
pub(crate) fn actor_args<'src>(expr: ExprParser<'src>) -> ActorArgsParser<'src> {
    let in_keyword = select! {
        TokenKind::Keyword(k) if k == "in" => Expr::Ident("in".to_string())
    };

    let ease_named = select! { TokenKind::Ident(name) if name == "ease" => name }
        .map_with(|name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (name, extra.span())
        })
        .then_ignore(colon())
        .map(|(name, span)| {
            crate::occurrence::record(OccurrenceKind::Property, name.clone(), span);
            name
        })
        .then(common::expr_with_span(in_keyword.or(expr.clone())))
        .map(|(name, (value, value_span))| {
            if parse_easing_expr(&value).is_some() {
                crate::occurrence::mark_enum_value(&value, value_span);
            }
            ActorArg::Named(Property {
                name,
                value,
                value_span: Some(value_span),
                trailing_comment: None,
            })
        });

    let spanned_ident = common::ident().map_with(
        |name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (name, extra.span())
        },
    );

    let named = spanned_ident
        .separated_by(punct(TokenKind::Dot))
        .at_least(1)
        .collect::<Vec<_>>()
        .then_ignore(colon())
        .map(|parts: Vec<(String, ByteSpan)>| {
            let mut names = Vec::with_capacity(parts.len());
            for (name, span) in parts {
                crate::occurrence::record(OccurrenceKind::Property, name.clone(), span);
                names.push(name);
            }
            names.join(".")
        })
        .then(common::expr_with_span(expr.clone()))
        .map(|(name, (value, value_span))| {
            if crate::occurrence::is_builtin_enum_property_value(&name, &value) {
                crate::occurrence::mark_enum_value(&value, value_span);
            }
            ActorArg::Named(Property {
                name,
                value,
                value_span: Some(value_span),
                trailing_comment: None,
            })
        });

    let positional = common::expr_with_span(expr).map(|(value, span)| {
        ActorArg::Positional(PositionalArg {
            value,
            span: Some(span),
        })
    });

    choice((ease_named, named, positional))
        .separated_by(comma())
        .allow_trailing()
        .collect::<Vec<_>>()
        .delimited_by(lparen(), rparen())
        // Do not consume a closure parameter list on a following line.
        .then_ignore(arrow().not())
        .validate(|items, extra, emitter| {
            let mut named_seen = false;
            let mut positional_args = Vec::new();
            let mut named_props = Vec::new();
            for item in items {
                match item {
                    ActorArg::Named(prop) => {
                        named_seen = true;
                        named_props.push(prop);
                    },
                    ActorArg::Positional(arg) => {
                        if named_seen {
                            emitter.emit(rule_error(
                                arg.span.unwrap_or_else(|| extra.span()),
                                "diagnostic-parse-named-order",
                                "positional arguments must appear before named arguments",
                                None,
                            ));
                        } else {
                            positional_args.push(arg);
                        }
                    },
                }
            }
            (positional_args, named_props)
        })
        .or_not()
        .map(|parsed| parsed.unwrap_or_default())
        .boxed()
}

/// Parse an actor type identifier, optionally namespace-qualified (`ui::Badge`),
/// requiring the final segment to start with an uppercase letter.
pub(crate) fn qualified_type_ident<'src>() -> IdentParser<'src> {
    let spanned_ident = common::ident().map_with(
        |name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (name, extra.span())
        },
    );
    let upper_ident = spanned_ident.clone().filter(|(name, _): &(String, ByteSpan)| {
        name.chars().next().is_some_and(|c| c.is_uppercase())
    });

    spanned_ident
        .then_ignore(colon_colon())
        .repeated()
        .collect::<Vec<_>>()
        .then(upper_ident)
        .map(|(prefixes, last)| {
            let mut names = Vec::with_capacity(prefixes.len() + 1);
            for (name, span) in prefixes {
                crate::occurrence::record(OccurrenceKind::Type, name.clone(), span);
                names.push(name);
            }
            crate::occurrence::record(OccurrenceKind::Type, last.0.clone(), last.1);
            names.push(last.0);
            names.join("::")
        })
        .boxed()
}
