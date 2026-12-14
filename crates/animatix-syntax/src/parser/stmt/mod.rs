//!
//! Statement parsers for the Animatix DSL.

mod actors;
mod assignments;
mod decls;

use chumsky::prelude::*;

use super::common::{
    self, ExprParser, IdentParser, InlineItemsParser, ModifiersParser, ParserExtra, PropertyParser,
    StmtParser, StrInput,
};
use super::error::rule_error;
use super::stmt_dispatch::*;
pub(super) use super::stmt_types::{TypeAnnotationParser, type_annotation_parser};
use super::token_parser::*;
use crate::ast::*;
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
        let param_def = decls::param_def_parser(expr.clone(), type_annotation.clone());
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
        let let_decl = decls::let_decl_parser(expr.clone(), source.clone());
        let return_stmt = decls::return_stmt_parser(expr.clone());
        let conditional =
            super::control::conditional_stmt(expr.clone(), scoped_always_body.clone()).boxed();
        let match_stmt = super::control::match_stmt(expr.clone(), scoped_always_body).boxed();
        let for_stmt =
            super::control::for_stmt(expr.clone(), modifiers.clone(), scoped_for_loop_body).boxed();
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
        let type_alias = decls::type_alias_parser(ctx.type_annotation.clone());
        let import = decls::import_stmt_parser();
        let public_prop = decls::public_prop_parser(&ctx);
        let assignment = assignments::assignment_parser(&ctx);
        let reactive = assignments::reactive_binding_parser(&ctx);
        let svg = actors::shape_actor_parser(&ctx, "Svg", "unnamed_svg");
        let image = actors::shape_actor_parser(&ctx, "Image", "unnamed_image");
        let callout = actors::shape_actor_parser(&ctx, "Callout", "unnamed_callout");
        let always = decls::always_parser(&ctx);
        let sequence = decls::sequence_parser(&ctx);
        let stagger = decls::stagger_parser(&ctx);
        let fn_decl = decls::fn_decl_parser(&ctx);
        let component = decls::component_def_parser(&ctx);
        let math = actors::math_shorthand_parser(&ctx);
        let text = actors::text_shorthand_parser(&ctx);
        let actor = actors::actor_decl_parser(&ctx);
        // Stored plan values can be mounted with a bare reference, such as
        // `clip` after `let clip = make_clip()`. Their runtime type is checked
        // when the expression is built.
        let expr_stmt = {
            let source = ctx.source.clone();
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
        };
        let target_choice =
            choice((assignment.clone(), reactive.clone(), actor.clone(), expr_stmt.clone()))
                .boxed();
        let full = choice((
            block_comment_reject(),
            common::step_marker(),
            ctx.let_decl.clone(),
            type_alias.clone(),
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
                        PubStart::Type => attempt!(type_alias),
                        PubStart::Component => attempt!(component),
                        PubStart::Fn => attempt!(fn_decl),
                        PubStart::Public => attempt!(public_prop),
                        PubStart::Actor => attempt!(actor),
                    },
                    _ => {},
                },
                Some(TokenKind::Ident(_)) => match after_ident(inp) {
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
                    AfterIdent::LParen => attempt!(expr_stmt),
                    AfterIdent::Dot | AfterIdent::Index => attempt!(target_choice),
                    AfterIdent::Other => attempt!(expr_stmt),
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
