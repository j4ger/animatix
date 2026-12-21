//! Parser helpers over [`crate::token`]'s lossless stream. Leaf combinators
//! match [`TokenKind`]s; the tokenizer handles whitespace and comments.

use chumsky::input::MapExtra;
use chumsky::prelude::*;

use super::token_parser::{self, TokErr, TokInput};
use crate::ast::*;
use crate::easing::parse_easing_expr;

// Type aliases

pub(crate) type ParserExtra<'src> = TokErr<'src>;
pub(crate) type StrInput<'src> = TokInput<'src>;
pub(crate) type ExprParser<'src> = Boxed<'src, 'src, StrInput<'src>, Expr, ParserExtra<'src>>;
pub(crate) type TimeParser<'src> = Boxed<'src, 'src, StrInput<'src>, Time, ParserExtra<'src>>;
pub(crate) type IdentParser<'src> = Boxed<'src, 'src, StrInput<'src>, String, ParserExtra<'src>>;
pub(crate) type PropertyParser<'src> =
    Boxed<'src, 'src, StrInput<'src>, Property, ParserExtra<'src>>;
pub(crate) type ModifierParser<'src> =
    Boxed<'src, 'src, StrInput<'src>, Modifier, ParserExtra<'src>>;
pub(crate) type ModifiersParser<'src> =
    Boxed<'src, 'src, StrInput<'src>, Vec<Modifier>, ParserExtra<'src>>;
pub(crate) type InlineItemsParser<'src> =
    Boxed<'src, 'src, StrInput<'src>, Vec<InlineItem>, ParserExtra<'src>>;
pub(crate) type StmtParser<'src> = Boxed<'src, 'src, StrInput<'src>, Stmt, ParserExtra<'src>>;
pub(crate) type SourceIndex<'src> =
    Option<std::sync::Arc<(crate::token::LineIndex<'src>, Option<crate::module::FileId>)>>;

/// Convert a parser byte range through the source's precomputed line index.
pub(crate) fn source_span(index: &SourceIndex<'_>, bytes: ByteSpan) -> Option<Span> {
    index.as_ref().map(|index| {
        let (index, file) = index.as_ref();
        let (start_line, start_col) = index.byte_to_line_col(bytes.start);
        let (end_line, end_col) = index.byte_to_line_col(bytes.end);
        Span {
            file: *file,
            ..Span::new(start_line + 1, start_col + 1, end_line + 1, end_col + 1)
        }
    })
}

// Identifier parser

/// Parse an identifier; the lexer already distinguishes [`crate::token::TokenKind::Keyword`].
pub(crate) fn ident<'src>() -> IdentParser<'src> {
    token_parser::ident().boxed()
}

/// Parse a keyword token as a bare identifier value, so keyword-named
/// enumeration values are expressible (e.g. `[strategy: match]`).
pub(crate) fn keyword_ident<'src>() -> ExprParser<'src> {
    select! { crate::token::TokenKind::Keyword(k) => Expr::Ident(k.as_str().to_string()) }.boxed()
}

/// Parse an identifier and record its occurrence with the given role.
pub(crate) fn ident_occ<'src>(kind: crate::occurrence::OccurrenceKind) -> IdentParser<'src> {
    ident_occ_with(kind, false)
}

/// Parse an identifier and record it as a declaration occurrence.
pub(crate) fn ident_decl_occ<'src>(kind: crate::occurrence::OccurrenceKind) -> IdentParser<'src> {
    ident_occ_with(kind, true)
}

fn ident_occ_with<'src>(
    kind: crate::occurrence::OccurrenceKind,
    declaration: bool,
) -> IdentParser<'src> {
    token_parser::ident()
        .map_with(move |name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            if declaration {
                crate::occurrence::record_declaration(kind, name.clone(), extra.span());
            } else {
                crate::occurrence::record(kind, name.clone(), extra.span());
            }
            name
        })
        .boxed()
}

/// Run in a fresh lexical scope, leaving it on success. Call only after
/// committing to the syntax: failed alternatives must not leak scopes.
pub(crate) fn scoped<'src, T: 'src>(
    parser: impl Parser<'src, StrInput<'src>, T, ParserExtra<'src>> + Clone + 'src,
) -> Boxed<'src, 'src, StrInput<'src>, T, ParserExtra<'src>> {
    scoped_with(parser, false)
}

/// Run in a fresh export-boundary scope (e.g. `evolve`), where `pub state`
/// declarations bind in the enclosing scope while private `state` stays local.
pub(crate) fn scoped_export_boundary<'src, T: 'src>(
    parser: impl Parser<'src, StrInput<'src>, T, ParserExtra<'src>> + Clone + 'src,
) -> Boxed<'src, 'src, StrInput<'src>, T, ParserExtra<'src>> {
    scoped_with(parser, true)
}

fn scoped_with<'src, T: 'src>(
    parser: impl Parser<'src, StrInput<'src>, T, ParserExtra<'src>> + Clone + 'src,
    export_boundary: bool,
) -> Boxed<'src, 'src, StrInput<'src>, T, ParserExtra<'src>> {
    empty::<StrInput<'src>, ParserExtra<'src>>()
        .map_with(move |(), _: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            if export_boundary {
                crate::occurrence::push_export_boundary_scope();
            } else {
                crate::occurrence::push_scope();
            }
        })
        .then(parser)
        .then(empty::<StrInput<'src>, ParserExtra<'src>>().map_with(
            |(), _: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                crate::occurrence::pop_scope();
            },
        ))
        .map(|(((), value), ())| value)
        .boxed()
}

// Dotted identifier parser

/// Parse a dotted identifier path and record every segment with `kind`.
pub(crate) fn dotted_ident_occ<'src>(
    kind: crate::occurrence::OccurrenceKind,
) -> impl Parser<'src, StrInput<'src>, Vec<String>, ParserExtra<'src>> + Clone {
    ident_occ(kind)
        .separated_by(token_parser::punct(crate::token::TokenKind::Dot))
        .at_least(1)
        .collect()
}

// Indexed dotted identifier parser (for targets/assignments)

/// One parsed `[ ... ]` suffix on a target segment.
#[derive(Clone)]
enum TargetIndex {
    /// `[expr]`
    Single(Expr),
    /// `[*]`
    Wildcard,
    /// `[start..=end]`
    Slice(Expr, Expr),
}

/// Parse a dotted path where each segment may carry a static integer array
/// index, a runtime index expression, a `[*]` wildcard or a `[start..=end]`
/// inclusive slice, returning `(segment, was_indexed)`.
pub(crate) fn indexed_dotted_ident_with_meta<'src>(
    expr: ExprParser<'src>,
) -> impl Parser<'src, StrInput<'src>, Vec<(TargetSegment, bool)>, ParserExtra<'src>> + Clone {
    let index_value = expr;
    let wildcard = token_parser::punct(crate::token::TokenKind::Star)
        .then_ignore(token_parser::punct(crate::token::TokenKind::RBracket))
        .to(TargetIndex::Wildcard);
    let slice = index_value
        .clone()
        .then_ignore(token_parser::punct(crate::token::TokenKind::RangeInclusive))
        .then(index_value.clone())
        .then_ignore(token_parser::punct(crate::token::TokenKind::RBracket))
        .map(|(start, end)| TargetIndex::Slice(start, end));
    // Python-style `[start:end]` and half-open `[start..end]` are not the
    // supported slice syntax; diagnose them with a fix-it but recover as an
    // inclusive slice so one mistake yields one diagnostic.
    let fixit_separator = choice((
        token_parser::punct(crate::token::TokenKind::Colon).to(()),
        token_parser::punct(crate::token::TokenKind::Dot)
            .then(token_parser::punct(crate::token::TokenKind::Dot))
            .to(()),
    ));
    let fixit = index_value
        .clone()
        .then(fixit_separator)
        .then(index_value.clone())
        .then_ignore(token_parser::punct(crate::token::TokenKind::RBracket))
        .validate(|((start, ()), end), extra, emitter| {
            emitter.emit(super::error::rule_error(
                extra.span(),
                "diagnostic-parse-array-slice",
                "Animatix array slices use inclusive range syntax `arr[start..=end]`; \
                 replace `:` or `..` with `..=` (e.g. `arr[0..=3]`)",
                None,
            ));
            TargetIndex::Slice(start, end)
        });
    let single = index_value
        .then_ignore(token_parser::punct(crate::token::TokenKind::RBracket))
        .map(TargetIndex::Single);

    let index = token_parser::punct(crate::token::TokenKind::LBracket)
        .ignore_then(choice((wildcard, slice, fixit, single)))
        .or_not();

    let segment = ident()
        .map_with(|name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (name, extra.span())
        })
        .then(index)
        .map(|((name, span), index)| (name, span, index));

    segment
        .separated_by(token_parser::punct(crate::token::TokenKind::Dot))
        .at_least(1)
        .collect::<Vec<_>>()
        .map(|segments| {
            let count = segments.len();
            segments
                .into_iter()
                .enumerate()
                .map(|(idx, (name, span, index))| {
                    let has_index = index.is_some();
                    // A single unindexed segment (`scale = 1`) targets a
                    // property/variable; an indexed single segment
                    // (`sorted[0] = "9"`) targets an actor label; dotted
                    // targets start with a label and finish with the property.
                    let kind = if (count == 1 && !has_index) || idx > 0 {
                        crate::occurrence::OccurrenceKind::Property
                    } else {
                        crate::occurrence::OccurrenceKind::Label
                    };
                    crate::occurrence::record(kind, name.clone(), span);
                    let seg = match index {
                        Some(TargetIndex::Single(Expr::Num(n))) if n.trunc() == n && n >= 0.0 => {
                            TargetSegment::Static(format!("{}__{}", name, n as usize))
                        },
                        Some(TargetIndex::Single(e)) => TargetSegment::Indexed {
                            base: name,
                            index: Box::new(e),
                        },
                        Some(TargetIndex::Wildcard) => TargetSegment::Wildcard { base: name },
                        Some(TargetIndex::Slice(start, end)) => TargetSegment::Slice {
                            base: name,
                            start: Box::new(start),
                            end: Box::new(end),
                        },
                        None => TargetSegment::Static(name),
                    };
                    (seg, has_index)
                })
                .collect()
        })
}

// Type identifier parser

/// Parse a type identifier: an identifier starting with an uppercase letter.
pub(crate) fn type_ident<'src>() -> IdentParser<'src> {
    token_parser::ident()
        .map_with(|name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (name, extra.span())
        })
        .filter(|(name, _): &(String, ByteSpan)| {
            name.chars().next().is_some_and(|c| c.is_uppercase())
        })
        .map_with(|(name, span), _: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            crate::occurrence::record(crate::occurrence::OccurrenceKind::Type, name.clone(), span);
            name
        })
        .boxed()
}

// Label expression parser

/// Parse a label expression: `name` or `name[index_expr]`.
pub(crate) fn label_expr<'src>(
    expr: impl Parser<'src, StrInput<'src>, Expr, ParserExtra<'src>> + Clone + 'src,
) -> Boxed<'src, 'src, StrInput<'src>, (String, Option<Expr>, ByteSpan), ParserExtra<'src>> {
    ident()
        .map_with(|name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            (name, extra.span())
        })
        .then(
            expr.clone()
                .delimited_by(
                    token_parser::punct(crate::token::TokenKind::LBracket),
                    token_parser::punct(crate::token::TokenKind::RBracket),
                )
                .or_not(),
        )
        .map(|((name, span), index)| (name, index, span))
        .boxed()
}

// String literal parsers

/// Parse a quoted string literal without interpolation, returning `Expr::Str`.
/// Used in pattern positions (`match` arms) where interpolation is not allowed.
pub(crate) fn string_literal<'src>()
-> impl Parser<'src, StrInput<'src>, Expr, ParserExtra<'src>> + Clone {
    token_parser::string().map(Expr::Str)
}

/// Parse an expression-position string literal: double-quoted strings undergo
/// `{expr}` interpolation lowering; single-quoted and raw strings stay literal.
pub(crate) fn interpolated_string_literal<'src>()
-> impl Parser<'src, StrInput<'src>, Expr, ParserExtra<'src>> + Clone {
    token_parser::string_with_kind().map(|(raw, interpolate)| {
        if interpolate {
            super::interpolation::lower_interpolated_string(&raw)
        } else {
            Expr::Str(raw)
        }
    })
}

/// Parsed keyframe header before cues and body statements are attached.
#[derive(Clone, Debug)]
pub(crate) enum ParsedKeyframeHeader {
    Absolute {
        time: Time,
        modifiers: Vec<Modifier>,
    },
    Relative {
        offset: Time,
        modifiers: Vec<Modifier>,
    },
    RelativeEnd {
        offset: Option<Time>,
        negative: bool,
        modifiers: Vec<Modifier>,
    },
}

/// Parse an absolute (`#2s`), relative-start (`#+1s`), or relative-end (`#>`,
/// `#>0.4s`, `#>-0.2s`, `#>(expr)`) keyframe header with optional trailing
/// block modifiers (`[1.75s, in_out]`). Records `header_kind` on the time
/// header span before `[modifiers]`.
pub(crate) fn keyframe_header<'src>(
    expr: ExprParser<'src>,
    time_with_expr: TimeParser<'src>,
    modifiers: ModifiersParser<'src>,
    header_kind: crate::highlight::HeaderKind,
) -> Boxed<'src, 'src, StrInput<'src>, ParsedKeyframeHeader, ParserExtra<'src>> {
    let hash_gt = token_parser::hash()
        .map_with(|(), extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            extra.span()
        })
        .then(token_parser::gt().map_with(
            |(), extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| extra.span(),
        ))
        .filter(|(hash_span, gt_span)| hash_span.end == gt_span.start)
        .map(|(_, gt_span)| gt_span);

    let computed_with_start = token_parser::lparen()
        .map_with(|(), extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
            extra.span().start
        })
        .then(expr.then_ignore(token_parser::rparen()).map(|e| Time::Expression(Box::new(e))));

    let relative_end_offset = {
        let neg_time = token_parser::minus()
            .map_with(|(), extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                extra.span()
            })
            .then(choice((
                token_parser::standard_time().map(|t| (t, None)),
                computed_with_start.clone().map(|(start, t)| (t, Some(start))),
            )))
            .filter(|(minus_span, (_, expr_start))| {
                expr_start.is_none_or(|start| minus_span.end == start)
            })
            .map(|(_, (t, _))| (Some(t), true, None));
        let pos_time = token_parser::standard_time().map(|t| (Some(t), false, None));
        let pos_expr = computed_with_start.map(|(start, t)| (Some(t), false, Some(start)));
        choice((neg_time, pos_time, pos_expr)).or_not()
    };

    let relative_end = hash_gt
        .then(relative_end_offset)
        .filter(|(gt_span, offset)| {
            offset
                .as_ref()
                .and_then(|(_, _, expr_start)| *expr_start)
                .is_none_or(|s| gt_span.end == s)
        })
        .then_ignore(token_parser::colon().or_not())
        .map_with(move |(_, offset), extra| {
            crate::occurrence::record_header(extra.span(), header_kind);
            match offset {
                Some((t, negative, _)) => (t, negative),
                None => (None, false),
            }
        })
        .then(modifiers.clone())
        .map(|((offset, negative), mods)| ParsedKeyframeHeader::RelativeEnd {
            offset,
            negative,
            modifiers: mods,
        });

    let abs_or_rel = token_parser::hash()
        .ignore_then(token_parser::plus().or_not())
        .then(time_with_expr)
        .then_ignore(token_parser::colon().or_not())
        .map_with(move |header, extra| {
            crate::occurrence::record_header(extra.span(), header_kind);
            header
        })
        .then(modifiers)
        .map(|((is_relative, time), mods)| {
            if is_relative.is_some() {
                ParsedKeyframeHeader::Relative {
                    offset: time,
                    modifiers: mods,
                }
            } else {
                ParsedKeyframeHeader::Absolute {
                    time,
                    modifiers: mods,
                }
            }
        });

    choice((relative_end, abs_or_rel)).boxed()
}

// Time literal parser

/// Parse a time literal: `2s`, `500ms`, or `1.5s`.
pub(crate) fn time<'src>() -> TimeParser<'src> {
    token_parser::time().boxed()
}

/// Parse a keyframe time literal or a computed parenthesized expression.
pub(crate) fn time_with_expr<'src>(expr: ExprParser<'src>) -> TimeParser<'src> {
    let computed = expr
        .delimited_by(token_parser::lparen(), token_parser::rparen())
        .map(|expr| Time::Expression(Box::new(expr)));
    token_parser::time().or(computed).boxed()
}

// Expression with span helper

/// Wrap an expression parser to capture the byte span of the parsed value.
pub(crate) fn expr_with_span<'src>(
    expr: impl Parser<'src, StrInput<'src>, Expr, ParserExtra<'src>> + Clone + 'src,
) -> Boxed<'src, 'src, StrInput<'src>, (Expr, ByteSpan), ParserExtra<'src>> {
    expr.map_with(|value, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
        (value, extra.span())
    })
    .boxed()
}

// Property parser

/// Parse a property assignment: `name: value`.
pub(crate) fn property<'src>(
    expr: impl Parser<'src, StrInput<'src>, Expr, ParserExtra<'src>> + Clone + 'src,
) -> PropertyParser<'src> {
    let loop_property_name = select! {
        crate::token::TokenKind::Keyword(k) if k == "loop" => k
    }
    .map_with(|name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
        crate::occurrence::record(
            crate::occurrence::OccurrenceKind::Property,
            name.clone(),
            extra.span(),
        );
        name
    });
    let property_name = dotted_ident_occ(crate::occurrence::OccurrenceKind::Property)
        .map(|parts: Vec<String>| parts.join("."))
        .or(loop_property_name);

    let in_keyword = select! {
        crate::token::TokenKind::Keyword(k) if k == "in" => Expr::Ident("in".to_string())
    };

    let ease_property = select! {
        crate::token::TokenKind::Ident(name) if name == "ease" => name
    }
    .map_with(|name, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
        crate::occurrence::record(
            crate::occurrence::OccurrenceKind::Property,
            name.clone(),
            extra.span(),
        );
        name
    })
    .then_ignore(token_parser::colon())
    .then(expr_with_span(in_keyword.or(expr.clone())))
    .map(|(name, (value, value_span))| {
        if parse_easing_expr(&value).is_some() {
            crate::occurrence::mark_enum_value(&value, value_span);
        }
        Property {
            name,
            value,
            value_span: Some(value_span),
            trailing_comment: None,
        }
    });

    let general_property = property_name
        .then_ignore(token_parser::colon())
        .then(expr_with_span(expr))
        .map(|(name, (value, value_span))| {
            if crate::occurrence::is_builtin_enum_property_value(&name, &value) {
                crate::occurrence::mark_enum_value(&value, value_span);
            }
            Property {
                name,
                value,
                value_span: Some(value_span),
                trailing_comment: None,
            }
        });

    choice((ease_property, general_property)).labelled("property").boxed()
}

// Modifier parser

/// Parse a single modifier: `name: value`, `2s`, bare easing (including `in`), or any expression.
pub(crate) fn modifier<'src>(
    expr: impl Parser<'src, StrInput<'src>, Expr, ParserExtra<'src>> + Clone + 'src,
    time: impl Parser<'src, StrInput<'src>, Time, ParserExtra<'src>> + Clone + 'src,
    play_transition: bool,
) -> ModifierParser<'src> {
    let in_keyword = select! {
        crate::token::TokenKind::Keyword(k) if k == "in" => Expr::Ident("in".to_string())
    };

    choice((
        ident().or(select! { crate::token::TokenKind::Keyword(k) => k })
            .map_with(|name, extra| (name, extra.span()))
            .then_ignore(token_parser::colon())
            .then(expr_with_span(choice((time.clone().map(time_to_expr), keyword_ident().or(expr.clone())))))
            .map(|((name, key), (value, span))| {
                if name == "ease" && parse_easing_expr(&value).is_some() {
                    crate::occurrence::mark_enum_value(&value, span);
                }
                crate::occurrence::record(crate::occurrence::OccurrenceKind::Modifier, name.clone(), key);
                Modifier { name: Some(name), value }
            }),
        time.clone().map(|t| Modifier {
            name: None,
            value: time_to_expr(t),
        }),
        expr_with_span(in_keyword.or(expr.clone())).map(move |(value, span)| {
            if (play_transition
                && matches!(&value, Expr::Ident(name) if crate::transition_registry::find(name).is_some()))
                || parse_easing_expr(&value).is_some()
            {
                crate::occurrence::mark_enum_value(&value, span);
            }
            Modifier { name: None, value }
        }),
    ))
    .boxed()
}

fn time_to_expr(time: Time) -> Expr {
    match time {
        Time::Seconds(seconds) => Expr::Duration(seconds),
        Time::Milliseconds(milliseconds) => Expr::Duration(milliseconds as f64 / 1000.0),
        Time::Expression(expr) => *expr,
        other => Expr::Ident(crate::diag_format::format_time(&other)),
    }
}

// Modifiers list parser

/// Parse a bracketed modifier list: `[2s, ease: bounce]`.
pub(crate) fn modifiers<'src>(
    modifier: impl Parser<'src, StrInput<'src>, Modifier, ParserExtra<'src>> + Clone + 'src,
) -> ModifiersParser<'src> {
    modifier
        .separated_by(token_parser::comma())
        .collect::<Vec<_>>()
        .delimited_by(
            token_parser::punct(crate::token::TokenKind::LBracket),
            token_parser::punct(crate::token::TokenKind::RBracket),
        )
        .or_not()
        .map(|m: Option<Vec<Modifier>>| m.unwrap_or_default())
        .labelled("modifier list")
        .as_context()
        .boxed()
}

// Easing extraction

/// Consume a valid `ease:` or bare easing modifier (`in_out`, `expo_out`,
/// `cubic_bezier(0.16, 1, 0.3, 1)`). [`parse_easing_call`] owns arity.
/// Keep unknown values for build's `parse_timing_modifiers` diagnostics.
pub(crate) fn extract_easing(modifiers: &mut Vec<Modifier>) -> Option<crate::easing::Easing> {
    let mut easing = None;
    modifiers.retain(|m| {
        if (m.name.as_deref() == Some("ease") || m.name.is_none())
            && let Some(parsed) = parse_easing_expr(&m.value)
        {
            easing = Some(parsed);
            return false;
        }
        true
    });
    easing
}

/// A numbered or unnumbered slide step at a statement boundary.
pub(crate) fn step_marker<'src>() -> StmtParser<'src> {
    token_parser::hash()
        .ignore_then(select! {
            crate::token::TokenKind::Keyword(k) if k == "step" || k == "pause" => (),
            crate::token::TokenKind::Ident(i) if i == "step" || i == "pause" => (),
        })
        .then(token_parser::number().or_not())
        .map_with(|(_, num), extra| {
            crate::occurrence::record_header(extra.span(), crate::highlight::HeaderKind::Keyframe);
            Stmt::Step {
                index: num.map(|n| n as u64),
                span: None,
            }
        })
        .labelled("step marker")
        .boxed()
}
