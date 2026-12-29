//! Validation of member reads, calls, conditionals, lists, closures, and comparisons.

use super::TypeEnv;
use crate::ast::{ByteSpan, Expr, Span};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typing::{self, Type as TypedType};

impl TypeEnv<'_> {
    pub(super) fn check_face_literal(
        &self,
        receiver: &Expr,
        name: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let TypedType::Actor(ty) = typing::infer_expr_type(receiver, &self.typed) else {
            return;
        };
        let name = match name {
            Expr::Str(name) => name,
            Expr::Ident(name) if self.typed.lookup_ident(name).is_none() => name,
            _ => return,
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
        let mut has_local_bindings = false;
        crate::walk::walk_expr(root, &mut |node| {
            has_local_bindings |= matches!(node, Expr::Closure(..) | Expr::LetChain(..));
        });
        if !has_local_bindings {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::TypeMismatch,
                DiagnosticPhase::Build,
                format!(
                    "Cannot compare {left} with {right}; use two numbers or two durations (scene time t is a number in seconds)"
                ),
            ));
        }
    }

    pub(super) fn check_spanned_expr(
        &mut self,
        expr: &Expr,
        span: Option<Span>,
        value_span: Option<ByteSpan>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> TypedType {
        self.check_spanned_expr_with_expected(expr, None, span, value_span, diagnostics)
    }

    pub(super) fn check_spanned_expr_with_expected(
        &mut self,
        expr: &Expr,
        expected: Option<&TypedType>,
        span: Option<Span>,
        value_span: Option<ByteSpan>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> TypedType {
        let start = diagnostics.len();
        let ty = self.check_expr_with_expected(expr, expected, diagnostics);
        self.record_expr_type(span, ty.clone());
        for diagnostic in &mut diagnostics[start..] {
            if diagnostic.location.span.is_none() && diagnostic.location.line.is_none() {
                *diagnostic = diagnostic.clone().with_ast_span(span).with_byte_span(value_span);
            }
        }
        ty
    }

    pub(super) fn check_expr_calls(
        &mut self,
        expr: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> TypedType {
        self.check_expr_with_expected(expr, None, diagnostics)
    }

    pub(super) fn check_expr_with_expected(
        &mut self,
        expr: &Expr,
        expected: Option<&TypedType>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> TypedType {
        self.check_expr_node(expr, expected, expr, false, diagnostics)
    }

    fn check_expr_node(
        &mut self,
        node: &Expr,
        expected: Option<&TypedType>,
        root: &Expr,
        is_call_head: bool,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> TypedType {
        match node {
            Expr::Binary(left, op, right) => {
                if matches!(
                    op,
                    crate::ast::BinaryOp::Lt
                        | crate::ast::BinaryOp::Lte
                        | crate::ast::BinaryOp::Gt
                        | crate::ast::BinaryOp::Gte
                ) {
                    self.check_ordered_comparison(root, left, right, diagnostics);
                }
                self.check_expr_node(left, None, root, false, diagnostics);
                self.check_expr_node(right, None, root, false, diagnostics);
                typing::infer_expr_type(node, &self.typed)
            },
            Expr::Unary(_, inner) => {
                self.check_expr_node(inner, None, root, false, diagnostics);
                typing::infer_expr_type(node, &self.typed)
            },
            Expr::Call(callee, args) => {
                self.check_expr_node(callee, None, root, true, diagnostics);
                self.check_call(callee, args, diagnostics);
                typing::infer_expr_type(node, &self.typed)
            },
            Expr::Closure(params, body) => {
                self.check_closure_node(params, body, expected, root, diagnostics)
            },
            Expr::LetChain(bindings, tail) => {
                self.typed.push_scope();
                for (name, value) in bindings {
                    let ty = self.check_expr_node(value, None, root, false, diagnostics);
                    self.typed.bind(name, ty);
                }
                let ty = self.check_expr_node(tail, expected, root, false, diagnostics);
                self.typed.pop_scope();
                ty
            },
            Expr::Conditional(cond, then_expr, else_expr) => {
                self.check_conditional_node(cond, then_expr, else_expr, expected, root, diagnostics)
            },
            Expr::List(items) => self.check_list_node(items, expected, root, diagnostics),
            Expr::Tuple(items) => {
                for item in items {
                    self.check_expr_node(item, None, root, false, diagnostics);
                }
                typing::infer_expr_type(node, &self.typed)
            },
            Expr::Index(base, index) => {
                self.check_expr_node(base, None, root, false, diagnostics);
                self.check_expr_node(index, None, root, false, diagnostics);
                typing::infer_expr_type(node, &self.typed)
            },
            Expr::Match(scrutinee, arms) => {
                self.check_expr_node(scrutinee, None, root, false, diagnostics);
                for (_, arm) in arms {
                    self.check_expr_node(arm, expected, root, false, diagnostics);
                }
                typing::infer_expr_type_with_expected(node, expected, &self.typed)
            },
            Expr::Construct(_, props) => {
                for prop in props {
                    self.check_spanned_expr(&prop.value, None, prop.value_span, diagnostics);
                }
                typing::infer_expr_type(node, &self.typed)
            },
            Expr::Timeline(plan) | Expr::Sequence(plan) => {
                let prev_depth = self.function_depth;
                self.function_depth = 0;
                self.check_stmt_body(&plan.statements, diagnostics);
                self.function_depth = prev_depth;
                TypedType::Timeline
            },
            Expr::Stagger { modifiers, plan } => {
                for modifier in modifiers {
                    self.check_expr_node(&modifier.value, None, root, false, diagnostics);
                }
                let prev_depth = self.function_depth;
                self.function_depth = 0;
                self.check_stmt_body(&plan.statements, diagnostics);
                self.function_depth = prev_depth;
                TypedType::Timeline
            },
            Expr::Field(receiver, _name) => {
                self.check_expr_node(receiver, None, root, false, diagnostics);
                if !is_call_head {
                    self.check_member_value_read(node, diagnostics);
                }
                typing::infer_expr_type(node, &self.typed)
            },
            Expr::Path(_) => {
                if !is_call_head {
                    self.check_member_value_read(node, diagnostics);
                }
                typing::infer_expr_type(node, &self.typed)
            },
            _ => typing::infer_expr_type_with_expected(node, expected, &self.typed),
        }
    }

    fn check_closure_node(
        &mut self,
        params: &[String],
        body: &Expr,
        expected: Option<&TypedType>,
        root: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> TypedType {
        let expected_parts =
            expected.and_then(|exp| typing::expected_function_parts(exp, params.len()));
        self.typed.push_scope();
        let bound_params: Vec<TypedType> = if let Some((exp_params, _)) = expected_parts {
            for (param, ty) in params.iter().zip(exp_params) {
                self.typed.bind(param, ty.clone());
            }
            exp_params.to_vec()
        } else {
            for param in params {
                self.typed.bind(param, TypedType::Any);
            }
            vec![TypedType::Any; params.len()]
        };
        let expected_ret = expected_parts.map(|(_, ret)| ret);
        let ret_ty = self.check_expr_node(body, expected_ret, root, false, diagnostics);
        self.typed.pop_scope();
        TypedType::Function {
            params: bound_params,
            ret: Box::new(ret_ty),
        }
    }

    fn check_conditional_node(
        &mut self,
        cond: &Expr,
        then_expr: &Expr,
        else_expr: &Expr,
        expected: Option<&TypedType>,
        root: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> TypedType {
        self.check_expr_node(cond, None, root, false, diagnostics);
        let then_ty = self.check_expr_node(then_expr, expected, root, false, diagnostics);
        let else_ty = self.check_expr_node(else_expr, expected, root, false, diagnostics);
        if let Some(unified) = typing::unify_branch_types(&then_ty, &else_ty) {
            unified
        } else {
            self.has_errors = true;
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::TypeMismatch,
                DiagnosticPhase::Build,
                format!(
                    "Incompatible branches in conditional expression: `then` branch has type {then_ty}, `else` branch has type {else_ty}"
                ),
            ));
            TypedType::Error
        }
    }

    fn check_list_node(
        &mut self,
        items: &[Expr],
        expected: Option<&TypedType>,
        root: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> TypedType {
        let expected_elem = expected.and_then(typing::expected_list_element);
        if items.is_empty() {
            return TypedType::List(Box::new(expected_elem.cloned().unwrap_or(TypedType::Any)));
        }
        let mut elem_types = Vec::with_capacity(items.len());
        for item in items {
            let ty = self.check_expr_node(item, expected_elem, root, false, diagnostics);
            elem_types.push(ty);
        }
        if let Some(unified) = typing::unify_list_element_types(&elem_types) {
            TypedType::List(Box::new(unified))
        } else {
            self.has_errors = true;
            let first = &elem_types[0];
            let mismatch = elem_types
                .iter()
                .skip(1)
                .find(|ty| {
                    typing::unify_list_element_types(&[first.clone(), (*ty).clone()]).is_none()
                })
                .unwrap_or(first);
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::TypeMismatch,
                DiagnosticPhase::Build,
                format!("Heterogeneous list literal: expected elements of type {first}, found {mismatch}"),
            ));
            TypedType::List(Box::new(TypedType::Error))
        }
    }

    fn check_member_value_read(&self, node: &Expr, diagnostics: &mut Vec<Diagnostic>) {
        if let Expr::Path(parts) = node {
            for idx in 1..parts.len() {
                if let Some(TypedType::FaceSet(role)) = self.typed.lookup_path(&parts[..idx]) {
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
            Expr::Field(receiver, name) => (typing::infer_expr_type(receiver, &self.typed), name),
            Expr::Path(parts)
                if let Some((name, parts)) = parts.split_last()
                    && !parts.is_empty() =>
            {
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
