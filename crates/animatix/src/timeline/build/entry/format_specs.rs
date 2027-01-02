//! Build-time validation of `format()` template specifiers.
//!
//! The evaluator falls back to default formatting for an unsupported
//! placeholder, but silence at build time is what made `format("{:.1f}", x)`
//! look accepted while printing braces. This pass walks every expression the
//! build will evaluate, including `always` assignments, and names the actor
//! and specifier for each one the evaluator cannot parse.

use super::*;
use crate::ast::{ByteSpan, Expr, InlineItem, Property, Stmt};

pub(super) fn validate_format_specs(stmts: &[Stmt], diagnostics: &mut Vec<Diagnostic>) {
    visit_stmts(stmts, None, diagnostics);
}

fn visit_stmts(stmts: &[Stmt], actor: Option<&str>, diagnostics: &mut Vec<Diagnostic>) {
    for stmt in stmts {
        match stmt {
            Stmt::ActorDecl {
                label,
                positional_args,
                props,
                modifiers,
                children,
                ..
            } => {
                let current = if label.is_empty() {
                    actor
                } else {
                    Some(label.as_str())
                };
                for arg in positional_args {
                    visit_expr(
                        &arg.value,
                        current,
                        current.unwrap_or("actor"),
                        arg.span,
                        diagnostics,
                    );
                }
                visit_props(props, current, diagnostics);
                visit_modifiers(modifiers, current, diagnostics);
                visit_inline_items(children, current, diagnostics);
            },
            Stmt::Assignment {
                target,
                property,
                value,
                modifiers,
                value_span,
                ..
            } => {
                let current = target.first().map(|seg| seg.label_str()).or(actor);
                let subject = property_subject(current, property);
                visit_expr(value, current, &subject, *value_span, diagnostics);
                visit_modifiers(modifiers, current, diagnostics);
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                value_span,
                ..
            } => {
                let current = target.first().map(|seg| seg.label_str()).or(actor);
                let subject = property_subject(current, property);
                visit_expr(value, current, &subject, *value_span, diagnostics);
            },
            Stmt::LetDecl { name, value, .. } | Stmt::StateDecl { name, value, .. } => {
                visit_expr(value, actor, name, None, diagnostics);
            },
            Stmt::Evolve {
                modifiers, body, ..
            } => {
                visit_modifiers(modifiers, actor, diagnostics);
                visit_stmts(body, actor, diagnostics);
            },
            Stmt::PoseDecl { variants, .. } => {
                for v in variants {
                    visit_stmts(&v.body, actor, diagnostics);
                }
            },
            Stmt::OnEvent { body, .. }
            | Stmt::Keyframe { body, .. }
            | Stmt::RelativeKeyframe { body, .. }
            | Stmt::RelativeEndKeyframe { body, .. }
            | Stmt::Sequence { body, .. }
            | Stmt::Always { body, .. }
            | Stmt::Block { body, .. } => visit_stmts(body, actor, diagnostics),
            Stmt::Stagger {
                modifiers, body, ..
            } => {
                visit_modifiers(modifiers, actor, diagnostics);
                visit_stmts(body, actor, diagnostics);
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                visit_expr(condition, actor, actor.unwrap_or("if"), None, diagnostics);
                visit_stmts(then_branch, actor, diagnostics);
                if let Some(else_branch) = else_branch {
                    visit_stmts(else_branch, actor, diagnostics);
                }
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                visit_expr(scrutinee, actor, actor.unwrap_or("match"), None, diagnostics);
                for (_, body) in arms {
                    visit_stmts(body, actor, diagnostics);
                }
            },
            Stmt::ForLoop {
                iterable,
                body,
                modifiers,
                ..
            } => {
                visit_expr(iterable, actor, actor.unwrap_or("for"), None, diagnostics);
                visit_modifiers(modifiers, actor, diagnostics);
                visit_stmts(body, actor, diagnostics);
            },
            Stmt::ComponentDef(def, _) => visit_stmts(&def.body, actor, diagnostics),
            Stmt::FnDecl { body, .. } => visit_stmts(body, actor, diagnostics),
            Stmt::Scene { body, .. } => visit_stmts(body, actor, diagnostics),
            Stmt::Config { settings, .. } => visit_props(settings, actor, diagnostics),
            Stmt::Return {
                value: Some(value), ..
            } => {
                visit_expr(value, actor, actor.unwrap_or("expression"), None, diagnostics);
            },
            Stmt::Expr {
                expr: value,
                modifiers,
                ..
            } => {
                visit_expr(value, actor, actor.unwrap_or("expression"), None, diagnostics);
                visit_modifiers(modifiers, actor, diagnostics);
            },
            Stmt::Return { value: None, .. }
            | Stmt::TypeAlias { .. }
            | Stmt::PublicProp { .. }
            | Stmt::Import { .. }
            | Stmt::Play { .. }
            | Stmt::Step { .. }
            | Stmt::Integrate { .. }
            | Stmt::Comment(..) => {},
        }
    }
}

fn visit_props(props: &[Property], actor: Option<&str>, diagnostics: &mut Vec<Diagnostic>) {
    for prop in props {
        let subject = property_subject(actor, &prop.name);
        visit_expr(&prop.value, actor, &subject, prop.value_span, diagnostics);
    }
}

fn visit_modifiers(modifiers: &[Modifier], actor: Option<&str>, diagnostics: &mut Vec<Diagnostic>) {
    for modifier in modifiers {
        let subject = actor.map_or("modifier".to_string(), |label| format!("{label}.modifier"));
        visit_expr(&modifier.value, actor, &subject, None, diagnostics);
    }
}

fn visit_inline_items(
    items: &[InlineItem],
    actor: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for item in items {
        match item {
            InlineItem::Anonymous {
                positional_args,
                props,
                modifiers,
                children,
                ..
            } => {
                for arg in positional_args {
                    visit_expr(&arg.value, actor, actor.unwrap_or("actor"), arg.span, diagnostics);
                }
                visit_props(props, actor, diagnostics);
                visit_modifiers(modifiers, actor, diagnostics);
                visit_inline_items(children, actor, diagnostics);
            },
            InlineItem::Labeled {
                label,
                positional_args,
                props,
                modifiers,
                children,
                ..
            } => {
                for arg in positional_args {
                    visit_expr(&arg.value, Some(label), label, arg.span, diagnostics);
                }
                visit_props(props, Some(label), diagnostics);
                visit_modifiers(modifiers, Some(label), diagnostics);
                visit_inline_items(children, Some(label), diagnostics);
            },
            InlineItem::ForLoop { iterable, body, .. } => {
                visit_expr(iterable, actor, actor.unwrap_or("for"), None, diagnostics);
                visit_inline_items(body, actor, diagnostics);
            },
            InlineItem::SlotFill { items, .. } => visit_inline_items(items, actor, diagnostics),
            InlineItem::Expr(expr, _) => {
                visit_expr(expr, actor, actor.unwrap_or("timeline"), None, diagnostics)
            },
            InlineItem::LetDecl { name, value, .. } => {
                visit_expr(value, actor, name, None, diagnostics);
            },
            InlineItem::ComponentBody(_) | InlineItem::SlotMarker { .. } => {},
        }
    }
}

fn property_subject(actor: Option<&str>, property: &str) -> String {
    actor.map_or_else(|| property.to_string(), |label| format!("{label}.{property}"))
}

fn visit_expr(
    expr: &Expr,
    actor: Option<&str>,
    subject: &str,
    span: Option<ByteSpan>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    animatix_syntax::walk::walk_expr(expr, &mut |candidate| {
        let Expr::Call(callee, args) = candidate else {
            return;
        };
        if !callee
            .callable_name()
            .is_some_and(|name| name == "format" || name == "std::format")
        {
            return;
        }
        let Some(Expr::Str(template)) = args
            .iter()
            .find(|arg| arg.name.as_deref() == Some("template"))
            .or_else(|| args.first())
            .map(|arg| &arg.value)
        else {
            return;
        };
        let named = actor.unwrap_or(subject);
        for spec in animatix_core::format::unsupported_specifiers(template) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::UnsupportedFormatSpecifier,
                    DiagnosticPhase::Build,
                    format!(
                        "`{named}`: unsupported format specifier `{{{spec}}}` in format() on \
                         `{subject}`; expected `{{}}` or `{{:[[fill]align][sign][0][width][,][.precision][f|d|%|e|E|x|X]}}`."
                    ),
                )
                .with_subject(named)
                .with_byte_span(span),
            );
        }
    });
}
