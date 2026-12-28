//!
//! Statement parsers for the Animatix DSL.

use super::error::rule_error;
use chumsky::input::MapExtra;
use chumsky::prelude::*;

use super::common::{
    self, ExprParser, IdentParser, InlineItemsParser, ModifiersParser, ParserExtra, PropertyParser,
    StmtParser, StrInput,
};
use super::stmt_dispatch::*;
use super::stmt_types::type_keyword;
pub(super) use super::stmt_types::{TypeAnnotationParser, type_annotation_parser};
use super::token_parser::*;
use crate::ast::*;
use crate::occurrence::OccurrenceKind;
use crate::token::TokenKind;

/// A type-erased parser over the token stream.
type StmtBoxed<'src, T> = Boxed<'src, 'src, StrInput<'src>, T, ParserExtra<'src>>;

type TargetParser<'src> = StmtBoxed<'src, Vec<(TargetSegment, bool)>>;

/// Parsers shared by several statement builders, built once per recursion.
struct StmtCtx<'src> {
    stmt: StmtParser<'src>,
    expr: ExprParser<'src>,
    property: PropertyParser<'src>,
    modifiers: ModifiersParser<'src>,
    inline_items: InlineItemsParser<'src>,
    ident: IdentParser<'src>,
    type_annotation: TypeAnnotationParser<'src>,
    param_def: StmtBoxed<'src, ParamDef>,
    target: TargetParser<'src>,
    block_props: StmtBoxed<'src, Vec<Property>>,
    let_decl: StmtParser<'src>,
    return_stmt: StmtParser<'src>,
    conditional: StmtParser<'src>,
    match_stmt: StmtParser<'src>,
    for_stmt: StmtParser<'src>,
    source: common::SourceIndex<'src>,
}

impl<'src> StmtCtx<'src> {
    fn new(
        stmt: StmtParser<'src>,
        expr: ExprParser<'src>,
        property: PropertyParser<'src>,
        modifiers: ModifiersParser<'src>,
        inline_items: InlineItemsParser<'src>,
        source: common::SourceIndex<'src>,
    ) -> Self {
        let ident = common::ident();
        let type_annotation = type_annotation_parser();
        let param_def = param_def_parser(expr.clone(), type_annotation.clone());
        let target = common::indexed_dotted_ident_with_meta(expr.clone()).boxed();
        let block_props = property
            .clone()
            .separated_by(comma())
            .allow_trailing()
            .collect::<Vec<_>>()
            .delimited_by(lbrace(), rbrace())
            .boxed();
        let always_body =
            stmt.clone().repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace());
        let scoped_always_body = common::scoped(always_body);
        let for_loop_body =
            stmt.clone().repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace());
        let scoped_for_loop_body = common::scoped(for_loop_body);
        let let_decl = let_decl_parser(expr.clone(), source.clone());
        let return_stmt = return_stmt_parser(expr.clone());
        let conditional =
            super::control::conditional_stmt(expr.clone(), scoped_always_body.clone()).boxed();
        let match_stmt = super::control::match_stmt(expr.clone(), scoped_always_body).boxed();
        let for_stmt = super::control::for_stmt(
            expr.clone(),
            modifiers.clone(),
            scoped_for_loop_body,
            source.clone(),
        )
        .boxed();
        Self {
            stmt,
            expr,
            property,
            modifiers,
            inline_items,
            ident,
            type_annotation,
            param_def,
            target,
            block_props,
            let_decl,
            return_stmt,
            conditional,
            match_stmt,
            for_stmt,
            source,
        }
    }
}

fn param_def_parser<'src>(
    expr: ExprParser<'src>,
    type_annotation: TypeAnnotationParser<'src>,
) -> StmtBoxed<'src, ParamDef> {
    common::ident_decl_occ(OccurrenceKind::Parameter)
        .clone()
        .then(
            colon()
                .ignore_then(type_annotation.clone().map(Some))
                .then(assign().ignore_then(expr.clone()).or_not())
                .map(|(ty, default)| (ty, default))
                .or(assign().ignore_then(expr.clone()).map(|e| (None, Some(e))))
                .or_not()
                .map(|opt| opt.unwrap_or((None, None))),
        )
        .map(|(name, (param_type, default))| ParamDef {
            name,
            param_type,
            default,
        })
        .boxed()
}

fn let_decl_parser<'src>(
    expr: ExprParser<'src>,
    source: common::SourceIndex<'src>,
) -> StmtParser<'src> {
    keyword("pub")
        .or_not()
        .then(
            keyword("let")
                .ignore_then(common::ident_decl_occ(OccurrenceKind::Variable).clone())
                .then_ignore(assign())
                .then(expr),
        )
        .map_with(move |(pub_kw, (name, value)), extra| Stmt::LetDecl {
            is_pub: pub_kw.is_some(),
            name,
            value,
            span: common::source_span(&source, extra.span()),
        })
        .labelled("let declaration")
        .as_context()
        .boxed()
}

fn return_stmt_parser<'src>(expr: ExprParser<'src>) -> StmtParser<'src> {
    keyword("return")
        .ignore_then(expr.or_not())
        .map(|value| Stmt::Return { value, span: None })
        .labelled("return statement")
        .as_context()
        .boxed()
}

fn type_alias_parser<'src>(type_annotation: TypeAnnotationParser<'src>) -> StmtParser<'src> {
    keyword("pub")
        .or_not()
        .then(
            keyword("type")
                .ignore_then(common::ident_decl_occ(OccurrenceKind::TypeAlias).clone())
                .then_ignore(assign())
                .then(type_annotation),
        )
        .map(|(is_pub, (name, annotation))| Stmt::TypeAlias {
            is_pub: is_pub.is_some(),
            name,
            annotation,
            span: None,
        })
        .labelled("type alias")
        .as_context()
        .boxed()
}

fn import_stmt_parser<'src>() -> StmtParser<'src> {
    keyword("import")
        .ignore_then(string())
        .then(
            keyword("as")
                .ignore_then(common::ident_decl_occ(OccurrenceKind::ImportAlias).clone())
                .or_not(),
        )
        .try_map(|(path, alias), span| {
            if alias.as_deref() == Some("std") {
                Err(rule_error(
                    span,
                    "diagnostic-parse-reserved-import",
                    "import alias `std` is reserved for the standard library",
                    None,
                ))
            } else {
                Ok(Stmt::Import {
                    path,
                    alias,
                    span: None,
                })
            }
        })
        .labelled("import")
        .as_context()
        .boxed()
}

fn public_prop_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    let dot = punct(crate::token::TokenKind::Dot);
    keyword("pub")
        .ignore_then(common::ident().filter(|s: &String| s == "default").or_not())
        .then(
            common::ident()
                .filter(|s: &String| s == "self")
                .then_ignore(dot.clone())
                .then(common::ident().separated_by(dot).at_least(1).collect::<Vec<_>>()),
        )
        .then(keyword("as").ignore_then(common::ident()).or_not())
        .map_with(move |((default_kw, (root, rest)), alias), extra| {
            let mut segments = Vec::with_capacity(1 + rest.len());
            segments.push(TargetSegment::Static(root));
            for seg in rest {
                segments.push(TargetSegment::Static(seg));
            }
            let property = match segments.pop() {
                Some(TargetSegment::Static(p)) => p,
                _ => unreachable!("at_least(1) guarantees at least two segments"),
            };
            Stmt::PublicProp {
                is_default: default_kw.is_some(),
                target: segments,
                property,
                alias,
                owner: Vec::new(),
                span: common::source_span(&source, extra.span()),
            }
        })
        .labelled("public property")
        .as_context()
        .boxed()
}

fn assignment_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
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
                Err(rule_error(span, "diagnostic-parse-assignment-target", "assignment target must be a property name or actor.property path", None))
            } else if path.len() == 1 {
                let Some((seg, has_index)) = path.into_iter().next() else {
                    return Err(rule_error(
                        span,
                        "diagnostic-parse-assignment-target",
                        "assignment target must be a property name or actor.property path",
                        None,
                    ));
                };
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
                            return Err(rule_error(span, "diagnostic-parse-indexed-property", "indexed target cannot be a property name", None));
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
                        return Err(rule_error(span, "diagnostic-parse-index-on-property", "array index cannot appear on the property segment (e.g. use bars[i].color, not a.b[i])", None));
                    },
                    None => {
                        return Err(rule_error(span, "diagnostic-parse-assignment-property", "assignment target must include a property name", None));
                    },
                };
                let target = path[..path.len() - 1].iter().map(|(seg, _)| seg.clone()).collect();
                if crate::occurrence::is_builtin_enum_property_value(&property, &value) {
                    crate::occurrence::mark_enum_value(&value, value_span);
                }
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

fn reactive_binding_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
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
                Err(rule_error(span, "diagnostic-parse-reactive-target", "reactive binding target must include an actor label and a property (e.g. 'actor.prop := expr')", None))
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
                        return Err(rule_error(span, "diagnostic-parse-index-on-property", "array index cannot appear on the property segment (e.g. use bars[i].color, not a.b[i])", None));
                    },
                    None => {
                        return Err(rule_error(span, "diagnostic-parse-reactive-property", "reactive binding target must include a property name", None));
                    },
                };
                let target = path[..path.len() - 1].iter().map(|(seg, _)| seg.clone()).collect();
                if crate::occurrence::is_builtin_enum_property_value(&property, &value) {
                    crate::occurrence::mark_enum_value(&value, value_span);
                }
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

/// A labelled shape declaration (`Svg`, `Image`, `Callout`).
fn shape_actor_parser<'src>(
    ctx: &StmtCtx<'src>,
    ty: &'static str,
    default_label: &'static str,
) -> StmtParser<'src> {
    choice((
        underscore().to(None),
        ctx.ident.clone().map_with(|name, extra| Some((name, extra.span()))),
    ))
    .then_ignore(colon())
    .or_not()
    .then_ignore(type_keyword(ty))
    .then(ctx.block_props.clone())
    .map(move |(label, props)| {
        let (is_anonymous, label) = match label {
            Some(None) => (true, "_".to_string()),
            Some(Some((name, span))) => {
                crate::occurrence::record_declaration(OccurrenceKind::Label, name.clone(), span);
                (false, name)
            },
            None => (false, default_label.to_string()),
        };
        Stmt::ActorDecl {
            is_pub: false,
            is_anonymous,
            label,
            array_index: None,
            ty: ty.to_string(),
            positional_args: vec![],
            props,
            modifiers: vec![],
            children: vec![],
            span: None,
        }
    })
    .boxed()
}

/// `label: $$ … $$` shorthand for a `Math` actor.
fn math_shorthand_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    choice((
        underscore().to(None),
        ctx.ident.clone().map_with(|name, extra| Some((name, extra.span()))),
    ))
    .then_ignore(colon())
    .then(math())
    .then(ctx.modifiers.clone())
    .map_with(move |((label, content), modifiers), extra| {
        let (is_anonymous, label) = match label {
            None => (true, "_".to_string()),
            Some((name, span)) => {
                crate::occurrence::record_declaration(OccurrenceKind::Label, name.clone(), span);
                (false, name)
            },
        };
        Stmt::ActorDecl {
            is_pub: false,
            is_anonymous,
            label,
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
        }
    })
    .boxed()
}

/// `label: "…"` shorthand for a `Text` actor.
fn text_shorthand_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    choice((
        underscore().to(None),
        ctx.ident.clone().map_with(|name, extra| Some((name, extra.span()))),
    ))
    .then_ignore(colon())
    .then(common::interpolated_string_literal())
    .then(ctx.modifiers.clone())
    .map_with(move |((label, text), modifiers), extra| {
        let (is_anonymous, label) = match label {
            None => (true, "_".to_string()),
            Some((name, span)) => {
                crate::occurrence::record_declaration(OccurrenceKind::Label, name.clone(), span);
                (false, name)
            },
        };
        Stmt::ActorDecl {
            is_pub: false,
            is_anonymous,
            label,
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
        }
    })
    .boxed()
}

fn actor_decl_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    let label_expr = common::label_expr(ctx.expr.clone());
    let actor_header = choice((
        keyword("pub")
            .ignore_then(label_expr.clone())
            .map(|(label, array_index, span)| (true, false, label, array_index, Some(span))),
        underscore().to((false, true, "_".to_string(), None, None)),
        label_expr.map(|(label, array_index, span)| (false, false, label, array_index, Some(span))),
    ));
    let actor_type = common::ident_occ(OccurrenceKind::Type)
        .clone()
        .separated_by(colon_colon())
        .at_least(1)
        .collect::<Vec<_>>()
        .map(|parts| parts.join("::"));
    let labeled_head = actor_header.then_ignore(colon()).then(actor_type);
    let anonymous_head = super::actor_args::qualified_type_ident()
        .map(|ty| ((false, true, String::new(), None, None), ty));
    let actor_args = super::actor_args::actor_args(ctx.expr.clone());
    choice((labeled_head, anonymous_head))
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
        .try_map(|parsed, span| {
            let ((((((_, is_anonymous, ref label, _, _), _), (ref pos_args, ref paren_props)), ref trailing_props), _), ref children) = parsed;
            if is_anonymous
                && label.is_empty()
                && pos_args.is_empty()
                && paren_props.is_empty()
                && trailing_props.is_empty()
                && children.is_empty()
            {
                return Err(Rich::custom(
                    span,
                    "Bare type identifier without arguments, properties, or children is not an actor declaration",
                ));
            }
            Ok(parsed)
        })
        .map_with(
            move |(
                (
                    (
                        (
                            ((is_pub, is_anonymous, label, array_index, label_span), ty),
                            (positional_args, mut paren_props),
                        ),
                        mut trailing_props,
                    ),
                    mut modifiers,
                ),
                children,
            ),
                  extra| {
                if let Some(span) = label_span {
                    crate::occurrence::record_declaration(
                        OccurrenceKind::Label,
                        label.clone(),
                        span,
                    );
                }
                lift_duration_suffix_from_actor_props(&mut trailing_props, &mut modifiers);
                paren_props.extend(trailing_props);
                Stmt::ActorDecl {
                    is_pub,
                    is_anonymous,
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

fn sequence_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    keyword("sequence")
        .ignore_then(common::scoped(
            ctx.stmt.clone().repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace()),
        ))
        .map(|body| Stmt::Sequence { body, span: None })
        .boxed()
}

fn stagger_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    keyword("stagger")
        .ignore_then(ctx.modifiers.clone())
        .then(common::scoped(
            ctx.stmt.clone().repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace()),
        ))
        .map(|(modifiers, body)| Stmt::Stagger {
            modifiers,
            body,
            span: None,
        })
        .boxed()
}

fn always_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let always_body =
        ctx.stmt.clone().repeated().collect::<Vec<_>>().delimited_by(lbrace(), rbrace());
    keyword("always")
        .ignore_then(common::scoped(always_body))
        .map(|body| Stmt::Always { body, span: None })
        .labelled("always block")
        .as_context()
        .boxed()
}

fn fn_body_parser<'src>(ctx: &StmtCtx<'src>) -> StmtBoxed<'src, Vec<Stmt>> {
    let source = ctx.source.clone();
    // Function bodies can end in any expression; the final one is rewritten
    // as the function's inferred result below.
    choice((
        ctx.stmt.clone(),
        ctx.expr
            .clone()
            .map_with(
                move |expr, extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                    let span = common::source_span(&source, extra.span());
                    Stmt::Expr {
                        expr,
                        modifiers: Vec::new(),
                        span,
                    }
                },
            )
            .boxed(),
    ))
    .boxed()
    .repeated()
    .collect::<Vec<_>>()
    .delimited_by(lbrace(), rbrace())
    // Expression statements are legal between statements, but the last
    // bare expression in a function body is its inferred return value.
    .map(|mut body| {
        if let Some(Stmt::Expr {
            expr,
            modifiers,
            span,
        }) = body.last().cloned()
        {
            let value = if modifiers.is_empty() {
                expr
            } else {
                crate::call_modifiers::merge_call_modifiers_best_effort(&expr, &modifiers)
            };
            body.pop();
            body.push(Stmt::Return {
                value: Some(value),
                span,
            });
        }
        body
    })
    .boxed()
}

fn fn_decl_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    let fn_body = fn_body_parser(ctx);
    keyword("pub")
        .or_not()
        .map(|p| p.is_some())
        .then_ignore(keyword("fn"))
        .then(common::ident_decl_occ(OccurrenceKind::Function).clone())
        .then(common::scoped(
            ctx.param_def
                .clone()
                .separated_by(comma())
                .collect::<Vec<_>>()
                .delimited_by(lparen(), rparen())
                .then(thin_arrow().ignore_then(ctx.type_annotation.clone()).or_not())
                .then(fn_body),
        ))
        .map_with(
            move |((is_pub, name), ((params, return_type), body)),
                  extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                Stmt::FnDecl {
                    is_pub,
                    name,
                    params,
                    return_type,
                    body,
                    span: common::source_span(&source, extra.span()),
                }
            },
        )
        .boxed()
}

fn component_def_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    keyword("pub")
        .or_not()
        .map(|p| p.is_some())
        .then_ignore(keyword("component"))
        .then(common::ident_decl_occ(OccurrenceKind::Component).clone())
        .then(common::scoped(
            ctx.param_def
                .clone()
                .separated_by(comma())
                .collect::<Vec<_>>()
                .delimited_by(lparen(), rparen())
                .or_not()
                .map(|p| p.unwrap_or_default())
                .then(
                    ctx.stmt
                        .clone()
                        .repeated()
                        .collect::<Vec<_>>()
                        .delimited_by(lbrace(), rbrace())
                        .try_map(|body: Vec<Stmt>, span| {
                            for stmt in &body {
                                if matches!(stmt, Stmt::Import { .. }) {
                                    return Err(rule_error(
                                        span,
                                        "diagnostic-parse-component-import",
                                        "import statements are not allowed inside component bodies",
                                        None,
                                    ));
                                }
                            }
                            Ok(body)
                        }),
                ),
        ))
        .map_with(
            move |((is_pub, name), (params, body)),
                  extra: &mut MapExtra<'src, '_, StrInput<'src>, ParserExtra<'src>>| {
                Stmt::ComponentDef(
                    ComponentDef {
                        is_pub,
                        name,
                        params,
                        body,
                    },
                    common::source_span(&source, extra.span()),
                )
            },
        )
        .labelled("component definition")
        .as_context()
        .boxed()
}

/// Reject `/* */` block comments with a dedicated diagnostic.
fn block_comment_reject<'src>() -> StmtParser<'src> {
    slash()
        .ignore_then(star())
        .try_map(|_, span| {
            Err(rule_error(
                span,
                "diagnostic-parse-block-comment",
                "block comments (/* */) are not supported; use // line comments instead",
                None,
            ))
        })
        .boxed()
}

fn expr_stmt_parser<'src>(ctx: &StmtCtx<'src>) -> StmtParser<'src> {
    let source = ctx.source.clone();
    // Stored plan values can be mounted with a bare reference, such as
    // `clip` after `let clip = make_clip()`. Their runtime type is checked
    // when the expression is built.
    ctx.expr
        .clone()
        .then(ctx.modifiers.clone().map_with(|mods, e| (mods, e.span())))
        .try_map(move |(expr, (modifiers, mod_span)), byte_span| match expr {
            Expr::Call(..)
            | Expr::Timeline(..)
            | Expr::Sequence(..)
            | Expr::Stagger { .. }
            | Expr::Ident(..)
            | Expr::QualifiedPath(..)
            | Expr::Field(..)
            | Expr::Index(..) => Ok((expr, modifiers, mod_span, byte_span)),
            _ => Err(rule_error(
                byte_span,
                "diagnostic-parse-expression-statement",
                "expression statements must be calls or timeline-plan values",
                None,
            )),
        })
        .validate(move |(expr, modifiers, mod_span, byte_span), _, emitter| {
            let modifiers = if !modifiers.is_empty() && !matches!(expr, Expr::Call(..)) {
                emitter.emit(rule_error(
                    mod_span,
                    "diagnostic-parse-call-modifier-target",
                    "timing modifiers `[...]` on an expression statement require a call",
                    None,
                ));
                Vec::new()
            } else {
                modifiers
            };
            Stmt::Expr {
                expr,
                modifiers,
                span: common::source_span(&source, byte_span),
            }
        })
        .boxed()
}

/// Build the recursive statement parser.
pub(crate) fn parser<'src>(
    expr: ExprParser<'src>,
    property: PropertyParser<'src>,
    modifiers: ModifiersParser<'src>,
    inline_items: InlineItemsParser<'src>,
    source: common::SourceIndex<'src>,
) -> Boxed<'src, 'src, StrInput<'src>, Stmt, ParserExtra<'src>> {
    recursive(|stmt| {
        let ctx =
            StmtCtx::new(stmt.boxed(), expr, property, modifiers, inline_items, source.clone());
        let state_decl = super::evolve::state_decl_parser(ctx.expr.clone(), ctx.source.clone());
        let evolve = super::evolve::evolve_parser(
            ctx.stmt.clone(),
            ctx.expr.clone(),
            ctx.modifiers.clone(),
            ctx.source.clone(),
        );
        let pose_decl = super::interaction::pose_decl_parser(ctx.stmt.clone(), ctx.source.clone());
        let on_event = super::interaction::on_event_parser(
            ctx.stmt.clone(),
            ctx.expr.clone(),
            ctx.source.clone(),
        );
        let type_alias = type_alias_parser(ctx.type_annotation.clone());
        let import = import_stmt_parser();
        let public_prop = public_prop_parser(&ctx);
        let assignment = assignment_parser(&ctx);
        let reactive = reactive_binding_parser(&ctx);
        let svg = shape_actor_parser(&ctx, "Svg", "unnamed_svg");
        let image = shape_actor_parser(&ctx, "Image", "unnamed_image");
        let callout = shape_actor_parser(&ctx, "Callout", "unnamed_callout");
        let always = always_parser(&ctx);
        let sequence = sequence_parser(&ctx);
        let stagger = stagger_parser(&ctx);
        let fn_decl = fn_decl_parser(&ctx);
        let component = component_def_parser(&ctx);
        let math = math_shorthand_parser(&ctx);
        let text = text_shorthand_parser(&ctx);
        let actor = actor_decl_parser(&ctx);
        let expr_stmt = expr_stmt_parser(&ctx);
        let target_choice =
            choice((assignment.clone(), reactive.clone(), actor.clone(), expr_stmt.clone()))
                .boxed();
        let full = choice((
            block_comment_reject(),
            common::step_marker(),
            ctx.let_decl.clone(),
            state_decl.clone(),
            evolve.clone(),
            choice((pose_decl.clone(), on_event.clone(), type_alias.clone())).boxed(),
            import.clone(),
            public_prop.clone(),
            assignment.clone(),
            reactive.clone(),
            svg.clone(),
            image.clone(),
            callout.clone(),
            always.clone(),
            ctx.return_stmt.clone(),
            ctx.conditional.clone(),
            ctx.match_stmt.clone(),
            ctx.for_stmt.clone(),
            sequence.clone(),
            stagger.clone(),
            fn_decl.clone(),
            component.clone(),
            math.clone(),
            text.clone(),
            actor.clone(),
            expr_stmt.clone(),
        ))
        .labelled("statement")
        .boxed();

        // First-token dispatch: route the common statement forms straight to
        // their parser. Each attempt rewinds on failure; when every attempt
        // fails, the original 24-arm choice re-runs so error aggregation and
        // labels stay exactly as before.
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
                Some(TokenKind::Keyword(keyword)) => match keyword.as_str() {
                    "let" => attempt!(ctx.let_decl),
                    "state" => attempt!(state_decl),
                    "evolve" => attempt!(evolve),
                    "type" => attempt!(type_alias),
                    "import" => attempt!(import),
                    "always" => attempt!(always),
                    "return" => attempt!(ctx.return_stmt),
                    "if" => attempt!(ctx.conditional),
                    "match" => attempt!(ctx.match_stmt),
                    "for" => attempt!(ctx.for_stmt),
                    "sequence" => attempt!(sequence),
                    "stagger" => attempt!(stagger),
                    "fn" => attempt!(fn_decl),
                    "component" => attempt!(component),
                    "pub" => match after_pub(inp) {
                        PubStart::Let => attempt!(ctx.let_decl),
                        PubStart::State => attempt!(state_decl),
                        PubStart::Type => attempt!(type_alias),
                        PubStart::Component => attempt!(component),
                        PubStart::Fn => attempt!(fn_decl),
                        PubStart::Public => attempt!(public_prop),
                        PubStart::Actor => attempt!(actor),
                    },
                    _ => {},
                },
                Some(TokenKind::Ident(ident)) => {
                    if ident == "pose" {
                        attempt!(pose_decl);
                    } else if ident == "on" {
                        attempt!(on_event);
                    }
                    match after_ident(inp) {
                        AfterIdent::Colon => match after_colon(inp) {
                            ColonStart::Svg => {
                                attempt!(svg);
                                attempt!(actor);
                            },
                            ColonStart::Image => {
                                attempt!(image);
                                attempt!(actor);
                            },
                            ColonStart::Callout => {
                                attempt!(callout);
                                attempt!(actor);
                            },
                            ColonStart::Math => {
                                attempt!(math);
                                attempt!(actor);
                            },
                            ColonStart::Text => {
                                attempt!(text);
                                attempt!(actor);
                            },
                            ColonStart::Actor => {
                                attempt!(svg);
                                attempt!(image);
                                attempt!(callout);
                                attempt!(actor);
                            },
                        },
                        AfterIdent::Assign => attempt!(assignment),
                        AfterIdent::Reactive => attempt!(reactive),
                        AfterIdent::LParen => {
                            if ident.chars().next().is_some_and(|c| c.is_uppercase()) {
                                attempt!(actor);
                            }
                            attempt!(expr_stmt);
                        },
                        AfterIdent::Dot | AfterIdent::Index => attempt!(target_choice),
                        AfterIdent::Other => {
                            attempt!(actor);
                            attempt!(expr_stmt);
                        },
                    }
                },
                _ => {},
            }
            inp.rewind(before);
            inp.parse(&full)
        })
        .labelled("statement")
        .boxed()
    })
    .boxed()
}
