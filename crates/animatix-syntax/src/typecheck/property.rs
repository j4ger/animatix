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
        &mut self,
        ty: &str,
        props: &[Property],
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for prop in props {
            let expected_prop_ty = if prop.name == "func" {
                expected_plot_func_type(ty, props, &prop.value)
            } else {
                typing::property_type(ty, color_property_name(&prop.name))
            };
            let _ = self.check_spanned_expr_with_expected(
                &prop.value,
                expected_prop_ty.as_ref(),
                span.filter(|_| prop.value_span.is_none()),
                prop.value_span,
                diagnostics,
            );
            if prop.name == "role" && typing::known_properties().contains_key(ty) {
                self.check_role_value(ty, prop, diagnostics);
                continue;
            }
            match expected_prop_ty {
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
                        typing::Type::Str
                            | typing::Type::Enum(_)
                            | typing::Type::Any
                            | typing::Type::Error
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
        } else if target.len() > 1 {
            self.resolve_direct_target_type(target).and_then(|actor_ty| {
                let receiver = typing::Type::Actor(actor_ty);
                self.typed.lookup_property(&receiver, color_property_name(property))
            })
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

    /// Require explicit parameter type annotations on exported `pub fn` declarations.
    pub(super) fn check_pub_fn_param_annotations(
        &mut self,
        fn_name: &str,
        params: &[ParamDef],
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for param in params {
            if param.param_type.is_none() {
                self.has_errors = true;
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::TypeMismatch,
                        DiagnosticPhase::Build,
                        format!(
                            "Public function '{}' parameter '{}' is missing an explicit type annotation",
                            fn_name, param.name
                        ),
                    )
                    .with_ast_span(span)
                    .with_subject(format!("function.{}.{}", fn_name, param.name)),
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
        &mut self,
        component_name: &str,
        def: &ComponentDef,
        props: &[Property],
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        // Build a map of param name → ParamDef for quick lookup
        let param_map: HashMap<&str, &ParamDef> =
            def.params.iter().map(|p| (p.name.as_str(), p)).collect();

        for prop in props {
            let expected = param_map
                .get(prop.name.as_str())
                .and_then(|param| param.param_type.as_ref())
                .map(|ann| self.typed.resolve_annotation(ann));
            let actual = self.check_spanned_expr_with_expected(
                &prop.value,
                expected.as_ref(),
                span.filter(|_| prop.value_span.is_none()),
                prop.value_span,
                diagnostics,
            );
            if let Some(expected) = expected
                && !typing::is_subtype(&actual, &expected)
            {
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

fn expected_plot_func_type(ty: &str, props: &[Property], value: &Expr) -> Option<typing::Type> {
    use typing::Type;
    let fn_ty = |arity: usize, ret: Type| Type::Function {
        params: vec![Type::Num; arity],
        ret: Box::new(ret),
    };
    let canonical = animatix_core::builtins::canonical_actor_type(ty);
    match canonical {
        "PlotCurve" => {
            let kind = props.iter().find(|p| p.name == "kind").and_then(|p| match &p.value {
                Expr::Ident(k) | Expr::Str(k) => Some(k.as_str()),
                _ => None,
            });
            match kind {
                Some("implicit") => Some(fn_ty(2, Type::Num)),
                Some("parametric") => Some(fn_ty(1, Type::Union(vec![Type::Vec2, Type::Vec3]))),
                Some("cartesian" | "polar") => Some(fn_ty(1, Type::Num)),
                _ => {
                    let arity = match value {
                        Expr::Closure(params, _) if params.len() == 2 => 2,
                        _ => 1,
                    };
                    if arity == 2 {
                        Some(fn_ty(2, Type::Num))
                    } else {
                        Some(fn_ty(1, Type::Union(vec![Type::Num, Type::Vec2, Type::Vec3])))
                    }
                },
            }
        },
        "ImplicitCurve" | "Heatmap" | "ContourSet" => Some(fn_ty(2, Type::Num)),
        "VectorField" => Some(fn_ty(2, Type::Union(vec![Type::Vec2, Type::Vec3]))),
        "SurfacePlot" | "ParametricSurface" => {
            Some(fn_ty(2, Type::Union(vec![Type::Num, Type::Vec3])))
        },
        "Tube" => Some(fn_ty(1, Type::Vec3)),
        _ => None,
    }
}

fn color_property_name(property: &str) -> &str {
    if property == "stroke_color" {
        "stroke"
    } else {
        property
    }
}
