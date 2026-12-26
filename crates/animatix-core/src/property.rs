//! Canonical built-in descriptors shared by syntax and engine bindings.
//! `AuthoredTypeHint` supplies source types not implied by the stored kind.

use std::fmt;
use std::marker::PhantomData;

use crate::caps::{Applicable, ChildProcessingKind, ShapeKind};

/// Canonical `coord` coordinate-space enum values for plot-hosted child actors.
pub const COORD_SPACE_VALUES: &[&str] = &["local", "data"];

/// Canonical CSS compositing blend modes accepted by actor `blend` and `highlight(..., blend: ...)`.
pub const BLEND_MODES: &[&str] = &[
    "normal",
    "multiply",
    "screen",
    "overlay",
    "darken",
    "lighten",
    "color_dodge",
    "color_burn",
    "hard_light",
    "soft_light",
    "difference",
    "exclusion",
    "hue",
    "saturation",
    "color",
    "luminosity",
];

/// Canonical `caption_mode` enum values shared by the property registry and inspector UI.
pub const CAPTION_MODE_VALUES: &[&str] =
    &["word", "line", "pop", "karaoke", "karaoke_sweep", "block"];

/// Ordered reference documentation group ids for `docs/properties.md`.
///
/// Every row in [`PROPERTY_DESCRIPTORS`] carries one of these group ids in its
/// `doc_group` field; `cargo xtask sync-docs` renders one Markdown
/// table per group in this exact order.
pub const DOC_GROUPS: &[&str] = &[
    "legend-participation",
    "legend-primitive",
    "geometry",
    "style",
    "filter",
    "shape-specific",
    "text-math-code",
    "split-text",
    "captions-and-cues",
    "counter",
    "math-highlights",
    "text-metrics-internal",
    "retired-descriptors",
    "media",
    "particles",
    "plotting",
    "containers",
    "3d-material",
    "3d-lighting",
    "scene",
];

/// Scene-wide transform target shared by parser and engine: `camera.at`,
/// `camera.zoom`, and `camera.rotation`.
pub const CAMERA_TARGET: &str = "camera";

/// Stable property identifier used by runtime plans and schema consumers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PropertyId(pub u32);

/// Coarser extension-track kind. Tests require total mappings from engine
/// `ValueType` and parser `Type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PropertyValueKind {
    /// 32-bit float.
    F32,
    /// 32-bit unsigned integer.
    U32,
    /// Boolean flag.
    Bool,
    /// 2D vector.
    Vec2,
    /// 4D vector or color.
    Vec4,
    String,
    /// List of 2D points.
    PointList,
    /// Any finite property value.
    Generic,
}

/// Type accepted by the syntax checker, independent of track storage.
/// `Any` is intentionally not a storage type hint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AuthoredTypeHint {
    /// Derive the authoring type from [`PropertyValueKind`].
    Default,
    /// String expression.
    Str,
    /// Color expression.
    Color,
    /// Number or bare `auto`.
    NumOrAuto,
    /// Number or bare `none | axis | bottom | top` (e.g. `PlotCurve.fill_to`).
    NumOrFillBaseline,
    /// Font weight number (`100..=900`) or bare keyword (`bold`, `medium`, etc.).
    FontWeight,
    /// Number or list of numbers (e.g. `ContourSet.levels`).
    NumOrNumList,
    /// 2D range tuple or bare `auto` / `symmetric` (e.g. `color_domain`).
    Vec2OrAuto,
    /// List of colors or bare `auto` (e.g. `bar_colors`).
    ColorListOrAuto,
    /// Built-in color palette name or custom stop list (`List<Color>` / `(Color, Num)`).
    Palette,
    /// Boolean or string expression.
    BoolOrStr,
    /// List of 2D vectors.
    Vec2List,
    /// List of numbers.
    NumList,
    /// List of strings.
    StrList,
    /// List of durations or numbers (in seconds).
    DurationOrNumList,
    /// Built-in semantic role choices, narrowed by actor type in the syntax schema.
    Role,
    /// Fixed set of bare-identifier choices.
    Enum(&'static [&'static str]),
    /// 2D affine transform input forms.
    Transform,
    /// Three-number tuple.
    Vec3,
    /// Four-number tuple.
    Vec4,
    /// A reference to an actor.
    Actor,
    /// List of actor references.
    ActorList,
    /// Time duration such as `250ms` or `3s`.
    Duration,
    /// Named orthographic view preset or camera parameters (`(az, pitch)` / `(az, pitch, dist)`).
    CameraView,
    /// Unconstrained expression type.
    Any,
}

/// Canonical bare-identifier `font_weight` keywords.
pub const FONT_WEIGHTS: [&str; 10] = [
    "thin",
    "extralight",
    "light",
    "normal",
    "regular",
    "medium",
    "semibold",
    "bold",
    "extrabold",
    "black",
];

/// Canonical bare-identifier `Space3D.view` orthographic presets.
pub const CAMERA_VIEWS: [&str; 7] = ["iso", "front", "back", "left", "right", "top", "bottom"];

/// Canonical bare-identifier built-in color palettes (including `_r` reversals).
pub const COLOR_PALETTES: [&str; 22] = [
    "viridis",
    "plasma",
    "magma",
    "inferno",
    "cividis",
    "turbo",
    "grayscale",
    "coolwarm",
    "rdbu",
    "piyg",
    "spectral",
    "viridis_r",
    "plasma_r",
    "magma_r",
    "inferno_r",
    "cividis_r",
    "turbo_r",
    "grayscale_r",
    "coolwarm_r",
    "rdbu_r",
    "piyg_r",
    "spectral_r",
];

const AUTO_VARIANT: [&str; 1] = ["auto"];

/// Canonical bare-identifier `color_domain` modes.
pub const COLOR_DOMAIN_MODES: [&str; 2] = ["auto", "symmetric"];

/// Canonical bare-identifier `PlotCurve.fill_to` modes.
pub const FILL_TO_MODES: [&str; 4] = ["none", "axis", "bottom", "top"];

impl AuthoredTypeHint {
    /// Canonical bare-identifier enum choices accepted by this property, if any
    /// (covering both pure `Enum` properties and union hints with named presets).
    pub const fn enum_variants(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Enum(variants) => Some(variants),
            Self::CameraView => Some(&CAMERA_VIEWS),
            Self::FontWeight => Some(&FONT_WEIGHTS),
            Self::Palette => Some(&COLOR_PALETTES),
            Self::NumOrAuto | Self::ColorListOrAuto => Some(&AUTO_VARIANT),
            Self::NumOrFillBaseline => Some(&FILL_TO_MODES),
            Self::Vec2OrAuto => Some(&COLOR_DOMAIN_MODES),
            _ => None,
        }
    }
}

/// One built-in property contract. Use `PropertyDescriptor::new` for the
/// default source type and `with_authored_type` for exceptions.
pub struct PropertyDescriptor {
    /// Canonical source-text name.
    pub name: &'static str,
    /// Actor types (or shape kinds) the property applies to.
    pub applicable: Applicable,
    /// Finite value kind stored by dynamic property tracks.
    pub value_kind: PropertyValueKind,
    /// Authoring-time type hint; `Default` derives from `value_kind`.
    pub authored_type: AuthoredTypeHint,
    /// Shared animation, access and dependency flags.
    pub flags: PropertyFlags,
    /// Documentation reference group id (one of [`DOC_GROUPS`]).
    pub doc_group: &'static str,
}

impl PropertyDescriptor {
    /// Const constructor for [`PROPERTY_DESCRIPTORS`].
    pub const fn new(
        name: &'static str,
        applicable: Applicable,
        value_kind: PropertyValueKind,
    ) -> Self {
        Self {
            name,
            applicable,
            value_kind,
            authored_type: AuthoredTypeHint::Default,
            flags: PropertyFlags::empty(),
            doc_group: "",
        }
    }

    /// Attach the shared property flags.
    pub const fn with_flags(mut self, flags: PropertyFlags) -> Self {
        self.flags = flags;
        self
    }

    /// Override the authoring-time type inferred from `value_kind`.
    pub const fn with_authored_type(mut self, authored_type: AuthoredTypeHint) -> Self {
        self.authored_type = authored_type;
        self
    }

    /// Assign the reference documentation group id.
    pub const fn with_doc_group(mut self, doc_group: &'static str) -> Self {
        self.doc_group = doc_group;
        self
    }

    /// True when this property applies to an actor of `actor_type` with `caps`,
    /// combining `self.applicable` with the actor card's `own_properties`.
    pub fn applies_to(&self, caps: &crate::caps::ActorCaps, actor_type: &str) -> bool {
        property_applies_to(self.name, self.applicable, caps, actor_type)
    }
}

/// True when `property_name` with applicability `applicable` applies to an
/// actor of `actor_type` with `caps`, combining `applicable` with the actor's
/// catalog card [`crate::builtins::PrimitiveInfo::own_properties`].
pub fn property_applies_to(
    property_name: &str,
    applicable: Applicable,
    caps: &crate::caps::ActorCaps,
    actor_type: &str,
) -> bool {
    applicable.includes(caps, actor_type)
        || crate::builtins::catalog_lookup(actor_type)
            .is_some_and(|info| info.own_properties.contains(&property_name))
}

/// Feature flags that change how the engine processes a property.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PropertyFlags(u8);

impl PropertyFlags {
    /// This property supports keyframe animation.
    pub const ANIMATED: Self = Self(0b0000_0001);
    /// This property can be assigned from source expressions.
    pub const ASSIGNABLE: Self = Self(0b0000_0010);
    /// This property can receive injected environment values.
    pub const INJECTABLE: Self = Self(0b0000_0100);
    /// Changes to this property affect layout resolution.
    pub const LAYOUT_AFFECTING: Self = Self(0b0000_1000);
    /// Changes to this property alter spatial placement, orientation, or dimensions.
    pub const SPATIAL: Self = Self(0b0001_0000);
    /// Changes to this property alter visibility or presence.
    pub const PRESENCE: Self = Self(0b0010_0000);
    /// Changes to this property require regenerating vector paths.
    pub const PATH_AFFECTING: Self = Self(0b0100_0000);
    /// No frame consumer samples an `always` override for this property.
    pub const NO_FRAME_OVERRIDE: Self = Self(0b1000_0000);

    /// `ANIMATED | ASSIGNABLE` combined.
    pub const ASSIGNABLE_A: Self = Self(0b0000_0011);
    /// `ANIMATED | ASSIGNABLE | INJECTABLE` combined.
    pub const ASSIGNABLE_AI: Self = Self(0b0000_0111);
    /// `ANIMATED | INJECTABLE` combined.
    pub const ANIMATED_I: Self = Self(0b0000_0101);
    /// `ANIMATED | ASSIGNABLE | INJECTABLE | SPATIAL` combined.
    pub const SPATIAL_AI: Self = Self(0b0001_0111);
    /// `ANIMATED | ASSIGNABLE | INJECTABLE | PRESENCE` combined.
    pub const PRESENCE_AI: Self = Self(0b0010_0111);
    /// `ANIMATED | ASSIGNABLE | INJECTABLE | PATH_AFFECTING` combined.
    pub const PATH_AI: Self = Self(0b0100_0111);
    /// `ANIMATED | ASSIGNABLE | INJECTABLE | SPATIAL | PATH_AFFECTING` combined.
    pub const SPATIAL_PATH_AI: Self = Self(0b0101_0111);
    /// All basic flags combined.
    pub const ALL: Self = Self(0b0000_1111);

    /// Returns an empty flag set.
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Returns `true` if all bits in `other` are set in `self`.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Combine two flag sets (const, usable in statics).
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// Declarative macro defining canonical built-in property descriptor tables.
#[macro_export]
macro_rules! declare_property_descriptors {
    ($(
        $(#[$doc:meta])*
        $name:literal => ($applicable:expr, $val_kind:ident $(, $authored_type:ident $( ( $($authored_arg:tt)* ) )?)?) $(@ $doc_group:literal)? $(; $flags:expr)?
    ),* $(,)?) => {
        /// Every built-in property, in declaration order. **The order is the ABI**:
        /// [`PropertyId`] is the row index and serialized plans store those ids, so
        /// append but never reorder or remove. `property_id_order_is_pinned` guards it.
        pub static PROPERTY_DESCRIPTORS: &[$crate::property::PropertyDescriptor] = &[
            $(
                $crate::property::PropertyDescriptor::new(
                    $name,
                    $applicable,
                    $crate::property::PropertyValueKind::$val_kind,
                )
                    $(.with_authored_type($crate::property::AuthoredTypeHint::$authored_type $( ( $($authored_arg)* ) )?))?
                    $(.with_doc_group($doc_group))?
                    $(.with_flags($flags))?,
            )*
        ];
    };
}

const POSITION_ONLY_ACTORS: &[&str] = &["Anchor"];

const BACKDROP_ACTORS: Applicable = Applicable::Any(&[
    Applicable::LayoutContainers,
    Applicable::Actors(&["Text", "Captions"]),
]);

/// Allowed stroke `line_cap` enum variants, in wire `u32` order (`0..=2`).
pub const LINE_CAPS: [&str; 3] = ["butt", "round", "square"];

/// Canonical `Space3D.lighting` preset names.
pub const SPACE3D_LIGHTING_PRESETS: &[&str] =
    &["default", "studio_pbr", "cyber_rim", "matte_draft", "none"];
/// Allowed stroke `line_join` enum variants, in wire `u32` order (`0..=2`).
pub const LINE_JOINS: [&str; 3] = ["miter", "round", "bevel"];

/// Parse a `line_cap` enum name into its wire `u32` code (`0=butt, 1=round, 2=square`).
pub fn parse_line_cap(name: &str) -> Option<u32> {
    match name {
        "butt" => Some(0),
        "round" => Some(1),
        "square" => Some(2),
        _ => None,
    }
}

/// Convert a wire `line_cap` `u32` code into its canonical enum name.
pub fn line_cap_name(cap: u32) -> &'static str {
    match cap {
        1 => "round",
        2 => "square",
        _ => "butt",
    }
}

/// Parse a `line_join` enum name into its wire `u32` code (`0=miter, 1=round, 2=bevel`).
pub fn parse_line_join(name: &str) -> Option<u32> {
    match name {
        "miter" => Some(0),
        "round" => Some(1),
        "bevel" => Some(2),
        _ => None,
    }
}

/// Convert a wire `line_join` `u32` code into its canonical enum name.
pub fn line_join_name(join: u32) -> &'static str {
    match join {
        1 => "round",
        2 => "bevel",
        _ => "miter",
    }
}

use PropertyFlags as F;

declare_property_descriptors! {
    "align" => (Applicable::LayoutContainers, String, Enum(&["start", "center", "end"])) @ "containers",
    "anchor" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Generic) @ "geometry"; F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "ascent" => (Applicable::Never, F32) @ "text-metrics-internal"; F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "at" => (Applicable::Everything, Vec2) @ "geometry"; F::SPATIAL_AI,
    "background_color" => (Applicable::Never, Vec4, Color) @ "scene"; F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "bar_colors" => (Applicable::PrimitiveOwned, Generic, ColorListOrAuto) @ "plotting",
    "bar_width" => (Applicable::PrimitiveOwned, F32, NumOrAuto) @ "plotting",
    "baseline" => (Applicable::Never, F32) @ "text-metrics-internal"; F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "bounds" => (Applicable::ChildProcessing(ChildProcessingKind::Filter), Vec4, Vec4) @ "filter"; F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "char_progress" => (Applicable::TextLike, F32) @ "text-math-code"; F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "code" => (Applicable::Actors(&["Code"]), String) @ "text-math-code"; F::ANIMATED,
    // Exclude surface-less Filter and Mask scopes: a scope color would be ignored.
    "color" => (Applicable::AllDrawables, Vec4, Color) @ "style"; F::ASSIGNABLE_AI,
    "cols" => (Applicable::PrimitiveOwned, U32) @ "containers",
    "commands" => (Applicable::ShapeKinds(&[ShapeKind::Path]), Generic) @ "shape-specific"; F::ASSIGNABLE_A.union(F::SPATIAL).union(F::PATH_AFFECTING),
    "data" => (Applicable::PrimitiveOwned, Generic) @ "plotting",
    "density" => (Applicable::PrimitiveOwned, F32) @ "plotting",
    "descent" => (Applicable::Never, F32) @ "text-metrics-internal"; F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "direction" => (Applicable::PrimitiveOwned, String, Enum(&["vertical", "horizontal", "up", "down", "left", "right", "auto"])) @ "plotting",
    "fill_opacity" => (Applicable::Any(&[Applicable::AllShapesExceptLine, Applicable::Actors(&["Boolean", "PlotCurve", "ScatterPlot"])]), F32) @ "style"; F::ASSIGNABLE_AI,
    "font_family" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), String) @ "text-math-code"; F::ASSIGNABLE_A,
    "font_size" => (// `Legend`, `Counter`, and `Brace` render through the text path and read
        // `font_size`, so the row must list them or the applicability lint warns.
        Applicable::Actors(&[
            "Brace", "Captions", "Code", "Colorbar", "Counter", "Cue", "Legend", "Math", "Text",
        ]), F32) @ "text-math-code"; F::ASSIGNABLE_A,
    "font_style" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), String, Enum(&["normal", "italic", "oblique"])) @ "text-math-code"; F::ASSIGNABLE_A,
    "font_weight" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), F32, FontWeight) @ "text-math-code"; F::ASSIGNABLE_A,
    "from" => (Applicable::Actors(&["Arrow", "Brace", "Callout", "Connector", "Line"]), Vec2) @ "shape-specific"; F::SPATIAL_PATH_AI,
    "func" => (Applicable::Actors(&["ContourSet", "Heatmap", "PlotCurve", "SurfacePlot", "Tube", "VectorField"]), Generic) @ "plotting",
    "gap" => (// `BarChart` bar spacing and container child gap: one row, two consumers.
        Applicable::Actors(&[
            "BarChart", "Col", "Grid", "Group", "Legend", "Mask", "Row",
        ]), F32, NumOrAuto) @ "containers",
    "grid" => (Applicable::PlotHost, Bool) @ "plotting",
    "head_size" => (Applicable::Any(&[
            Applicable::ShapeKinds(&[ShapeKind::Arrow]),
            Applicable::Callout,
        ]), F32) @ "shape-specific"; F::PATH_AI,
    "height" => (Applicable::Any(&[Applicable::SizedActors, Applicable::Actors(&["Cylinder"])]), F32) @ "geometry"; F::ASSIGNABLE_AI.union(F::SPATIAL).union(F::PATH_AFFECTING),
    "highlight_color" => (Applicable::PrimitiveOwned, Vec4, Color) @ "math-highlights"; F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "highlight_opacity" => (Applicable::PrimitiveOwned, F32) @ "math-highlights"; F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "highlight_padding" => (Applicable::PrimitiveOwned, F32) @ "math-highlights"; F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "highlight_radius" => (Applicable::PrimitiveOwned, F32) @ "math-highlights"; F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "kind" => (Applicable::PrimitiveOwned, String, Enum(&["cartesian", "polar", "parametric", "implicit"])) @ "plotting",
    "label" => (Applicable::Any(&[Applicable::Callout, Applicable::Actors(&["Brace"])]), String) @ "shape-specific"; F::ASSIGNABLE_A,
    "label_at" => (Applicable::Callout, Vec2) @ "shape-specific"; F::ASSIGNABLE_AI,
    "label_color" => (Applicable::Any(&[Applicable::LegendHost, Applicable::Actors(&["Colorbar"])]), Vec4, Color) @ "legend-primitive"; F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "legend" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Generic, BoolOrStr) @ "legend-participation"; F::ASSIGNABLE_A,
    // Layout containers do not consume this text property.
    "letter_spacing" => (Applicable::Actors(&[
            "Captions", "Code", "Math", "Text",
        ]), F32) @ "text-math-code"; F::ASSIGNABLE_A,
    "levels" => (Applicable::PrimitiveOwned, Generic, NumOrNumList) @ "plotting",
    "line_cap" => (Applicable::AllShapes, U32, Enum(&LINE_CAPS)) @ "shape-specific"; F::ASSIGNABLE_AI,
    "line_height" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), F32) @ "text-math-code"; F::ASSIGNABLE_A,
    "line_join" => (Applicable::AllShapes, U32, Enum(&LINE_JOINS)) @ "shape-specific"; F::ASSIGNABLE_AI,
    "max_depth" => (Applicable::Actors(&["ContourSet", "PlotCurve"]), F32) @ "plotting",
    "max_height" => (Applicable::SizedActors, F32) @ "geometry"; F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "max_value" => (Applicable::PrimitiveOwned, F32, NumOrAuto) @ "plotting",
    // Retired alias for `text_max_width`; kept in-place to preserve PropertyId indices.
    "max_width" => (Applicable::Never, F32) @ "retired-descriptors",
    "min_height" => (Applicable::SizedActors, F32) @ "geometry"; F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "min_width" => (Applicable::SizedActors, F32) @ "geometry"; F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "offset" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Vec2) @ "geometry"; F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "opacity" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32) @ "style"; F::PRESENCE_AI,
    "overflow" => (
        Applicable::Any(&[
            Applicable::TextLike,
            Applicable::PlotHost,
            Applicable::LayoutContainers,
            Applicable::Actors(&["Group"]),
        ]),
        String,
        Enum(&["visible", "clip", "ellipsis"])
    ) @ "text-math-code"; F::ASSIGNABLE_A,
    "padding" => (Applicable::Actors(&["Col", "Graph", "Grid", "Row", "Stack"]), F32) @ "containers",
    "place" => (Applicable::Callout, Generic, Enum(&["auto", "top", "bottom", "left", "right", "above", "below"])) @ "shape-specific"; F::ASSIGNABLE,
    "points" => (Applicable::Any(&[Applicable::ShapeKinds(&[ShapeKind::Polygon]), Applicable::Actors(&["Tube", "PlotCurve", "ScatterPlot"])]), PointList, Vec2List) @ "shape-specific"; F::ASSIGNABLE_A.union(F::SPATIAL).union(F::PATH_AFFECTING).union(F::NO_FRAME_OVERRIDE),
    "position" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Vec2) @ "geometry"; F::SPATIAL_AI,
    "radius_x" => (Applicable::ShapeKinds(&[ShapeKind::Ellipse]), F32) @ "shape-specific"; F::SPATIAL_PATH_AI,
    "radius_y" => (Applicable::ShapeKinds(&[ShapeKind::Ellipse]), F32) @ "shape-specific"; F::SPATIAL_PATH_AI,
    "resolution" => (Applicable::Actors(&["ContourSet", "Heatmap", "PlotCurve", "SurfacePlot"]), F32) @ "plotting",
    "rotation" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32) @ "geometry"; F::SPATIAL_AI,
    "scale" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32) @ "geometry"; F::SPATIAL_AI,
    "shift" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Vec2) @ "shape-specific"; F::SPATIAL_AI,
    "show_axis" => (Applicable::PrimitiveOwned, Bool) @ "plotting",
    "show_labels" => (Applicable::PrimitiveOwned, Bool) @ "plotting",
    "size" => (Applicable::ExceptTextLikeExceptActors(POSITION_ONLY_ACTORS), Vec2) @ "geometry"; F::ALL.union(F::SPATIAL).union(F::PATH_AFFECTING),
    // Solo hides unrelated subtrees in preview and export.
    "solo" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Bool) @ "style"; F::ASSIGNABLE,
    "source" => (Applicable::Actors(&["Audio", "Captions", "Image", "Svg", "Video", "Mesh3D", "Snapshot", "Space3D"]), String) @ "media"; F::ASSIGNABLE,
    "standoff" => (Applicable::Any(&[Applicable::Callout, Applicable::Actors(&["Brace"])]), F32) @ "shape-specific"; F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "stroke" => (Applicable::Any(&[Applicable::AllStrokePaths, Applicable::Actors(&["SurfacePlot"])]), Vec4, Color) @ "style"; F::ASSIGNABLE_AI,
    "stroke_progress" => (Applicable::Any(&[Applicable::AllStrokePaths, Applicable::Actors(&["Tube", "Svg"])]), F32) @ "style"; F::ASSIGNABLE_AI,
    "stroke_width" => (Applicable::Any(&[Applicable::AllStrokePaths, Applicable::Actors(&["SurfacePlot"])]), F32) @ "style"; F::ASSIGNABLE_AI,
    "swatch_size" => (Applicable::LegendHost, F32) @ "legend-primitive"; F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "t_domain" => (Applicable::Actors(&["PlotCurve", "Tube"]), Vec2) @ "plotting"; F::ASSIGNABLE_AI,
    "target" => (Applicable::Any(&[Applicable::Callout, Applicable::Actors(&["Colorbar"])]), Generic) @ "shape-specific"; F::ASSIGNABLE,
    // Uniform body property for every text-like actor; `code` is the `Code` spelling.
    "text" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Cue"])]), String) @ "text-math-code"; F::ASSIGNABLE_A,
    "text_align" => (Applicable::TextLike, String, Enum(&["left", "center", "right", "justify"])) @ "text-math-code"; F::ASSIGNABLE_A,
    // Canonical text wrap width.
    "text_max_width" => (
        Applicable::Any(&[
            Applicable::LegendHost,
            Applicable::TextLike,
            Applicable::Actors(&["Captions"]),
        ]), F32) @ "text-math-code"; F::ASSIGNABLE_A,
    "tick_labels" => (Applicable::PlotHost, String, Enum(&["auto", "both", "x", "y", "none"])) @ "plotting",
    "ticks" => (Applicable::PlotHost, Bool) @ "plotting",
    "title" => (Applicable::Any(&[Applicable::LegendHost, Applicable::Actors(&["Colorbar"])]), String) @ "legend-primitive"; F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "to" => (Applicable::Actors(&["Arrow", "Brace", "Callout", "Connector", "Line"]), Vec2) @ "shape-specific"; F::SPATIAL_PATH_AI,
    "to_offset" => (Applicable::Callout, Vec2) @ "shape-specific"; F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "tolerance" => (Applicable::PrimitiveOwned, F32) @ "plotting",
    "transform" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Generic, Transform) @ "geometry"; F::SPATIAL_AI,
    "url" => (Applicable::Actors(&["Image", "Svg"]), String) @ "media"; F::ASSIGNABLE,
    "vertical_align" => (Applicable::Actors(&["Col", "Row"]), String, Enum(&["center", "baseline", "top", "bottom"])) @ "containers",
    "volume" => (Applicable::Actors(&["Audio", "Video"]), F32) @ "media"; F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "width" => (Applicable::SizedActors, F32) @ "geometry"; F::ASSIGNABLE_AI.union(F::SPATIAL).union(F::PATH_AFFECTING),
    "word_spacing" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), F32) @ "text-math-code"; F::ASSIGNABLE_A,
    "x_domain" => (Applicable::Any(&[Applicable::PlotGeometry, Applicable::Actors(&["SurfacePlot"])]), Vec2) @ "plotting",
    "x_range" => (Applicable::Actors(&["Graph", "NumberPlane", "PlotCurve"]), Generic, Vec3) @ "plotting",
    "x_scale" => (Applicable::PlotHost, String, Enum(&["linear", "log"])) @ "plotting",
    "y_domain" => (Applicable::Any(&[Applicable::PlotGeometry, Applicable::Actors(&["SurfacePlot"])]), Vec2) @ "plotting",
    "y_range" => (Applicable::Actors(&["Graph", "NumberPlane", "PlotCurve"]), Generic, Vec3) @ "plotting",
    "y_scale" => (Applicable::PlotHost, String, Enum(&["linear", "log"])) @ "plotting",
    // Backdrop scopes use this for the clipped composite.
    "corner_radius" => (Applicable::Any(&[
        Applicable::Actors(&["Rect", "Connector", "Image", "Mask", "Group"]),
        Applicable::ChildProcessing(ChildProcessingKind::Backdrop),
    ]), F32) @ "geometry"; F::PATH_AI,
    "language" => (Applicable::Actors(&["Audio", "Captions", "Code"]), String) @ "text-math-code"; F::ASSIGNABLE_A,
    "dash_offset" => (Applicable::AllStrokePaths, F32) @ "style"; F::ASSIGNABLE_AI,
    "dash_pattern" => (Applicable::AllStrokePaths, Generic, NumList) @ "style"; F::ASSIGNABLE_A,
    "blend" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), String, Enum(BLEND_MODES)) @ "style"; F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "fill_gradient" => (Applicable::Any(&[Applicable::AllShapesExceptLine, Applicable::TextLike]), Generic) @ "style"; F::ASSIGNABLE_A,
    "stroke_gradient" => (Applicable::AllStrokePaths, Generic) @ "style"; F::ASSIGNABLE_A,
    "gradient_extend" => (Applicable::Any(&[Applicable::AllShapes, Applicable::AllStrokePaths]), String, Enum(&["pad", "repeat", "reflect"])) @ "style"; F::ASSIGNABLE_A,
    "gradient_space" => (Applicable::Any(&[Applicable::AllShapes, Applicable::AllStrokePaths]), String, Enum(&["oklab", "srgb"])) @ "style"; F::ASSIGNABLE_A,
    // Expand named stroke icons at build time; `Generic` matches `BuildTimeOnly`.
    "icon" => (Applicable::PrimitiveOwned, String) @ "shape-specific",
    // Any root can opt out; `Generic` matches the build-time-only binding.
    "camera_follow" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Bool) @ "scene",
    // Parallax multiplier for camera movement on root actors (1.0 normal, 0.0 static).
    "parallax" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32) @ "scene",
    // Connector routing algorithm ("elbow", "l-bend", "straight").
    "routing" => (Applicable::PrimitiveOwned, String, Enum(&["elbow", "l_bend", "straight", "curved", "bezier"])) @ "shape-specific"; F::ASSIGNABLE_AI,
    "arrow" => (Applicable::PrimitiveOwned, Bool) @ "shape-specific"; F::ASSIGNABLE_AI,
    // Split-text reveal granularity: "char" (default), "word", or "line".
    "split_by" => (Applicable::TextLike, String, Enum(&["char", "word", "line", "words", "lines"])) @ "split-text"; F::ASSIGNABLE_A,
    // Split-text stagger between units as a duration fraction (0.0–1.0).
    "split_stagger" => (Applicable::TextLike, F32, Duration) @ "split-text"; F::ASSIGNABLE_A,
    // Vertical offset in scene points from which split text units emerge.
    "split_offset_y" => (Applicable::TextLike, F32) @ "split-text"; F::ASSIGNABLE_A,
    "split_mask" => (Applicable::TextLike, Bool) @ "split-text"; F::ASSIGNABLE_A,
    "value" => (Applicable::PrimitiveOwned, F32) @ "counter"; F::ASSIGNABLE_AI,
    "prefix" => (Applicable::PrimitiveOwned, String) @ "counter"; F::ASSIGNABLE_AI,
    "suffix" => (Applicable::PrimitiveOwned, String) @ "counter"; F::ASSIGNABLE_AI,
    "decimals" => (Applicable::PrimitiveOwned, U32) @ "counter"; F::ASSIGNABLE_AI,
    "comma" => (Applicable::PrimitiveOwned, Bool) @ "counter"; F::ASSIGNABLE_AI,
    // Declarative idle ambient motion ("float" or "breath").
    "idle" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), String, Enum(&["none", "float", "breath"])) @ "style"; F::ASSIGNABLE_AI,
    // Instanced Gaussian shadow [offset_x, offset_y, blur, spread].
    "shadow" => (Applicable::Any(&[Applicable::AllShapesExceptLine, Applicable::LayoutContainers]), Vec4, Vec4) @ "style"; F::ASSIGNABLE_AI,
    "shadow_color" => (Applicable::Any(&[Applicable::AllShapesExceptLine, Applicable::LayoutContainers]), Vec4, Color) @ "style"; F::ASSIGNABLE_AI,
    // 2.5D X-axis rotation angle in radians.
    "rotate_x" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32) @ "geometry"; F::ASSIGNABLE_AI.union(F::SPATIAL),
    // 2.5D Y-axis rotation angle in radians.
    "rotate_y" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32) @ "geometry"; F::ASSIGNABLE_AI.union(F::SPATIAL),
    // 2.5D perspective projection camera distance in points.
    // Reserved for future perspective projection; keep its stable row/PropertyId.
    "perspective" => (Applicable::Never, F32) @ "geometry",
    "z_index" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32) @ "style"; F::ASSIGNABLE_AI,
    "domain" => (Applicable::Actors(&["PlotCurve", "Tube"]), Vec2) @ "plotting"; F::ASSIGNABLE_AI,
    "shared_id" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), String) @ "scene"; F::ASSIGNABLE,
    // Display mode for captions ("block", "karaoke", "pop", "roll").
    "caption_mode" => (Applicable::Actors(&["Captions"]), String, Enum(CAPTION_MODE_VALUES)) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "active_color" => (Applicable::Actors(&["Captions", "Cue"]), Vec4, Color) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "inactive_color" => (Applicable::Actors(&["Captions"]), Vec4, Color) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "backdrop" => (BACKDROP_ACTORS, Bool) @ "style"; F::ASSIGNABLE_AI,
    "backdrop_color" => (BACKDROP_ACTORS, Vec4, Color) @ "style"; F::ASSIGNABLE_AI,
    "backdrop_radius" => (BACKDROP_ACTORS, F32) @ "style"; F::ASSIGNABLE_AI,
    // Padding (horizontal, vertical) around text inside the backdrop box.
    "backdrop_padding" => (Applicable::Actors(&["Text", "Captions"]), Vec2) @ "style"; F::ASSIGNABLE_AI,
    // Scale multiplier for active word spring pop in "pop" caption mode.
    "pop_scale" => (Applicable::Actors(&["Captions"]), F32) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "max_lines" => (Applicable::Actors(&["Captions"]), U32) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    // Fade/slide transition duration for captions in seconds.
    "transition_time" => (Applicable::Actors(&["Captions"]), F32, Duration) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    // Path to speech transcript file (.json, .vtt, .srt) for Audio or Captions actor.
    "transcript" => (Applicable::Actors(&["Audio", "Captions"]), String) @ "media"; F::ASSIGNABLE,
    // Start time of a caption cue in seconds.
    "start" => (Applicable::Actors(&["Cue"]), F32, Duration) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    // End time of a caption cue in seconds.
    "end" => (Applicable::Actors(&["Cue"]), F32, Duration) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    // Optional explicit per-word start timestamps (in seconds) for a caption cue.
    "word_timings" => (Applicable::Actors(&["Cue"]), Generic, DurationOrNumList) @ "captions-and-cues",
    // Horizontal text anchor placement relative to 'at' ("left", "center", "right").
    "text_anchor" => (Applicable::TextLike, String, Enum(&["left", "center", "right", "start", "end"])) @ "text-math-code"; F::ASSIGNABLE_A,
    // Layout item maximum width (distinct from `max_width`, the text wrap width).
    "max_item_width" => (Applicable::SizedActors, F32) @ "geometry"; F::SPATIAL_AI,
    "role" => (Applicable::Actors(crate::roles::ROLE_ACTORS), String, Role) @ "style",
    "x_ticks" => (Applicable::PlotHost, Generic, NumOrNumList) @ "plotting",
    "y_ticks" => (Applicable::PlotHost, Generic, NumOrNumList) @ "plotting",
    "x_tick_labels" => (Applicable::PlotHost, Generic, StrList) @ "plotting",
    "y_tick_labels" => (Applicable::PlotHost, Generic, StrList) @ "plotting",
    "backdrop_stroke" => (Applicable::Any(&[Applicable::LayoutContainers, Applicable::Actors(&["Text"])]), Vec4, Color) @ "style"; F::ASSIGNABLE_AI,
    "backdrop_stroke_width" => (Applicable::Any(&[Applicable::LayoutContainers, Applicable::Actors(&["Text"])]), F32) @ "style"; F::ASSIGNABLE_AI,
    "fit_min_size" => (Applicable::Actors(&["Text"]), F32) @ "text-math-code",
    "fit_max_height" => (Applicable::Actors(&["Text"]), F32) @ "text-math-code",
    "fit_max_lines" => (Applicable::Actors(&["Text"]), U32) @ "text-math-code",
    "text_file" => (Applicable::Actors(&["Code"]), String) @ "text-math-code",
    "typst_modules" => (Applicable::Never, Generic, Any) @ "retired-descriptors",
    "tab_width" => (Applicable::Actors(&["Code"]), U32) @ "text-math-code",
    "line_numbers" => (Applicable::Actors(&["Code"]), Bool) @ "text-math-code",
    "first_line" => (Applicable::Actors(&["Code"]), U32) @ "text-math-code",
    "focus_lines" => (Applicable::Actors(&["Code"]), Vec2) @ "text-math-code"; F::ASSIGNABLE_AI,
    "unfocused_opacity" => (Applicable::Actors(&["Code"]), F32) @ "text-math-code"; F::ASSIGNABLE_AI,
    "caption_pause" => (Applicable::Actors(&["Captions"]), F32, Duration) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "caption_outline" => (Applicable::Actors(&["Captions"]), Vec4, Color) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "caption_outline_width" => (Applicable::Actors(&["Captions"]), F32) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "caption_shadow" => (Applicable::Actors(&["Captions"]), Vec2) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "caption_shadow_color" => (Applicable::Actors(&["Captions"]), Vec4, Color) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "word_backdrop_color" => (Applicable::Actors(&["Captions"]), Vec4, Color) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "word_backdrop_padding" => (Applicable::Actors(&["Captions"]), Vec2) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "word_backdrop_radius" => (Applicable::Actors(&["Captions"]), F32) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "equation_transition" => (Applicable::Never, F32) @ "retired-descriptors",
    "fragment_order" => (Applicable::Never, F32) @ "retired-descriptors",
    "fragment_color" => (Applicable::Never, Vec4, Color) @ "retired-descriptors",
    "text_spans" => (Applicable::Actors(&["Text"]), Generic, Any) @ "text-math-code",
    "selected_span" => (Applicable::Actors(&["Text"]), String) @ "text-math-code"; F::ASSIGNABLE_AI,
    "span_opacity" => (Applicable::Actors(&["Text"]), F32) @ "text-math-code"; F::ASSIGNABLE_AI,
    "span_progress" => (Applicable::Actors(&["Text"]), F32) @ "text-math-code"; F::ASSIGNABLE_AI,
    "span_color" => (Applicable::Actors(&["Text"]), Vec4, Color) @ "text-math-code"; F::ASSIGNABLE_AI,
    "text_cursor" => (Applicable::Actors(&["Text"]), Bool) @ "text-math-code"; F::ASSIGNABLE_AI,
    "diff_from" => (Applicable::Actors(&["Code"]), String) @ "text-math-code",
    "diff_file" => (Applicable::Actors(&["Code"]), String) @ "text-math-code",
    "caption_enter" => (Applicable::Actors(&["Captions"]), F32, Duration) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "caption_exit" => (Applicable::Actors(&["Captions"]), F32, Duration) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "caption_page_transition" => (Applicable::Actors(&["Captions"]), F32, Duration) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "shared_text_transition" => (Applicable::Actors(&["Text"]), String, Enum(&["none", "fade_through"])) @ "scene"; F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "equation_source" => (Applicable::Never, String) @ "retired-descriptors",
    "clip" => (Applicable::Actors(&["Mask"]), Generic, Actor) @ "containers",
    "isolate_opacity" => (Applicable::Actors(&["Group"]), Bool) @ "containers",
    "in_point" => (Applicable::Actors(&["Audio", "Video"]), F32, Duration) @ "media",
    "out_point" => (Applicable::Actors(&["Video"]), F32, Duration) @ "media",
    "fit" => (Applicable::Actors(&["Video", "Image"]), String, Enum(&["contain", "cover", "fill"])) @ "media",
    "crop" => (Applicable::Actors(&["Video", "Image"]), Vec4, Vec4) @ "media",
    "end_behavior" => (Applicable::Actors(&["Video"]), String, Enum(&["hide", "hold"])) @ "media",
    "rate" => (Applicable::Actors(&["Emitter"]), F32) @ "particles"; F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "origin" => (Applicable::Actors(&["Emitter"]), Generic) @ "particles",
    "seed" => (Applicable::Actors(&["Emitter"]), F32) @ "particles",
    "lifetime" => (Applicable::Actors(&["Emitter"]), F32, Duration) @ "particles",
    "speed" => (Applicable::Actors(&["Emitter"]), F32) @ "particles",
    "jitter" => (Applicable::Actors(&["Emitter"]), F32) @ "particles",
    "particle_style" => (Applicable::Actors(&["Emitter"]), String, Enum(&["bubble", "dust", "spark"])) @ "particles",
    "particle_size" => (Applicable::Actors(&["Emitter"]), F32) @ "particles",
    "spread" => (Applicable::Actors(&["Emitter"]), F32) @ "particles",
    "heading" => (Applicable::Actors(&["Emitter"]), F32) @ "particles",
    "particle_shape" => (Applicable::Actors(&["Emitter"]), Generic) @ "particles",
    "motion" => (Applicable::Actors(&["Emitter"]), String, Enum(&["linear", "drift", "ballistic"])) @ "particles",
    "particle_scale" => (Applicable::Actors(&["Emitter"]), Vec2) @ "particles",
    "particle_angle" => (Applicable::Actors(&["Emitter"]), Vec2) @ "particles",
    "particle_spin" => (Applicable::Actors(&["Emitter"]), Vec2) @ "particles",
    "particle_animation" => (Applicable::Actors(&["Emitter"]), Generic) @ "particles",
    "particle_exit" => (Applicable::Actors(&["Emitter"]), String, Enum(&["shrink", "none"])) @ "particles",
    "elevation" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32) @ "geometry"; F::ASSIGNABLE_AI.union(F::SPATIAL),
    "contact_shadow" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Generic) @ "style",
    "xyz" => (Applicable::Actors(&["Group", "Group3D", "Anchor", "Plane", "Box3D", "Sphere", "Line", "Arrow", "PlotCurve", "SurfacePlot", "Cylinder", "Tube", "Mesh3D", "Torus", "Extrude", "Lathe", "Boolean", "PointLight", "SpotLight"]), Generic, Vec3) @ "geometry"; F::SPATIAL_AI,
    "rotate_deg" => (Applicable::Actors(&["Group", "Group3D", "Plane", "Box3D", "Sphere", "Line", "Arrow", "PlotCurve", "SurfacePlot", "Cylinder", "Tube", "Mesh3D", "Torus", "Extrude", "Lathe", "Boolean"]), Generic, Vec3) @ "geometry"; F::SPATIAL_AI,
    "view" => (Applicable::Actors(&["Space3D"]), Generic, CameraView) @ "geometry"; F::SPATIAL_AI,
    "mount" => (Applicable::Actors(&["Plane"]), String, Enum(&crate::spatial::PLANE_MOUNTS)) @ "geometry"; F::INJECTABLE,
    "radius" => (Applicable::Actors(&["Sphere", "Ellipse", "Cylinder", "Tube", "Torus", "PointLight", "SpotLight"]), F32) @ "geometry"; F::SPATIAL_AI,
    "top_radius" => (Applicable::Actors(&["Cylinder"]), F32) @ "geometry"; F::SPATIAL_AI,
    "tube_radius" => (Applicable::Actors(&["Torus"]), F32) @ "geometry"; F::SPATIAL_AI,
    "segments" => (Applicable::Actors(&["Torus", "Lathe"]), F32) @ "geometry"; F::SPATIAL_AI,
    "depth" => (Applicable::Actors(&["Extrude"]), F32) @ "geometry"; F::SPATIAL_AI,
    "bevel" => (Applicable::Actors(&["Extrude", "Box3D"]), F32) @ "geometry"; F::SPATIAL_AI,
    "sweep_deg" => (Applicable::Actors(&["Lathe"]), F32) @ "geometry"; F::SPATIAL_AI,
    "shade" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D", "Torus", "Extrude", "Lathe", "Boolean"]), String, Enum(&["matte", "flat"])) @ "3d-material"; F::INJECTABLE,
    "metallic" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D", "Torus", "Extrude", "Lathe", "Boolean"]), F32) @ "3d-material"; F::SPATIAL_AI,
    "roughness" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D", "Torus", "Extrude", "Lathe", "Boolean"]), F32) @ "3d-material"; F::SPATIAL_AI,
    "rim" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D", "Torus", "Extrude", "Lathe", "Boolean"]), F32) @ "3d-material"; F::SPATIAL_AI,
    "emissive" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D", "Torus", "Extrude", "Lathe", "Boolean"]), F32) @ "3d-material"; F::SPATIAL_AI,
    "surface_pattern" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D", "Torus", "Extrude", "Lathe", "Boolean"]), String, Enum(&["none", "brushed", "grain", "grid", "marble", "trail", "dashed", "pulse", "star", "magma", "wet_asphalt", "tile", "ripple"])) @ "3d-material"; F::SPATIAL_AI,
    "pattern_phase" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D", "Torus", "Extrude", "Lathe", "Boolean"]), F32) @ "3d-material"; F::SPATIAL_AI,
    "pattern_speed" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D", "Torus", "Extrude", "Lathe", "Boolean"]), F32) @ "3d-material"; F::SPATIAL_AI,
    "taper" => (Applicable::Actors(&["Tube"]), F32) @ "geometry"; F::SPATIAL_AI,
    "light_dir" => (Applicable::Actors(&["Space3D"]), Generic, Vec3) @ "3d-lighting"; F::SPATIAL_AI,
    "double_sided" => (Applicable::Actors(&["Plane"]), Bool) @ "geometry"; F::INJECTABLE,
    // Dashed color used only for model-stroke spans hidden by opaque solids.
    "hidden_stroke" => (Applicable::Actors(&["Line", "Arrow", "PlotCurve"]), Vec4, Color) @ "style"; F::ASSIGNABLE_AI,
    "section_normal" => (Applicable::Actors(&["Space3D", "Group", "Group3D"]), Generic, Vec3) @ "geometry"; F::SPATIAL_AI,
    "section_offset" => (Applicable::Actors(&["Space3D", "Group", "Group3D"]), F32) @ "geometry"; F::SPATIAL_AI,
    "section_cap_color" => (Applicable::Actors(&["Space3D", "Group", "Group3D"]), Vec4, Color) @ "3d-material"; F::SPATIAL_AI,
    "section_hatch" => (Applicable::Actors(&["Space3D", "Group", "Group3D"]), Bool) @ "3d-material"; F::SPATIAL_AI,

    "texture" => (Applicable::Actors(&["Mesh3D"]), String) @ "media",
    "unit_scale" => (Applicable::Actors(&["Mesh3D"]), F32) @ "geometry",
    // Optional exact GLB node selector stored with the imported Mesh3D asset.
    "node" => (Applicable::Actors(&["Mesh3D"]), String) @ "media",
    "relative_to" => (Applicable::Actors(&["Snapshot"]), Generic, Actor) @ "media",
    "above" => (Applicable::Everything, Generic, Actor) @ "geometry"; F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "below" => (Applicable::Everything, Generic, Actor) @ "geometry"; F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "left_of" => (Applicable::Everything, Generic, Actor) @ "geometry"; F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "right_of" => (Applicable::Everything, Generic, Actor) @ "geometry"; F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "look_at" => (Applicable::Actors(&["Space3D"]), Generic, Vec3) @ "geometry"; F::SPATIAL_AI,
    "clip_viewport" => (Applicable::Actors(&["Space3D"]), Bool) @ "geometry"; F::INJECTABLE,
    "acceleration" => (Applicable::Actors(&["Emitter"]), Vec2) @ "particles",
    "drag" => (Applicable::Actors(&["Emitter"]), F32) @ "particles",
    "align_to_velocity" => (Applicable::Actors(&["Emitter"]), Bool) @ "particles",
    "palette" => (Applicable::Actors(&["Colorbar", "ContourSet", "Graph", "Heatmap", "ScatterPlot", "VectorField"]), Generic, Palette) @ "plotting"; F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "color_domain" => (Applicable::Actors(&["Colorbar", "ContourSet", "Graph", "Heatmap", "ScatterPlot", "VectorField"]), Generic, Vec2OrAuto) @ "plotting"; F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "out_of_range" => (Applicable::Actors(&["ContourSet", "Graph", "Heatmap", "ScatterPlot", "VectorField"]), String, Enum(&["clamp", "mask", "omit"])) @ "plotting"; F::ASSIGNABLE.union(F::NO_FRAME_OVERRIDE),
    "orientation" => (Applicable::Actors(&["Colorbar"]), String, Enum(&["vertical", "horizontal", "v", "h"])) @ "plotting"; F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "unit" => (Applicable::Actors(&["Colorbar"]), String) @ "plotting"; F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "tick_count" => (Applicable::Actors(&["Colorbar"]), U32) @ "plotting"; F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "op" => (Applicable::PrimitiveOwned, String, Enum(&["union", "subtract", "intersect"])) @ "geometry"; F::ASSIGNABLE_AI,
    "pivot" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Vec2) @ "geometry"; F::SPATIAL_AI,
    "loop" => (Applicable::Actors(&["Audio"]), Bool) @ "media",
    "fade_in" => (Applicable::Actors(&["Audio"]), F32, Duration) @ "media",
    "fade_out" => (Applicable::Actors(&["Audio"]), F32, Duration) @ "media",
    "playback_rate" => (Applicable::Actors(&["Audio", "Video"]), F32) @ "media",
    "duck_under" => (Applicable::Actors(&["Audio"]), String) @ "media",
    "duck_gain" => (Applicable::Actors(&["Audio"]), F32) @ "media",
    "invert" => (Applicable::PrimitiveOwned, Bool) @ "containers"; F::ASSIGNABLE_AI,
    "keep_clip" => (Applicable::PrimitiveOwned, Bool) @ "containers"; F::ASSIGNABLE_AI,
    "scale_x" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32) @ "geometry"; F::SPATIAL_AI,
    "scale_y" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32) @ "geometry"; F::SPATIAL_AI,
    "stroke_start" => (Applicable::Any(&[Applicable::AllStrokePaths, Applicable::Actors(&["Tube", "Svg"])]), F32) @ "style"; F::ASSIGNABLE_AI,
    "stroke_end" => (Applicable::Any(&[Applicable::AllStrokePaths, Applicable::Actors(&["Tube", "Svg"])]), F32) @ "style"; F::ASSIGNABLE_AI,
    "start_angle" => (Applicable::Actors(&["Ellipse"]), F32) @ "shape-specific"; F::SPATIAL_PATH_AI,
    "end_angle" => (Applicable::Actors(&["Ellipse"]), F32) @ "shape-specific"; F::SPATIAL_PATH_AI,
    "inner_radius" => (Applicable::Actors(&["Ellipse"]), F32) @ "shape-specific"; F::SPATIAL_PATH_AI,
    "fill_to" => (Applicable::Actors(&["PlotCurve"]), Generic, NumOrFillBaseline) @ "plotting",
    "point_radius" => (Applicable::Actors(&["ScatterPlot"]), F32) @ "plotting"; F::ASSIGNABLE_AI,
    "point_shape" => (Applicable::Actors(&["ScatterPlot"]), String, Enum(&["circle", "square", "diamond", "cross", "ring"])) @ "plotting"; F::ASSIGNABLE_A,
    "sharpness" => (Applicable::Actors(&["Brace"]), F32) @ "shape-specific"; F::ASSIGNABLE_AI,
    "roll" => (Applicable::PrimitiveOwned, Bool) @ "counter"; F::ASSIGNABLE_AI,
    // Coordinate space for child positioning inside plot hosts ("local" pixels or "data" axes).
    "coord" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), String, Enum(COORD_SPACE_VALUES)) @ "geometry"; F::SPATIAL_AI,
    "sketch_roughness" => (Applicable::AllStrokePaths, F32) @ "style"; F::ASSIGNABLE_AI,
    "sketch_seed" => (Applicable::AllStrokePaths, U32) @ "style"; F::ASSIGNABLE_A,
    "sketch_passes" => (Applicable::AllStrokePaths, U32) @ "style"; F::ASSIGNABLE_A,
    "boil_fps" => (Applicable::AllStrokePaths, F32) @ "style"; F::ASSIGNABLE_AI,
    "fill_style" => (Applicable::AllStrokePaths, String, Enum(&["solid", "hachure", "cross_hatch", "zigzag", "dots", "wash"])) @ "style"; F::ASSIGNABLE_A,
    "text_path" => (Applicable::Actors(&["Text"]), String, Actor) @ "text-math-code"; F::ASSIGNABLE,
    "path_offset" => (Applicable::Actors(&["Text"]), F32) @ "text-math-code"; F::ASSIGNABLE_AI,
    "path_align" => (Applicable::Actors(&["Text"]), String, Enum(&["start", "center", "end"])) @ "text-math-code"; F::ASSIGNABLE_A,
    "path_upright" => (Applicable::Actors(&["Text"]), Bool) @ "text-math-code"; F::ASSIGNABLE_A,
    "render_style" => (Applicable::Any(&[Applicable::AllStrokePaths, Applicable::LayoutContainers, Applicable::Actors(&["Group", "Mask"])]), String, Enum(&["none", "sketch", "risograph", "blueprint", "ink", "chalk"])) @ "style"; F::ASSIGNABLE_A,
    "stroke_brush" => (Applicable::AllStrokePaths, String, Enum(&["uniform", "tapered", "calligraphy", "chalk"])) @ "style"; F::ASSIGNABLE_A,
    "stroke_overshoot" => (Applicable::AllStrokePaths, F32) @ "style"; F::ASSIGNABLE_AI,
    "fill_offset" => (Applicable::AllStrokePaths, Vec2) @ "style"; F::ASSIGNABLE_AI,
    "fill_density" => (Applicable::AllStrokePaths, F32) @ "style"; F::ASSIGNABLE_AI,
    "word_backdrop_transition" => (Applicable::Actors(&["Captions"]), F32, Duration) @ "captions-and-cues"; F::ASSIGNABLE_AI,
    "shadows" => (Applicable::Actors(&["Space3D"]), Bool) @ "3d-lighting"; F::ASSIGNABLE_A,
    "shadow_bias" => (Applicable::Actors(&["Space3D"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "lighting" => (Applicable::Actors(&["Space3D"]), String, Enum(SPACE3D_LIGHTING_PRESETS)) @ "3d-lighting"; F::INJECTABLE,
    "spread_box" => (Applicable::Actors(&["Emitter"]), Vec2) @ "particles",
    "prewarm" => (Applicable::Actors(&["Emitter"]), Bool) @ "particles",
    "point_light_1_pos" => (Applicable::Actors(&["Space3D"]), Generic, Vec3) @ "3d-lighting"; F::SPATIAL_AI,
    "point_light_1_color" => (Applicable::Actors(&["Space3D"]), Vec4, Color) @ "3d-lighting"; F::SPATIAL_AI,
    "point_light_1_radius" => (Applicable::Actors(&["Space3D"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "point_light_1_intensity" => (Applicable::Actors(&["Space3D"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "point_light_2_pos" => (Applicable::Actors(&["Space3D"]), Generic, Vec3) @ "3d-lighting"; F::SPATIAL_AI,
    "point_light_2_color" => (Applicable::Actors(&["Space3D"]), Vec4, Color) @ "3d-lighting"; F::SPATIAL_AI,
    "point_light_2_radius" => (Applicable::Actors(&["Space3D"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "point_light_2_intensity" => (Applicable::Actors(&["Space3D"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "anchor_z" => (Applicable::Actors(&["Box3D", "Cylinder", "Sphere", "Torus", "Extrude", "Mesh3D"]), String, Enum(&["center", "bottom", "top"])) @ "geometry"; F::INJECTABLE,
    "intensity" => (Applicable::Actors(&["PointLight", "SpotLight"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "spot_dir" => (Applicable::Actors(&["PointLight", "SpotLight"]), Generic, Vec3) @ "3d-lighting"; F::SPATIAL_AI,
    "cone_deg" => (Applicable::Actors(&["PointLight", "SpotLight"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "penumbra" => (Applicable::Actors(&["PointLight", "SpotLight"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "fog_color" => (Applicable::Actors(&["Space3D"]), Vec4, Color) @ "3d-lighting"; F::SPATIAL_AI,
    "fog_density" => (Applicable::Actors(&["Space3D"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "fog_near" => (Applicable::Actors(&["Space3D"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "fog_far" => (Applicable::Actors(&["Space3D"]), F32) @ "3d-lighting"; F::SPATIAL_AI,
    "dof_blur" => (Applicable::Actors(&["Space3D"]), F32) @ "geometry"; F::SPATIAL_AI,
    "dof_focus" => (Applicable::Actors(&["Space3D"]), F32) @ "geometry"; F::SPATIAL_AI,
    "dof_range" => (Applicable::Actors(&["Space3D"]), F32) @ "geometry"; F::SPATIAL_AI,
    "hide" => (Applicable::Actors(&["Space3D"]), Generic, ActorList) @ "geometry"; F::ASSIGNABLE,
    "visible" => (Applicable::Actors(&["Space3D"]), Bool) @ "geometry"; F::ASSIGNABLE,
    // Container-level default coordinate space for direct children of plot hosts ("local" or "data").
    "child_coord" => (Applicable::PlotHost, String, Enum(COORD_SPACE_VALUES)) @ "plotting"; F::SPATIAL_AI,
}

/// The descriptor for `name`, when it is a built-in property.
pub fn descriptor(name: &str) -> Option<&'static PropertyDescriptor> {
    descriptor_id(name).map(|id| &PROPERTY_DESCRIPTORS[id.0 as usize])
}

/// The [`PropertyId`] for `name` — its index in [`PROPERTY_DESCRIPTORS`].
pub fn descriptor_id(name: &str) -> Option<PropertyId> {
    static IDS: std::sync::LazyLock<std::collections::HashMap<&'static str, PropertyId>> =
        std::sync::LazyLock::new(|| {
            PROPERTY_DESCRIPTORS
                .iter()
                .enumerate()
                .map(|(index, descriptor)| (descriptor.name, PropertyId(index as u32)))
                .collect()
        });
    IDS.get(name).copied()
}

/// Strongly-typed handle for a built-in property in [`PROPERTY_DESCRIPTORS`].
///
/// Carries the stable [`PropertyId`] (row index), canonical source name, and
/// phantom Rust value type `T` so consumers can address tagged properties
/// without raw stringly-typed lookups or manual type downcasts.
pub struct PropKey<T> {
    /// Stable property identifier (row index in [`PROPERTY_DESCRIPTORS`]).
    pub id: PropertyId,
    /// Canonical source-text property name.
    pub name: &'static str,
    _ty: PhantomData<fn() -> T>,
}

impl<T> Clone for PropKey<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for PropKey<T> {}

impl<T> PartialEq for PropKey<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.name == other.name
    }
}

impl<T> Eq for PropKey<T> {}

impl<T> fmt::Debug for PropKey<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PropKey")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish()
    }
}

impl<T> PropKey<T> {
    /// Construct a typed handle from its descriptor row index and canonical name.
    pub const fn new(id: PropertyId, name: &'static str) -> Self {
        Self {
            id,
            name,
            _ty: PhantomData,
        }
    }

    /// Derive a typed handle at compile time from a canonical name in
    /// [`PROPERTY_DESCRIPTORS`].
    pub const fn for_name(name: &'static str) -> Self {
        Self::new(const_descriptor_id(name), name)
    }
}

const fn const_str_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Const lookup of a built-in property's [`PropertyId`] by canonical name.
///
/// Panics at compile time if `name` is not present in [`PROPERTY_DESCRIPTORS`].
pub const fn const_descriptor_id(name: &str) -> PropertyId {
    let mut i = 0;
    while i < PROPERTY_DESCRIPTORS.len() {
        if const_str_eq(PROPERTY_DESCRIPTORS[i].name, name) {
            return PropertyId(i as u32);
        }
        i += 1;
    }
    panic!("unknown property name in PROPERTY_DESCRIPTORS")
}

/// Strongly-typed [`PropKey`] constants for representative `Tagged` built-in
/// properties.
///
/// Each key derives its [`PropertyId`] at compile time from
/// [`PROPERTY_DESCRIPTORS`] and is verified against the descriptor table's
/// index and [`PropertyValueKind`] in unit tests.
pub mod keys {
    use super::PropKey;

    // f32 tagged properties
    pub const ELEVATION: PropKey<f32> = PropKey::for_name("elevation");
    pub const ROTATE_X: PropKey<f32> = PropKey::for_name("rotate_x");
    pub const ROTATE_Y: PropKey<f32> = PropKey::for_name("rotate_y");
    pub const VALUE: PropKey<f32> = PropKey::for_name("value");
    pub const BACKDROP_RADIUS: PropKey<f32> = PropKey::for_name("backdrop_radius");
    pub const WORD_BACKDROP_RADIUS: PropKey<f32> = PropKey::for_name("word_backdrop_radius");
    pub const WORD_BACKDROP_TRANSITION: PropKey<f32> =
        PropKey::for_name("word_backdrop_transition");
    pub const BACKDROP_STROKE_WIDTH: PropKey<f32> = PropKey::for_name("backdrop_stroke_width");
    pub const POP_SCALE: PropKey<f32> = PropKey::for_name("pop_scale");
    pub const TRANSITION_TIME: PropKey<f32> = PropKey::for_name("transition_time");
    pub const START: PropKey<f32> = PropKey::for_name("start");
    pub const END: PropKey<f32> = PropKey::for_name("end");
    pub const SPAN_OPACITY: PropKey<f32> = PropKey::for_name("span_opacity");
    pub const SPAN_PROGRESS: PropKey<f32> = PropKey::for_name("span_progress");
    pub const UNFOCUSED_OPACITY: PropKey<f32> = PropKey::for_name("unfocused_opacity");
    pub const SPLIT_STAGGER: PropKey<f32> = PropKey::for_name("split_stagger");
    pub const SPLIT_OFFSET_Y: PropKey<f32> = PropKey::for_name("split_offset_y");
    pub const CAPTION_ENTER: PropKey<f32> = PropKey::for_name("caption_enter");
    pub const CAPTION_EXIT: PropKey<f32> = PropKey::for_name("caption_exit");
    pub const CAPTION_PAGE_TRANSITION: PropKey<f32> = PropKey::for_name("caption_page_transition");
    pub const CAPTION_PAUSE: PropKey<f32> = PropKey::for_name("caption_pause");
    pub const CAPTION_OUTLINE_WIDTH: PropKey<f32> = PropKey::for_name("caption_outline_width");
    pub const SCALE_X: PropKey<f32> = PropKey::for_name("scale_x");
    pub const SCALE_Y: PropKey<f32> = PropKey::for_name("scale_y");
    pub const STROKE_START: PropKey<f32> = PropKey::for_name("stroke_start");
    pub const STROKE_END: PropKey<f32> = PropKey::for_name("stroke_end");
    pub const START_ANGLE: PropKey<f32> = PropKey::for_name("start_angle");
    pub const END_ANGLE: PropKey<f32> = PropKey::for_name("end_angle");
    pub const INNER_RADIUS: PropKey<f32> = PropKey::for_name("inner_radius");

    // u32 tagged properties
    pub const DECIMALS: PropKey<u32> = PropKey::for_name("decimals");
    pub const MAX_LINES: PropKey<u32> = PropKey::for_name("max_lines");
    pub const TAB_WIDTH: PropKey<u32> = PropKey::for_name("tab_width");
    pub const FIRST_LINE: PropKey<u32> = PropKey::for_name("first_line");
    pub const FIT_MAX_LINES: PropKey<u32> = PropKey::for_name("fit_max_lines");
    pub const TICK_COUNT: PropKey<u32> = PropKey::for_name("tick_count");

    // bool tagged properties
    pub const SOLO: PropKey<bool> = PropKey::for_name("solo");
    pub const BACKDROP: PropKey<bool> = PropKey::for_name("backdrop");
    pub const ARROW: PropKey<bool> = PropKey::for_name("arrow");
    pub const COMMA: PropKey<bool> = PropKey::for_name("comma");
    pub const ROLL: PropKey<bool> = PropKey::for_name("roll");
    pub const COORD: PropKey<String> = PropKey::for_name("coord");
    pub const CHILD_COORD: PropKey<String> = PropKey::for_name("child_coord");
    pub const LINE_NUMBERS: PropKey<bool> = PropKey::for_name("line_numbers");
    pub const SPLIT_MASK: PropKey<bool> = PropKey::for_name("split_mask");
    pub const TEXT_CURSOR: PropKey<bool> = PropKey::for_name("text_cursor");

    // [f32; 2] tagged properties
    pub const BACKDROP_PADDING: PropKey<[f32; 2]> = PropKey::for_name("backdrop_padding");
    pub const FOCUS_LINES: PropKey<[f32; 2]> = PropKey::for_name("focus_lines");
    pub const CAPTION_SHADOW: PropKey<[f32; 2]> = PropKey::for_name("caption_shadow");
    pub const WORD_BACKDROP_PADDING: PropKey<[f32; 2]> = PropKey::for_name("word_backdrop_padding");

    // [f32; 4] (Vec4 / Color) tagged properties
    pub const SHADOW: PropKey<[f32; 4]> = PropKey::for_name("shadow");
    pub const SHADOW_COLOR: PropKey<[f32; 4]> = PropKey::for_name("shadow_color");
    pub const ACTIVE_COLOR: PropKey<[f32; 4]> = PropKey::for_name("active_color");
    pub const INACTIVE_COLOR: PropKey<[f32; 4]> = PropKey::for_name("inactive_color");
    pub const BACKDROP_COLOR: PropKey<[f32; 4]> = PropKey::for_name("backdrop_color");
    pub const BACKDROP_STROKE: PropKey<[f32; 4]> = PropKey::for_name("backdrop_stroke");
    pub const CAPTION_OUTLINE: PropKey<[f32; 4]> = PropKey::for_name("caption_outline");
    pub const CAPTION_SHADOW_COLOR: PropKey<[f32; 4]> = PropKey::for_name("caption_shadow_color");
    pub const WORD_BACKDROP_COLOR: PropKey<[f32; 4]> = PropKey::for_name("word_backdrop_color");
    pub const SPAN_COLOR: PropKey<[f32; 4]> = PropKey::for_name("span_color");

    // String tagged properties
    pub const IDLE: PropKey<String> = PropKey::for_name("idle");
    pub const ROLE: PropKey<String> = PropKey::for_name("role");
    pub const ROUTING: PropKey<String> = PropKey::for_name("routing");
    pub const PREFIX: PropKey<String> = PropKey::for_name("prefix");
    pub const SUFFIX: PropKey<String> = PropKey::for_name("suffix");
    pub const SHARED_ID: PropKey<String> = PropKey::for_name("shared_id");
    pub const SHARED_TEXT_TRANSITION: PropKey<String> = PropKey::for_name("shared_text_transition");
    pub const CAPTION_MODE: PropKey<String> = PropKey::for_name("caption_mode");
    pub const SELECTED_SPAN: PropKey<String> = PropKey::for_name("selected_span");
    pub const SPLIT_BY: PropKey<String> = PropKey::for_name("split_by");
    pub const ORIENTATION: PropKey<String> = PropKey::for_name("orientation");
    pub const UNIT: PropKey<String> = PropKey::for_name("unit");
    pub const TRANSCRIPT: PropKey<String> = PropKey::for_name("transcript");
    pub const TEXT_FILE: PropKey<String> = PropKey::for_name("text_file");
    pub const DIFF_FROM: PropKey<String> = PropKey::for_name("diff_from");
    pub const DIFF_FILE: PropKey<String> = PropKey::for_name("diff_file");
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    mod macro_test {
        use super::*;

        declare_property_descriptors! {
            "test_prop" => (Applicable::Everything, F32) @ "geometry",
            "test_color" => (Applicable::AllDrawables, Vec4),
            "test_enum" => (Applicable::Everything, String, Enum(&["alpha", "beta"])) @ "style",
        }

        #[test]
        fn test_declare_property_descriptors_macro() {
            assert_eq!(PROPERTY_DESCRIPTORS.len(), 3);
            assert_eq!(PROPERTY_DESCRIPTORS[0].name, "test_prop");
            assert_eq!(PROPERTY_DESCRIPTORS[0].value_kind, PropertyValueKind::F32);
            assert_eq!(PROPERTY_DESCRIPTORS[0].doc_group, "geometry");
            assert_eq!(PROPERTY_DESCRIPTORS[1].name, "test_color");
            assert_eq!(PROPERTY_DESCRIPTORS[1].value_kind, PropertyValueKind::Vec4);
            assert_eq!(PROPERTY_DESCRIPTORS[1].doc_group, "");
            assert_eq!(PROPERTY_DESCRIPTORS[2].name, "test_enum");
            assert_eq!(
                PROPERTY_DESCRIPTORS[2].authored_type,
                AuthoredTypeHint::Enum(&["alpha", "beta"])
            );
            assert_eq!(PROPERTY_DESCRIPTORS[2].doc_group, "style");
        }
    }

    #[test]
    fn all_descriptor_names_are_unique() {
        let mut seen = HashSet::with_capacity(PROPERTY_DESCRIPTORS.len());
        for desc in PROPERTY_DESCRIPTORS {
            assert!(seen.insert(desc.name), "duplicate property descriptor name `{}`", desc.name);
        }
    }

    #[test]
    fn every_descriptor_has_known_non_empty_doc_group() {
        let known: HashSet<&str> = DOC_GROUPS.iter().copied().collect();
        assert_eq!(known.len(), DOC_GROUPS.len(), "DOC_GROUPS contains duplicate group ids");
        let mut used = HashSet::new();
        for desc in PROPERTY_DESCRIPTORS {
            assert!(
                !desc.doc_group.is_empty(),
                "descriptor `{}` is missing a doc_group",
                desc.name
            );
            assert!(
                known.contains(desc.doc_group),
                "descriptor `{}` references unknown doc_group `{}`",
                desc.name,
                desc.doc_group
            );
            used.insert(desc.doc_group);
        }
        for group in DOC_GROUPS {
            assert!(
                used.contains(group),
                "DOC_GROUPS entry `{group}` has no properties in PROPERTY_DESCRIPTORS"
            );
        }
    }

    fn assert_key_matches<T>(key: PropKey<T>, expected_kind: PropertyValueKind) {
        let idx = key.id.0 as usize;
        assert!(
            idx < PROPERTY_DESCRIPTORS.len(),
            "PropKey `{}` id {:?} out of bounds",
            key.name,
            key.id
        );
        let desc = &PROPERTY_DESCRIPTORS[idx];
        assert_eq!(
            desc.name, key.name,
            "PropKey `{}` id {:?} points to `{}`",
            key.name, key.id, desc.name
        );
        assert_eq!(
            descriptor_id(key.name),
            Some(key.id),
            "descriptor_id(`{}`) disagrees with PropKey id",
            key.name
        );
        assert_eq!(
            desc.value_kind, expected_kind,
            "PropKey `{}` expected {:?}, descriptor has {:?}",
            key.name, expected_kind, desc.value_kind
        );
    }

    #[test]
    fn typed_keys_match_descriptors_and_value_kinds() {
        use PropertyValueKind as K;

        for key in [
            keys::ELEVATION,
            keys::ROTATE_X,
            keys::ROTATE_Y,
            keys::VALUE,
            keys::BACKDROP_RADIUS,
            keys::BACKDROP_STROKE_WIDTH,
            keys::POP_SCALE,
            keys::TRANSITION_TIME,
            keys::START,
            keys::END,
            keys::SPAN_OPACITY,
            keys::SPAN_PROGRESS,
            keys::UNFOCUSED_OPACITY,
            keys::SPLIT_STAGGER,
            keys::SPLIT_OFFSET_Y,
            keys::CAPTION_ENTER,
            keys::CAPTION_EXIT,
            keys::CAPTION_PAGE_TRANSITION,
            keys::CAPTION_PAUSE,
            keys::CAPTION_OUTLINE_WIDTH,
            keys::SCALE_X,
            keys::SCALE_Y,
            keys::STROKE_START,
            keys::STROKE_END,
            keys::START_ANGLE,
            keys::END_ANGLE,
            keys::INNER_RADIUS,
        ] {
            assert_key_matches(key, K::F32);
        }

        for key in [
            keys::DECIMALS,
            keys::MAX_LINES,
            keys::TAB_WIDTH,
            keys::FIRST_LINE,
            keys::FIT_MAX_LINES,
            keys::TICK_COUNT,
        ] {
            assert_key_matches(key, K::U32);
        }

        for key in [
            keys::SOLO,
            keys::BACKDROP,
            keys::ARROW,
            keys::COMMA,
            keys::LINE_NUMBERS,
            keys::SPLIT_MASK,
            keys::TEXT_CURSOR,
        ] {
            assert_key_matches(key, K::Bool);
        }

        for key in [
            keys::BACKDROP_PADDING,
            keys::FOCUS_LINES,
            keys::CAPTION_SHADOW,
        ] {
            assert_key_matches(key, K::Vec2);
        }

        for key in [
            keys::SHADOW,
            keys::SHADOW_COLOR,
            keys::ACTIVE_COLOR,
            keys::INACTIVE_COLOR,
            keys::BACKDROP_COLOR,
            keys::BACKDROP_STROKE,
            keys::CAPTION_OUTLINE,
            keys::CAPTION_SHADOW_COLOR,
            keys::WORD_BACKDROP_COLOR,
            keys::SPAN_COLOR,
        ] {
            assert_key_matches(key, K::Vec4);
        }

        for key in [
            keys::IDLE,
            keys::ROLE,
            keys::ROUTING,
            keys::PREFIX,
            keys::SUFFIX,
            keys::SHARED_ID,
            keys::SHARED_TEXT_TRANSITION,
            keys::CAPTION_MODE,
            keys::SELECTED_SPAN,
            keys::SPLIT_BY,
            keys::ORIENTATION,
            keys::UNIT,
            keys::TRANSCRIPT,
            keys::TEXT_FILE,
            keys::DIFF_FROM,
            keys::DIFF_FILE,
        ] {
            assert_key_matches(key, K::String);
        }
    }
}
