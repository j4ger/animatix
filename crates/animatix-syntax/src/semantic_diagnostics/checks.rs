use super::spatial::ContextualTypes;
use super::*;
use crate::ast::{ByteSpan, Expr, Property, TargetSegment};
use crate::diagnostics::DiagnosticPresentation;

fn actual_property_type(
    expected: &typing::Type,
    value: &Expr,
    type_env: &typing::TypeEnv,
) -> typing::Type {
    match (expected, value) {
        // Bare enum values such as `align: end` or `shade: flat` resolve in the
        // property's own enum scope rather than shadowing against same-named actors or builtins.
        (typing::Type::Str, Expr::Ident(_)) => typing::Type::Str,
        (typing::Type::Enum(_), Expr::Ident(_)) => expected.clone(),
        (typing::Type::Union(parts), Expr::Ident(name))
            if parts.iter().any(|part| match part {
                typing::Type::Enum(variants) => variants.iter().any(|v| v == name),
                _ => false,
            }) =>
        {
            expected.clone()
        },
        (typing::Type::Function { params, .. }, Expr::Closure(inputs, _))
            if inputs.len() == params.len() =>
        {
            let ret = typing::infer_callback_return(value, params, type_env);
            typing::Type::Function {
                params: params.clone(),
                ret: Box::new(ret),
            }
        },
        _ => typing::infer_expr_type(value, type_env),
    }
}

pub(super) fn check_stmt(
    stmt: &Stmt,
    symbols: &SymbolTable,
    type_env: &typing::TypeEnv,
    tokens: &[Token],
    source: &str,
    contextual_types: &ContextualTypes,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match stmt {
        Stmt::Assignment {
            target,
            property,
            value,
            value_span,
            span,
            ..
        } => check_assignment(
            target,
            property,
            value,
            *value_span,
            span,
            symbols,
            type_env,
            contextual_types,
            diagnostics,
        ),
        Stmt::ReactiveBinding {
            target,
            property,
            value,
            value_span,
            span,
            ..
        } if value_span.is_some_and(|span| contextual_types.contains_key(&span.start)) => {
            check_assignment(
                target,
                property,
                value,
                *value_span,
                span,
                symbols,
                type_env,
                contextual_types,
                diagnostics,
            );
        },
        Stmt::ActorDecl {
            label,
            ty,
            positional_args,
            props,
            span,
            ..
        } => check_actor_decl(
            label,
            ty,
            positional_args,
            props,
            span,
            symbols,
            type_env,
            tokens,
            source,
            contextual_types,
            diagnostics,
        ),
        _ => {},
    }
}

/// Check an assignment's target label, then its property against the resolved
/// actor/effect type. Stage-parameter assignments are validated against the
/// stage's declared effect instead of the host property table.
#[allow(clippy::too_many_arguments)]
fn check_assignment(
    target: &[TargetSegment],
    property: &str,
    value: &Expr,
    value_span: Option<ByteSpan>,
    span: &Option<Span>,
    symbols: &SymbolTable,
    type_env: &typing::TypeEnv,
    contextual_types: &ContextualTypes,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let (line, col, _end_line, end_col) = span_positions(span);

    if let Some(seg) = target.first() {
        let label = seg.label_str();
        // Camera and scene.background_color are seeded targets, not actor
        // declarations. Other scene assignments must still be diagnosed.
        let is_scene_background = label == "scene" && property == "background_color";
        let is_defined = is_scene_background
            || label == animatix_core::property::CAMERA_TARGET
            || (label == "self" && type_env.lookup_ident("self").is_some())
            || symbols.labels.contains_key(label)
            || is_array_member_label(label).is_some_and(|base| symbols.array_labels.contains(base))
            || is_component_array_member(symbols, label);
        if !is_defined {
            diagnostics.push(
                span_diagnostic(
                    DiagnosticSeverity::Warning,
                    DiagnosticCode::UndefinedLabel,
                    format!("Undefined label: {}", label),
                    line,
                    col,
                    end_col,
                )
                .with_presentation(DiagnosticPresentation::UndefinedLabel)
                .with_subject(label.to_string()),
            );
        }
    }

    if target.is_empty() || property.is_empty() {
        check_direct_assignment(target, property, value, span, symbols, type_env, diagnostics);
        return;
    }

    if let Some(expected) = value_span.and_then(|span| contextual_types.get(&span.start)) {
        let actual = actual_property_type(expected, value, type_env);
        if !crate::typing::is_subtype(&actual, expected) {
            let label = target.last().map(TargetSegment::label_str).unwrap_or("");
            diagnostics.push(type_mismatch_diagnostic(
                label, property, expected, &actual, line, col, end_col,
            ));
        }
        return;
    }

    // Both scope.stage.param and stage.param use the declared effect's
    // parameters (built-in or manifest), not the host's property table.
    let stage_label = target.last().map(|seg| seg.label_str());
    let effect_ty = stage_label
        .and_then(|label| symbols.inline_child_type(label))
        .filter(|ty| symbols.is_effect_type(ty) && !symbols.components.contains_key(*ty))
        .map(str::to_string);
    if let Some(effect_ty) = effect_ty {
        if symbols.has_properties_for(&effect_ty) {
            if !symbols.has_property(&effect_ty, property) {
                diagnostics.push(
                    span_diagnostic(
                        DiagnosticSeverity::Info,
                        DiagnosticCode::UnknownProperty,
                        format!("Effect '{}' has no parameter '{}'", effect_ty, property),
                        line,
                        col,
                        end_col,
                    )
                    .with_presentation(
                        DiagnosticPresentation::UnknownEffectParameter {
                            effect: effect_ty.clone(),
                            parameter: property.to_owned(),
                        },
                    ),
                );
            }

            if let Some(expected_type) = symbols.property_type(&effect_ty, property) {
                let actual_type = actual_property_type(expected_type, value, type_env);
                if !crate::typing::is_subtype(&actual_type, expected_type) {
                    diagnostics.push(type_mismatch_diagnostic(
                        &effect_ty,
                        property,
                        expected_type,
                        &actual_type,
                        line,
                        col,
                        end_col,
                    ));
                }
            }
        }
    } else if let Some(param) = if target.len() >= 2
        && stage_label.is_none_or(|label| {
            symbols.inline_child_type(label).is_none_or(|ty| {
                symbols.caps_of(ty).is_none() && !symbols.components.contains_key(ty)
            })
        }) {
        crate::schema::effect_specs()
            .iter()
            .find_map(|spec| spec.params.iter().find(|param| param.name.as_ref() == property))
    } else {
        None
    } {
        if let Some(expected_type) = crate::symbol_table::effect_param_type(param) {
            let actual_type = actual_property_type(&expected_type, value, type_env);
            if !crate::typing::is_subtype(&actual_type, &expected_type) {
                diagnostics.push(
                    span_diagnostic(
                        DiagnosticSeverity::Warning,
                        DiagnosticCode::TypeMismatch,
                        format!(
                            "Type mismatch for effect parameter '{}': expected {:?}, found {:?}",
                            property, expected_type, actual_type
                        ),
                        line,
                        col,
                        end_col,
                    )
                    .with_presentation(
                        DiagnosticPresentation::EffectParameterTypeMismatch {
                            parameter: property.to_owned(),
                            expected: format!("{expected_type:?}"),
                            actual: format!("{actual_type:?}"),
                        },
                    ),
                );
            }
        }
    } else if let Some(stage_label) = stage_param_segment(target, symbols, property) {
        // Unknown effects are reported separately. Don't validate their
        // parameters as host properties (e.g. a missing Pixelate's scalar
        // size against Filter.size's Vec2).
        let _ = stage_label;
    } else {
        check_actor_property_assignment(
            target,
            property,
            value,
            span,
            symbols,
            type_env,
            diagnostics,
        );
    }
}

fn check_direct_assignment(
    target: &[TargetSegment],
    property: &str,
    value: &Expr,
    span: &Option<Span>,
    symbols: &SymbolTable,
    type_env: &typing::TypeEnv,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let (line, col, _end_line, end_col) = span_positions(span);
    let (display_label, ty) = if target.is_empty() {
        let Some(info) = symbols.labels.get(property) else {
            return;
        };
        if info.kind != crate::symbol_table::LabelKind::Actor {
            return;
        }
        (property, info.ty.as_deref())
    } else {
        let label = target.last().map(TargetSegment::label_str).unwrap_or("");
        let base = is_array_member_label(label).unwrap_or(label);
        let ty = symbols
            .labels
            .get(label)
            .or_else(|| symbols.labels.get(base))
            .and_then(|info| info.ty.as_deref())
            .or_else(|| symbols.inline_child_types.get(label).map(String::as_str))
            .or_else(|| symbols.inline_child_types.get(base).map(String::as_str));
        (label, ty)
    };
    if let Some(ty) = ty
        && let Some((eff_prop, expected_type)) = direct_assign_expected_type(ty, symbols)
    {
        let actual_type = actual_property_type(&expected_type, value, type_env);
        if !crate::typing::is_subtype(&actual_type, &expected_type) {
            diagnostics.push(type_mismatch_diagnostic(
                display_label,
                eff_prop,
                &expected_type,
                &actual_type,
                line,
                col,
                end_col,
            ));
        }
    }
}

fn check_actor_property_assignment(
    target: &[TargetSegment],
    property: &str,
    value: &Expr,
    span: &Option<Span>,
    symbols: &SymbolTable,
    type_env: &typing::TypeEnv,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let (line, col, _end_line, end_col) = span_positions(span);
    let label = target.last().map(|seg| seg.label_str()).unwrap_or("");
    let base = is_array_member_label(label).unwrap_or(label);
    let resolved = symbols.labels.get(label).or_else(|| symbols.labels.get(base));
    let ty = resolved
        .and_then(|info| info.ty.as_ref())
        .or_else(|| symbols.inline_child_types.get(label))
        .or_else(|| symbols.inline_child_types.get(base));
    if ty.is_none() && target.len() >= 2 && label == "view" {
        let parent_label = target[target.len() - 2].label_str();
        let parent_base = is_array_member_label(parent_label).unwrap_or(parent_label);
        let parent_ty = symbols
            .labels
            .get(parent_label)
            .or_else(|| symbols.labels.get(parent_base))
            .and_then(|info| info.ty.as_ref())
            .or_else(|| symbols.inline_child_types.get(parent_label))
            .or_else(|| symbols.inline_child_types.get(parent_base));
        if parent_ty.is_some_and(|t| {
            animatix_core::spatial::role_for_type(t) == animatix_core::spatial::SpatialRole::Space
        }) {
            if animatix_core::property::SPACE3D_VIEW_KWARGS.contains(&property) {
                let actual_type = actual_property_type(&typing::Type::Num, value, type_env);
                if !crate::typing::is_subtype(&actual_type, &typing::Type::Num) {
                    diagnostics.push(type_mismatch_diagnostic(
                        parent_label,
                        &format!("view.{property}"),
                        &typing::Type::Num,
                        &actual_type,
                        line,
                        col,
                        end_col,
                    ));
                }
            } else {
                diagnostics.push(
                    span_diagnostic(
                        DiagnosticSeverity::Error,
                        DiagnosticCode::UnknownProperty,
                        format!(
                            "Unknown Space3D.view sub-field '{property}'; expected one of: azimuth_deg, pitch_deg, distance"
                        ),
                        line,
                        col,
                        end_col,
                    )
                    .with_subject(format!("{parent_label}.view.{property}")),
                );
            }
            return;
        }
    }
    if let Some(ty) = ty
        && let Some(comp) =
            symbols.components.get(ty).or_else(|| symbols.resolve_namespaced_component(ty))
        && let Some(pub_prop) = comp.public_props.iter().find(|p| p.export_name == property)
    {
        if let Some(expected_type) = &pub_prop.ty {
            let actual_type = actual_property_type(expected_type, value, type_env);
            if !crate::typing::is_subtype(&actual_type, expected_type) {
                diagnostics.push(type_mismatch_diagnostic(
                    label,
                    property,
                    expected_type,
                    &actual_type,
                    line,
                    col,
                    end_col,
                ));
            }
        }
        return;
    }
    if let Some(ty) = ty
        && symbols.has_properties_for(ty)
        && !symbols.components.contains_key(ty)
    {
        let is_relative_gap =
            property == "gap" && !animatix_core::spatial::role_for_type(ty).model_only();
        if !symbols.has_property(ty, property)
            && !resolved.is_some_and(|info| info.plot_params.iter().any(|p| p == property))
            && !is_relative_gap
        {
            diagnostics.push(
                span_diagnostic(
                    DiagnosticSeverity::Info,
                    DiagnosticCode::UnknownProperty,
                    format!(
                        "Property '{}' not commonly used on {} (may still be valid)",
                        property, ty
                    ),
                    line,
                    col,
                    end_col,
                )
                .with_presentation(DiagnosticPresentation::UncommonProperty {
                    actor_type: ty.to_string(),
                    property: property.to_owned(),
                }),
            );
        }

        if let Some(expected_type) = symbols.property_type(ty, property) {
            let actual_type = actual_property_type(expected_type, value, type_env);
            let is_connector_endpoint = animatix_core::builtins::caps_for_type(ty)
                .is_some_and(|c| c.connector)
                && matches!(property, "from" | "to")
                && matches!(
                    actual_type,
                    typing::Type::Actor(_) | typing::Type::Str | typing::Type::Tuple(_)
                );
            if !is_connector_endpoint && !crate::typing::is_subtype(&actual_type, expected_type) {
                diagnostics.push(type_mismatch_diagnostic(
                    label,
                    property,
                    expected_type,
                    &actual_type,
                    line,
                    col,
                    end_col,
                ));
            }
        } else if is_relative_gap {
            let actual_type = actual_property_type(&typing::Type::Num, value, type_env);
            if !crate::typing::is_subtype(&actual_type, &typing::Type::Num) {
                diagnostics.push(type_mismatch_diagnostic(
                    label,
                    property,
                    &typing::Type::Num,
                    &actual_type,
                    line,
                    col,
                    end_col,
                ));
            }
        }
    }
}

fn direct_assign_expected_type<'a>(
    ty: &str,
    symbols: &'a SymbolTable,
) -> Option<(&'a str, typing::Type)> {
    if let Some(comp) =
        symbols.components.get(ty).or_else(|| symbols.resolve_namespaced_component(ty))
    {
        let default_prop = comp.default_prop.as_ref()?;
        return default_prop.ty.clone().map(|t| (default_prop.export_name.as_str(), t));
    }
    let prop_name = animatix_core::builtins::value_prop_for_type(ty)?;
    let expected = symbols.property_type(ty, prop_name)?;
    Some((prop_name, expected.clone()))
}

/// Check an actor declaration's type and each of its properties.
#[allow(clippy::too_many_arguments)]
fn check_actor_decl(
    label: &str,
    ty: &str,
    positional_args: &[crate::ast::PositionalArg],
    props: &[Property],
    span: &Option<Span>,
    symbols: &SymbolTable,
    type_env: &typing::TypeEnv,
    tokens: &[Token],
    source: &str,
    contextual_types: &ContextualTypes,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let (line, col, _end_line, end_col) = span_positions(span);
    // Without an actor declaration span, match its own label: Type token
    // pair so same-type declarations don't share a diagnostic position.
    let type_range = find_decl_type_range(tokens, source, label, ty);

    // Accept local and imported components, including alias.Component.
    let ty_known = symbols.has_type(ty)
        || symbols.components.contains_key(ty)
        || symbols.resolve_namespaced_component(ty).is_some();
    if !ty_known {
        // Match the build's unknown-actor-type error. Missing plugins for
        // known types are warnings handled outside this check.
        let (ty_line, ty_col, ty_end_col) = match type_range {
            Some((start, end)) => (start.0 + 1, start.1 + 1, end.1 + 1),
            None => (line, col, end_col),
        };
        diagnostics.push(
            span_diagnostic(
                DiagnosticSeverity::Error,
                DiagnosticCode::UnknownType,
                format!("Unknown type: {}", ty),
                ty_line,
                ty_col,
                ty_end_col,
            )
            .with_presentation(DiagnosticPresentation::UnknownType(ty.to_owned())),
        );
    }

    check_actor_properties(
        ty,
        positional_args,
        props,
        span,
        symbols,
        type_env,
        source,
        contextual_types,
        diagnostics,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_actor_properties(
    ty: &str,
    positional_args: &[crate::ast::PositionalArg],
    props: &[Property],
    span: &Option<Span>,
    symbols: &SymbolTable,
    type_env: &typing::TypeEnv,
    source: &str,
    contextual_types: &ContextualTypes,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if symbols.has_properties_for(ty) && !symbols.components.contains_key(ty) {
        let (resolved_props, _) = crate::positional::resolve_actor_positional_args(
            ty,
            positional_args,
            props,
            None,
            ty,
            *span,
            crate::diagnostics::DiagnosticPhase::Build,
        );
        let props = resolved_props.as_slice();
        let (line, col, _, end_col) = span_positions(span);
        let plot_params = plot_runtime_params(ty, props);
        let has_relative_placement = props
            .iter()
            .any(|p| matches!(p.name.as_str(), "above" | "below" | "left_of" | "right_of"));
        for prop in props {
            let (prop_line, prop_col, prop_end_line, prop_end_col) =
                property_positions(prop, source, line, col, end_col);
            let is_relative_gap = has_relative_placement && prop.name == "gap";
            if !symbols.has_property(ty, &prop.name)
                && !plot_params.contains(&prop.name)
                && !is_relative_gap
            {
                diagnostics.push(
                    span_diagnostic(
                        DiagnosticSeverity::Info,
                        DiagnosticCode::UnknownProperty,
                        format!(
                            "Property '{}' not commonly used on {} (may still be valid)",
                            prop.name, ty
                        ),
                        prop_line,
                        prop_col,
                        prop_end_col,
                    )
                    .with_presentation(
                        DiagnosticPresentation::UncommonProperty {
                            actor_type: ty.to_owned(),
                            property: prop.name.clone(),
                        },
                    ),
                );
                if let Some(last) = diagnostics.last_mut() {
                    last.location.end_line = Some(prop_end_line);
                }
            }

            let expected_type = prop
                .value_span
                .and_then(|span| contextual_types.get(&span.start))
                .or_else(|| symbols.property_type(ty, &prop.name))
                .or_else(|| is_relative_gap.then_some(&typing::Type::Num));
            if let Some(expected_type) = expected_type {
                let actual_type = actual_property_type(expected_type, &prop.value, type_env);
                let is_connector_endpoint = animatix_core::builtins::caps_for_type(ty)
                    .is_some_and(|c| c.connector)
                    && matches!(prop.name.as_str(), "from" | "to")
                    && matches!(
                        actual_type,
                        typing::Type::Actor(_) | typing::Type::Str | typing::Type::Tuple(_)
                    );
                if !is_connector_endpoint && !crate::typing::is_subtype(&actual_type, expected_type)
                {
                    diagnostics.push(type_mismatch_diagnostic(
                        ty,
                        &prop.name,
                        expected_type,
                        &actual_type,
                        prop_line,
                        prop_col,
                        prop_end_col,
                    ));
                    if let Some(last) = diagnostics.last_mut() {
                        last.location.end_line = Some(prop_end_line);
                    }
                }
            }
        }
    }
}
