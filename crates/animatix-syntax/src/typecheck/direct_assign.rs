//! Positional constructor argument checking, component `pub default` validation,
//! and direct primary-property assignment checks (`actor = expr`, `arr[i] = expr`).

use super::TypeEnv;
use crate::ast::{
    ByteSpan, ComponentDef, Expr, PositionalArg, Property, Span, Stmt, TargetSegment,
};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typing::{self, Type as TypedType};

impl<'a> TypeEnv<'a> {
    /// Validate positional constructor arguments, expression calls in all props,
    /// and component/primitive property contracts.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn check_actor_args_and_props(
        &self,
        subject: &str,
        ty: &str,
        positional_args: &[PositionalArg],
        props: &[Property],
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for arg in positional_args {
            self.check_spanned_expr(&arg.value, span, arg.span, diagnostics);
        }
        for prop in props {
            self.check_spanned_expr(&prop.value, None, prop.value_span, diagnostics);
        }
        let component_params = self.components.get(ty).map(|e| e.definition.params.as_slice());
        let (resolved_props, pos_diags) = crate::positional::resolve_actor_positional_args(
            ty,
            positional_args,
            props,
            component_params,
            subject,
            span,
            DiagnosticPhase::Build,
        );
        diagnostics.extend(pos_diags);
        if let Some(entry) = self.components.get(ty) {
            self.check_component_props(ty, &entry.definition, &resolved_props, diagnostics);
        } else {
            self.check_primitive_props(ty, &resolved_props, diagnostics);
        }
    }

    /// Reject components that declare more than one `pub default` export, even
    /// when the component is never instantiated in the current file.
    pub(super) fn check_component_public_props(
        &self,
        def: &ComponentDef,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut seen_default = false;
        for stmt in &def.body {
            if let Stmt::PublicProp {
                is_default: true,
                span,
                ..
            } = stmt
            {
                if seen_default {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidPropertyValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Component '{}' can declare at most one `pub default` property",
                                def.name
                            ),
                        )
                        .with_ast_span(*span)
                        .with_subject(def.name.clone()),
                    );
                } else {
                    seen_default = true;
                }
            }
        }
    }

    /// Validate a direct primary-property assignment (`caption = "Hi"`,
    /// `sorted[0] = "9"`, `sorted[i] = "9"`), preserving local `let`/param/loop
    /// variable reassignment.
    pub(super) fn check_direct_assignment(
        &self,
        target: &[TargetSegment],
        property: &str,
        value: &Expr,
        value_span: Option<ByteSpan>,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if target.is_empty() {
            if self.local_vars.contains(property) {
                return;
            }
            let Some(actor_ty) = self.labels.get(property) else {
                return;
            };
            self.check_direct_assignment_target(
                property,
                actor_ty,
                value,
                value_span,
                span,
                diagnostics,
            );
            return;
        }

        if property.is_empty() {
            let Some(actor_ty) = self.resolve_direct_target_type(target) else {
                return;
            };
            let display_key =
                crate::format_core::format_target_segments(target, crate::format_core::format_expr);
            self.check_direct_assignment_target(
                &display_key,
                &actor_ty,
                value,
                value_span,
                span,
                diagnostics,
            );
        }
    }

    pub(super) fn resolve_direct_target_type(&self, target: &[TargetSegment]) -> Option<String> {
        if target.len() == 1 {
            let seg = &target[0];
            let base = match seg {
                TargetSegment::Static(s) => {
                    crate::ast::is_array_member_label(s).unwrap_or(s.as_str())
                },
                TargetSegment::Indexed { base, .. }
                | TargetSegment::Wildcard { base }
                | TargetSegment::Slice { base, .. } => base.as_str(),
            };
            return self.labels.get(base).cloned();
        }

        let mut current = {
            let first = target.first()?;
            let base = match first {
                TargetSegment::Static(s) => {
                    crate::ast::is_array_member_label(s).unwrap_or(s.as_str())
                },
                TargetSegment::Indexed { base, .. }
                | TargetSegment::Wildcard { base }
                | TargetSegment::Slice { base, .. } => base.as_str(),
            };
            let ty = self.typed.lookup_ident(base)?;
            unwrap_indexed_type(first, ty)
        };
        for seg in &target[1..] {
            let name = match seg {
                TargetSegment::Static(s) => {
                    crate::ast::is_array_member_label(s).unwrap_or(s.as_str())
                },
                TargetSegment::Indexed { base, .. }
                | TargetSegment::Wildcard { base }
                | TargetSegment::Slice { base, .. } => base.as_str(),
            };
            let next = self.typed.lookup_property(&current, name)?;
            current = unwrap_indexed_type(seg, next);
        }
        match current {
            TypedType::Actor(ty) | TypedType::Component(ty) => Some(ty),
            _ => None,
        }
    }

    fn check_direct_assignment_target(
        &self,
        display_key: &str,
        actor_ty: &str,
        value: &Expr,
        value_span: Option<ByteSpan>,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Some(entry) = self.components.get(actor_ty) {
            let default_export = entry.definition.body.iter().find_map(|stmt| match stmt {
                Stmt::PublicProp {
                    is_default: true,
                    target,
                    property,
                    ..
                } => Some((target, property)),
                _ => None,
            });
            let Some((export_target, export_prop)) = default_export else {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidAssignmentTarget,
                        DiagnosticPhase::Build,
                        crate::positional::direct_assign_unsupported_message(display_key, true),
                    )
                    .with_ast_span(span)
                    .with_subject(display_key.to_string()),
                );
                return;
            };
            if self.component_public_prop_type(&entry.definition, export_target, export_prop, 0)
                == Some(TypedType::Color)
            {
                self.check_color_value_public(export_prop, value, value_span, diagnostics);
            }
            return;
        }

        if let Some(value_prop) = animatix_core::builtins::value_prop_for_type(actor_ty) {
            if typing::property_type(actor_ty, value_prop) == Some(TypedType::Color) {
                self.check_color_value_public(value_prop, value, value_span, diagnostics);
            }
            return;
        }

        let is_known_builtin = animatix_core::builtins::catalog_lookup(actor_ty).is_some()
            || animatix_core::builtins::actor_alias_lookup(actor_ty).is_some();
        if is_known_builtin {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    crate::positional::direct_assign_unsupported_message(display_key, false),
                )
                .with_ast_span(span)
                .with_subject(display_key.to_string()),
            );
        }
    }

    fn component_public_prop_type(
        &self,
        def: &ComponentDef,
        target: &[TargetSegment],
        property: &str,
        depth: usize,
    ) -> Option<TypedType> {
        if depth >= 8 {
            return None;
        }
        let rel_path: String = target
            .iter()
            .map(|seg| seg.label_str())
            .skip_while(|seg| *seg == "self")
            .collect::<Vec<_>>()
            .join(".");
        let members = crate::symbol_table::declared_actor_members(&def.body, &|ty| {
            self.components.contains_key(ty)
        });
        let member_ty = match members.get(&rel_path)? {
            TypedType::List(inner) => inner.as_ref(),
            other => other,
        };
        match member_ty {
            TypedType::Actor(actor_ty) => typing::property_type(actor_ty, property),
            TypedType::Component(comp_ty) => {
                let nested = &self.components.get(comp_ty)?.definition;
                let nested_export = nested.body.iter().find_map(|stmt| match stmt {
                    Stmt::PublicProp {
                        target,
                        property: prop,
                        alias,
                        ..
                    } if alias.as_deref().unwrap_or(prop.as_str()) == property => {
                        Some((target.as_slice(), prop.as_str()))
                    },
                    _ => None,
                });
                if let Some((nt, np)) = nested_export {
                    self.component_public_prop_type(nested, nt, np, depth + 1)
                } else {
                    typing::property_type("Group", property)
                }
            },
            _ => None,
        }
    }
}

fn unwrap_indexed_type(seg: &TargetSegment, ty: TypedType) -> TypedType {
    let is_indexed = matches!(
        seg,
        TargetSegment::Indexed { .. }
            | TargetSegment::Wildcard { .. }
            | TargetSegment::Slice { .. }
    ) || matches!(seg, TargetSegment::Static(s) if crate::ast::is_array_member_label(s).is_some());
    if is_indexed && let TypedType::List(inner) = ty {
        *inner
    } else {
        ty
    }
}
