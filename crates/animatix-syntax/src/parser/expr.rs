//! Recursive expression grammar for the Animatix DSL.

use super::error::rule_error;
use chumsky::input::MapExtra;
use chumsky::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

use super::common::{self, ExprParser, ParserExtra, StrInput};
use super::token_parser::*;
use crate::ast::*;
use crate::diagnostics::Diagnostic;
use crate::occurrence::OccurrenceKind;
use crate::token::TokenKind;

enum PlanItem {
    Keyframe(common::ParsedKeyframeHeader),
    Statement(Stmt),
}

/// Build the boxed expression parser.
pub(crate) fn parser<'src>(
    warnings: Rc<RefCell<Vec<Diagnostic>>>,
    source: common::SourceIndex<'src>,
) -> ExprParser<'src> {
    recursive(|expr| {
        let expr: ExprParser<'src> = expr.boxed();
        // Reuse the recursive expression handle for statements inside plans,
        // which can contain nested plans and calls.
        let property = common::property(expr.clone());
        let modifier = common::modifier(expr.clone(), common::time(), false);
        let modifiers = common::modifiers(modifier);
        let inline = super::inline::parser(
            expr.clone(),
            property.clone(),
            modifiers.clone(),
            warnings.clone(),
            source.clone(),
        );
        let stmt =
            super::stmt::parser(expr.clone(), property, modifiers.clone(), inline, source.clone());
        let access = access_parser(
            expr.clone(),
            atom_parsers(expr.clone(), stmt.clone(), modifiers.clone()),
        );
        let logical = binary_chain(unary_parser(access));
        let closure = closure_parser(&expr);
        let conditional_expr = conditional_parser(&expr);
        let match_expr = match_parser(&expr);

        choice((closure, conditional_expr, match_expr, logical))
            .labelled("expression")
            .as_context()
            .boxed()
    })
    .boxed()
}

/// Literal, reference and collection atom parsers.
///
/// Covers numbers, percents, strings, booleans, null, `&actor.prop` references,
/// calls, tuple/array literals and type constructors. Every recursive position
/// uses `expr`.
fn atom_parsers<'src>(
    expr: ExprParser<'src>,
    stmt: super::common::StmtParser<'src>,
    modifiers: super::common::ModifiersParser<'src>,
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

    choice((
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
        variable_ident.map(Expr::Ident),
    ))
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

fn plan_body_parser<'src>(
    expr: ExprParser<'src>,
    stmt: super::common::StmtParser<'src>,
    modifiers: super::common::ModifiersParser<'src>,
) -> impl Parser<'src, StrInput<'src>, Vec<Stmt>, ParserExtra<'src>> + Clone {
    let keyframe = common::keyframe_header(
        expr.clone(),
        common::time_with_expr(expr),
        modifiers,
        crate::highlight::HeaderKind::Local,
    )
    .map(PlanItem::Keyframe);
    let item = choice((keyframe, stmt.clone().map(PlanItem::Statement)));
    item.repeated()
        .collect::<Vec<_>>()
        .delimited_by(lbrace(), rbrace())
        .map(group_plan_items)
}

fn build_plan_keyframe(header: common::ParsedKeyframeHeader, body: Vec<Stmt>) -> Stmt {
    match header {
        common::ParsedKeyframeHeader::Absolute { time, modifiers } => Stmt::Keyframe {
            time,
            modifiers,
            cue_group: None,
            body,
            span: None,
        },
        common::ParsedKeyframeHeader::Relative { offset, modifiers } => Stmt::RelativeKeyframe {
            offset,
            modifiers,
            cue_group: None,
            body,
            span: None,
        },
        common::ParsedKeyframeHeader::RelativeEnd {
            offset,
            negative,
            modifiers,
        } => Stmt::RelativeEndKeyframe {
            offset,
            negative,
            modifiers,
            cue_group: None,
            body,
            span: None,
        },
    }
}

fn group_plan_items(items: Vec<PlanItem>) -> Vec<Stmt> {
    let mut body = Vec::new();
    let mut keyframe: Option<(common::ParsedKeyframeHeader, Vec<Stmt>)> = None;

    for item in items {
        match item {
            PlanItem::Keyframe(header) => {
                if let Some((old_header, statements)) = keyframe.take() {
                    body.push(build_plan_keyframe(old_header, statements));
                }
                keyframe = Some((header, Vec::new()));
            },
            PlanItem::Statement(statement) => {
                if let Some((_, statements)) = keyframe.as_mut() {
                    statements.push(statement);
                } else {
                    body.push(statement);
                }
            },
        }
    }

    if let Some((header, statements)) = keyframe {
        body.push(build_plan_keyframe(header, statements));
    }
    body
}

/// Field/method/index access chain applied to `base_atom`.
fn access_parser<'src>(expr: ExprParser<'src>, base_atom: ExprParser<'src>) -> ExprParser<'src> {
    let ident = common::ident();
    let field_segment = ident.clone().map_with(
        |seg, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (seg, extra.span())
        },
    );
    let field_step = dot().ignore_then(field_segment.clone()).map(|(seg, span)| {
        crate::occurrence::record(OccurrenceKind::Property, seg.clone(), span);
        seg
    });
    let qual_step = colon_colon().ignore_then(field_segment).map(|(seg, span)| {
        crate::occurrence::record(OccurrenceKind::Variable, seg.clone(), span);
        seg
    });
    let call_step = call_arguments(expr.clone())
        .delimited_by(
            lparen(),
            rparen().or(hash().rewind().or(end()).validate(|(), extra, emitter| {
                emitter.emit(Rich::custom(extra.span(), "expected ')' to close call"));
            })),
        )
        // A following arrow means these parentheses start a closure, not
        // call arguments. This lets a closure tail follow a let-binding
        // expression such as `let scale = x * 10\n(y) => y + scale`.
        .then_ignore(arrow().not())
        .map_with(|args, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (args, extra.span())
        });
    let lbracket_spanned = lbracket().map_with(
        |(), extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| extra.span(),
    );
    // Durations cannot be indices: leave `[250ms]` for the statement modifier
    // parser. `[start:end]` and `[start..end]` are diagnosed with the same
    // fix-it the assignment-target parser uses, then recovered as `start`.
    // A spaced bracket (`for x in y [step: 1s]`) is a modifier list, never an
    // index, so the fix-it path is only taken for an adjacent bracket.
    let index_value = expr.clone().filter(|index| !matches!(index, Expr::Duration(_)));
    let fixit_separator = choice((colon().to(()), dot().then(dot()).to(())));
    let index_step = lbracket_spanned.clone().then(index_value.clone()).then_ignore(rbracket());
    let index_fixit_step = lbracket_spanned
        .then(index_value.clone())
        .then(fixit_separator)
        .then(index_value)
        .then_ignore(rbracket())
        .validate(|(((lbracket_span, index), ()), _end), extra, emitter| {
            emitter.emit(rule_error(
                extra.span(),
                "diagnostic-parse-array-slice",
                "Animatix array slices use inclusive range syntax `arr[start..=end]`; \
                 replace `:` or `..` with `..=` (e.g. `arr[0..=3]`)",
                None,
            ));
            (lbracket_span, index)
        });

    custom(move |inp| {
        let start = inp.cursor();
        let mut base = inp.parse(&base_atom)?;
        let expr_span = inp.span_since(&start);
        let expr_start = expr_span.start;
        let mut last_end = expr_span.end;

        loop {
            let step_start = inp.cursor();
            let checkpoint = inp.save();
            match inp.peek() {
                Some(TokenKind::Dot) => match inp.parse(&field_step) {
                    Ok(seg) => {
                        base = Expr::Field(Box::new(base), seg);
                        last_end = inp.span_since(&step_start).end;
                    },
                    Err(_) => {
                        inp.rewind(checkpoint);
                        break;
                    },
                },
                Some(TokenKind::ColonColon) => match inp.parse(&qual_step) {
                    Ok(seg) => {
                        base = match base {
                            Expr::Ident(name) => Expr::QualifiedPath(vec![name, seg]),
                            Expr::QualifiedPath(mut parts) => {
                                parts.push(seg);
                                Expr::QualifiedPath(parts)
                            },
                            other => Expr::Field(Box::new(other), seg),
                        };
                        last_end = inp.span_since(&step_start).end;
                    },
                    Err(_) => {
                        inp.rewind(checkpoint);
                        break;
                    },
                },
                Some(TokenKind::LParen) => match inp.parse(&call_step) {
                    Ok((args, span)) => {
                        if let Some(name) = callee_occurrence(&base) {
                            crate::occurrence::mark_call_callee(&name, expr_start, span.start);
                        }
                        base = Expr::Call(Box::new(base), args);
                        last_end = inp.span_since(&step_start).end;
                    },
                    Err(_) => {
                        inp.rewind(checkpoint);
                        break;
                    },
                },
                Some(TokenKind::LBracket) => {
                    let bracket_start = inp.span_since(&step_start).start;
                    let adjacent = bracket_start == last_end;
                    if adjacent {
                        let fixit_checkpoint = inp.save();
                        match inp.parse(&index_fixit_step) {
                            Ok((_, index_expr)) => {
                                base = Expr::Index(Box::new(base), Box::new(index_expr));
                                last_end = inp.span_since(&step_start).end;
                                continue;
                            },
                            Err(_) => inp.rewind(fixit_checkpoint),
                        }
                    }
                    match inp.parse(&index_step) {
                        Ok((lbracket_span, index_expr)) => {
                            // A space before `[easing]` marks a trailing statement
                            // modifier (`a.x = target [out]`), whereas adjacent
                            // `arr[out]` stays a postfix index expression.
                            let separated = lbracket_span.start > last_end;
                            if separated && crate::easing::parse_easing_expr(&index_expr).is_some()
                            {
                                inp.rewind(checkpoint);
                                break;
                            }
                            base = Expr::Index(Box::new(base), Box::new(index_expr));
                            last_end = inp.span_since(&step_start).end;
                        },
                        Err(_) => {
                            inp.rewind(checkpoint);
                            break;
                        },
                    }
                },
                _ => break,
            }
        }

        Ok(base)
    })
    .boxed()
}

fn call_arguments<'src>(
    expr: ExprParser<'src>,
) -> impl Parser<'src, StrInput<'src>, Vec<CallArgument>, ParserExtra<'src>> + Clone {
    let in_keyword = select! {
        TokenKind::Keyword(k) if k == "in" => Expr::Ident("in".to_string())
    };
    let ease_named = select! { TokenKind::Ident(name) if name == "ease" => name }
        .map_with(|name, extra| (name, extra.span()))
        .then_ignore(colon())
        .map(|(name, span)| {
            crate::occurrence::record(OccurrenceKind::Parameter, name.clone(), span);
            name
        })
        .then(common::expr_with_span(in_keyword.or(expr.clone())))
        .map(|(name, (value, byte_span))| {
            if crate::easing::parse_easing_expr(&value).is_some() {
                crate::occurrence::mark_enum_value(&value, byte_span);
            }
            CallArgument {
                name: Some(name),
                value,
                byte_span: Some(byte_span),
            }
        });
    let named = common::ident()
        .or(select! { TokenKind::Keyword(name) => name })
        .map_with(|name, extra| (name, extra.span()))
        .then_ignore(colon())
        .map(|(name, span)| {
            crate::occurrence::record(OccurrenceKind::Parameter, name.clone(), span);
            name
        })
        .then(common::expr_with_span(expr.clone()))
        .map(|(name, (value, byte_span))| CallArgument {
            name: Some(name),
            value,
            byte_span: Some(byte_span),
        });
    let positional = common::expr_with_span(expr.clone()).map(|(value, byte_span)| CallArgument {
        name: None,
        value,
        byte_span: Some(byte_span),
    });
    choice((ease_named, named, positional))
        .separated_by(comma())
        .allow_trailing()
        .collect::<Vec<_>>()
        .try_map(|args, span| {
            let mut named_seen = false;
            let mut names = std::collections::HashSet::new();
            for argument in &args {
                match &argument.name {
                    Some(name) => {
                        named_seen = true;
                        if !names.insert(name.clone()) {
                            return Err(rule_error(
                                span,
                                "diagnostic-parse-duplicate-argument",
                                format!("duplicate named argument '{name}'"),
                                Some(name),
                            ));
                        }
                    },
                    None if named_seen => {
                        return Err(rule_error(
                            span,
                            "diagnostic-parse-named-order",
                            "positional arguments must come before named arguments",
                            None,
                        ));
                    },
                    None => {},
                }
            }
            Ok(args)
        })
}

fn callee_occurrence(callee: &Expr) -> Option<String> {
    match callee {
        Expr::Ident(name) => Some(name.clone()),
        Expr::Field(_, name) => Some(name.clone()),
        Expr::Path(parts) | Expr::QualifiedPath(parts) => parts.last().cloned(),
        _ => None,
    }
}

/// Prefix operators (`-`, `!`) applied to an access chain.
fn unary_parser<'src>(access: ExprParser<'src>) -> ExprParser<'src> {
    let prefix_op = minus().to(UnaryOp::Neg).or(not().to(UnaryOp::Not));

    prefix_op
        .repeated()
        .collect::<Vec<_>>()
        .then(access)
        .map(|(ops, expr)| {
            ops.into_iter().rev().fold(expr, |acc, op| Expr::Unary(op, Box::new(acc)))
        })
        .boxed()
}

/// Binary operator precedence chain, from `^` (tightest) down to `&&`/`||`.
fn binary_chain<'src>(unary: ExprParser<'src>) -> ExprParser<'src> {
    let pow = recursive(|pow| {
        unary
            .clone()
            .then(caret().to(BinaryOp::Pow).then(pow).or_not())
            .map(|(lhs, rhs)| {
                if let Some((op, rhs)) = rhs {
                    Expr::Binary(Box::new(lhs), op, Box::new(rhs))
                } else {
                    lhs
                }
            })
    })
    .boxed();

    let product = pow.clone().foldl(
        choice((
            star().to(BinaryOp::Mul),
            slash().to(BinaryOp::Div),
            percent_op().to(BinaryOp::Mod),
        ))
        .then(pow.clone())
        .repeated(),
        |lhs, (op, rhs)| Expr::Binary(Box::new(lhs), op, Box::new(rhs)),
    );

    let sum = product.clone().foldl(
        choice((plus().to(BinaryOp::Add), minus().to(BinaryOp::Sub)))
            .then(product.clone())
            .repeated(),
        |lhs, (op, rhs)| Expr::Binary(Box::new(lhs), op, Box::new(rhs)),
    );

    let compare_op = choice((
        ge().to(BinaryOp::Gte),
        le().to(BinaryOp::Lte),
        eq().to(BinaryOp::Eq),
        neq().to(BinaryOp::Neq),
        gt().to(BinaryOp::Gt),
        lt().to(BinaryOp::Lt),
    ));

    let comparison =
        sum.clone().foldl(compare_op.then(sum.clone()).repeated(), |lhs, (op, rhs)| {
            Expr::Binary(Box::new(lhs), op, Box::new(rhs))
        });

    comparison
        .clone()
        .foldl(
            choice((and().to(BinaryOp::And), or().to(BinaryOp::Or)))
                .then(comparison.clone())
                .repeated(),
            |lhs, (op, rhs)| Expr::Binary(Box::new(lhs), op, Box::new(rhs)),
        )
        .boxed()
}

/// `if <expr> { … } else { … }` conditional expression.
fn conditional_parser<'src>(expr: &ExprParser<'src>) -> ExprParser<'src> {
    keyword("if")
        .ignore_then(expr.clone())
        .then(expr.clone().delimited_by(lbrace(), rbrace()))
        .then(keyword("else").ignore_then(expr.clone().delimited_by(lbrace(), rbrace())))
        .map(|((condition, then_branch), else_branch)| {
            Expr::Conditional(Box::new(condition), Box::new(then_branch), Box::new(else_branch))
        })
        .boxed()
}

/// Closure expression: `(a, b) => body`, `a => body`, with optional block body.
fn closure_parser<'src>(expr: &ExprParser<'src>) -> ExprParser<'src> {
    let ident = common::ident();
    let spanned_ident = ident.clone().map_with(
        |name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (name, extra.span())
        },
    );

    choice((
        spanned_ident
            .clone()
            .separated_by(comma())
            .allow_trailing()
            .collect::<Vec<_>>()
            .delimited_by(lparen(), rparen()),
        spanned_ident.clone().map(|i| vec![i]),
    ))
    .then_ignore(arrow())
    .map_with(|params, _: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
        crate::occurrence::push_scope();
        for (name, span) in &params {
            crate::occurrence::record_declaration(OccurrenceKind::Parameter, name.clone(), *span);
        }
        params
    })
    .then(
        // Only { let opens a closure block; {1, 2} stays a list.
        closure_let_chain(expr.clone())
            .or(expr.clone())
            .then(empty::<StrInput<'src>, ParserExtra<'src>>().map_with(
                |(), _: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                    crate::occurrence::pop_scope();
                },
            ))
            .map(|(body, ())| body),
    )
    .map(|(params, body)| {
        Expr::Closure(params.into_iter().map(|(name, _)| name).collect(), Box::new(body))
    })
    .boxed()
}

/// `match <expr> { pattern => expr, … }` expression, including pattern grammar.
fn match_parser<'src>(expr: &ExprParser<'src>) -> ExprParser<'src> {
    let match_pat = recursive(|match_pat| {
        let wildcard = underscore().to(MatchPattern::Wildcard);
        let num_pat = number().map(MatchPattern::Num);
        let str_pat = super::common::string_literal().map(|e| match e {
            Expr::Str(s) => MatchPattern::Str(s),
            _ => unreachable!(),
        });
        let bool_pat = bool_lit().map(MatchPattern::Bool);

        let literal_pat = choice((num_pat, str_pat, bool_pat)).boxed();

        let range_pat = literal_pat
            .clone()
            .then_ignore(range_inclusive())
            .then(literal_pat.clone())
            .map(|(lo, hi)| MatchPattern::Range(Box::new(lo), Box::new(hi)))
            .boxed();

        let tuple_pat = match_pat
            .clone()
            .separated_by(comma())
            .allow_trailing()
            .collect::<Vec<_>>()
            .delimited_by(lparen(), rparen())
            .map(MatchPattern::Tuple)
            .boxed();

        let atom = choice((wildcard.clone(), range_pat, tuple_pat, literal_pat)).boxed();

        atom.clone()
            .foldl(pipe().ignore_then(atom.clone()).repeated(), |left, right| match left {
                MatchPattern::Or(mut items) => {
                    items.push(right);
                    MatchPattern::Or(items)
                },
                other => MatchPattern::Or(vec![other, right]),
            })
            .boxed()
    });

    keyword("match")
        .ignore_then(expr.clone())
        .then(
            match_pat
                .clone()
                .then_ignore(arrow())
                .then(expr.clone())
                .separated_by(comma())
                .allow_trailing()
                .collect::<Vec<(MatchPattern, _)>>()
                .delimited_by(lbrace(), rbrace()),
        )
        .map(|(scrutinee, arms)| {
            Expr::Match(
                Box::new(scrutinee),
                arms.into_iter().map(|(p, e)| (p, Box::new(e))).collect(),
            )
        })
        .boxed()
}

/// Parse newline-separated `let` bindings and a tail expression; each `let`
/// ends the prior expression. Use a pure `fn` for other statement kinds.
fn closure_let_chain<'src, P>(
    expr: P,
) -> impl Parser<'src, StrInput<'src>, Expr, ParserExtra<'src>> + Clone
where
    P: Parser<'src, StrInput<'src>, Expr, ParserExtra<'src>> + Clone,
{
    let binding = keyword("let")
        .ignore_then(common::ident_decl_occ(OccurrenceKind::Variable).clone())
        .then_ignore(assign())
        .then(expr.clone())
        .map(|(name, value)| (name, value))
        .labelled("let binding");

    binding
        .repeated()
        .at_least(1)
        .collect::<Vec<_>>()
        .then(expr)
        .delimited_by(lbrace(), rbrace())
        .map(|(bindings, tail)| Expr::LetChain(bindings, Box::new(tail)))
        .labelled("closure let block")
}
