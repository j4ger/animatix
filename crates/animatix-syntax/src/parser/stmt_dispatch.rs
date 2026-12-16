//! First-token lookahead helpers for statement dispatch.

use super::common::{ParserExtra, StrInput};
use super::token_parser::*;
use crate::token::TokenKind;

#[derive(Clone, Copy)]
pub(super) enum AfterIdent {
    Colon,
    Assign,
    Reactive,
    LParen,
    Dot,
    Index,
    Other,
}

#[derive(Clone, Copy)]
pub(super) enum ColonStart {
    Svg,
    Image,
    Callout,
    Math,
    Text,
    Actor,
}

#[derive(Clone, Copy)]
pub(super) enum PubStart {
    Let,
    State,
    Type,
    Component,
    Fn,
    Public,
    Actor,
}

pub(super) fn after_ident<'src>(
    inp: &mut chumsky::input::InputRef<'src, '_, StrInput<'src>, ParserExtra<'src>>,
) -> AfterIdent {
    let before = inp.save();
    let _ = inp.parse(ident());
    let after = match inp.peek() {
        Some(TokenKind::Colon) => AfterIdent::Colon,
        Some(
            TokenKind::Assign
            | TokenKind::PlusAssign
            | TokenKind::MinusAssign
            | TokenKind::StarAssign,
        ) => AfterIdent::Assign,
        Some(TokenKind::ReactiveAssign) => AfterIdent::Reactive,
        Some(TokenKind::LParen) => AfterIdent::LParen,
        Some(TokenKind::Dot) => AfterIdent::Dot,
        Some(TokenKind::LBracket) => AfterIdent::Index,
        _ => AfterIdent::Other,
    };
    inp.rewind(before);
    after
}

pub(super) fn after_colon<'src>(
    inp: &mut chumsky::input::InputRef<'src, '_, StrInput<'src>, ParserExtra<'src>>,
) -> ColonStart {
    let before = inp.save();
    let _ = inp.parse(ident());
    let _ = inp.parse(colon());
    let after = match inp.peek() {
        Some(TokenKind::Ident(name)) if name == "Svg" => ColonStart::Svg,
        Some(TokenKind::Ident(name)) if name == "Image" => ColonStart::Image,
        Some(TokenKind::Ident(name)) if name == "Callout" => ColonStart::Callout,
        Some(TokenKind::Math(_)) => ColonStart::Math,
        Some(TokenKind::Str(_) | TokenKind::RawStr(_)) => ColonStart::Text,
        _ => ColonStart::Actor,
    };
    inp.rewind(before);
    after
}

pub(super) fn after_pub<'src>(
    inp: &mut chumsky::input::InputRef<'src, '_, StrInput<'src>, ParserExtra<'src>>,
) -> PubStart {
    let before = inp.save();
    let _ = inp.parse(keyword("pub"));
    let after = match inp.peek() {
        Some(TokenKind::Keyword(k)) if k == "let" => PubStart::Let,
        Some(TokenKind::Keyword(k)) if k == "state" => PubStart::State,
        Some(TokenKind::Keyword(k)) if k == "type" => PubStart::Type,
        Some(TokenKind::Keyword(k)) if k == "component" => PubStart::Component,
        Some(TokenKind::Keyword(k)) if k == "fn" => PubStart::Fn,
        Some(TokenKind::Ident(name)) if name == "self" || name == "default" => PubStart::Public,
        _ => PubStart::Actor,
    };
    inp.rewind(before);
    after
}
