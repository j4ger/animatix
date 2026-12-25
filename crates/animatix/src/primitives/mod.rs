//! Unified primitive system for Animatix.
//!
//! Every actor type (shape, text, media, plot, container) is a `Primitive`.
//! `BUILT_INS` is the bootstrap list — each row pairs an `animatix-core::builtins`
//! identity card with the behaviour implementing it and the family function
//! pointers that drive evaluation/building; `PrimitiveRegistry` seeds
//! built-ins through the same registration path used by extensions.
//!
//! ## Architecture
//!
//! ```text
//! BUILT_INS array (bootstrap: card + behaviour + family behaviour)
//!        │
//!        ├──► PrimitiveRegistry (single storage for built-ins + extensions)
//!        ├──► BehaviorRegistry (one BehaviorDef per row, ID = row index)
//!        └──► PrimitiveInfo cards (animatix_core::builtins::CATALOG, the metadata source)
//! ```
//!
//! Identity is the authored type name, stored per entity in `World`
//! (`World::actor_type`); the
//! engine dispatches on `ActorCaps`, a `Copy` projection derived from the
//! catalog row. There is no actor-kind enum to extend.
//!
//! ## Unified Core Abstractions
//!
//! - **Effect (`animatix_core::effect::Effect`)**: Self-describing GPU kernels declaring
//!   params, WGSL passes, `pack`, `support`, and `is_translation_invariant()` (used by
//!   `FrameGpu` to coalesce disjoint sibling `Filter` ROIs into a shared scratch atlas).
//! - **Property (`animatix_core::property::PROPERTY_DESCRIPTORS`)**: Append-only descriptors
//!   owning canonical name, applicability, `PropertyValueKind`, `AuthoredTypeHint`, flags,
//!   and `doc_group`, paired with typed `PropKey<T>` handles and `tagged!` runtime bindings
//!   in `timeline::property_registry`.
//! - **Actor (`animatix_core::builtins::PrimitiveInfo`)**: Each card declares its mutually
//!   exclusive `PrimitiveArchetype` (`Shape`, `Text`, `Plot`, `Connector`, `Media`,
//!   `Container`, `Generic`), `PrimitiveCapabilities`, and actor-exclusive `own_properties`,
//!   and is paired 1-to-1 by symbol in `BUILT_INS` via `builtin!`.
//!
//! ## Adding a new primitive
//!
//! 1. Add the identity card: a `pub static <NAME>: PrimitiveInfo` in
//!    `crates/animatix-core/src/builtins/catalog/info_impl.rs` (setting its
//!    `PrimitiveArchetype`, capabilities, child processing, and any actor-exclusive
//!    `own_properties`) and append `&<NAME>` to `CATALOG`. Tooling, the parser's contract
//!    tables, and the inspector palette all derive from the card.
//! 2. Create `primitives/<name>.rs` implementing `Primitive` (behaviour only — no metadata
//!    methods).
//! 3. Append a `builtin!(<NAME>, &<NAME>, <family>::evaluate_<name> [, <build_extra>])`
//!    row to `BUILT_INS`. The row pairs the catalog card by symbol with the compiled-in
//!    behaviour and family function pointers, so metadata and behaviour cannot drift
//!    positionally; `registry_matches_primitives` pins the 1-to-1 pairing with `CATALOG`.
//! 4. If the primitive has properties, append core descriptors to `PROPERTY_DESCRIPTORS`
//!    (setting `doc_group`, and `Applicable::PrimitiveOwned` when listed in `own_properties`)
//!    plus matching rows in `timeline::property_registry::BINDINGS` (using `tagged!` for
//!    standard tagged properties). Append descriptor rows — the row index is the serialized
//!    `PropertyId`.
//! 5. Document it (`docs/primitives.md`, `docs/spec.md`), refresh `docs/properties.md` via
//!    `cargo xtask sync-docs --write`, and add render/hit-region coverage if it draws.
//!
//! The `animatix-core::builtins` catalog is the authoritative list of built-ins.

use crate::timeline::behavior::FamilyBehavior;
use crate::timeline::behavior::builtin;

pub mod commands;
mod context;
mod shadow;
pub mod styling;
pub mod stylize;
pub(crate) mod surface;
mod r#trait;

pub use commands::{RenderCommand, image_display_transform, translate_text_paths};
pub use context::{
    AssignmentCtx, BuildCtx, CaptionCue, EvaluateCtx, RenderChildrenCtx, RenderCtx, TextCompileCtx,
};
pub(crate) use context::{RenderFrame, RenderOutputs};
pub use styling::sample_shape_style;
pub(crate) use styling::{ShapeCommandMemo, evaluate_shape_render, stamp_stroke_decoration};
#[cfg(test)]
pub(crate) use r#trait::clip_bezpath_from_commands;
pub use r#trait::{Primitive, evaluate_text_paths};
pub(crate) use r#trait::{
    clear_anchor_shift_cache, evaluate_text_paths_with_content, resolve_half_size,
    text_frame_values, unreadable_layout_value,
};

/// Child-rendering strategy selected by a primitive.
pub use animatix_syntax::schema::ChildProcessingKind as ChildProcessing;
// ── Re-export all primitive modules ──────────────────────────────────────

mod rect;
pub use rect::RECT;
mod ellipse;
pub use ellipse::ELLIPSE;
mod line;
pub use line::LINE;
mod arrow;
pub use arrow::ARROW;
pub(crate) use arrow::{build_arrow_parts, build_arrow_path};
mod polygon;
pub use polygon::POLYGON;
mod path;
pub use path::PATH;
pub(crate) mod text;
pub use text::TEXT;
mod code;
pub use code::CODE;
mod math;
pub use math::MATH;
mod image;
pub use image::IMAGE;
#[cfg(feature = "svg")]
mod svg;
#[cfg(feature = "svg")]
pub use svg::SVG;
mod bar_chart;
pub use bar_chart::BAR_CHART;
pub(crate) mod plot;
pub(crate) mod plot_assignment;
pub use plot::{CONTOUR_SET, GRAPH, HEATMAP, NUMBER_PLANE, PLOT_CURVE, SCATTER_PLOT, VECTOR_FIELD};
mod container_props;
mod row;
pub use row::ROW;
mod col;
pub use col::COL;
mod grid;
pub use grid::GRID;
mod stack;
pub use stack::STACK;
mod group;
pub use group::GROUP;
mod mask;
pub use mask::MASK;
mod filter;
pub use filter::FILTER;
pub mod payload;
pub use payload::*;
mod registry;
pub use registry::{PrimitiveRegistrationError, PrimitiveRegistry};

mod audio;
pub use audio::AUDIO;

mod video;
use video::VIDEO;

pub(crate) mod captions;
pub use captions::CAPTIONS;
mod cue;
pub use cue::CUE;
mod callout;
pub use callout::CALLOUT;
pub(crate) mod colorbar;
mod emitter;
pub use colorbar::COLORBAR;
pub(crate) mod legend;
pub use legend::LEGEND;
pub(crate) mod connector;
pub use connector::CONNECTOR;
pub(crate) mod brace;
pub use brace::BRACE;
pub(crate) mod counter;
pub use counter::COUNTER;

mod impls;

pub(crate) use impls::actor_category_to_primitive_category;
pub use impls::{primitive_catalog, primitive_info_by_name};

/// A built-in primitive: its `animatix-core::builtins` identity card paired by symbol
/// with the engine behaviour that implements it, plus the family function
/// pointers used by evaluation and custom declaration build logic.
pub struct BuiltIn {
    /// The identity card from the `animatix-core::builtins` catalog (metadata source).
    pub info: &'static PrimitiveInfo,
    /// The compiled-in behaviour implementation.
    pub behavior: &'static dyn Primitive,
    /// Evaluation and custom build function pointers for this primitive.
    pub family: FamilyBehavior,
}

use group::SpatialPrimitive;

/// Pair an `animatix-core` catalog card symbol with its runtime behaviour and family hooks.
macro_rules! builtin {
    ($card:ident, $behavior:expr, $eval:expr) => {
        BuiltIn::new(&animatix_core::builtins::catalog::$card, $behavior, $eval, None)
    };
    ($card:ident, $behavior:expr, $eval:expr, $build:expr) => {
        BuiltIn::new(&animatix_core::builtins::catalog::$card, $behavior, $eval, Some($build))
    };
}

/// Bootstrap list of all built-in primitives.
///
/// `PrimitiveRegistry::new()` registers these through the same `register`
/// path used by extension primitives. The row index is the stable
/// [`BehaviorId`](crate::timeline::BehaviorId) for a built-in, so new rows are
/// appended; the order is not presentation-only.
pub static BUILT_INS: &[BuiltIn] = &[
    // Shapes
    builtin!(RECT, &RECT, builtin::shape::evaluate_rect),
    builtin!(ELLIPSE, &ELLIPSE, builtin::shape::evaluate_ellipse),
    builtin!(LINE, &LINE, builtin::shape::evaluate_line),
    builtin!(ARROW, &ARROW, builtin::shape::evaluate_arrow),
    builtin!(POLYGON, &POLYGON, builtin::shape::evaluate_polygon),
    builtin!(PATH, &PATH, builtin::shape::evaluate_path),
    // Text
    builtin!(TEXT, &TEXT, builtin::text::evaluate_text, builtin::text::build_extra_text_named),
    builtin!(CODE, &CODE, builtin::text::evaluate_code, builtin::text::build_extra_text_named),
    builtin!(MATH, &MATH, builtin::text::evaluate_math, builtin::text::build_extra_text_named),
    // Media
    builtin!(
        IMAGE,
        &IMAGE,
        builtin::media::evaluate_image,
        builtin::media::build_extra_media_named
    ),
    #[cfg(feature = "svg")]
    builtin!(SVG, &SVG, builtin::media::evaluate_svg, builtin::media::build_extra_media_named),
    builtin!(
        AUDIO,
        &AUDIO,
        builtin::media::evaluate_audio,
        builtin::media::build_extra_media_named
    ),
    // Plots
    builtin!(
        GRAPH,
        &GRAPH,
        builtin::plot::evaluate_plot,
        builtin::plot::build_extra_plot_named
    ),
    builtin!(
        PLOT_CURVE,
        &PLOT_CURVE,
        builtin::plot::evaluate_plot,
        builtin::plot::build_extra_plot_named
    ),
    builtin!(
        VECTOR_FIELD,
        &VECTOR_FIELD,
        builtin::plot::evaluate_plot,
        builtin::plot::build_extra_plot_named
    ),
    builtin!(
        HEATMAP,
        &HEATMAP,
        builtin::plot::evaluate_plot,
        builtin::plot::build_extra_plot_named
    ),
    builtin!(
        CONTOUR_SET,
        &CONTOUR_SET,
        builtin::plot::evaluate_plot,
        builtin::plot::build_extra_plot_named
    ),
    builtin!(
        NUMBER_PLANE,
        &NUMBER_PLANE,
        builtin::plot::evaluate_plot,
        builtin::plot::build_extra_plot_named
    ),
    builtin!(
        BAR_CHART,
        &BAR_CHART,
        builtin::plot::evaluate_plot,
        builtin::plot::build_extra_plot_named
    ),
    // Containers
    builtin!(ROW, &ROW, builtin::container::evaluate_container),
    builtin!(COL, &COL, builtin::container::evaluate_container),
    builtin!(GRID, &GRID, builtin::container::evaluate_container),
    builtin!(STACK, &STACK, builtin::container::evaluate_container),
    builtin!(GROUP, &GROUP, builtin::container::evaluate_container),
    builtin!(MASK, &MASK, builtin::effect::evaluate_effect),
    builtin!(FILTER, &FILTER, builtin::effect::evaluate_effect),
    // Captions container & Cue sub-item
    builtin!(CAPTIONS, &CAPTIONS, builtin::captions::evaluate_captions),
    builtin!(CUE, &CUE, builtin::captions::evaluate_cue, builtin::captions::build_extra_cue),
    // Annotations
    builtin!(CALLOUT, &CALLOUT, builtin::annotation::evaluate_callout),
    builtin!(
        LEGEND,
        &LEGEND,
        builtin::annotation::evaluate_legend,
        builtin::annotation::build_extra_legend
    ),
    builtin!(CONNECTOR, &CONNECTOR, builtin::annotation::evaluate_connector),
    builtin!(
        COUNTER,
        &COUNTER,
        builtin::text::evaluate_counter,
        builtin::text::build_extra_text_named
    ),
    builtin!(
        VIDEO,
        &VIDEO,
        crate::timeline::video::evaluate_builtin,
        crate::timeline::video::build_extra
    ),
    builtin!(
        SNAPSHOT,
        &crate::timeline::snapshot::SnapshotPrimitive,
        crate::timeline::snapshot::evaluate,
        crate::timeline::snapshot::build
    ),
    builtin!(
        EMITTER,
        &emitter::EMITTER,
        crate::timeline::particles::evaluate,
        crate::timeline::particles::build
    ),
    builtin!(SPACE3D, &SpatialPrimitive("Space3D"), builtin::container::evaluate_container),
    builtin!(GROUP3D, &SpatialPrimitive("Group3D"), builtin::container::evaluate_container),
    builtin!(
        POINT_LIGHT,
        &SpatialPrimitive("PointLight"),
        builtin::container::evaluate_container
    ),
    builtin!(
        SPOT_LIGHT,
        &SpatialPrimitive("SpotLight"),
        builtin::container::evaluate_container
    ),
    builtin!(PLANE, &SpatialPrimitive("Plane"), builtin::container::evaluate_container),
    builtin!(BOX3D, &SpatialPrimitive("Box3D"), builtin::container::evaluate_container),
    builtin!(SPHERE, &SpatialPrimitive("Sphere"), builtin::container::evaluate_container),
    builtin!(
        SURFACE_PLOT,
        &SpatialPrimitive("SurfacePlot"),
        builtin::container::evaluate_container
    ),
    builtin!(MESH3D, &SpatialPrimitive("Mesh3D"), builtin::container::evaluate_container),
    builtin!(CYLINDER, &SpatialPrimitive("Cylinder"), builtin::container::evaluate_container),
    builtin!(TUBE, &SpatialPrimitive("Tube"), builtin::container::evaluate_container),
    builtin!(TORUS, &SpatialPrimitive("Torus"), builtin::container::evaluate_container),
    builtin!(EXTRUDE, &SpatialPrimitive("Extrude"), builtin::container::evaluate_container),
    builtin!(LATHE, &SpatialPrimitive("Lathe"), builtin::container::evaluate_container),
    builtin!(BOOLEAN, &SpatialPrimitive("Boolean"), builtin::container::evaluate_container),
    builtin!(ANCHOR, &SpatialPrimitive("Anchor"), builtin::container::evaluate_anchor),
    builtin!(
        COLORBAR,
        &COLORBAR,
        builtin::annotation::evaluate_colorbar,
        builtin::annotation::build_extra_colorbar
    ),
    builtin!(
        SCATTER_PLOT,
        &SCATTER_PLOT,
        builtin::plot::evaluate_plot,
        builtin::plot::build_extra_plot_named
    ),
    builtin!(BRACE, &BRACE, builtin::annotation::evaluate_brace),
];

pub use animatix_core::builtins::PrimitiveInfo;

pub(crate) use impls::{media_default_props, shape_default_props, text_default_props};

#[cfg(test)]
mod tests;
