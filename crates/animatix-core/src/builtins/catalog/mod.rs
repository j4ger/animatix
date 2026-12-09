//! The built-in primitive catalog: one [`PrimitiveInfo`] identity card per
//! built-in actor type.
//!
//! This is the single author-visible source for primitive metadata — display
//! name, category, icon, capabilities, child processing, and the shape/text
//! projections. Each built-in is one `pub static` card below, assembled into
//! [`CATALOG`]; the engine's `BUILT_INS` rows reference these cards by symbol,
//! so metadata and behaviour cannot drift positionally. The parser crate
//! derives its contract tables from the catalog. Adding a built-in primitive
//! is one behaviour file in the engine plus one card here plus one `BUILT_INS`
//! registration row — no parallel declarations anywhere else.

use std::borrow::Cow;

use crate::caps::{
    ActorCaps, ActorCategory, ChildProcessingKind, PlotKind, PrimitiveCapabilities, ShapeKind,
    TextKind,
};
use crate::features::FeatureMask;
use crate::icon_glyphs;

/// The engine-visible identity card of one built-in primitive.
///
/// Built-ins borrow string literals (`Cow::Borrowed`, no allocation); an
/// extension primitive owns the names it received over FFI (`Cow::Owned`), so
/// registering one allocates nothing permanently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrimitiveInfo {
    /// Authored type name (`.amx`) — the registry key.
    pub type_name: Cow<'static, str>,
    /// Human-readable label for UI palettes and tooltips.
    pub display_name: Cow<'static, str>,
    /// UI category.
    pub category: ActorCategory,
    /// Opaque icon identifier (an [`crate::icon_glyphs`] constant).
    pub icon_id: Cow<'static, str>,
    /// Whether shown in an "advanced" submenu instead of top-level.
    pub advanced: bool,
    /// Engine capabilities.
    pub capabilities: PrimitiveCapabilities,
    /// Optional engine feature this primitive requires. The browser loader
    /// unions these bits across a scene and only downloads the engine packages
    /// that can satisfy them; native builds ignore the mask.
    pub required_features: FeatureMask,
    /// Child-processing strategy.
    pub child_processing: ChildProcessingKind,
    /// Coordinate-domain behavior for the actor and its children.
    pub spatial: crate::spatial::SpatialRole,
    /// The concrete shape geometry, for shape primitives.
    pub shape: Option<ShapeKind>,
    /// The text engine backing this actor, for text-like primitives.
    pub text: Option<TextKind>,
    /// Which plot family this actor belongs to, for plot primitives. Carried to
    /// the engine through `PrimitiveFamilyDescriptor`, replacing the plot
    /// builder's `ty == "VectorField"`-style string compares.
    pub plot: Option<PlotKind>,
    /// Renders as a stroke-based path (shapes and `PlotCurve`).
    pub stroke_path: bool,
    /// The generic actor-declaration body writes this primitive's declaration
    /// properties into the connector geometry lanes (`from` / `to` / `routing` /
    /// `arrow`), so the primitive is deliberately *not* dispatched to
    /// [`super::PrimitiveInfo`]'s `Primitive::build` path. Catalog data rather
    /// than a `ty == "Connector"` compare at each dispatch site.
    pub connector: bool,
    /// Author-facing documentation for completions, tooltips, and hover info.
    pub doc: &'static str,
    /// Default snippet / property stub when inserting or stubbing this primitive.
    pub default_stub: Option<&'static str>,
    /// Ordered property names bound by positional constructor arguments `Type(arg0, arg1)`.
    pub positional_keys: &'static [&'static str],
    /// Primary property targeted by direct actor assignment `actor = expr`, if any.
    pub value_prop: Option<&'static str>,
}

/// Built-in actor type alias (e.g. `Circle` -> `Ellipse`) with its own positional
/// schema and documentation while lowering to a canonical built-in primitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActorAliasInfo {
    /// Authored alias type name (e.g. `"Circle"`).
    pub alias_name: &'static str,
    /// Canonical built-in primitive type name (e.g. `"Ellipse"`).
    pub target_type: &'static str,
    /// Ordered property names bound by positional constructor arguments.
    pub positional_keys: &'static [&'static str],
    /// Primary property targeted by direct actor assignment, if any.
    pub value_prop: Option<&'static str>,
    /// Author-facing documentation for hover and completions.
    pub doc: &'static str,
    /// Default snippet / property stub for completions.
    pub default_stub: Option<&'static str>,
}

/// Build a [`PrimitiveCapabilities`] set from the fields that are `true`;
/// every omitted field stays `false` via [`PrimitiveCapabilities::NONE`].
///
/// The named form keeps each card's intent reviewable and makes an accidental
/// positional flip impossible. Evaluating in a const context keeps the catalog
/// in static data.
macro_rules! caps {
    ($($field:ident),* $(,)?) => {
        PrimitiveCapabilities {
            $($field: true,)*
            ..PrimitiveCapabilities::NONE
        }
    };
}

const SHAPE_CAPS: PrimitiveCapabilities = caps!(vector_paths, is_shape, has_visual_content);
const TEXT_CAPS: PrimitiveCapabilities = caps!(text_paths, has_visual_content);
const PLOT_CAPS: PrimitiveCapabilities = caps!(vector_paths, plot_geometry, has_visual_content);
const CONTAINER_CAPS: PrimitiveCapabilities = caps!(layout_container, is_container);
const CAPTIONS_CAPS: PrimitiveCapabilities = caps!(
    text_paths,
    layout_container,
    is_container,
    has_visual_content,
    time_dependent,
    transcript
);
const CUE_CAPS: PrimitiveCapabilities = caps!(text_paths, has_visual_content, time_dependent);
const GROUP_CAPS: PrimitiveCapabilities = caps!(is_container);
/// `Audio` carries the `transcript` property the build's speech pre-pass
/// parses; it paints nothing itself.
const AUDIO_CAPS: PrimitiveCapabilities = caps!(transcript);
const IMAGE_CAPS: PrimitiveCapabilities = caps!(image_payload, has_visual_content);
const SVG_CAPS: PrimitiveCapabilities = caps!(vector_paths, has_visual_content);
const GRAPH_CAPS: PrimitiveCapabilities =
    caps!(vector_paths, plot_geometry, plot_host, has_visual_content);
const ANNOTATION_CAPS: PrimitiveCapabilities = caps!(vector_paths, has_visual_content);

mod caps_impl;
mod info_impl;
mod lookup;
#[cfg(test)]
mod tests;

pub use info_impl::*;
pub use lookup::{
    actor_alias_lookup, canonical_actor_type, canonical_property_alias, caps_for_type,
    caps_from_info, catalog_lookup, positional_keys_for_type, value_prop_for_type,
};
