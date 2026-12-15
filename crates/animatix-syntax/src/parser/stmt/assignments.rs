//! Assignment and reactive binding statement parsers.

use chumsky::input::MapExtra;
use chumsky::prelude::*;

use super::super::common::{self, ParserExtra, StmtParser, StrInput};
use super::super::error::rule_error;
use super::super::token_parser::*;
use super::StmtCtx;
use crate::ast::*;

pub(super) fn assignment_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    ctx.target
        .clone()
        .then(assignment_op())
        .then(ctx.expr.clone().map_with(
            |value, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                (value, extra.span())
            },
        ))
        .then(ctx.modifiers.clone())
        .try_map(move |(((path, op), (value, value_span)), mut modifiers), span| {
            if path.is_empty() {
                Err(rule_error(
                    span,
                    "diagnostic-parse-assignment-target",
                    "assignment target must be a property name or actor.property path",
                    None,
                ))
            } else if path.len() == 1 {
                let (seg, has_index) = path.into_iter().next().unwrap();
                let easing = common::extract_easing(&mut modifiers);
                if has_index {
                    Ok(Stmt::Assignment {
                        target: vec![seg],
                        property: String::new(),
                        op,
                        value,
                        modifiers,
                        easing,
                        value_span: Some(value_span),
                        span: common::source_span(&source, span),
                    })
                } else {
                    let property = match seg {
                        TargetSegment::Static(s) => s,
                        TargetSegment::Indexed { .. }
                        | TargetSegment::Wildcard { .. }
                        | TargetSegment::Slice { .. } => {
                            return Err(rule_error(
                                span,
                                "diagnostic-parse-indexed-property",
                                "indexed target cannot be a property name",
                                None,
                            ));
                        },
                    };
                    Ok(Stmt::Assignment {
                        target: vec![],
                        property,
                        op,
                        value,
                        modifiers,
                        easing,
                        value_span: Some(value_span),
                        span: common::source_span(&source, span),
                    })
                }
            } else {
                let property = match path.last() {
                    Some((TargetSegment::Static(s), false)) => s.clone(),
                    Some((_, true))
                    | Some((
                        TargetSegment::Indexed { .. }
                        | TargetSegment::Wildcard { .. }
                        | TargetSegment::Slice { .. },
                        _,
                    )) => {
                        return Err(rule_error(
                            span,
                            "diagnostic-parse-index-on-property",
                            "array index cannot appear on the property segment (e.g. use bars[i].color, not a.b[i])",
                            None,
                        ));
                    },
                    None => {
                        return Err(rule_error(
                            span,
                            "diagnostic-parse-assignment-property",
                            "assignment target must include a property name",
                            None,
                        ));
                    },
                };
                let target = path[..path.len() - 1].iter().map(|(seg, _)| seg.clone()).collect();
                let easing = common::extract_easing(&mut modifiers);
                Ok(Stmt::Assignment {
                    target,
                    property,
                    op,
                    value,
                    modifiers,
                    easing,
                    value_span: Some(value_span),
                    span: common::source_span(&source, span),
                })
            }
        })
        .labelled("assignment")
        .as_context()
        .boxed()
}

/// Which of `=`, `+=`, `-=`, or `*=` an assignment uses.
fn assignment_op<'src>() -> impl Parser<'src, StrInput<'src>, AssignOp, ParserExtra<'src>> + Clone {
    choice((
        plus_assign().to(AssignOp::AddAssign),
        minus_assign().to(AssignOp::SubAssign),
        star_assign().to(AssignOp::MulAssign),
        assign().to(AssignOp::Set),
    ))
}

pub(super) fn reactive_binding_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    ctx.target
        .clone()
        .then_ignore(reactive_assign())
        .then(ctx.expr.clone().map_with(
            |value, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                (value, extra.span())
            },
        ))
        .try_map(|(path, (value, value_span)), span| {
            if path.len() < 2 {
                Err(rule_error(
                    span,
                    "diagnostic-parse-reactive-target",
                    "reactive binding target must include an actor label and a property (e.g. 'actor.prop := expr')",
                    None,
                ))
            } else {
                let property = match path.last() {
                    Some((TargetSegment::Static(s), false)) => s.clone(),
                    Some((_, true))
                    | Some((
                        TargetSegment::Indexed { .. }
                        | TargetSegment::Wildcard { .. }
                        | TargetSegment::Slice { .. },
                        _,
                    )) => {
                        return Err(rule_error(
                            span,
                            "diagnostic-parse-index-on-property",
                            "array index cannot appear on the property segment (e.g. use bars[i].color, not a.b[i])",
                            None,
                        ));
                    },
                    None => {
                        return Err(rule_error(
                            span,
                            "diagnostic-parse-reactive-property",
                            "reactive binding target must include a property name",
                            None,
                        ));
                    },
                };
                let target = path[..path.len() - 1].iter().map(|(seg, _)| seg.clone()).collect();
                Ok(Stmt::ReactiveBinding {
                    target,
                    property,
                    value,
                    value_span: Some(value_span),
                    span: None,
                })
            }
        })
        .labelled("reactive binding")
        .boxed()
}
