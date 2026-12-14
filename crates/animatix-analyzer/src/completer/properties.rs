use super::*;
use animatix_core::actor_query::Access;
use animatix_core::spatial::Domain;

pub(super) fn property_completions(
    symbols: &SymbolTable,
    actor_type: Option<&str>,
    manifest: &ExtensionManifest,
    domain: Option<Domain>,
    access: Access,
    prefix: &str,
) -> Vec<CompletionItem> {
    let mut items = Vec::new();

    if let Some(ty) = actor_type {
        // Effects are not primitives: offer their declared parameters plus the
        // implicit `enabled` flag, and nothing else.
        if let Some(effect) = manifest.effects.iter().find(|effect| effect.name == *ty) {
            let display = effect.display_name.as_deref().unwrap_or(&effect.name);
            for param in &effect.params {
                items.push(CompletionItem {
                    label: param.name.clone(),
                    kind: CompletionKind::Property,
                    detail: Some(format!("{display} parameter")),
                    detail_message: Some(CompletionDetail::EffectParameter(display.to_owned())),
                    documentation: None,
                    insert_text: Some(format!("{}: ", param.name)),
                });
            }
            items.push(CompletionItem {
                label: "enabled".to_string(),
                kind: CompletionKind::Property,
                detail: Some(format!("{display} parameter")),
                detail_message: Some(CompletionDetail::EffectParameter(display.to_owned())),
                documentation: None,
                insert_text: Some("enabled: ".to_string()),
            });
            return items;
        }
        if let Some(effect) = animatix_syntax::schema::effect_spec(ty) {
            for param in &effect.params {
                items.push(CompletionItem {
                    label: param.name.to_string(),
                    kind: CompletionKind::Property,
                    detail: Some(format!("{} parameter", effect.display_name)),
                    detail_message: Some(CompletionDetail::EffectParameter(
                        effect.display_name.to_string(),
                    )),
                    documentation: None,
                    insert_text: Some(format!("{}: ", param.name)),
                });
            }
            items.push(CompletionItem {
                label: "enabled".to_string(),
                kind: CompletionKind::Property,
                detail: Some(format!("{} parameter", effect.display_name)),
                detail_message: Some(CompletionDetail::EffectParameter(
                    effect.display_name.to_string(),
                )),
                documentation: None,
                insert_text: Some("enabled: ".to_string()),
            });
            return items;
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
                            if ty == "Box3D" && prop == "size" {
                                Some("Full dimensions (width, depth, height) in model units".into())
                            } else {
                                property_documentation(prop).map(str::to_string)
                            },
                            CompletionDetail::Property(ty.to_owned()),
                        )
                    });
                let detail = if domain.is_none() {
                    match prop {
                        "xyz" | "rotate_deg" => format!("{detail} · model coordinates"),
                        _ => detail,
                    }
                } else {
                    detail
                };
                items.push(CompletionItem {
                    label: prop.to_owned(),
                    kind: CompletionKind::Property,
                    detail: Some(detail),
                    detail_message: Some(detail_message),
                    documentation: doc,
                    insert_text: Some(format!("{}: ", prop)),
                });
            }
        }
    }

    if actor_type.is_some() || access != Access::Declare {
        return items;
    }
    // Fall back to common properties while the declaration type is incomplete.
    for prop in &[
        "position", "anchor", "offset", "scale", "rotation", "opacity", "color",
    ] {
        if !items.iter().any(|i| &i.label == prop) {
            let doc = property_documentation(prop);
            items.push(CompletionItem {
                label: prop.to_string(),
                kind: CompletionKind::Property,
                detail: Some("Common property".to_string()),
                detail_message: Some(CompletionDetail::CommonProperty),
                documentation: doc.map(|s| s.to_string()),
                insert_text: Some(format!("{}: ", prop)),
            });
        }
    }

    items
}

/// Documentation for common properties.
pub fn property_documentation(name: &str) -> Option<&str> {
    match name {
        "xyz" => Some("Local (x, y, z) model position; positive z points up"),
        "rotate_deg" => Some("Local X, Y and Z rotations in degrees"),
        "view" => Some(
            "Named view, ortho(azimuth_deg:…, pitch_deg:…), or perspective(azimuth_deg:…, pitch_deg:…, distance:…)",
        ),
        "azimuth_deg" => Some("Camera azimuth angle in degrees on Space3D.view"),
        "pitch_deg" => Some("Camera pitch angle in degrees (-90..90) on Space3D.view"),
        "distance" => Some("Perspective camera distance (positive) on Space3D.view"),
        "mount" => Some("Face orientation of the Plane"),
        "double_sided" => Some("Draw the Plane when seen from behind"),
        "shade" => Some("Matte lighting or flat actor color"),
        "order" => Some("Depth-tested or authored drawing order in this Space3D"),
        "light_dir" => Some("Vector pointing from the surface to the light in model coordinates"),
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
        "scale" => Some("Scale factor (1.0 = normal)"),
        "rotation" => Some("2D rotation in radians (pi / 2 is a quarter turn)"),
        "opacity" => Some("Opacity (0.0 = transparent, 1.0 = opaque)"),
        "color" => Some("Color value (name, hex, or rgb)"),
        "content" => Some("Text content"),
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
        "fill" => Some("Fill color"),
        "stroke" => Some("Stroke color"),
        "stroke_width" => Some("Stroke width in pixels"),
        "size" | "extent" => Some("Size as (width, height)"),
        "bounds" => Some("Region (x, y, width, height) for a content filter"),
        "corner_radius" => Some("Corner radius in pixels. A Filter uses it for its backdrop clip."),
        "radius" => Some("Radius for circles/rounded shapes"),
        "start" => Some("Start point as (x, y)"),
        "end" => Some("End point as (x, y)"),
        "url" | "src" => Some("URL for image/svg"),
        "text" => Some("Button text"),
        "x_range" => Some("X axis range"),
        "y_range" => Some("Y axis range"),
        "function" => Some("Function to plot"),
        _ => None,
    }
}
