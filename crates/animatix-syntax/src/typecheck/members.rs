//! Validation of member reads, calls, and comparisons.

use super::TypeEnv;
use crate::ast::Expr;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typing::{self, Type as TypedType};

impl TypeEnv<'_> {
    pub(super) fn check_face_literal(
        &self,
        receiver: &Expr,
        name: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let (TypedType::Actor(ty), Expr::Str(name)) =
            (typing::infer_expr_type(receiver, &self.typed), name)
        else {
            return;
        };
        let slots = animatix_core::spatial::role_for_type(&ty).face_slots();
        if !slots.is_empty() {
            check_face_name(slots, name, diagnostics);
        }
    }

    fn check_ordered_comparison(
        &self,
        root: &Expr,
        left: &Expr,
        right: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let left = typing::infer_expr_type(left, &self.typed);
        let right = typing::infer_expr_type(right, &self.typed);
        if !matches!(
            (&left, &right),
            (TypedType::Num, TypedType::Duration) | (TypedType::Duration, TypedType::Num)
        ) {
            return;
        }
        // The expression walker does not carry local closure scopes. Do not
        // reject comparisons if either apparent type may have been shadowed.
        let mut has_local_bindings = false;
        crate::walk::walk_expr(root, &mut |node| {
            has_local_bindings |= matches!(node, Expr::Closure(..) | Expr::LetChain(..));
        });
        if !has_local_bindings {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::TypeMismatch,
                DiagnosticPhase::Build,
                format!("Cannot compare {left} with {right}; use two numbers or two durations (scene time t is a number in seconds)"),
            ));
        }
    }

    pub(super) fn check_spanned_expr(
        &self,
        expr: &Expr,
        span: Option<crate::ast::Span>,
        value_span: Option<crate::ast::ByteSpan>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let start = diagnostics.len();
        self.check_expr_calls(expr, diagnostics);
        for diagnostic in &mut diagnostics[start..] {
            if diagnostic.location.span.is_none() && diagnostic.location.line.is_none() {
                *diagnostic = diagnostic.clone().with_ast_span(span).with_byte_span(value_span);
            }
        }
    }

    pub(super) fn check_expr_calls(&self, expr: &Expr, diagnostics: &mut Vec<Diagnostic>) {
        let mut call_head = None;
        crate::walk::walk_expr(expr, &mut |node| {
            // The traversal visits the call and then its callee. Only fields
            // used as values (rather than as the callee) need this check.
            let is_call_head = call_head.take().is_some_and(|callee| std::ptr::eq(callee, node));
            if let Expr::Binary(left, op, right) = node
                && matches!(
                    op,
                    crate::ast::BinaryOp::Lt
                        | crate::ast::BinaryOp::Lte
                        | crate::ast::BinaryOp::Gt
                        | crate::ast::BinaryOp::Gte
                )
            {
                self.check_ordered_comparison(expr, left, right, diagnostics);
            }
            if let Expr::Call(callee, args) = node {
                self.check_call(callee, args, diagnostics);
                call_head = Some(callee.as_ref() as *const Expr);
            } else if !is_call_head {
                if let Expr::Path(parts) = node {
                    for idx in 1..parts.len() {
                        if let Some(TypedType::FaceSet(role)) =
                            self.typed.lookup_path(&parts[..idx])
                        {
                            check_face_name(role.face_slots(), &parts[idx], diagnostics);
                            break;
                        }
                    }
                } else if let Expr::Field(base, name) = node
                    && let TypedType::FaceSet(role) = typing::infer_expr_type(base, &self.typed)
                {
                    check_face_name(role.face_slots(), name, diagnostics);
                }
                let (receiver, name) = match node {
                    Expr::Field(receiver, name) => {
                        (typing::infer_expr_type(receiver, &self.typed), name)
                    },
                    Expr::Path(parts) if parts.len() > 1 => {
                        let (name, parts) = parts.split_last().unwrap();
                        (self.typed.lookup_path(parts).unwrap_or(TypedType::Any), name)
                    },
                    _ => return,
                };
                let solid_face_method = name == "face"
                    && matches!(&receiver, TypedType::Actor(ty) if !animatix_core::spatial::role_for_type(ty).face_slots().is_empty());
                if solid_face_method || receiver.operation_members().contains(&name.as_str()) {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::TypeMismatch,
                            DiagnosticPhase::Build,
                            format!("'{name}' is a method; call it with parentheses"),
                        )
                        .with_subject(name.clone()),
                    );
                }
            }
        });
    }
}

fn check_face_name(slots: &[&str], name: &str, diagnostics: &mut Vec<Diagnostic>) {
    if !slots.contains(&name) {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!("Unknown face '{name}'; available faces: {}", slots.join(", ")),
            )
            .with_subject(name.to_string()),
        );
    }
}
