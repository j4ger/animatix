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
    grammar(warnings, source).expr
}

/// The mutually recursive parser graph shared by the file and expression entry
/// points. Constructing this bundle once avoids rebuilding property, modifier,
/// inline, and statement parsers inside the expression recursion.
pub(crate) struct Grammar<'src> {
    pub(crate) expr: ExprParser<'src>,
    pub(crate) property: common::PropertyParser<'src>,
    pub(crate) modifiers: common::ModifiersParser<'src>,
    pub(crate) stmt: common::StmtParser<'src>,
}

pub(crate) fn grammar<'src>(
    warnings: Rc<RefCell<Vec<Diagnostic>>>,
    source: common::SourceIndex<'src>,
) -> Grammar<'src> {
    type SideParsers<'src> = (
        common::PropertyParser<'src>,
        common::ModifiersParser<'src>,
        common::StmtParser<'src>,
    );

    // `Recursive::declare()` would make the graph hold strong references to
    // itself, leaking the whole parser and every captured `Rc`. Chumsky's
    // `recursive()` uses a weak self-reference instead; the side parsers are
    // handed out through this cell because the closure must return a parser.
    let side: Rc<std::cell::Cell<Option<SideParsers<'src>>>> = Rc::new(std::cell::Cell::new(None));
    let side_out = Rc::clone(&side);
    let expr: ExprParser<'src> = recursive(move |recursive_expr| {
        let expr: ExprParser<'src> = recursive_expr.boxed();

        // Reuse the recursive expression handle for statements inside plans,
        // which can contain nested plans and calls.
        let property = common::property(expr.clone());
        let modifier = common::modifier(expr.clone(), common::time(), false);
        let modifiers = common::modifiers(modifier);
        let inline = super::inline::parser(
            expr.clone(),
            property.clone(),
            modifiers.clone(),
            warnings,
            source.clone(),
        );
        let stmt = super::stmt::parser(
            expr.clone(),
            property.clone(),
            modifiers.clone(),
            inline,
            source.clone(),
        );
        side_out.set(Some((property.clone(), modifiers.clone(), stmt.clone())));

        let access = access_parser(
            expr.clone(),
            super::atoms::atom_parsers(expr.clone(), stmt.clone(), modifiers.clone()),
            source,
        );
        let logical = binary_chain(unary_parser(access));
        let closure = closure_parser(&expr);
        let conditional_expr = conditional_parser(&expr);
        let match_expr = match_parser(&expr);

        let full = choice((
            closure.clone(),
            conditional_expr.clone(),
            match_expr.clone(),
            logical.clone(),
        ));
        // `logical` is the only path left once the first token cannot start a
        // closure, so non-closure expressions skip the closure attempt. When
        // every path fails, the original four-arm choice re-runs so the
        // aggregated diagnostic is unchanged.
        let non_closure = choice((conditional_expr.clone(), match_expr.clone(), logical.clone()));
        custom(move |inp| {
            let before = inp.save();
            if looks_like_closure(inp) {
                match inp.parse(&closure) {
                    Ok(value) => return Ok(value),
                    Err(_) => inp.rewind(before.clone()),
                }
            }
            match inp.parse(&non_closure) {
                Ok(value) => Ok(value),
                Err(_) => {
                    inp.rewind(before);
                    inp.parse(&full)
                },
            }
        })
        .labelled("expression")
        .as_context()
        .boxed()
    })
    .boxed();

    let (property, modifiers, stmt) =
        side.take().expect("recursive expression grammar is defined eagerly");
    Grammar {
        expr,
        property,
        modifiers,
        stmt,
    }
}

pub(super) fn plan_body_parser<'src>(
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
fn access_parser<'src>(
    expr: ExprParser<'src>,
    base_atom: ExprParser<'src>,
    source: common::SourceIndex<'src>,
) -> ExprParser<'src> {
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
                Some(TokenKind::LParen) => {
                    let _ = inp.next_maybe();
                    let lparen_start = inp.span_since(&step_start).start;
                    inp.rewind(checkpoint.clone());
                    let crosses_newline = source.as_ref().is_some_and(|source| {
                        let (index, _) = source.as_ref();
                        let prev_line = index.byte_to_line_col(last_end).0;
                        let next_line = index.byte_to_line_col(lparen_start).0;
                        prev_line != next_line
                    });
                    if crosses_newline {
                        break;
                    }
                    match inp.parse(&call_step) {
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
                    }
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
                            let is_trailing_modifier =
                                crate::easing::parse_easing_expr(&index_expr).is_some()
                                    || matches!(index_expr, Expr::Duration(_) | Expr::Null)
                                    || matches!(
                                        &index_expr,
                                        Expr::Ident(name)
                                            if matches!(
                                                name.as_str(),
                                                "settle_in"
                                                    | "pop_in"
                                                    | "grow_in"
                                                    | "draw_in"
                                                    | "reveal_in"
                                                    | "wipe_in"
                                                    | "fade_in"
                                                    | "semantic"
                                                    | "none"
                                            )
                                    );
                            if separated && is_trailing_modifier {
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

pub(super) fn call_arguments<'src>(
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

/// `if <expr> { … } else if <expr> { … } else { … }` conditional expression.
fn conditional_parser<'src>(expr: &ExprParser<'src>) -> ExprParser<'src> {
    let expr = expr.clone();
    recursive(move |cond| {
        let else_branch = choice((cond, expr.clone().delimited_by(lbrace(), rbrace())));
        keyword("if")
            .ignore_then(expr.clone())
            .then(expr.clone().delimited_by(lbrace(), rbrace()))
            .then(keyword("else").ignore_then(else_branch))
            .map(|((condition, then_branch), else_branch)| {
                Expr::Conditional(Box::new(condition), Box::new(then_branch), Box::new(else_branch))
            })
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

/// Cheap syntactic lookahead for `ident =>` or `(params) =>`.
fn looks_like_closure<'src>(
    inp: &mut chumsky::input::InputRef<'src, '_, StrInput<'src>, ParserExtra<'src>>,
) -> bool {
    let before = inp.save();
    let first = inp.peek_maybe();
    let looks = match first.as_deref() {
        Some(TokenKind::Ident(_)) => {
            let _ = inp.next_maybe();
            peek_is_arrow(inp)
        },
        Some(TokenKind::LParen) => {
            let mut depth = 0usize;
            let mut closed = false;
            loop {
                match inp.next_maybe().as_deref() {
                    Some(TokenKind::LParen) => depth += 1,
                    Some(TokenKind::RParen) => {
                        depth -= 1;
                        if depth == 0 {
                            closed = true;
                            break;
                        }
                    },
                    None => break,
                    _ => {},
                }
            }
            closed && peek_is_arrow(inp)
        },
        _ => false,
    };
    inp.rewind(before);
    looks
}

fn peek_is_arrow<'src>(
    inp: &mut chumsky::input::InputRef<'src, '_, StrInput<'src>, ParserExtra<'src>>,
) -> bool {
    let peeked = inp.peek_maybe();
    matches!(peeked.as_deref(), Some(TokenKind::Arrow))
}
