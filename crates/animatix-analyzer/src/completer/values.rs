use std::sync::LazyLock;

use animatix_core::spatial::{Domain, SpatialRole, role_for_type};
use animatix_syntax::ast::TypeAnnotation;

use super::*;

static VALUE_COMPLETIONS: LazyLock<Vec<CompletionItem>> = LazyLock::new(|| {
    [
        ("true", "Boolean", CompletionDetail::Boolean),
        ("false", "Boolean", CompletionDetail::Boolean),
        ("null", "Null value", CompletionDetail::Null),
    ]
    .into_iter()
    .map(|(label, detail, detail_message)| CompletionItem {
        label: label.to_string(),
        kind: CompletionKind::Value,
        detail: Some(detail.to_string()),
        detail_message: Some(detail_message),
        documentation: None,
        insert_text: None,
    })
    .collect()
});

/// Value completions for a `config { key: ... }` entry.
pub(super) fn config_value_completions(
    key: &str,
    custom_themes: &[(String, animatix_core::theme::ThemeOrigin)],
) -> Vec<CompletionItem> {
    let presets = animatix_syntax::config_keys::config_value_presets(key);
    if !presets.is_empty() {
        let is_enum = animatix_syntax::config_keys::CONFIG_KEYS
            .iter()
            .find(|info| info.name == key)
            .is_some_and(|info| info.value == animatix_syntax::config_keys::ConfigValueKind::Enum);
        if is_enum {
            let choices: Vec<String> = presets.iter().map(|s| (*s).to_owned()).collect();
            return enum_completions(&choices);
        }
        let mut items = quoted_choices(presets);
        if key == "theme" && !custom_themes.is_empty() {
            for (name, origin) in custom_themes {
                if let Some(existing) = items.iter_mut().find(|item| item.label == *name) {
                    existing.detail = Some(format!("Custom theme override ({})", origin.label()));
                } else {
                    items.push(CompletionItem {
                        label: name.clone(),
                        kind: CompletionKind::Value,
                        detail: Some(format!("Custom theme ({})", origin.label())),
                        detail_message: None,
                        documentation: None,
                        insert_text: Some(format!("{name:?}")),
                    });
                }
            }
        }
        return items;
    }
    value_completions()
}

/// Common literal values offered when the expected parameter is unknown.
pub(super) fn value_completions() -> Vec<CompletionItem> {
    VALUE_COMPLETIONS.clone()
}

/// Value completions for a property, derived from the component definition's
/// declared parameter type, or from the property name when the type is
/// unannotated.
pub(super) fn value_for_property(
    property_name: &Option<String>,
    actor_type: Option<&str>,
    domain: Option<Domain>,
    symbols: &SymbolTable,
) -> Vec<CompletionItem> {
    let mut items = Vec::new();

    let presets: &[&str] = match (actor_type.map(role_for_type), property_name.as_deref()) {
        (Some(SpatialRole::Space), Some("view")) => {
            animatix_syntax::config_keys::SPACE3D_VIEW_PRESETS
        },
        (Some(SpatialRole::Space), Some("lighting")) => {
            animatix_syntax::config_keys::SPACE3D_LIGHTING_PRESETS
        },
        (Some(SpatialRole::Curve), Some("kind")) if domain == Some(Domain::Model) => {
            &["parametric"]
        },
        _ => &[],
    };
    if !presets.is_empty() {
        let choices: Vec<String> = presets.iter().map(|s| (*s).to_owned()).collect();
        return enum_completions(&choices);
    }

    if let Some((actor_type, property)) = actor_type.zip(property_name.as_deref()) {
        let role = role_for_type(actor_type);
        if matches!(role, SpatialRole::Line | SpatialRole::Arrow)
            && matches!(property, "from" | "to")
        {
            return match domain {
                Some(Domain::Model) => simple_type_completions(&TypeAnnotation::Vec3),
                Some(Domain::Canvas | Domain::Surface) => {
                    simple_type_completions(&TypeAnnotation::Vec2)
                },
                None => Vec::new(),
            };
        }
        if domain == Some(Domain::Model) {
            let templates: &[(&str, &str)] = match (role, property) {
                (SpatialRole::Curve | SpatialRole::Tube, "func") => {
                    &[("(u) => (x, y, z)", "(u) => (${1:u}, ${2:0}, ${3:0})")]
                },
                (SpatialRole::HeightField, "func") => &[
                    ("(x, y) => z", "(x, y) => ${1:x * y}"),
                    ("(u, v) => (x, y, z)", "(u, v) => (${1:u}, ${2:v}, ${3:0})"),
                ],
                (SpatialRole::Curve | SpatialRole::Tube, "t_domain")
                | (SpatialRole::HeightField, "x_domain" | "y_domain") => {
                    &[("(min, max)", "(${1:0}, ${2:1})")]
                },
                _ => &[],
            };
            if !templates.is_empty() {
                return templates
                    .iter()
                    .map(|&(label, insert_text)| CompletionItem {
                        label: label.to_owned(),
                        insert_text: Some(insert_text.to_owned()),
                        kind: CompletionKind::Snippet,
                        detail: None,
                        detail_message: None,
                        documentation: None,
                    })
                    .collect();
            }
        }
    }

    if let Some(prop) = property_name.as_deref()
        && let Some(actor_type) = actor_type
        && let Some(prop_ty) = animatix_syntax::typing::property_type(actor_type, prop)
    {
        match prop_ty {
            animatix_syntax::typing::Type::Enum(variants) => return enum_completions(&variants),
            animatix_syntax::typing::Type::Union(parts) => {
                let variants: Vec<String> = parts
                    .into_iter()
                    .filter_map(|part| match part {
                        animatix_syntax::typing::Type::Enum(v) => Some(v),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                if !variants.is_empty() {
                    return enum_completions(&variants);
                }
            },
            _ => {},
        }
    }

    // Look up expected type from component definition
    let expected_type = expected_type_for(actor_type, property_name, symbols);

    // Provide type-specific completions
    if let Some(ref ty) = expected_type {
        items.extend(completions_for_type(ty));
    }

    // Property-name-specific completions (fallback when no type annotation)
    if expected_type.is_none()
        && let Some(name) = property_name
    {
        items.extend(completions_for_property_name(name));
    }

    // Always add common values
    items.extend(value_completions());
    items
}

/// Resolve the parameter type the component definition declares for `property_name`.
fn expected_type_for(
    actor_type: Option<&str>,
    property_name: &Option<String>,
    symbols: &SymbolTable,
) -> Option<TypeAnnotation> {
    let (ty, prop) = (actor_type?, property_name.as_ref()?);
    symbols.components.get(ty).and_then(|info| {
        info.params.iter().find(|p| p.name == *prop).and_then(|p| p.param_type.clone())
    })
}

/// Value completions for one declared parameter type.
fn completions_for_type(ty: &TypeAnnotation) -> Vec<CompletionItem> {
    match ty {
        TypeAnnotation::Union(types) => union_type_completions(types),
        other => simple_type_completions(other),
    }
}

/// Value completions for a single (non-union) type annotation.
fn simple_type_completions(ty: &TypeAnnotation) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    match ty {
        TypeAnnotation::Enum(values) => return enum_completions(values),
        TypeAnnotation::Bool => {
            items.extend(["true", "false"].iter().map(|v| CompletionItem {
                label: v.to_string(),
                kind: CompletionKind::Value,
                detail: Some("Boolean".to_string()),
                detail_message: Some(CompletionDetail::Boolean),
                documentation: None,
                insert_text: None,
            }));
        },
        TypeAnnotation::Vec2 => {
            items.push(CompletionItem {
                label: "(0, 0)".to_string(),
                kind: CompletionKind::Snippet,
                detail: Some("Vec2".to_string()),
                detail_message: None,
                documentation: Some("2D vector (x, y)".to_string()),
                insert_text: Some("(${1:x}, ${2:y})".to_string()),
            });
        },
        TypeAnnotation::Vec3 => {
            items.push(CompletionItem {
                label: "(0, 0, 0)".to_string(),
                kind: CompletionKind::Snippet,
                detail: Some("Vec3".to_string()),
                detail_message: None,
                documentation: Some("3D vector (x, y, z)".to_string()),
                insert_text: Some("(${1:x}, ${2:y}, ${3:z})".to_string()),
            });
        },
        TypeAnnotation::Tuple(_) => {
            items.push(CompletionItem {
                label: "(...)".to_string(),
                kind: CompletionKind::Snippet,
                detail: Some("Tuple".to_string()),
                detail_message: Some(CompletionDetail::Tuple),
                documentation: Some("Fixed-size heterogeneous tuple".to_string()),
                insert_text: Some("(${1:value}, ${2:value})".to_string()),
            });
        },
        TypeAnnotation::Scene => {
            items.push(CompletionItem {
                label: "scene".to_string(),
                kind: CompletionKind::Value,
                detail: Some("Scene".to_string()),
                detail_message: Some(CompletionDetail::Scene),
                documentation: Some("Scene reference".to_string()),
                insert_text: None,
            });
        },
        TypeAnnotation::Vec4 => {
            items.push(CompletionItem {
                label: "(0, 0, 0, 0)".to_string(),
                kind: CompletionKind::Snippet,
                detail: Some("Vec4".to_string()),
                detail_message: None,
                documentation: Some("4D vector (x, y, z, w)".to_string()),
                insert_text: Some("(${1:x}, ${2:y}, ${3:z}, ${4:w})".to_string()),
            });
        },
        TypeAnnotation::Color => {
            items.extend(["red", "blue", "green", "yellow", "white", "black"].iter().map(|v| {
                CompletionItem {
                    label: v.to_string(),
                    kind: CompletionKind::Value,
                    detail: Some("Color".to_string()),
                    detail_message: Some(CompletionDetail::Color),
                    documentation: None,
                    insert_text: None,
                }
            }));
            items.push(hex_color_completion());
            items.push(CompletionItem {
                label: "rgb(...)".to_string(),
                kind: CompletionKind::Snippet,
                detail: Some("Color".to_string()),
                detail_message: Some(CompletionDetail::Color),
                documentation: Some(
                    "RGB color with channels from 0 to 1: rgb(r, g, b)".to_string(),
                ),
                insert_text: Some("rgb(${1:1}, ${2:1}, ${3:1})".to_string()),
            });
        },
        TypeAnnotation::Str => {
            items.push(CompletionItem {
                label: "\"\"".to_string(),
                kind: CompletionKind::Snippet,
                detail: Some("String".to_string()),
                detail_message: Some(CompletionDetail::String),
                documentation: Some("String literal".to_string()),
                insert_text: Some("\"${1:text}\"".to_string()),
            });
        },
        TypeAnnotation::Num => {
            items.extend(["0", "1", "0.5"].iter().map(|v| CompletionItem {
                label: v.to_string(),
                kind: CompletionKind::Value,
                detail: Some("Number".to_string()),
                detail_message: Some(CompletionDetail::Number),
                documentation: None,
                insert_text: None,
            }));
        },
        _ => {},
    }
    items
}

/// Value completions for each member of a `Union` annotation, in declaration
/// order. A member without a literal form contributes nothing.
fn union_type_completions(types: &[TypeAnnotation]) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    for ty in types {
        match ty {
            TypeAnnotation::Bool
            | TypeAnnotation::Str
            | TypeAnnotation::Num
            | TypeAnnotation::Color
            | TypeAnnotation::Vec3
            | TypeAnnotation::Tuple(_) => items.extend(simple_type_completions(ty)),
            _ => {},
        }
    }
    items
}

/// Value completions for a name-keyed property, used when the component
/// definition carries no parameter type for it.
fn completions_for_property_name(name: &str) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    match name {
        "color" | "stroke" | "background_color" | "highlight_color" | "label_color" => {
            items.push(hex_color_completion());
        },
        "overflow" => {
            items.extend(["visible", "clip", "ellipsis"].iter().map(|v| CompletionItem {
                label: v.to_string(),
                kind: CompletionKind::Value,
                detail: Some("Overflow".to_string()),
                detail_message: Some(CompletionDetail::Overflow),
                documentation: None,
                insert_text: Some(format!("\"{}\"", v)),
            }));
        },
        "text_align" => {
            items.extend(["left", "center", "right", "justify"].iter().map(|v| CompletionItem {
                label: v.to_string(),
                kind: CompletionKind::Value,
                detail: Some("Alignment".to_string()),
                detail_message: Some(CompletionDetail::Alignment),
                documentation: None,
                insert_text: Some(format!("\"{}\"", v)),
            }));
        },
        "text_anchor" => {
            items.extend(["left", "center", "right"].iter().map(|v| CompletionItem {
                label: v.to_string(),
                kind: CompletionKind::Value,
                detail: Some("Anchor".to_string()),
                detail_message: Some(CompletionDetail::Anchor),
                documentation: None,
                insert_text: Some(format!("\"{}\"", v)),
            }));
        },
        "anchor" => {
            items.extend(
                [
                    "center",
                    "top",
                    "bottom",
                    "left",
                    "right",
                    "top-left",
                    "top-right",
                    "bottom-left",
                    "bottom-right",
                ]
                .iter()
                .map(|v| CompletionItem {
                    label: v.to_string(),
                    kind: CompletionKind::Value,
                    detail: Some("Anchor point".to_string()),
                    detail_message: Some(CompletionDetail::AnchorPoint),
                    documentation: None,
                    insert_text: Some(format!("\"{}\"", v)),
                }),
            );
        },
        "icon" => {
            for icon_name in animatix_core::stroke_icons::stroke_icon_names() {
                let ident = animatix_core::stroke_icons::stroke_icon_ident(icon_name);
                items.push(CompletionItem {
                    label: format!("icons::{ident}"),
                    kind: CompletionKind::Value,
                    detail: Some(format!("Stroke icon ({icon_name})")),
                    detail_message: Some(CompletionDetail::EnumChoice),
                    documentation: None,
                    insert_text: None,
                });
            }
        },
        "opacity" | "scale" => {
            items.extend([0.0, 0.25, 0.5, 0.75, 1.0].iter().map(|v| CompletionItem {
                label: format!("{}", v),
                kind: CompletionKind::Value,
                detail: Some("Number".to_string()),
                detail_message: Some(CompletionDetail::Number),
                documentation: None,
                insert_text: None,
            }));
        },
        _ => {},
    }
    items
}

pub(super) fn quoted_choices(names: &[&str]) -> Vec<CompletionItem> {
    names
        .iter()
        .map(|name| CompletionItem {
            label: (*name).into(),
            kind: CompletionKind::Value,
            insert_text: Some(format!("\"{name}\"")),
            documentation: None,
            detail: Some("Preset".into()),
            detail_message: Some(CompletionDetail::EnumChoice),
        })
        .collect()
}

pub(super) fn enum_completions(values: &[String]) -> Vec<CompletionItem> {
    values
        .iter()
        .map(|value| CompletionItem {
            label: value.clone(),
            kind: CompletionKind::Value,
            detail: Some("Enum choice".into()),
            detail_message: Some(CompletionDetail::EnumChoice),
            documentation: None,
            insert_text: None,
        })
        .collect()
}

fn hex_color_completion() -> CompletionItem {
    CompletionItem {
        label: "hex_color(...)".to_string(),
        kind: CompletionKind::Snippet,
        detail: Some("Color".to_string()),
        detail_message: Some(CompletionDetail::Color),
        documentation: Some(
            animatix_syntax::builtins::keyword_documentation("hex_color").to_string(),
        ),
        insert_text: Some("hex_color(\"${1:fff1d6}\")".to_string()),
    }
}
