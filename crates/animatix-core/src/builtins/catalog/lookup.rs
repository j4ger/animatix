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

/// Named non-face content slots accepted by a built-in actor type or alias (e.g. `clip`, `label`).
pub fn named_content_slots_for_type(ty: &str) -> &'static [&'static str] {
    catalog_lookup(ty).map_or(&[], PrimitiveInfo::named_content_slots)
}

/// Canonical built-in property aliases as `(canonical_actor_type, alias_prop, canonical_prop)`.
pub const PROPERTY_ALIASES: &[(&str, &str, &str)] = &[
    ("Image", "src", "source"),
    ("Svg", "src", "source"),
    ("Rect", "extent", "size"),
    ("Ellipse", "extent", "size"),
];

/// Returns `true` when `prop_name` is a known built-in property alias for any actor type.
pub fn is_property_alias(prop_name: &str) -> bool {
    PROPERTY_ALIASES.iter().any(|(_, alias, _)| *alias == prop_name)
}

/// Normalize built-in property aliases for an actor type.
///
/// - `Image` / `Svg`: `"src"` -> `"source"`
/// - `Rect` / `Ellipse` / `Circle`: `"extent"` -> `"size"`
pub fn canonical_property_alias<'a>(actor_ty: &str, prop_name: &'a str) -> &'a str {
    let canonical_actor = canonical_actor_type(actor_ty);
    PROPERTY_ALIASES
        .iter()
        .find_map(|&(actor, alias, canonical)| {
            (actor == canonical_actor && alias == prop_name).then_some(canonical)
        })
        .unwrap_or(prop_name)
}

pub fn catalog_lookup(name: &str) -> Option<&'static PrimitiveInfo> {
    let canonical = canonical_actor_type(name);
    CATALOG.iter().copied().find(|info| info.type_name.as_ref() == canonical)
}

/// Derive the engine's capability projection from a catalog row.
pub fn caps_from_info(info: &PrimitiveInfo) -> ActorCaps {
    let is_anchor = info.spatial == crate::spatial::SpatialRole::Anchor;
    let shape = info.shape();
    let stroke_primary =
        info.capabilities.stroke_primary || shape.is_some_and(ShapeKind::is_stroke_only);
    ActorCaps {
        category: info.category,
        child_processing: info.child_processing,
        shape,
        text: info.text(),
        layout: crate::caps::LayoutKind::from_type_name(&info.type_name),
        spatial: info.spatial,
        plot: info.plot(),
        media: info.media(),
        is_shape: info.capabilities.is_shape,
        stroke_path: info.is_stroke_path() || stroke_primary || info.capabilities.callout,
        text_paths: info.capabilities.text_paths,
        vector_paths: info.capabilities.vector_paths,
        image_payload: info.capabilities.image_payload,
        layout_container: info.capabilities.layout_container,
        is_container: info.capabilities.is_container,
        plot_geometry: info.capabilities.plot_geometry,
        plot_host: info.capabilities.plot_host,
        time_dependent: info.capabilities.time_dependent,
        transcript: info.capabilities.transcript,
        particle_emitter: info.capabilities.particle_emitter,
        snapshot_host: info.capabilities.snapshot_host,
        colorbar: info.capabilities.colorbar,
        caption_cue: info.capabilities.caption_cue,
        has_visual_content: !is_anchor
            && info.capabilities.inferred_has_visual_content(info.category),
        stroke_primary,
        callout: info.capabilities.callout,
        connector: info.is_connector(),
        legend_host: info.capabilities.legend_host,
    }
}

/// Derive caps for an authored type name from the catalog. Returns `None` for
/// unregistered names — callers decide the fallback (the all-false
/// [`ActorCaps::default()`] preserves the historical extension behaviour).
pub fn caps_for_type(actor_type: &str) -> Option<ActorCaps> {
    catalog_lookup(actor_type).map(caps_from_info)
}
