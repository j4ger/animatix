use std::sync::LazyLock;

use super::*;
use animatix_core::actor_query::Access;
use animatix_core::spatial::Domain;

static COMMON_PROPERTY_COMPLETIONS: LazyLock<Vec<CompletionItem>> = LazyLock::new(|| {
    [
        "position", "anchor", "offset", "scale", "rotate", "opacity", "color",
    ]
    .into_iter()
    .map(|prop| CompletionItem {
        label: prop.to_string(),
        kind: CompletionKind::Property,
        detail: Some("Common property".to_string()),
        detail_message: Some(CompletionDetail::CommonProperty),
        documentation: property_documentation(prop).map(str::to_string),
        insert_text: Some(format!("{prop}: ")),
    })
    .collect()
});

pub(super) fn property_completions(
    symbols: &SymbolTable,
    actor_type: Option<&str>,
    manifest: &ExtensionManifest,
    domain: Option<Domain>,
    access: Access,
    prefix: &str,
) -> Vec<CompletionItem> {
    property_completions_inner(symbols, actor_type, manifest, domain, access, prefix, false)
}

pub(super) fn member_property_completions(
    symbols: &SymbolTable,
    actor_type: &str,
    manifest: &ExtensionManifest,
    domain: Option<Domain>,
    access: Access,
    prefix: &str,
) -> Vec<CompletionItem> {
    let mut items = property_completions_inner(
        symbols,
        Some(actor_type),
        manifest,
        domain,
        access,
        prefix,
        true,
    );
    if animatix_core::builtins::caps_for_type(actor_type)
        .is_some_and(|c| c.text == Some(animatix_core::caps::TextKind::Text))
    {
        for (name, doc) in [
            ("chars", "Shaped character sub-unit view (.length, .center, [i], [*], [a..=b])"),
            ("words", "Shaped word sub-unit view (.length, .center, [i], [*], [a..=b])"),
            ("lines", "Shaped line sub-unit view (.length, .center, [i], [*], [a..=b])"),
        ] {
            if name.starts_with(prefix) && !items.iter().any(|i| i.label == name) {
                items.push(CompletionItem {
                    label: name.to_owned(),
                    kind: CompletionKind::Property,
                    detail: Some("Text sub-unit view".to_owned()),
                    detail_message: Some(CompletionDetail::Property("Text".to_owned())),
                    documentation: Some(doc.to_owned()),
                    insert_text: Some(name.to_owned()),
                });
            }
        }
    }
    items
}

fn effect_property_completions(
    ty: &str,
    manifest: &ExtensionManifest,
    prefix: &str,
    member_form: bool,
) -> Option<Vec<CompletionItem>> {
    let mut items = Vec::new();
    let push_param = |items: &mut Vec<CompletionItem>, name: &str, display: &str| {
        if member_form && !name.starts_with(prefix) {
            return;
        }
        items.push(CompletionItem {
            label: name.to_owned(),
            kind: CompletionKind::Property,
            detail: Some(format!("{display} parameter")),
            detail_message: Some(CompletionDetail::EffectParameter(display.to_owned())),
            documentation: None,
            insert_text: Some(if member_form {
                name.to_owned()
            } else {
                format!("{name}: ")
            }),
        });
    };

    if let Some(effect) = manifest.effects.iter().find(|effect| effect.name == *ty) {
        let display = effect.display_name.as_deref().unwrap_or(&effect.name);
        for param in &effect.params {
            push_param(&mut items, &param.name, display);
        }
        push_param(&mut items, "enabled", display);
        return Some(items);
    }
    if let Some(effect) = animatix_syntax::schema::effect_spec(ty) {
        for param in &effect.params {
            push_param(&mut items, &param.name, effect.display_name);
        }
        push_param(&mut items, "enabled", effect.display_name);
        return Some(items);
    }
    None
}

fn property_completions_inner(
    symbols: &SymbolTable,
    actor_type: Option<&str>,
    manifest: &ExtensionManifest,
    domain: Option<Domain>,
    access: Access,
    prefix: &str,
    member_form: bool,
) -> Vec<CompletionItem> {
    let mut items = Vec::new();

    if let Some(ty) = actor_type {
        // Effects are not primitives: offer their declared parameters plus the
        // implicit `enabled` flag, and nothing else.
        if let Some(effect_items) = effect_property_completions(ty, manifest, prefix, member_form) {
            return effect_items;
        }

        if manifest.properties.is_empty()
            && symbols.properties_for(ty).is_some()
            && let Some(cached_items) = if member_form {
                super::property_candidates::builtin_member_property_items(ty, domain, access)
            } else {
                super::property_candidates::builtin_property_items(ty, domain, access)
            }
        {
            return if prefix.is_empty() {
                cached_items.as_ref().to_vec()
            } else {
                cached_items
                    .iter()
                    .filter(|item| item.label.starts_with(prefix))
                    .cloned()
                    .collect()
            };
        }

        if let Some(props_iter) = symbols.properties_for(ty) {
            let props: Vec<&str> = props_iter.collect();
            let cached = super::property_candidates::builtin_candidates(ty, domain, access);
            let authored = || {
                props.iter().copied().filter(|name| {
                    let extension = manifest.properties.iter().find(|spec| {
                        spec.name == *name && spec.actor_types.iter().any(|actor| actor == ty)
                    });
                    match extension {
                        Some(spec) => {
                            spec.injectable
                                || !matches!(access, Access::BuildRead | Access::FrameRead)
                        },
                        None => {
                            cached.is_none() || animatix_core::property::descriptor(name).is_none()
                        },
                    }
                })
            };
            let candidates: Box<dyn Iterator<Item = &str>> = match &cached {
                Some(cached) if manifest.properties.is_empty() => Box::new(cached.iter().copied()),
                Some(cached) => Box::new(
                    cached.iter().copied().chain(authored().filter(|name| !cached.contains(name))),
                ),
                None => Box::new(authored()),
            };
            for prop in candidates.filter(|name| name.starts_with(prefix)) {
                let extension = manifest
                    .properties
                    .iter()
                    .find(|property| {
                        property.name == prop && property.actor_types.iter().any(|a| a == ty)
                    })
                    .map(|property| {
                        (
                            format!("Extension property of {}", ty),
                            format!("Extension type: {:?}", property.ty),
                            CompletionDetail::ExtensionProperty(ty.to_owned()),
                        )
                    });
                let (detail, doc, detail_message) = extension
                    .map(|(detail, doc, message)| (detail, Some(doc), message))
                    .unwrap_or_else(|| {
                        (
                            format!("Property of {}", ty),
                            if animatix_core::spatial::role_for_type(ty)
                                == animatix_core::spatial::SpatialRole::Box
                                && prop == "size"
                            {
                                Some("Full dimensions (width, depth, height) in model units".into())
                            } else {
                                property_documentation(prop).map(str::to_string)
                            },
                            CompletionDetail::Property(ty.to_owned()),
                        )
                    });
                let mut detail = if domain.is_none() {
                    match prop {
                        "xyz" => format!("{detail} · model coordinates"),
                        _ => detail,
                    }
                } else {
                    detail
                };
                if member_form
                    && let Some(spatial_ty) = domain
                        .and_then(|d| animatix_syntax::typing::spatial_property_type(d, ty, prop))
                {
                    detail = spatial_ty.to_string();
                }
                items.push(CompletionItem {
                    label: prop.to_owned(),
                    kind: CompletionKind::Property,
                    detail: Some(detail),
                    detail_message: Some(detail_message),
                    documentation: doc,
                    insert_text: Some(if member_form {
                        prop.to_owned()
                    } else {
                        format!("{prop}: ")
                    }),
                });
            }
        }
    }

    if actor_type.is_some() || access != Access::Declare {
        return items;
    }
    // Fall back to common properties while the declaration type is incomplete.
    if items.is_empty() {
        return COMMON_PROPERTY_COMPLETIONS.clone();
    }
    for common in COMMON_PROPERTY_COMPLETIONS.iter() {
        if !items.iter().any(|i| i.label == common.label) {
            items.push(common.clone());
        }
    }

    items
}

/// Documentation for common properties.
pub fn property_documentation(name: &str) -> Option<&str> {
    match name {
        "xyz" => Some("Local (x, y, z) model position; positive z points up"),
        "rotate" => Some(
            "Rotation in radians: scalar (2D/Z), (rx, ry, rz) tuple, or axis((ax, ay, az), angle)",
        ),
        "view" => Some(
            "Named view, ortho(azimuth:…, pitch:…), or perspective(azimuth:…, pitch:…, distance:…)",
        ),
        "azimuth" => Some("Camera azimuth angle in radians on Space3D.view (use deg literals)"),
        "pitch" => Some("Camera pitch angle in radians (-90deg..90deg) on Space3D.view"),
        "distance" => Some("Perspective camera distance (positive) on Space3D.view"),
        "mount" => Some("Face orientation of the Plane"),
        "double_sided" => Some("Draw the Plane when seen from behind"),
        "shade" => Some("Matte lighting or flat actor color"),
        "z_index" => Some(
            "Sibling drawing order within the same parent container (default 0; higher draws on top)",
        ),
        "light_dir" => Some("Vector pointing from the surface to the light in model coordinates"),
        "lighting" => Some(
            "Named Space3D lighting preset: default, studio_pbr, cyber_rim, matte_draft, or none (darkroom for Light/emissive; declaration-only)",
        ),
        "anchor_z" => Some("Vertical Z anchor on 3D solids: center (default), bottom, or top"),
        "intensity" => Some("Luminous intensity multiplier on Light (0 disables)"),
        "spot_dir" => {
            Some("Local-space aim direction vector for Light when cone > 0 (default (0, 0, -1))")
        },
        "cone" => Some(
            "Outer half-angle in radians for Light cone (e.g. `45deg`; 0 = omnidirectional point light; > 0 = spotlight)",
        ),
        "penumbra" => {
            Some("Soft outer falloff fraction in [0, 1] for Light spotlight cone (default 0.3)")
        },
        "fog_color" => Some("Atmospheric depth fog color in Space3D"),
        "fog_density" => Some("Exponential-squared fog density in Space3D (0 disables)"),
        "fog_near" => Some("Linear fog start distance from camera in Space3D"),
        "fog_far" => Some("Linear fog full-opacity distance from camera in Space3D"),
        "shadows" => Some(
            "Cast and receive directional shadows in Space3D (default true; shade: flat casts without receiving)",
        ),
        "shadow_bias" => Some(
            "Depth bias in light space to prevent shadow acne (default 0.0015, clamped to [0.0, 0.05])",
        ),
        "look_at" => Some("Model-space target point the Space3D camera orbits around"),
        "clip_viewport" => Some("Clip Space3D projection output to its declared 2D size"),
        "position" | "at" => Some("Position as (x, y) coordinates"),
        "anchor" => Some("Anchor point for positioning"),
        "offset" => Some("Offset from position"),
        "above" => {
            Some("Place this actor above the target actor's bounds (use `gap:` for spacing)")
        },
        "below" => {
            Some("Place this actor below the target actor's bounds (use `gap:` for spacing)")
        },
        "left_of" => Some(
            "Place this actor to the left of the target actor's bounds (use `gap:` for spacing)",
        ),
        "right_of" => Some(
            "Place this actor to the right of the target actor's bounds (use `gap:` for spacing)",
        ),
        "gap" => {
            Some("Spacing in pixels between container children or between relatively placed actors")
        },
        "scale" => Some("Uniform scale factor, (sx, sy) tuple in 2D, or (sx, sy, sz) in 3D"),
        "opacity" => Some("Opacity (0.0 = transparent, 1.0 = opaque)"),
        "color" => Some("Color value (name, hex, or rgb)"),
        "font_size" => Some("Font size in pixels"),
        "font_family" => Some("Font family name"),
        "font_weight" => Some(
            "Font weight: 100-900, or named (normal=400, bold=700, light=300, medium=500, semibold=600, black=900)",
        ),
        "font_style" => Some("Font style: 'normal' or 'italic'"),
        "line_height" => Some("Line height multiplier (default 1.2)"),
        "letter_spacing" => Some("Letter spacing in points (default 0)"),
        "word_spacing" => Some("Word spacing in points (default 0)"),
        "max_width" => Some("Max width for text wrapping (0 = no wrap)"),
        "text_align" => Some("Text alignment (left, center, right, justify)"),
        "text_anchor" => Some(
            "Text anchor placement relative to 'at': 'left' ('start'), 'center', 'right' ('end') (default 'center')",
        ),
        "overflow" => Some("Overflow behavior (visible, clip, ellipsis)"),
        "stroke" => Some("Stroke color"),
        "stroke_width" => Some("Stroke width in pixels"),
        "size" | "extent" => Some("Size as (width, height)"),
        "bounds" => Some("Region (x, y, width, height) for a content filter"),
        "corner_radius" => Some("Corner radius in pixels. A Filter uses it for its backdrop clip."),
        "radius" => Some("Radius for circles/rounded shapes"),
        "start" => Some("Start point as (x, y)"),
        "end" => Some("End point as (x, y)"),

        "text" => Some("Button text"),

        "func" => Some("Function to plot"),
        "src" => Some("Alias for source (local file path or HTTP(S) URL)"),
        "source" => Some("Local file path, HTTP(S) URL, or scene source reference"),
        _ => None,
    }
}

#[cfg(test)]
mod ssot_tests {
    use super::property_documentation;

    #[test]
    fn property_documentation_excludes_dead_keys_and_matches_core_ssot() {
        assert!(property_documentation("fill").is_none());
        assert!(property_documentation("content").is_none());
        for kwarg in animatix_core::property::SPACE3D_VIEW_KWARGS {
            assert!(
                property_documentation(kwarg).is_some(),
                "Space3D.view kwarg `{kwarg}` should have documentation"
            );
        }
        // Known valid aliases documented directly
        for alias in ["extent", "src"] {
            assert!(property_documentation(alias).is_some());
        }
    }
}
