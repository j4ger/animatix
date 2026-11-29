use super::spatial::ContextualTypes;
use super::*;
use crate::ast::{ByteSpan, Expr, Property, TargetSegment};
use crate::diagnostics::DiagnosticPresentation;

fn actual_property_type(
    expected: &typing::Type,
    value: &Expr,
    symbols: &SymbolTable,
) -> typing::Type {
    match (expected, value) {
        // Bare enum values such as `align: end` are interpreted as strings.
        (typing::Type::Str, Expr::Ident(_)) => typing::Type::Str,
        (typing::Type::Function { params, .. }, Expr::Closure(inputs, _))
            if inputs.len() == params.len() =>
        {
            let ret = typing::infer_callback_return(value, params, symbols.type_env());
            typing::Type::Function {
                params: params.clone(),
                ret: Box::new(ret),
            }
        },
        _ => symbols.infer_expr_type(value),
    }
}

pub(super) fn check_stmt(
    stmt: &Stmt,
    symbols: &SymbolTable,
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
                contextual_types,
                diagnostics,
            );
        },
        Stmt::ActorDecl {
            label,
            ty,
            props,
            span,
            ..
        } => check_actor_decl(
            label,
            ty,
            props,
            span,
            symbols,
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
fn check_assignment(
    target: &[TargetSegment],
    property: &str,
    value: &Expr,
    value_span: Option<ByteSpan>,
    span: &Option<Span>,
    symbols: &SymbolTable,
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

    if let Some(expected) = value_span.and_then(|span| contextual_types.get(&span.start)) {
        let actual = actual_property_type(expected, value, symbols);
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
        .filter(|ty| symbols.is_effect_type(ty))
        .map(str::to_string);
    if let Some(effect_ty) = effect_ty {
        if let Some(known_props) = symbols.properties.get(&effect_ty) {
            if !known_props.iter().any(|p| p == property) {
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

            let key = (effect_ty.clone(), property.to_string());
            if let Some(expected_type) = symbols.property_types.get(&key) {
                let actual_type = actual_property_type(expected_type, value, symbols);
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
        if let Some(expected_type) = crate::symbol_table::effect_param_type(param.kind) {
            let actual_type = actual_property_type(&expected_type, value, symbols);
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
        let label = target.last().map(|seg| seg.label_str()).unwrap_or("");
        let resolved = symbols.labels.get(label);
        let ty = resolved
            .and_then(|info| info.ty.as_ref())
            .or_else(|| symbols.inline_child_types.get(label));
        if let Some(ty) = ty
            && let Some(known_props) = symbols.properties.get(ty)
        {
            if !known_props.iter().any(|p| p == property)
                && !resolved.is_some_and(|info| info.plot_params.iter().any(|p| p == property))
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
                    .with_presentation(
                        DiagnosticPresentation::UncommonProperty {
                            actor_type: ty.to_string(),
                            property: property.to_owned(),
                        },
                    ),
                );
            }

            let key = (ty.clone(), property.to_string());
            if let Some(expected_type) = symbols.property_types.get(&key) {
                let actual_type = actual_property_type(expected_type, value, symbols);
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
        }
    }
}

/// Check an actor declaration's type and each of its properties.
fn check_actor_decl(
    label: &str,
    ty: &str,
    props: &[Property],
    span: &Option<Span>,
    symbols: &SymbolTable,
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
    let ty_known = symbols.types.contains(ty)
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

    check_actor_properties(ty, props, span, symbols, source, contextual_types, diagnostics);
}

pub(super) fn check_actor_properties(
    ty: &str,
    props: &[Property],
    span: &Option<Span>,
    symbols: &SymbolTable,
    source: &str,
    contextual_types: &ContextualTypes,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Some(known_props) = symbols.properties.get(ty) {
        let (line, col, _, end_col) = span_positions(span);
        let plot_params = plot_runtime_params(ty, props);
        for prop in props {
            let (prop_line, prop_col, prop_end_line, prop_end_col) =
                property_positions(prop, source, line, col, end_col);
            if !known_props.contains(&prop.name) && !plot_params.contains(&prop.name) {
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

            let key = (ty.to_string(), prop.name.clone());
            let expected_type = prop
                .value_span
                .and_then(|span| contextual_types.get(&span.start))
                .or_else(|| symbols.property_types.get(&key));
            if let Some(expected_type) = expected_type {
                let actual_type = actual_property_type(expected_type, &prop.value, symbols);
                if !crate::typing::is_subtype(&actual_type, expected_type) {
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
