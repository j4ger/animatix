//! Assignment statement checks, including read-modify-write operators
//! (`+=`, `-=`, `*=`).
//!
//! Compound assignments only make sense on values with a well-defined binary
//! operation: numbers, vectors, and durations. The runtime rejects everything
//! else, so the type checker reports it before a frame is built.

use super::TypeEnv;
use crate::ast::{AssignOp, ByteSpan, Expr, Span, Stmt, TargetSegment};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typing::{self, Type as TypedType};

impl TypeEnv<'_> {
    /// The shared entry for an assignment statement: expression checks, the
    /// compound-assignment whitelist, then the direct or colour property path.
    pub(super) fn check_assignment_stmt(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        op: AssignOp,
        value: &Expr,
        value_span: Option<ByteSpan>,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        self.check_spanned_expr(value, span, value_span, diagnostics);
        if target.is_empty() && self.readonly_vars.contains(property) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    format!(
                        "Cannot assign to read-only `pub state` variable `{property}` outside its declaring `evolve` block"
                    ),
                )
                .with_ast_span(span)
                .with_byte_span(value_span)
                .with_subject(property),
            );
            return;
        }
        self.check_slice_bounds(target, diagnostics);
        self.check_compound_assignment(target, property, op, value, value_span, span, diagnostics);
        if target.is_empty() || property.is_empty() {
            self.check_direct_assignment(target, property, value, value_span, span, diagnostics);
        } else {
            self.check_color_assignment(target, property, value, value_span, diagnostics);
            self.check_enum_assignment(target, property, value, value_span, diagnostics);
        }
    }

    /// Validate enum-typed property assignments (`actor.line_cap = round` or `"round"`).
    pub(super) fn check_enum_assignment(
        &self,
        target: &[TargetSegment],
        property: &str,
        value: &Expr,
        value_span: Option<ByteSpan>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if self.resolve_direct_target_type(target).is_none()
            && let Some(first) = target.first()
            && let Some(ty) = self.typed.lookup_ident(first.label_str())
            && !matches!(
                ty,
                TypedType::Actor(_) | TypedType::Component(_) | TypedType::Any | TypedType::List(_)
            )
        {
            return;
        }
        let target_ty = self
            .resolve_direct_target_type(target)
            .or_else(|| target.last().and_then(|seg| self.labels.get(seg.label_str()).cloned()));
        if let Some(ref ty) = target_ty
            && let Some(effect) = crate::schema::effect_spec(ty)
        {
            if let Some(param) = effect.params.iter().find(|p| p.name.as_ref() == property)
                && let Some(expected) = crate::symbol_table::effect_param_type(param)
                && matches!(expected, TypedType::Enum(_) | TypedType::Union(_))
            {
                self.check_enum_expr(
                    &format!("Effect parameter '{property}'"),
                    property,
                    value,
                    value_span,
                    &expected,
                    DiagnosticCode::InvalidPropertyValue,
                    diagnostics,
                );
            }
            return;
        }
        let Some(desc) = animatix_core::property::descriptor(property) else {
            return;
        };
        if matches!(desc.authored_type, animatix_core::property::AuthoredTypeHint::Duration) {
            self.check_duration_value(property, value, value_span, diagnostics);
            return;
        }
        let Some(variants) = desc.authored_type.enum_variants() else {
            return;
        };
        if let Expr::Str(raw) = value {
            let suggestion = raw.replace('-', "_");
            let message = if variants.contains(&raw.as_str()) {
                format!(
                    "Property '{}' expects an enum literal ({}), not a string; write `{}` instead of `\"{}\"`",
                    property,
                    variants.join(", "),
                    raw,
                    raw
                )
            } else if variants.contains(&suggestion.as_str()) {
                format!(
                    "Property '{}' expects an enum literal ({}), not a string; write `{}` instead of `\"{}\"`",
                    property,
                    variants.join(", "),
                    suggestion,
                    raw
                )
            } else {
                format!(
                    "Property '{}' expects an enum literal ({}), got string `\"{}\"`",
                    property,
                    variants.join(", "),
                    raw
                )
            };
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_byte_span(value_span)
                .with_subject(property),
            );
            return;
        }
        let name = match value {
            Expr::Ident(name) => {
                if let Some(bound_ty) = self.typed.lookup_ident(name)
                    && (matches!(
                        bound_ty,
                        TypedType::Str | TypedType::Enum(_) | TypedType::Any | TypedType::Error
                    ) || matches!(
                        desc.authored_type,
                        animatix_core::property::AuthoredTypeHint::FontWeight
                            | animatix_core::property::AuthoredTypeHint::NumOrAuto
                            | animatix_core::property::AuthoredTypeHint::NumOrFillBaseline
                    ) && matches!(bound_ty, TypedType::Num)
                        || matches!(
                            desc.authored_type,
                            animatix_core::property::AuthoredTypeHint::CameraView
                        ) && matches!(bound_ty, TypedType::Vec2 | TypedType::Vec3)
                        || matches!(
                            desc.authored_type,
                            animatix_core::property::AuthoredTypeHint::Vec2OrAuto
                        ) && matches!(bound_ty, TypedType::Vec2)
                        || matches!(
                            desc.authored_type,
                            animatix_core::property::AuthoredTypeHint::Palette
                                | animatix_core::property::AuthoredTypeHint::ColorListOrAuto
                        ) && matches!(bound_ty, TypedType::List(_)))
                {
                    return;
                }
                name
            },
            _ => return,
        };
        if variants.contains(&name.as_str()) {
            return;
        }
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!(
                    "Property '{}' expects one of {}, got '{}'",
                    property,
                    variants.join(", "),
                    name
                ),
            )
            .with_byte_span(value_span)
            .with_subject(property),
        );
    }

    /// Reject the broadcast targets `[*]` / `[start..=end]` inside an `always`
    /// body: always-block IR assigns one dynamic index, not every element.
    pub(super) fn check_always_broadcast_targets(
        &self,
        body: &[Stmt],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut scan = BroadcastTargetScan::default();
        for stmt in body {
            crate::visit::AstVisitor::visit_stmt(&mut scan, stmt);
        }
        for (segment, span) in scan.hits {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    format!(
                        "`{segment}` broadcasts over declared array elements, but `always` blocks address one dynamic index; use an explicit index (`{}[i]`) or a keyframe assignment",
                        segment.label_str()
                    ),
                )
                .with_ast_span(span)
                .with_subject(segment.label_str()),
            );
        }
    }

    /// Reject a compound assignment whose target or right-hand side cannot be
    /// updated in place. `Set` assignments are handled by the general paths.
    pub(super) fn check_compound_assignment(
        &self,
        target: &[TargetSegment],
        property: &str,
        op: AssignOp,
        value: &Expr,
        value_span: Option<ByteSpan>,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if !op.is_compound() {
            return;
        }
        let target_ty = self.compound_target_type(target, property);
        let rhs_ty = typing::infer_expr_type(value, &self.typed);
        let Some(message) = compound_assignment_problem(op, target_ty.as_ref(), &rhs_ty) else {
            return;
        };
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidCompoundAssignment,
                DiagnosticPhase::Build,
                message,
            )
            .with_subject(compound_subject(target, property))
            .with_ast_span(span)
            .with_byte_span(value_span),
        );
    }

    /// Check the bound expressions of `arr[start..=end]` target segments: they
    /// must be numbers (or gradual `Any`), like a runtime index.
    pub(super) fn check_slice_bounds(
        &mut self,
        target: &[TargetSegment],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for segment in target {
            let TargetSegment::Slice { start, end, .. } = segment else {
                continue;
            };
            for bound in [start.as_ref(), end.as_ref()] {
                self.check_expr_calls(bound, diagnostics);
                let ty = typing::infer_expr_type(bound, &self.typed);
                if matches!(ty, TypedType::Any | TypedType::Error | TypedType::Num)
                    || matches!(&ty, TypedType::Union(parts) if parts.iter().any(|part| matches!(part, TypedType::Any | TypedType::Error | TypedType::Num)))
                {
                    continue;
                }
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::TypeMismatch,
                        DiagnosticPhase::Build,
                        format!("Array slice bounds must be numbers, found `{ty}`"),
                    )
                    .with_subject(segment.label_str()),
                );
            }
        }
    }

    /// The declared type of the assignment target, if it is known. A bare name
    /// resolves through the local type scope, which covers `let`, parameters,
    /// and loop bindings.
    fn compound_target_type(&self, target: &[TargetSegment], property: &str) -> Option<TypedType> {
        if target.is_empty() {
            return self.typed.lookup_ident(property);
        }
        let actor_ty = self.resolve_direct_target_type(target)?;
        typing::property_type(&actor_ty, property)
    }
}

fn compound_subject(target: &[TargetSegment], property: &str) -> String {
    if target.is_empty() {
        property.to_owned()
    } else {
        let path = target.iter().map(TargetSegment::label_str).collect::<Vec<_>>().join(".");
        format!("{path}.{property}")
    }
}

pub(super) fn compound_assignment_problem(
    op: AssignOp,
    target_ty: Option<&TypedType>,
    rhs_ty: &TypedType,
) -> Option<String> {
    if let Some(target_ty) = target_ty
        && !compound_addable(target_ty)
    {
        return Some(format!(
            "Compound assignment `{op}` is not supported on `{target_ty}`; only numbers, vectors, and durations can be updated in place"
        ));
    }
    if op == AssignOp::MulAssign {
        if !compound_numeric(rhs_ty) {
            return Some(format!(
                "Compound assignment `{op}` requires a `Num` right-hand side, found `{rhs_ty}`"
            ));
        }
    } else if !compound_addable(rhs_ty) {
        return Some(format!(
            "Compound assignment `{op}` requires a number, vector, or duration value, found `{rhs_ty}`"
        ));
    }
    None
}

/// Add/Sub accept numbers, 2D/3D vectors, and durations. `Any` stays gradual
/// and unions are accepted when at least one member qualifies.
fn compound_addable(ty: &TypedType) -> bool {
    matches!(
        ty,
        TypedType::Any
            | TypedType::Error
            | TypedType::Num
            | TypedType::Vec2
            | TypedType::Vec3
            | TypedType::Duration
    ) || matches!(ty, TypedType::Union(parts) if parts.iter().any(compound_addable))
}

/// Multiplication accepts a scalar right-hand side only.
fn compound_numeric(ty: &TypedType) -> bool {
    matches!(ty, TypedType::Any | TypedType::Error | TypedType::Num)
        || matches!(ty, TypedType::Union(parts) if parts.iter().any(compound_numeric))
}

/// Collects `[*]` / `[start..=end]` target segments anywhere in an `always` body.
#[derive(Default)]
struct BroadcastTargetScan<'ast> {
    hits: Vec<(&'ast TargetSegment, Option<Span>)>,
}

impl<'ast> crate::visit::AstVisitor<'ast> for BroadcastTargetScan<'ast> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if let Stmt::Assignment { target, span, .. } | Stmt::ReactiveBinding { target, span, .. } =
            stmt
        {
            self.hits.extend(
                target
                    .iter()
                    .filter(|segment| segment.is_broadcast())
                    .map(|segment| (segment, *span)),
            );
        }
        crate::visit::walk_stmt(self, stmt);
    }
}
