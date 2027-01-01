//! Built-in effect definitions, callable descriptors, and the primitive
//! catalog.
//!
//! This module is the single author-visible source for what the language's
//! built-ins are. It sits alongside shared contracts in [`crate`]: the engine
//! uses it for behavior, and the parser derives author-visible contract tables
//! from it. Adding a built-in requires no parallel declaration elsewhere.
//!
//! Effects are complete implementations (parameters, WGSL shaders, `pack`,
//! `support`); primitives are represented by their identity cards
//! ([`PrimitiveInfo`] / [`CATALOG`]) while their behaviour lives in the
//! engine, because building an actor needs the engine's `Timeline`. The
//! engine's `BUILT_INS` rows pair each behaviour with its card by symbol, so
//! metadata and behaviour cannot drift positionally.
//!
//! The normative contract for effect pass layout, uniforms, identity
//! semantics, and failure policy lives in `docs/effects.md`.

pub mod callable;
pub mod catalog;
pub mod constants;
pub mod easing;
pub mod effects;
pub mod members;
pub mod scalar;
pub mod value_members;

pub use catalog::{
    ACTOR_ALIASES, ActorAliasInfo, CATALOG, PROPERTY_ALIASES, PrimitiveInfo, actor_alias_lookup,
    canonical_actor_type, canonical_property_alias, caps_for_type, caps_from_info, catalog_lookup,
    is_property_alias, named_content_slots_for_type, positional_keys_for_type, value_prop_for_type,
};
pub use effects::{
    ATMOSPHERE, BLOOM, BLUR, CHROMA_KEY, CHROMATIC_ABERRATION, COLOR_GRADE, DROP_SHADOW, DUOTONE,
    EDGE, GRAIN, LENS_DISTORTION, LEVELS, MOTION_BLUR, OUTLINE, PATTERN, PIXELATE, POSTERIZE,
    SHARPEN, SHIMMER, VIGNETTE, WAVE,
};

use crate::effect::Effect;

/// Canonical `.amx` declaration type name for Fluent localization bundles.
pub const FLUENT_RESOURCES_TYPE: &str = "FluentResources";

/// Implicit frame/state bindings available inside `evolve { ... }` simulation blocks.
pub const EVOLVE_IMPLICIT_LOCALS: &[&str] = &["dt", "t", "elapsed", "prev"];

/// Step-function parameter names lowered for `evolve { ... }` simulation blocks.
pub const EVOLVE_STEP_PARAMS: &[&str] = &["t", "elapsed", "dt", "step"];

/// Numeric glyph repertoire pre-seeded for counters and plot tick labels in static font subsetting.
pub const NUMERIC_GLYPH_CHARS: &str = "0123456789.-+e";

/// Return `(canonical_type_name, default_unnamed_label)` when `actor_type` supports
/// `{ prop: value }` block-property shorthand declarations (`Svg`, `Image`, `Callout`).
pub fn block_prop_shorthand(actor_type: &str) -> Option<(&'static str, &'static str)> {
    // Match exact authored canonical type names only (do not accept aliases).
    let info = catalog::CATALOG
        .iter()
        .copied()
        .find(|info| info.type_name.as_ref() == actor_type)?;
    caps_from_info(info).block_prop_shorthand()
}

// ── Built-in catalog ────────────────────────────────────────────────────────

/// Bootstrap list of all built-in effects, in registration order.
pub static EFFECTS: &[&dyn Effect] = &[
    &effects::BLUR,
    &effects::BLOOM,
    &effects::COLOR_GRADE,
    &effects::CHROMATIC_ABERRATION,
    &effects::SHARPEN,
    &effects::VIGNETTE,
    &effects::MOTION_BLUR,
    &effects::GRAIN,
    &effects::LEVELS,
    &effects::DROP_SHADOW,
    &effects::DUOTONE,
    &effects::EDGE,
    &effects::LENS_DISTORTION,
    &effects::POSTERIZE,
    &effects::ATMOSPHERE,
    &effects::SHIMMER,
    &effects::PIXELATE,
    &effects::OUTLINE,
    &effects::WAVE,
    &effects::CHROMA_KEY,
    &effects::PATTERN,
];

/// True when `name` is a built-in effect type.
///
/// Effect children (`Blur`, `Bloom`, …) live inside a `Filter` scope,
/// not in the primitive catalog. The browser feature walker must not mistake
/// them for an unknown actor and select the full engine.
pub fn is_effect(name: &str) -> bool {
    EFFECTS.iter().any(|effect| effect.type_name() == name)
        || EFFECT_ALIASES.iter().any(|alias| alias.type_name == name)
}

/// Effective capabilities of a Filter whose chain samples the backdrop.
pub fn backdrop_filter_caps() -> crate::caps::ActorCaps {
    crate::caps::ActorCaps {
        child_processing: crate::caps::ChildProcessingKind::Backdrop,
        // The clip region has bounds and anchors. It has no painted shape.
        is_shape: true,
        ..caps_from_info(&catalog::FILTER)
    }
}

mod registry;
pub use registry::{
    EFFECT_ALIASES, EffectAlias, EffectHandle, EffectInput, effect, effect_declaration,
    effect_for_type,
};

#[cfg(test)]
mod tests;
