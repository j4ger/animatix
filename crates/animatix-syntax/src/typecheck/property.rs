//! Component property and parameter checks.

use std::collections::HashMap;

use super::TypeEnv;
use super::expr::expr_summary;
use crate::ast::{ByteSpan, ComponentDef, Expr, ParamDef, Property, TargetSegment};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::module::expand::INSTANCE_FORWARDED_PROPS;
use crate::typing;

impl<'a> TypeEnv<'a> {
    pub(super) fn check_primitive_props(
        &self,
        ty: &str,
        props: &[Property],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for prop in props {
            if prop.name == "role" && typing::known_properties().contains_key(ty) {
                self.check_role_value(ty, prop, diagnostics);
                continue;
            }
            match typing::property_type(ty, color_property_name(&prop.name)) {
                Some(typing::Type::Color) => {
                    self.check_color_value(&prop.name, &prop.value, prop.value_span, diagnostics);
                },
                Some(typing::Type::Duration) => {
                    self.check_duration_value(
                        &prop.name,
                        &prop.value,
                        prop.value_span,
                        diagnostics,
                    );
                },
                Some(ref expected @ typing::Type::Enum(ref variants)) => {
                    self.check_enum_value(prop, variants, expected, diagnostics);
                },
                Some(ref expected @ typing::Type::Union(ref parts)) => {
                    if !parts.iter().any(|t| matches!(t, typing::Type::Str))
                        && let Some(variants) = parts.iter().find_map(|t| match t {
                            typing::Type::Enum(v) => Some(v.as_slice()),
                            _ => None,
                        })
                    {
                        self.check_enum_value(prop, variants, expected, diagnostics);
                    }
                },
                _ => {},
            }
        }
    }

    pub(super) fn check_duration_value(
        &self,
        name: &str,
        value: &Expr,
        value_span: Option<ByteSpan>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Expr::Num(n) = value {
            let suggestion = if n.fract() == 0.0 || *n >= 1.0 {
                format!("{n}s")
            } else {
                format!("{}ms", (*n * 1000.0).round() as i64)
            };
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Property '{}' expects a duration literal, not a bare number; write `{}` instead of `{}`",
                        name, suggestion, n
                    ),
                )
                .with_byte_span(value_span)
                .with_subject(name),
            );
        }
    }

    fn check_enum_value(
        &self,
        prop: &Property,
        variants: &[String],
        expected: &typing::Type,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Expr::Str(raw) = &prop.value {
            let suggestion = raw.replace('-', "_");
            let message = if variants.iter().any(|variant| variant == raw) {
                format!(
                    "Property '{}' expects an enum literal ({}), not a string; write `{}` instead of `\"{}\"`",
                    prop.name,
                    variants.join(", "),
                    raw,
                    raw
                )
            } else if variants.iter().any(|variant| variant == &suggestion) {
                format!(
                    "Property '{}' expects an enum literal ({}), not a string; write `{}` instead of `\"{}\"`",
                    prop.name,
                    variants.join(", "),
                    suggestion,
                    raw
                )
            } else {
                format!(
                    "Property '{}' expects an enum literal ({}), got string `\"{}\"`",
                    prop.name,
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
                .with_byte_span(prop.value_span)
                .with_subject(&prop.name),
            );
            return;
        }
        let name = match &prop.value {
            Expr::Ident(name) => {
                if let Some(bound_ty) = self.typed.lookup_ident(name)
                    && (matches!(
                        bound_ty,
                        typing::Type::Str | typing::Type::Enum(_) | typing::Type::Any
                    ) || typing::is_subtype(&bound_ty, expected))
                {
                    return;
                }
                name
            },
            // A variable or computed value is validated after it is resolved at build time.
            _ => return,
        };
        if variants.iter().any(|variant| variant == name) {
            return;
        }
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!(
                    "Property '{}' expects one of {}, got '{}'",
                    prop.name,
                    variants.join(", "),
                    name
                ),
            )
            .with_byte_span(prop.value_span)
            .with_subject(&prop.name),
        );
    }

    fn check_role_value(&self, ty: &str, prop: &Property, diagnostics: &mut Vec<Diagnostic>) {
        use animatix_core::roles::{ROLES, Role};

        if let Expr::Str(raw) = &prop.value {
            let choices = ROLES
                .iter()
                .filter_map(|(role, name)| role.applies_to(ty).then_some(*name))
                .collect::<Vec<_>>()
                .join(", ");
            let message = if Role::from_name(raw).is_some_and(|role| role.applies_to(ty)) {
                format!(
                    "Property 'role' expects a bare role identifier ({choices}), not a string; write `{raw}` instead of `\"{raw}\"`"
                )
            } else {
                format!(
                    "Property 'role' expects a bare role identifier ({choices}), got string `\"{raw}\"`"
                )
            };
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_byte_span(prop.value_span)
                .with_subject("role"),
            );
            return;
        }
        let name = match &prop.value {
            Expr::Ident(name)
                if matches!(self.typed.lookup_ident(name), None | Some(typing::Type::Actor(_))) =>
            {
                name
            },
            // A variable or computed value is validated after it is resolved at build time.
            _ => return,
        };
        if Role::from_name(name).is_some_and(|role| role.applies_to(ty)) {
            return;
        }
        let choices = ROLES
            .iter()
            .filter_map(|(role, name)| role.applies_to(ty).then_some(*name))
            .collect::<Vec<_>>()
            .join(", ");
        let message = if choices.is_empty() {
            format!("{ty} does not accept visual roles.")
        } else {
            format!("Role '{name}' is invalid for {ty}. Choose {choices}.")
        };
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                message,
            )
            .with_byte_span(prop.value_span)
            .with_subject("role"),
        );
    }

    pub(super) fn check_color_assignment(
        &self,
        target: &[TargetSegment],
        property: &str,
        value: &Expr,
        value_span: Option<ByteSpan>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(label) = target.last() else {
            return;
        };
        let expected = if target.len() == 1
            && label.label_str() == "scene"
            && property == "background_color"
        {
            Some(typing::Type::Color)
        } else {
            self.typed.lookup_ident(label.label_str()).and_then(|ty| {
                let receiver = match (label, ty) {
                    (
                        TargetSegment::Indexed { .. }
                        | TargetSegment::Wildcard { .. }
                        | TargetSegment::Slice { .. },
                        typing::Type::List(element),
                    ) => *element,
                    (_, ty) => ty,
                };
                let property = if matches!(receiver, typing::Type::Actor(_)) {
                    color_property_name(property)
                } else {
                    property
                };
                self.typed.lookup_property(&receiver, property)
            })
        };
        if expected == Some(typing::Type::Color) {
            self.check_color_value(property, value, value_span, diagnostics);
        }
    }

    pub(super) fn check_color_value_public(
        &self,
        property: &str,
        value: &Expr,
        value_span: Option<ByteSpan>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        self.check_color_value(property, value, value_span, diagnostics);
    }

    fn check_color_value(
        &self,
        property: &str,
        value: &Expr,
        value_span: Option<ByteSpan>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if typing::infer_expr_type(value, &self.typed) == typing::Type::Str {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::TypeMismatch,
                    DiagnosticPhase::Build,
                    format!("Property '{property}' expects a Color, got Str. Use hex_color(...) for fixed colors."),
                )
                .with_byte_span(value_span)
                .with_subject(property),
            );
        }
    }

    /// Check that all parameters have type annotations when strict_types is enabled.
    pub(super) fn check_param_annotations(
        &self,
        owner_name: &str,
        owner_kind: &str,
        params: &[ParamDef],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for param in params {
            if param.param_type.is_none() {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::TypeMismatch,
                        DiagnosticPhase::Build,
                        format!(
                            "Parameter '{}' of {} '{}' is missing a type annotation (required in strict mode)",
                            param.name, owner_kind, owner_name
                        ),
                    )
                    .with_subject(format!("{}.{}.{}", owner_kind, owner_name, param.name)),
                );
            }
        }
    }

    /// Warn when a parameter annotation references an alias that was never
    /// declared. The gradual checker still treats it as `Any`, so this does not
    /// reject the file, but it prevents the alias from silently weakening types.
    pub(super) fn check_param_type_aliases(
        &self,
        owner_name: &str,
        owner_kind: &str,
        params: &[ParamDef],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for param in params {
            if let Some(annotation) = &param.param_type
                && let Some(alias) = self.typed.unresolved_alias(annotation)
            {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::UnknownTypeAlias,
                        DiagnosticPhase::Build,
                        format!(
                            "Parameter '{}' of {} '{}' references unknown type alias '{}'",
                            param.name, owner_kind, owner_name, alias
                        ),
                    )
                    .with_subject(format!("{}.{}.{}", owner_kind, owner_name, param.name)),
                );
            }
        }
    }

    pub(super) fn check_component_props(
        &self,
        component_name: &str,
        def: &ComponentDef,
        props: &[Property],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        // Build a map of param name → ParamDef for quick lookup
        let param_map: HashMap<&str, &ParamDef> =
            def.params.iter().map(|p| (p.name.as_str(), p)).collect();

        for prop in props {
            if let Some(param) = param_map.get(prop.name.as_str())
                && let Some(expected) = &param.param_type
            {
                let actual = typing::infer_expr_type(&prop.value, &self.typed);
                let expected = self.typed.resolve_annotation(expected);
                if !typing::is_subtype(&actual, &expected) {
                    diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::TypeMismatch,
                                DiagnosticPhase::Build,
                                format!(
                                    "Type mismatch: parameter '{}' of component '{}' expects {}, got {} (from {})",
                                    prop.name,
                                    component_name,
                                    expected,
                                    actual,
                                    expr_summary(&prop.value)
                                ),
                            )
                            .with_subject(format!("{}.{}", component_name, prop.name))
                            .with_byte_span(prop.value_span),
                        );
                }
            }
        }

        // Warn on extra properties that don't match any defined parameter.
        // Universal actor properties (opacity/at/anchor/offset) are exempt:
        // expansion forwards them onto the root actor, so they do have an
        // effect.
        for prop in props {
            if !param_map.contains_key(prop.name.as_str())
                && !INSTANCE_FORWARDED_PROPS.contains(&prop.name.as_str())
            {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::UnknownComponentProperty,
                        DiagnosticPhase::Build,
                        format!(
                            "Unknown property '{}' for component '{}'; this has no effect and may be a typo",
                            prop.name, component_name
                        ),
                    )
                    .with_subject(format!("{}.{}", component_name, prop.name)),
                );
            }
        }
    }
}

fn color_property_name(property: &str) -> &str {
    if property == "stroke_color" {
        "stroke"
    } else {
        property
    }
}
