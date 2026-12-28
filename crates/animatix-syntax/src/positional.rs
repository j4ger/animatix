//! Shared actor positional-argument resolution, actor/property alias
//! normalization, and direct-assignment error wording.
//!
//! Used uniformly by component expansion, type checking, semantic diagnostics,
//! and the timeline builder so positional binding rules cannot drift across
//! compiler layers.

use crate::ast::{ParamDef, PositionalArg, Property, Span};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use std::borrow::Cow;

/// Resolve an actor declaration's positional arguments against either a custom
/// component's declared parameters or the built-in schema's `positional_keys`.
///
/// Returns `(resolved_props, diagnostics)` where positional-derived properties
/// precede authored named properties.
pub fn resolve_actor_positional_args(
    ty: &str,
    positional_args: &[PositionalArg],
    named_props: &[Property],
    component_params: Option<&[ParamDef]>,
    subject: &str,
    decl_span: Option<Span>,
    phase: DiagnosticPhase,
) -> (Vec<Property>, Vec<Diagnostic>) {
    let (props, diagnostics) = resolve_actor_positional_args_cow(
        ty,
        positional_args,
        named_props,
        component_params,
        subject,
        decl_span,
        phase,
    );
    (props.into_owned(), diagnostics)
}

/// Cow-returning form of [`resolve_actor_positional_args`] for read-only
/// callers: when there is nothing to resolve, the authored properties are
/// borrowed instead of cloned.
pub(crate) fn resolve_actor_positional_args_cow<'a>(
    ty: &str,
    positional_args: &[PositionalArg],
    named_props: &'a [Property],
    component_params: Option<&[ParamDef]>,
    subject: &str,
    decl_span: Option<Span>,
    phase: DiagnosticPhase,
) -> (Cow<'a, [Property]>, Vec<Diagnostic>) {
    if positional_args.is_empty() {
        return (Cow::Borrowed(named_props), Vec::new());
    }

    let keys: Option<Vec<&str>> = if let Some(params) = component_params {
        Some(params.iter().map(|param| param.name.as_str()).collect())
    } else {
        animatix_core::builtins::positional_keys_for_type(ty).map(|keys| keys.to_vec())
    };

    let Some(keys) = keys else {
        return (Cow::Borrowed(named_props), Vec::new());
    };

    let mut diagnostics = Vec::new();
    let mut resolved = Vec::with_capacity(positional_args.len() + named_props.len());

    if positional_args.len() > keys.len() {
        let message = if keys.is_empty() {
            format!("'{ty}' does not accept positional arguments; pass named properties instead")
        } else if keys.as_slice() == ["size"]
            && animatix_core::spatial::role_for_type(ty) == animatix_core::spatial::SpatialRole::Box
            && positional_args.len() == 3
        {
            format!(
                "'{ty}' accepts at most 1 positional argument (size), got 3. Wrap width, depth, and height in a tuple: {ty}((w, d, h)) or pass size: (w, d, h)"
            )
        } else if keys.as_slice() == ["size"] && positional_args.len() == 2 {
            format!(
                "'{ty}' accepts at most 1 positional argument (size), got 2. Wrap width and height in a tuple: {ty}((w, h)) or pass size: (w, h)"
            )
        } else {
            format!(
                "'{ty}' accepts at most {} positional argument(s) ({}), got {}",
                keys.len(),
                keys.join(", "),
                positional_args.len()
            )
        };
        let extra_span = positional_args.get(keys.len()).and_then(|arg| arg.span);
        diagnostics.push(
            Diagnostic::error(DiagnosticCode::InvalidPropertyValue, phase, message)
                .with_subject(subject.to_string())
                .with_ast_span(decl_span)
                .with_byte_span(extra_span),
        );
    }

    for (idx, arg) in positional_args.iter().enumerate() {
        let Some(&key) = keys.get(idx) else {
            break;
        };
        let canonical_key = if component_params.is_some() {
            key
        } else {
            animatix_core::builtins::canonical_property_alias(ty, key)
        };
        if let Some(duplicate) = named_props.iter().find(|prop| {
            let prop_canonical = if component_params.is_some() {
                prop.name.as_str()
            } else {
                animatix_core::builtins::canonical_property_alias(ty, &prop.name)
            };
            prop_canonical == canonical_key
        }) {
            let message = if duplicate.name == key {
                format!("Property '{key}' on '{ty}' is specified both positionally and by name")
            } else {
                format!(
                    "Property '{key}' on '{ty}' is specified both positionally and by alias '{}'",
                    duplicate.name
                )
            };
            diagnostics.push(
                Diagnostic::error(DiagnosticCode::InvalidPropertyValue, phase, message)
                    .with_subject(format!("{subject}.{key}"))
                    .with_ast_span(decl_span)
                    .with_byte_span(duplicate.value_span.or(arg.span)),
            );
        }
        resolved.push(Property {
            name: key.to_string(),
            value: arg.value.clone(),
            value_span: arg.span,
            trailing_comment: None,
        });
    }

    resolved.extend(named_props.iter().cloned());
    (Cow::Owned(resolved), diagnostics)
}

/// Lower built-in actor aliases (e.g. `Circle` -> `Ellipse`) and canonicalize
/// property aliases (`src` -> `url`, `extent` -> `size`) for a built-in actor
/// declaration.
pub fn normalize_actor_decl_type_and_props(
    ty: &str,
    mut props: Vec<Property>,
) -> (String, Vec<Property>) {
    for prop in &mut props {
        let canonical = animatix_core::builtins::canonical_property_alias(ty, &prop.name);
        if canonical != prop.name {
            prop.name = canonical.to_string();
        }
    }
    let canonical_ty = animatix_core::builtins::canonical_actor_type(ty).to_string();
    if let Some(alias) = animatix_core::builtins::actor_alias_lookup(ty) {
        for &(key, val) in alias.default_num_props {
            if !props.iter().any(|p| p.name == key) {
                props.push(Property {
                    name: key.to_string(),
                    value: crate::ast::Expr::Num(val),
                    value_span: None,
                    trailing_comment: None,
                });
            }
        }
    }
    (canonical_ty, props)
}

/// Format the canonical PRD R3.3 diagnostic for direct assignment to an actor
/// or component without a default `value_prop`.
pub fn direct_assign_unsupported_message(target_key: &str, is_component: bool) -> String {
    if is_component {
        format!(
            "{target_key} does not support direct assignment; specify a property like {target_key}.at or {target_key}.size, or declare `pub default` on its component"
        )
    } else {
        format!(
            "{target_key} does not support direct assignment; specify a property like {target_key}.at or {target_key}.size"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Expr;

    #[test]
    fn cone_alias_defaults_top_radius_to_zero() {
        let (canonical, props) = normalize_actor_decl_type_and_props(
            "Cone",
            vec![
                Property {
                    name: "radius".to_string(),
                    value: Expr::Num(30.0),
                    value_span: None,
                    trailing_comment: None,
                },
                Property {
                    name: "height".to_string(),
                    value: Expr::Num(60.0),
                    value_span: None,
                    trailing_comment: None,
                },
            ],
        );
        assert_eq!(canonical, "Cylinder");
        let top = props.iter().find(|p| p.name == "top_radius").expect("top_radius defaulted");
        assert!(matches!(top.value, Expr::Num(v) if v == 0.0));
    }

    #[test]
    fn cone_alias_preserves_explicit_top_radius() {
        let (canonical, props) = normalize_actor_decl_type_and_props(
            "Cone",
            vec![
                Property {
                    name: "radius".to_string(),
                    value: Expr::Num(30.0),
                    value_span: None,
                    trailing_comment: None,
                },
                Property {
                    name: "top_radius".to_string(),
                    value: Expr::Num(10.0),
                    value_span: None,
                    trailing_comment: None,
                },
            ],
        );
        assert_eq!(canonical, "Cylinder");
        let top_props: Vec<_> = props.iter().filter(|p| p.name == "top_radius").collect();
        assert_eq!(top_props.len(), 1);
        assert!(matches!(top_props[0].value, Expr::Num(v) if v == 10.0));
    }
}
