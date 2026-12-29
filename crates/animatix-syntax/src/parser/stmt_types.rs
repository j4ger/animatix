//! Type annotations for statement parsers.

use chumsky::input::MapExtra;
use chumsky::prelude::*;

use super::common::{self, ParserExtra, StrInput};
use super::token_parser::*;
use crate::ast::{ByteSpan, TypeAnnotation};
use crate::occurrence::OccurrenceKind;

pub(super) type TypeAnnotationParser<'src> =
    Boxed<'src, 'src, StrInput<'src>, TypeAnnotation, ParserExtra<'src>>;

/// Match a type keyword and record it as a [`OccurrenceKind::Type`] occurrence.
pub(super) fn type_keyword<'src>(
    name: &'static str,
) -> Boxed<'src, 'src, StrInput<'src>, (), ParserExtra<'src>> {
    common::ident()
        .map_with(|s, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (s, extra.span())
        })
        .filter(move |(s, _): &(String, ByteSpan)| s == name)
        // Validation runs even when an enclosing combinator ignores the value.
        .validate(|(s, span), _, _| {
            crate::occurrence::record(OccurrenceKind::Type, s, span);
        })
        .boxed()
}

/// Match a built-in block-property shorthand primitive type (`Svg`, `Image`, `Callout`),
/// recording it as [`OccurrenceKind::Type`] and returning `(canonical_type_name, default_unnamed_label)`.
pub(super) fn block_prop_type_keyword<'src>()
-> Boxed<'src, 'src, StrInput<'src>, (&'static str, &'static str), ParserExtra<'src>> {
    common::ident()
        .map_with(|s, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (s, extra.span())
        })
        .filter(|(s, _): &(String, ByteSpan)| {
            animatix_core::builtins::block_prop_shorthand(s).is_some()
        })
        .validate(|(s, span), _, _| {
            let pair = animatix_core::builtins::block_prop_shorthand(&s).unwrap_or_default();
            crate::occurrence::record(OccurrenceKind::Type, s, span);
            pair
        })
        .boxed()
}

pub(super) fn type_annotation_parser<'src>() -> TypeAnnotationParser<'src> {
    recursive(|type_annotation| {
        let simple = choice((
            type_keyword("Num").to(TypeAnnotation::Num),
            type_keyword("Duration").to(TypeAnnotation::Duration),
            type_keyword("Timeline").to(TypeAnnotation::Timeline),
            type_keyword("Unit").to(TypeAnnotation::Unit),
            type_keyword("Str").to(TypeAnnotation::Str),
            type_keyword("Bool").to(TypeAnnotation::Bool),
            type_keyword("Vec2").to(TypeAnnotation::Vec2),
            type_keyword("Vec3").to(TypeAnnotation::Vec3),
            type_keyword("Vec4").to(TypeAnnotation::Vec4),
            type_keyword("Color").to(TypeAnnotation::Color),
            type_keyword("Easing").to(TypeAnnotation::Easing),
            type_keyword("Actor").to(TypeAnnotation::Actor),
            type_keyword("Scene").to(TypeAnnotation::Scene),
            type_keyword("Any").to(TypeAnnotation::Any),
        ));
        let list = type_keyword("List")
            .ignore_then(lt())
            .ignore_then(type_annotation.clone())
            .then_ignore(gt())
            .map(|inner| TypeAnnotation::List(Box::new(inner)));
        let alias_middle = common::ident_occ(OccurrenceKind::Type)
            .filter(|s: &String| s.chars().next().is_some_and(|c| c.is_lowercase() || c == '_'));
        let canonical_alias = common::ident_occ(OccurrenceKind::Type)
            .then(colon_colon().ignore_then(alias_middle.clone()).repeated().collect::<Vec<_>>())
            .then_ignore(colon_colon())
            .then(common::type_ident())
            .map(|((first, middle), last)| {
                let mut parts = vec![first];
                parts.extend(middle);
                parts.push(last);
                TypeAnnotation::Alias(parts.join("::"))
            });
        let tuple = type_keyword("Tuple")
            .ignore_then(lt())
            .ignore_then(
                type_annotation
                    .clone()
                    .separated_by(comma())
                    .allow_trailing()
                    .collect::<Vec<_>>()
                    .or_not()
                    .map(|items| items.unwrap_or_default()),
            )
            .then_ignore(gt())
            .map(TypeAnnotation::Tuple)
            .boxed();
        let function = type_keyword("Fn")
            .ignore_then(
                type_annotation
                    .clone()
                    .separated_by(comma())
                    .allow_trailing()
                    .collect::<Vec<_>>()
                    .or_not()
                    .map(|items| items.unwrap_or_default())
                    .delimited_by(lparen(), rparen()),
            )
            .then_ignore(arrow())
            .then(type_annotation.clone())
            .map(|(params, ret)| TypeAnnotation::Function {
                params,
                ret: Box::new(ret),
            })
            .boxed();
        let enum_annotation = type_keyword("Enum")
            .ignore_then(choice((lt().to(()), lparen().to(()))))
            .ignore_then(common::ident().separated_by(comma()).allow_trailing().collect::<Vec<_>>())
            .then_ignore(choice((gt().to(()), rparen().to(()))))
            .map(TypeAnnotation::Enum)
            .boxed();
        let atom = simple
            .or(list)
            .or(tuple)
            .or(function)
            .or(enum_annotation)
            .or(common::type_ident().map(TypeAnnotation::Alias))
            .or(canonical_alias)
            .boxed();
        let union = atom
            .clone()
            .then(pipe().ignore_then(atom.clone()).repeated().collect::<Vec<_>>())
            .map(|(first, rest)| {
                if rest.is_empty() {
                    first
                } else {
                    let mut types = vec![first];
                    types.extend(rest);
                    TypeAnnotation::Union(types)
                }
            });
        union.or(atom)
    })
    .boxed()
}
