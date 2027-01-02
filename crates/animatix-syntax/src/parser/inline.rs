//!
//! Inline item parser for the Animatix parser.
//!
//! This module provides the [`FlatItem`] type (internal flat representation
//! used during parsing) and the [`parser()`] function that builds the inline
//! items combinator.

use super::error::rule_error;
use std::cell::RefCell;
use std::rc::Rc;

use chumsky::input::MapExtra;
use chumsky::prelude::*;

use super::common::{self, ExprParser, InlineItemsParser, ParserExtra, StrInput};
use super::token_parser::*;
use crate::ast::*;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::occurrence::OccurrenceKind;
use crate::token::TokenKind;

/// Internal flat representation of items parsed inside an actor block.
#[derive(Clone)]
pub(crate) enum FlatItem {
    /// `label: Type(args...) [modifiers] [{ children }]`
    Labeled(
        String,
        Option<Expr>,
        String,
        Vec<PositionalArg>,
        Vec<Property>,
        Vec<Modifier>,
        Vec<InlineItem>,
        Option<Span>,
    ),
    /// `Type(args...) [modifiers] [{ children }]`
    Anonymous(String, Vec<PositionalArg>, Vec<Property>, Vec<Modifier>, Vec<InlineItem>),
    /// `name: value`
    Prop(Property, ByteSpan),
    /// `{ children }` — attaches to preceding item
    Children(Vec<InlineItem>),
    Modifiers(Vec<Modifier>),
    /// `@slot [modifiers]` in component definition blocks
    SlotMarker(Vec<Modifier>),
    /// `@slotname [modifiers] { items }` in component instantiation blocks
    SlotFill(String, Vec<Modifier>, Vec<InlineItem>),
    /// `for item, i in list { ... }` or `for (a, b) in list { ... }` inside container children
    ForLoop(LoopPattern, Option<String>, Expr, Vec<InlineItem>, Option<Span>),
    /// A function call or timeline plan placed in the containing actor's body.
    Expr(Expr, Option<Span>),
    /// `let name = value` inside a container or inline `for` block.
    LetDecl(String, Expr, Option<Span>),
}

/// Build the inline items parser.
pub(crate) fn parser<'src>(
    expr: ExprParser<'src>,
    property: impl Parser<'src, StrInput<'src>, Property, ParserExtra<'src>> + Clone + 'src,
    modifiers: impl Parser<'src, StrInput<'src>, Vec<Modifier>, ParserExtra<'src>> + Clone + 'src,
    warnings: Rc<RefCell<Vec<Diagnostic>>>,
    source: common::SourceIndex<'src>,
) -> InlineItemsParser<'src> {
    let type_ident = super::actor_args::qualified_type_ident();
    let label_expr = common::label_expr(expr.clone());
    let actor_args = super::actor_args::actor_args(expr.clone());

    let inline_items = recursive(|inline_items| {
        let label_source = source.clone();
        let children_block = inline_items
            .clone()
            .delimited_by(lbrace(), rbrace())
            .or_not()
            .map(|c| c.unwrap_or_default());

        let for_inline_index =
            comma().ignore_then(common::ident_decl_occ(OccurrenceKind::Variable)).or_not();

        let slot_fill = at()
            .ignore_then(common::ident())
            .then(modifiers.clone())
            .then(inline_items.clone().delimited_by(lbrace(), rbrace()))
            .map(|((name, mods), items)| FlatItem::SlotFill(name, mods, items));
        let let_source = source.clone();
        let let_item = keyword("let")
            .ignore_then(common::ident_decl_occ(OccurrenceKind::Variable))
            .then_ignore(assign())
            .then(expr.clone())
            .map_with(
                move |(name, value), extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                    let span = common::source_span(&let_source, extra.span());
                    FlatItem::LetDecl(name, value, span)
                },
            );
        let slot_marker = at_slot().ignore_then(modifiers.clone()).map(FlatItem::SlotMarker);
        let for_item = {
            let for_source = source.clone();
            let loop_var_pat = common::ident_decl_occ(OccurrenceKind::Variable)
                .map(LoopPattern::Single)
                .or(common::ident_decl_occ(OccurrenceKind::Variable)
                    .separated_by(comma())
                    .collect::<Vec<_>>()
                    .delimited_by(lparen(), rparen())
                    .map(LoopPattern::Tuple));
            keyword("for")
                .ignore_then(common::scoped(
                    loop_var_pat
                        .then(for_inline_index)
                        .then_ignore(keyword("in"))
                        .then(expr.clone())
                        .then(common::scoped(
                            inline_items.clone().delimited_by(lbrace(), rbrace()),
                        )),
                ))
                .map_with(
                    move |(((var, index_var), iterable), body),
                          extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                        let span = common::source_span(&for_source, extra.span());
                        FlatItem::ForLoop(var, index_var, iterable, body, span)
                    },
                )
        };
        let labeled = label_expr
            .clone()
            .then_ignore(colon())
            .then(type_ident.clone())
            .then(actor_args.clone())
            .then(modifiers.clone())
            .then(children_block.clone())
            .map(
                move |(
                    ((((label, array_index, label_span), ty), (positional_args, props)), mods),
                    children,
                )| {
                    crate::occurrence::record_declaration(
                        OccurrenceKind::Label,
                        label.clone(),
                        label_span,
                    );
                    FlatItem::Labeled(
                        label,
                        array_index,
                        ty,
                        positional_args,
                        props,
                        mods,
                        children,
                        common::source_span(&label_source, label_span),
                    )
                },
            );
        let anonymous = underscore()
            .then_ignore(colon())
            .or_not()
            .ignore_then(type_ident.clone())
            .then(actor_args.clone())
            .then(modifiers.clone())
            .then(children_block.clone())
            .map(|(((ty, (positional_args, props)), mods), children)| {
                FlatItem::Anonymous(ty, positional_args, props, mods, children)
            });
        let prop_item = property.clone().map_with(
            |p, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                FlatItem::Prop(p, extra.span())
            },
        );
        let children =
            inline_items.clone().delimited_by(lbrace(), rbrace()).map(FlatItem::Children);
        let mods_item = modifiers.clone().filter(|m| !m.is_empty()).map(FlatItem::Modifiers);
        let expr_item = {
            let expr = expr.clone().try_map(container_body_expr);
            let source = source.clone();
            expr.map_with(
                move |expr, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                    let span = common::source_span(&source, extra.span());
                    FlatItem::Expr(expr, span)
                },
            )
        };
        let full = choice((
            slot_fill.clone(),
            slot_marker.clone(),
            for_item.clone(),
            let_item.clone(),
            labeled.clone(),
            anonymous.clone(),
            prop_item.clone(),
            children.clone(),
            mods_item.clone(),
            expr_item.clone(),
        ));

        // First-token dispatch: a plain `name: value` property skips the
        // backtracking label/actor arms, and calls skip the earlier arms.
        let flat_item = custom(move |inp| {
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
                Some(TokenKind::At) => attempt!(slot_fill),
                Some(TokenKind::AtSlot) => attempt!(slot_marker),
                Some(TokenKind::Keyword(word)) if word == "for" => attempt!(for_item),
                Some(TokenKind::Keyword(word)) if word == "let" => attempt!(let_item),
                Some(TokenKind::LBrace) => attempt!(children),
                Some(TokenKind::LBracket) => attempt!(mods_item),
                Some(TokenKind::Underscore) => attempt!(anonymous),
                Some(TokenKind::Ident(name)) => match inline_start(inp) {
                    Some(InlineStart::Labeled) => {
                        attempt!(labeled);
                        attempt!(prop_item);
                    },
                    Some(InlineStart::Property) => attempt!(prop_item),
                    None => {
                        if name.chars().next().is_some_and(|c| c.is_uppercase()) {
                            attempt!(anonymous);
                        } else {
                            attempt!(expr_item);
                        }
                    },
                },
                _ => {},
            }
            inp.rewind(before);
            inp.parse(&full)
        });
        let w = warnings.clone();
        flat_item
            .separated_by(comma().or_not())
            .allow_trailing()
            .collect::<Vec<_>>()
            .map(move |items| collect_inline_items(items, &w))
    });

    inline_items.boxed()
}

fn collect_inline_items(
    items: Vec<FlatItem>,
    warnings: &Rc<RefCell<Vec<Diagnostic>>>,
) -> Vec<InlineItem> {
    let mut result = Vec::new();
    for item in items {
        match item {
            FlatItem::Labeled(
                label,
                array_index,
                ty,
                positional_args,
                props,
                mods,
                children,
                span,
            ) => {
                result.push(InlineItem::Labeled {
                    label,
                    span,
                    array_index,
                    ty,
                    positional_args,
                    props,
                    modifiers: mods,
                    children,
                });
            },
            FlatItem::Anonymous(ty, positional_args, props, mods, children) => {
                result.push(InlineItem::Anonymous {
                    ty,
                    positional_args,
                    props,
                    modifiers: mods,
                    children,
                });
            },
            FlatItem::Prop(p, span) => match result.last_mut() {
                Some(InlineItem::Labeled { props, .. } | InlineItem::Anonymous { props, .. }) => {
                    props.push(p);
                },
                _ => push_braced_property_warning(&p, span, warnings),
            },
            FlatItem::Modifiers(mods) => {
                if let Some(
                    InlineItem::Labeled { modifiers, .. } | InlineItem::Anonymous { modifiers, .. },
                ) = result.last_mut()
                {
                    modifiers.extend(mods);
                }
            },
            FlatItem::Children(children) => {
                if let Some(
                    InlineItem::Labeled { children: c, .. }
                    | InlineItem::Anonymous { children: c, .. },
                ) = result.last_mut()
                {
                    *c = children;
                }
            },
            FlatItem::SlotMarker(modifiers) => result.push(InlineItem::SlotMarker { modifiers }),
            FlatItem::ForLoop(var, index_var, iterable, body, span) => {
                result.push(InlineItem::ForLoop {
                    var,
                    index_var,
                    iterable,
                    body,
                    span,
                });
            },
            FlatItem::SlotFill(name, modifiers, items) => {
                result.push(InlineItem::SlotFill {
                    slot: name,
                    modifiers,
                    items,
                });
            },
            FlatItem::Expr(expr, span) => result.push(InlineItem::Expr(expr, span)),
            FlatItem::LetDecl(name, value, span) => {
                result.push(InlineItem::LetDecl { name, value, span });
            },
        }
    }
    result
}

fn push_braced_property_warning(
    prop: &Property,
    span: ByteSpan,
    warnings: &Rc<RefCell<Vec<Diagnostic>>>,
) {
    let prop_name = &prop.name;
    let location_span = prop.value_span.unwrap_or(span);
    warnings.borrow_mut().push(
        Diagnostic::warning(
            DiagnosticCode::BracedPropertySilentDrop,
            DiagnosticPhase::Parse,
            format!(
                "property '{prop_name}' inside braces has no preceding actor to attach to; properties must be declared before the children block, e.g. 'Type, {prop_name}: value'"
            ),
        )
        .with_location(0, 0, location_span.start..location_span.end),
    );
}

fn container_body_expr<'src>(
    expr: Expr,
    span: ByteSpan,
) -> Result<Expr, Rich<'src, crate::token::TokenKind, ByteSpan>> {
    match expr {
        Expr::Call(..) | Expr::Timeline(..) | Expr::Sequence(..) | Expr::Stagger { .. } => Ok(expr),
        _ => Err(rule_error(
            span,
            "diagnostic-parse-container-expression",
            "container body expressions must be calls or timeline values",
            None,
        )),
    }
}

/// What an `Ident ...` inline item resolves to after lookahead.
enum InlineStart {
    /// `label: Type...` — the token after the colon is an uppercase type.
    Labeled,
    /// `label: value` — a property.
    Property,
}

/// Look past `label[expr]? :` to classify the item without parsing it.
fn inline_start<'src>(
    inp: &mut chumsky::input::InputRef<'src, '_, StrInput<'src>, ParserExtra<'src>>,
) -> Option<InlineStart> {
    let before = inp.save();
    let _ = inp.next_maybe();
    if matches!(peek_kind(inp), Some(TokenKind::LBracket)) {
        let mut depth = 0usize;
        loop {
            match inp.next_maybe().as_deref() {
                Some(TokenKind::LBracket) => depth += 1,
                Some(TokenKind::RBracket) => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                },
                None => break,
                _ => {},
            }
        }
    }
    let start = match peek_kind(inp) {
        Some(TokenKind::Colon) => {
            let _ = inp.next_maybe();
            // Walk an optional `ns::sub::Type` path so lowercase namespace prefixes
            // (e.g. `badge: ui::Badge`) and namespaced constants (`color: mat::STEEL`)
            // are classified by their final segment.
            if let Some(TokenKind::Ident(name)) = peek_kind(inp) {
                let mut last_starts_upper = name.chars().next().is_some_and(|c| c.is_uppercase());
                let mut last_has_lowercase = name.chars().any(|c| c.is_lowercase());
                let _ = inp.next_maybe();
                while matches!(peek_kind(inp), Some(TokenKind::ColonColon)) {
                    let _ = inp.next_maybe();
                    if let Some(TokenKind::Ident(seg)) = peek_kind(inp) {
                        last_starts_upper = seg.chars().next().is_some_and(|c| c.is_uppercase());
                        last_has_lowercase = seg.chars().any(|c| c.is_lowercase());
                        let _ = inp.next_maybe();
                    } else {
                        last_starts_upper = false;
                        break;
                    }
                }
                if last_starts_upper {
                    let next = peek_kind(inp);
                    if is_expr_continuation(next) {
                        Some(InlineStart::Property)
                    } else if matches!(next, Some(TokenKind::LBracket)) {
                        // PascalCase types followed by `[` are actor modifiers (e.g.
                        // `card: Rect [opacity: 0.5]`), whereas ALL-CAPS names followed
                        // by `[` are indexed constant expressions (e.g. `x: ITEMS[0]`).
                        if last_has_lowercase {
                            Some(InlineStart::Labeled)
                        } else {
                            Some(InlineStart::Property)
                        }
                    } else if last_has_lowercase
                        || matches!(next, Some(TokenKind::LParen | TokenKind::LBrace))
                    {
                        Some(InlineStart::Labeled)
                    } else {
                        // Bare ALL-CAPS identifiers without `(`/`{` (e.g. `color: MAT_STEEL`)
                        // are parsed as constant property values rather than actor types.
                        Some(InlineStart::Property)
                    }
                } else {
                    Some(InlineStart::Property)
                }
            } else {
                Some(InlineStart::Property)
            }
        },
        _ => None,
    };
    inp.rewind(before);
    start
}

fn peek_kind<'a, 'src>(
    inp: &'a mut chumsky::input::InputRef<'src, '_, StrInput<'src>, ParserExtra<'src>>,
) -> Option<&'a TokenKind> {
    let peeked = inp.peek_maybe();
    match peeked.as_ref() {
        Some(chumsky::util::Maybe::Ref(token)) => Some(*token),
        _ => None,
    }
}

fn is_expr_continuation(token: Option<&TokenKind>) -> bool {
    matches!(
        token,
        Some(
            TokenKind::Plus
                | TokenKind::Minus
                | TokenKind::Star
                | TokenKind::Slash
                | TokenKind::PercentOp
                | TokenKind::Caret
                | TokenKind::Eq
                | TokenKind::Neq
                | TokenKind::Lt
                | TokenKind::Gt
                | TokenKind::Le
                | TokenKind::Ge
                | TokenKind::And
                | TokenKind::Or
                | TokenKind::Dot
                | TokenKind::RangeInclusive
                | TokenKind::Pipe
        )
    )
}
