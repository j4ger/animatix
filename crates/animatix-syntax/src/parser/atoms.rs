//! Expression atoms: literals, references, collections and plan literals.

use chumsky::input::MapExtra;
use chumsky::prelude::*;

use super::common::{self, ExprParser, ModifiersParser, ParserExtra, StmtParser, StrInput};
use super::error::rule_error;
use super::expr::{call_arguments, plan_body_parser};
use super::token_parser::*;
use crate::ast::*;
use crate::occurrence::OccurrenceKind;
use crate::token::TokenKind;

/// Literal, reference and collection atom parsers.
///
/// Covers numbers, percents, strings, booleans, null, `&actor.prop` references,
/// calls, tuple/array literals and type constructors. Every recursive position
/// uses `expr`.
pub(super) fn atom_parsers<'src>(
    expr: ExprParser<'src>,
    stmt: StmtParser<'src>,
    modifiers: ModifiersParser<'src>,
) -> ExprParser<'src> {
    let variable_ident = common::ident_occ(OccurrenceKind::Variable);

    let num = number().map(Expr::Num);
    let percent = percent().map(Expr::Percent);
    let str_val = common::interpolated_string_literal();
    let math_val = math().map(Expr::Str);
    let native_hex_color = hex_color_lit().map(|hex| Expr::Color(parse_native_hex_color(&hex)));
    let hex_color = hex_color_parser(expr.clone());
    let bool_val = bool_lit().map(Expr::Bool);
    let null_val = null().to(Expr::Null);

    let tuple = expr
        .clone()
        .separated_by(comma())
        .allow_trailing()
        .collect::<Vec<_>>()
        .delimited_by(lparen(), rparen())
        .map(|items| {
            if items.is_empty() {
                Expr::Unit
            } else if items.len() == 1 {
                items.into_iter().next().unwrap_or(Expr::Tuple(Vec::new()))
            } else {
                Expr::Tuple(items)
            }
        })
        .boxed();

    let array = expr
        .clone()
        .separated_by(comma())
        .allow_trailing()
        .collect::<Vec<_>>()
        .delimited_by(lbrace(), rbrace())
        .map(Expr::List)
        .boxed();

    let bracket_list = expr
        .clone()
        .separated_by(comma())
        .allow_trailing()
        .collect::<Vec<_>>()
        .delimited_by(lbracket(), rbracket())
        .validate(|items, extra, emitter| {
            emitter.emit(rule_error(
                extra.span(),
                "diagnostic-parse-bracket-list",
                "Animatix uses `{...}` for list literals, not `[...]`; replace `[...]` with `{...}`",
                None,
            ));
            Expr::List(items)
        })
        .boxed();

    let duration = select! {
        TokenKind::Time { value, ms } => Expr::Duration(if ms { value / 1000.0 } else { value }),
    }
    .boxed();

    let construct = common::ident()
        .map_with(|name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (name, extra.span())
        })
        .filter(|(name, _): &(String, ByteSpan)| {
            name.chars().next().is_some_and(|c| c.is_uppercase())
        })
        .map_with(|(name, span), _: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            crate::occurrence::record(OccurrenceKind::Type, name.clone(), span);
            name
        })
        .then(
            common::dotted_ident_occ(OccurrenceKind::Property)
                .then_ignore(colon())
                .then(expr.clone())
                .map(|(parts, value)| Property {
                    name: parts.join("."),
                    value,
                    value_span: None,
                    trailing_comment: None,
                })
                .separated_by(comma())
                .allow_trailing()
                .collect::<Vec<_>>()
                .delimited_by(lbrace(), rbrace()),
        )
        .map(|(name, props)| Expr::Construct(name, props))
        .labelled("type constructor")
        .as_context()
        .boxed();

    // Accept only &actor.prop: component paths have no independent state.
    let prop_ref = amp()
        .ignore_then(common::ident())
        .then(dot().ignore_then(common::ident()))
        .map(|(label, prop)| Expr::Unary(UnaryOp::Ref, Box::new(Expr::Path(vec![label, prop]))))
        .labelled("property reference");

    let plan_body = plan_body_parser(expr.clone(), stmt.clone(), modifiers.clone());
    let timeline = hash()
        .ignore_then(plan_body.clone())
        .try_map(|body, span| {
            if body.iter().any(|stmt| {
                matches!(stmt, crate::ast::Stmt::Config { .. } | crate::ast::Stmt::Play { .. })
            }) {
                Err(rule_error(
                    span,
                    "diagnostic-parse-scene-level",
                    "config and play are only allowed at the scene/file level",
                    None,
                ))
            } else {
                Ok(Expr::Timeline(PlanBody::new(body)))
            }
        })
        .boxed();

    let sequence = keyword("sequence")
        .ignore_then(plan_body.clone())
        .map(|body| Expr::Sequence(PlanBody::new(body)))
        .boxed();

    let stagger = keyword("stagger")
        .ignore_then(modifiers.clone())
        .then(plan_body)
        .map(|(modifiers, body)| Expr::Stagger {
            modifiers,
            plan: PlanBody::new(body),
        })
        .boxed();

    let variable = variable_ident.map(Expr::Ident);
    let full = choice((
        prop_ref.clone(),
        percent.clone(),
        duration.clone(),
        num.clone(),
        str_val.clone(),
        math_val.clone(),
        native_hex_color.clone(),
        hex_color.clone(),
        bool_val.clone(),
        null_val.clone(),
        timeline.clone(),
        sequence.clone(),
        stagger.clone(),
        tuple.clone(),
        array.clone(),
        bracket_list.clone(),
        construct.clone(),
        variable.clone(),
    ));

    dispatch_atoms(AtomParsers {
        prop_ref: prop_ref.boxed(),
        percent: percent.boxed(),
        duration: duration.boxed(),
        num: num.boxed(),
        str_val: str_val.boxed(),
        math_val: math_val.boxed(),
        native_hex_color: native_hex_color.boxed(),
        hex_color,
        bool_val: bool_val.boxed(),
        null_val: null_val.boxed(),
        timeline,
        sequence,
        stagger,
        tuple,
        array,
        bracket_list,
        construct,
        variable: variable.boxed(),
        full: full.boxed(),
    })
}

struct AtomParsers<'src> {
    prop_ref: ExprParser<'src>,
    percent: ExprParser<'src>,
    duration: ExprParser<'src>,
    num: ExprParser<'src>,
    str_val: ExprParser<'src>,
    math_val: ExprParser<'src>,
    native_hex_color: ExprParser<'src>,
    hex_color: ExprParser<'src>,
    bool_val: ExprParser<'src>,
    null_val: ExprParser<'src>,
    timeline: ExprParser<'src>,
    sequence: ExprParser<'src>,
    stagger: ExprParser<'src>,
    tuple: ExprParser<'src>,
    array: ExprParser<'src>,
    bracket_list: ExprParser<'src>,
    construct: ExprParser<'src>,
    variable: ExprParser<'src>,
    full: ExprParser<'src>,
}

/// First-token dispatch avoids walking the 18-arm choice for the common
/// literal/identifier forms. A failed attempt rewinds and the original
/// choice re-runs so diagnostics keep their aggregation.
fn dispatch_atoms<'src>(parsers: AtomParsers<'src>) -> ExprParser<'src> {
    let AtomParsers {
        prop_ref,
        percent,
        duration,
        num,
        str_val,
        math_val,
        native_hex_color,
        hex_color,
        bool_val,
        null_val,
        timeline,
        sequence,
        stagger,
        tuple,
        array,
        bracket_list,
        construct,
        variable,
        full,
    } = parsers;
    custom(move |inp| {
        let before = inp.save();
        macro_rules! attempt {
            ($parser:expr) => {
                match inp.parse(&$parser) {
                    Ok(value) => return Ok(value),
                    Err(_) => inp.rewind(before.clone()),
                }
            };
        }
        let peeked = inp.peek_maybe();
        match peeked.as_deref() {
            Some(TokenKind::Amp) => attempt!(prop_ref),
            Some(TokenKind::Percent(_)) => attempt!(percent),
            Some(TokenKind::Time { .. }) => attempt!(duration),
            Some(TokenKind::Number(_)) => attempt!(num),
            Some(TokenKind::Str(_) | TokenKind::RawStr(_)) => attempt!(str_val),
            Some(TokenKind::Math(_)) => attempt!(math_val),
            Some(TokenKind::HexColor(_)) => attempt!(native_hex_color),
            Some(TokenKind::Keyword(word)) => match word.as_str() {
                "hex_color" => attempt!(hex_color),
                "sequence" => attempt!(sequence),
                "stagger" => attempt!(stagger),
                _ => {},
            },
            Some(TokenKind::Bool(_)) => attempt!(bool_val),
            Some(TokenKind::Null) => attempt!(null_val),
            Some(TokenKind::Hash) => attempt!(timeline),
            Some(TokenKind::LParen) => attempt!(tuple),
            Some(TokenKind::LBrace) => attempt!(array),
            Some(TokenKind::LBracket) => attempt!(bracket_list),
            Some(TokenKind::Ident(name)) => {
                if name.chars().next().is_some_and(|c| c.is_uppercase()) && next_is_lbrace(inp) {
                    attempt!(construct);
                }
                attempt!(variable);
            },
            _ => {},
        }
        inp.rewind(before);
        inp.parse(&full)
    })
    .boxed()
}

fn hex_color_parser<'src>(expr: ExprParser<'src>) -> ExprParser<'src> {
    keyword("hex_color")
        .ignore_then(call_arguments(expr).delimited_by(lparen(), rparen()))
        .validate(|args, extra, emitter| {
            let span = args.first().and_then(|arg| arg.byte_span).unwrap_or_else(|| extra.span());
            let result = match args.as_slice() {
                [
                    CallArgument {
                        name: None,
                        value: Expr::Str(digits),
                        ..
                    },
                ] => parse_hex_color(digits, span),
                _ => Err(rule_error(
                    span,
                    "diagnostic-parse-hex-arity",
                    "hex_color requires one quoted hex literal",
                    None,
                )),
            };
            match result {
                Ok(rgba) => Expr::Color(rgba),
                Err(message) => {
                    // Keep the diagnostic at the argument through parser recovery.
                    emitter.emit(message);
                    Expr::Null
                },
            }
        })
        .boxed()
}

fn parse_hex_color<'src>(
    digits: &str,
    span: crate::ast::ByteSpan,
) -> Result<[u8; 4], Rich<'src, TokenKind, crate::ast::ByteSpan>> {
    if let Some(digits) = digits.strip_prefix('#') {
        let message = "Omit the leading '#' in hex_color.";
        return Err(
            if matches!(digits.len(), 6 | 8) && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                rule_error(
                    span,
                    "diagnostic-parse-hex-suggestion",
                    format!(r#"{message} Write hex_color("{digits}")."#),
                    Some(digits),
                )
            } else {
                rule_error(span, "diagnostic-parse-hex-prefix", message, None)
            },
        );
    }
    if !matches!(digits.len(), 6 | 8) {
        return Err(rule_error(
            span,
            "diagnostic-parse-hex-length",
            "hex_color requires RRGGBB or RRGGBBAA",
            None,
        ));
    }
    if let Some(invalid) = digits.chars().find(|digit| !digit.is_ascii_hexdigit()) {
        let value = format!("{invalid:?}");
        return Err(rule_error(
            span,
            "diagnostic-parse-hex-digit",
            format!("Invalid hexadecimal digit {value} in hex_color"),
            Some(&value),
        ));
    }
    let value = u32::from_str_radix(digits, 16).map_err(|error| {
        rule_error(span, "diagnostic-parse-hex-invalid", &error, Some(&error.to_string()))
    })?;
    let rgba = if digits.len() == 6 {
        (value << 8) | 0xff
    } else {
        value
    };
    Ok(rgba.to_be_bytes())
}

fn parse_native_hex_color(digits: &str) -> [u8; 4] {
    let bytes = digits.as_bytes();
    let nibble = |b: u8| match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    };
    let pair = |hi: u8, lo: u8| (nibble(hi) << 4) | nibble(lo);
    match bytes.len() {
        3 => [
            nibble(bytes[0]) * 17,
            nibble(bytes[1]) * 17,
            nibble(bytes[2]) * 17,
            255,
        ],
        4 => [
            nibble(bytes[0]) * 17,
            nibble(bytes[1]) * 17,
            nibble(bytes[2]) * 17,
            nibble(bytes[3]) * 17,
        ],
        6 => [
            pair(bytes[0], bytes[1]),
            pair(bytes[2], bytes[3]),
            pair(bytes[4], bytes[5]),
            255,
        ],
        8 => [
            pair(bytes[0], bytes[1]),
            pair(bytes[2], bytes[3]),
            pair(bytes[4], bytes[5]),
            pair(bytes[6], bytes[7]),
        ],
        _ => [0, 0, 0, 255],
    }
}

/// Whether the token after the current one is `{` (constructor lookahead).
fn next_is_lbrace<'src>(
    inp: &mut chumsky::input::InputRef<'src, '_, StrInput<'src>, ParserExtra<'src>>,
) -> bool {
    let before = inp.save();
    let _ = inp.next_maybe();
    let next = inp.peek_maybe();
    let is_lbrace = matches!(next.as_deref(), Some(TokenKind::LBrace));
    inp.rewind(before);
    is_lbrace
}
