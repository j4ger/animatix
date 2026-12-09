use super::*;

pub fn actor_alias_lookup(name: &str) -> Option<&'static ActorAliasInfo> {
    ACTOR_ALIASES.iter().copied().find(|alias| alias.alias_name == name)
}

/// Resolve built-in actor type aliases (e.g. `"Circle"` -> `"Ellipse"`).
pub fn canonical_actor_type(ty: &str) -> &str {
    actor_alias_lookup(ty).map_or(ty, |alias| alias.target_type)
}

/// Ordered positional constructor keys for a built-in actor type or alias.
pub fn positional_keys_for_type(ty: &str) -> Option<&'static [&'static str]> {
    if let Some(alias) = actor_alias_lookup(ty) {
        return Some(alias.positional_keys);
    }
    catalog_lookup(ty).map(|info| info.positional_keys)
}

/// Primary property targeted by direct assignment (`actor = expr`) for a built-in actor type or alias.
pub fn value_prop_for_type(ty: &str) -> Option<&'static str> {
    if let Some(alias) = actor_alias_lookup(ty) {
        return alias.value_prop;
    }
    catalog_lookup(ty).and_then(|info| info.value_prop)
}

/// Normalize built-in property aliases for an actor type.
///
/// - `Image` / `Svg`: `"src"` -> `"url"`
/// - `Rect` / `Ellipse` / `Circle`: `"extent"` -> `"size"`
pub fn canonical_property_alias<'a>(actor_ty: &str, prop_name: &'a str) -> &'a str {
    match (canonical_actor_type(actor_ty), prop_name) {
        ("Image" | "Svg", "src") => "url",
        ("Rect" | "Ellipse", "extent") => "size",
        _ => prop_name,
    }
}

pub fn catalog_lookup(name: &str) -> Option<&'static PrimitiveInfo> {
    let canonical = canonical_actor_type(name);
    CATALOG.iter().copied().find(|info| info.type_name.as_ref() == canonical)
}

/// Derive the engine's capability projection from a catalog row.
pub fn caps_from_info(info: &PrimitiveInfo) -> ActorCaps {
    let is_anchor = info.spatial == crate::spatial::SpatialRole::Anchor;
    let stroke_primary = info.capabilities.stroke_primary
        || (info.shape.is_some_and(|k| matches!(k, ShapeKind::Line | ShapeKind::Arrow)));
    ActorCaps {
        category: info.category,
        child_processing: info.child_processing,
        shape: info.shape,
        text: info.text,
        is_shape: info.capabilities.is_shape,
        stroke_path: info.stroke_path || stroke_primary || info.capabilities.callout,
        text_paths: info.capabilities.text_paths,
        vector_paths: info.capabilities.vector_paths,
        image_payload: info.capabilities.image_payload,
        layout_container: info.capabilities.layout_container,
        is_container: info.capabilities.is_container,
        plot_geometry: info.capabilities.plot_geometry,
        plot_host: info.capabilities.plot_host,
        time_dependent: info.capabilities.time_dependent,
        transcript: info.capabilities.transcript,
        has_visual_content: !is_anchor
            && (info.capabilities.has_visual_content
                || (!info.capabilities.is_container
                    && (info.capabilities.is_shape
                        || info.capabilities.text_paths
                        || info.capabilities.image_payload
                        || info.capabilities.vector_paths
                        || info.capabilities.plot_geometry
                        || info.capabilities.plot_host
                        || matches!(
                            info.category,
                            ActorCategory::Shape
                                | ActorCategory::Text
                                | ActorCategory::Plot
                                | ActorCategory::Annotation
                        )))),
        stroke_primary,
        callout: info.capabilities.callout,
        connector: info.connector,
        legend_host: info.capabilities.legend_host,
    }
}

/// Derive caps for an authored type name from the catalog. Returns `None` for
/// unregistered names — callers decide the fallback (the all-false
/// [`ActorCaps::default()`] preserves the historical extension behaviour).
pub fn caps_for_type(actor_type: &str) -> Option<ActorCaps> {
    catalog_lookup(actor_type).map(caps_from_info)
}
