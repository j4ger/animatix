//! Canonical built-in descriptors shared by syntax and engine bindings.
//! `AuthoredTypeHint` supplies source types not implied by the stored kind.

use crate::caps::{Applicable, ChildProcessingKind, ShapeKind};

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
    /// Number or string expression.
    NumOrStr,
    /// Boolean or string expression.
    BoolOrStr,
    /// List of 2D vectors.
    Vec2List,
    /// List of numbers.
    NumList,
    /// Built-in semantic role choices, narrowed by actor type in the syntax schema.
    Role,
    /// 2D affine transform input forms.
    Transform,
    /// Three-number tuple.
    Vec3,
    /// Four-number tuple.
    Vec4,
    /// A reference to an actor.
    Actor,
    /// Time duration such as `250ms` or `3s`.
    Duration,
    /// Named orthographic view or camera parameters.
    CameraView,
    /// Unconstrained expression type.
    Any,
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
        $name:literal => ($applicable:expr, $val_kind:ident $(, $authored_type:ident)?) $(; $flags:expr)?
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
                ) $(.with_authored_type($crate::property::AuthoredTypeHint::$authored_type))? $(.with_flags($flags))?,
            )*
        ];
    };
}

const POSITION_ONLY_ACTORS: &[&str] = &["Anchor"];

const BACKDROP_ACTORS: Applicable = Applicable::Any(&[
    Applicable::LayoutContainers,
    Applicable::Actors(&["Text", "Captions"]),
]);

use PropertyFlags as F;

declare_property_descriptors! {
    "align" => (Applicable::LayoutContainers, String),
    "anchor" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Generic); F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "ascent" => (Applicable::Never, F32); F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "at" => (Applicable::Everything, Vec2); F::SPATIAL_AI,
    "background_color" => (Applicable::Never, Vec4, Color); F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "bar_colors" => (Applicable::Actors(&["BarChart"]), Generic),
    "bar_width" => (Applicable::Actors(&["BarChart"]), F32, NumOrStr),
    "baseline" => (Applicable::Never, F32); F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "bounds" => (Applicable::ChildProcessing(ChildProcessingKind::Filter), Vec4, Vec4); F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "char_progress" => (Applicable::TextLike, F32); F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "code" => (Applicable::Actors(&["Code"]), String); F::ANIMATED,
    // Exclude surface-less Filter and Mask scopes: a scope color would be ignored.
    "color" => (Applicable::AllDrawables, Vec4, Color); F::ASSIGNABLE_AI,
    "cols" => (Applicable::Actors(&["Grid"]), U32),
    "commands" => (Applicable::ShapeKinds(&[ShapeKind::Path]), Generic); F::ASSIGNABLE_A.union(F::SPATIAL).union(F::PATH_AFFECTING),
    "data" => (Applicable::Actors(&["BarChart"]), Generic),
    "density" => (Applicable::Actors(&["VectorField"]), F32),
    "descent" => (Applicable::Never, F32); F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "direction" => (Applicable::Actors(&["BarChart"]), String),
    "domain" => (Applicable::Actors(&["PlotCurve", "Tube"]), Vec2); F::ASSIGNABLE_AI,
    "fill_opacity" => (Applicable::AllShapesExceptLine, F32); F::ASSIGNABLE_AI,
    "font_family" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), String); F::ASSIGNABLE_A,
    "font_size" => (// `Legend` and `Counter` render through the text path and read
        // `font_size`, so the row must list them or the applicability lint warns.
        Applicable::Actors(&[
            "Captions", "Code", "Colorbar", "Counter", "Cue", "Legend", "Math", "Text",
        ]), F32); F::ASSIGNABLE_A,
    "font_style" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), String); F::ASSIGNABLE_A,
    "font_weight" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), F32, NumOrStr); F::ASSIGNABLE_A,
    "from" => (Applicable::Actors(&["Arrow", "Callout", "Connector", "Line"]), Vec2); F::SPATIAL_PATH_AI,
    "func" => (Applicable::Actors(&["ContourSet", "Heatmap", "PlotCurve", "SurfacePlot", "Tube", "VectorField"]), Generic),
    "gap" => (// `BarChart` bar spacing and container child gap: one row, two consumers.
        Applicable::Actors(&[
            "BarChart", "Col", "Grid", "Group", "Legend", "Mask", "Row", "Stack",
        ]), F32, NumOrStr),
    "grid" => (Applicable::PlotHost, Bool),
    "head_size" => (Applicable::Any(&[
            Applicable::ShapeKinds(&[ShapeKind::Arrow]),
            Applicable::Callout,
        ]), F32); F::PATH_AI,
    "height" => (Applicable::Any(&[Applicable::SizedActors, Applicable::Actors(&["Cylinder"])]), F32); F::ANIMATED_I.union(F::SPATIAL).union(F::PATH_AFFECTING).union(F::NO_FRAME_OVERRIDE),
    "highlight_color" => (Applicable::Actors(&["Math"]), Vec4, Color); F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "highlight_opacity" => (Applicable::Actors(&["Math"]), F32); F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "highlight_padding" => (Applicable::Actors(&["Math"]), F32); F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "highlight_radius" => (Applicable::Actors(&["Math"]), F32); F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
    "kind" => (Applicable::Actors(&["PlotCurve"]), String),
    "label" => (Applicable::Callout, String); F::ASSIGNABLE_A,
    "label_at" => (Applicable::Callout, Vec2); F::ASSIGNABLE_AI,
    "label_color" => (Applicable::Any(&[Applicable::LegendHost, Applicable::Actors(&["Colorbar"])]), Vec4, Color); F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "legend" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Generic, BoolOrStr); F::ASSIGNABLE_A,
    // Layout containers do not consume this text property.
    "letter_spacing" => (Applicable::Actors(&[
            "Captions", "Code", "Math", "Text",
        ]), F32); F::ASSIGNABLE_A,
    "levels" => (Applicable::Actors(&["ContourSet"]), Vec2, Any),
    "line_cap" => (Applicable::AllShapes, U32); F::ASSIGNABLE_AI,
    "line_height" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), F32); F::ASSIGNABLE_A,
    "line_join" => (Applicable::AllShapes, U32); F::ASSIGNABLE_AI,
    "max_depth" => (Applicable::Actors(&["ContourSet", "PlotCurve"]), F32),
    "max_height" => (Applicable::SizedActors, F32); F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "max_value" => (Applicable::Actors(&["BarChart"]), F32, NumOrStr),
    // Like letter spacing, this applies to text rather than layout.
    "max_width" => (Applicable::Actors(&[
            "Code", "Math", "Text",
        ]), F32); F::ASSIGNABLE_A,
    "min_height" => (Applicable::SizedActors, F32); F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "min_width" => (Applicable::SizedActors, F32); F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "offset" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Vec2); F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "opacity" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32); F::PRESENCE_AI,
    "overflow" => (Applicable::TextLike, String); F::ASSIGNABLE_A,
    "padding" => (Applicable::Actors(&["Col", "Graph", "Grid", "Row", "Stack"]), F32),
    "place" => (Applicable::Callout, Generic, Str); F::ASSIGNABLE,
    "points" => (Applicable::Any(&[Applicable::ShapeKinds(&[ShapeKind::Polygon]), Applicable::Actors(&["Tube", "PlotCurve"])]), PointList, Vec2List); F::ASSIGNABLE_A.union(F::SPATIAL).union(F::PATH_AFFECTING).union(F::NO_FRAME_OVERRIDE),
    "position" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Vec2); F::SPATIAL_AI,
    "radius_x" => (Applicable::ShapeKinds(&[ShapeKind::Ellipse]), F32); F::SPATIAL_PATH_AI,
    "radius_y" => (Applicable::ShapeKinds(&[ShapeKind::Ellipse]), F32); F::SPATIAL_PATH_AI,
    "resolution" => (Applicable::Actors(&["ContourSet", "Heatmap", "PlotCurve", "SurfacePlot"]), F32),
    "rotation" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32); F::SPATIAL_AI,
    "scale" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32); F::SPATIAL_AI,
    "shift" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Vec2); F::SPATIAL_AI,
    "show_axis" => (Applicable::Actors(&["BarChart"]), Generic, BoolOrStr),
    "show_labels" => (Applicable::Actors(&["BarChart"]), Generic, BoolOrStr),
    "size" => (Applicable::ExceptTextLikeExceptActors(POSITION_ONLY_ACTORS), Vec2); F::ALL.union(F::SPATIAL).union(F::PATH_AFFECTING),
    // Solo hides unrelated subtrees in preview and export.
    "solo" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Bool); F::ASSIGNABLE,
    "source" => (Applicable::Actors(&["Audio", "Captions", "Video", "Mesh3D", "Snapshot"]), String); F::ASSIGNABLE,
    "standoff" => (Applicable::Callout, F32); F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "stroke" => (Applicable::AllStrokePaths, Vec4, Color); F::ASSIGNABLE_AI,
    "stroke_progress" => (Applicable::Any(&[Applicable::AllStrokePaths, Applicable::Actors(&["Tube", "Svg"])]), F32); F::ASSIGNABLE_AI,
    "stroke_width" => (Applicable::AllStrokePaths, F32); F::ASSIGNABLE_AI,
    "swatch_size" => (Applicable::LegendHost, F32); F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "t_domain" => (Applicable::Actors(&["PlotCurve", "Tube"]), Vec2); F::ASSIGNABLE_AI,
    "target" => (Applicable::Any(&[Applicable::Callout, Applicable::Actors(&["Colorbar"])]), Generic); F::ASSIGNABLE,
    // Uniform body property for every text-like actor; `code` is the `Code` spelling.
    "text" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Cue"])]), String); F::ASSIGNABLE_A,
    "text_align" => (Applicable::TextLike, String); F::ASSIGNABLE_A,
    // Canonical wrap width; `max_width` remains its legacy alias.
    "text_max_width" => (
        Applicable::Any(&[
            Applicable::LegendHost,
            Applicable::TextLike,
            Applicable::Actors(&["Captions"]),
        ]), F32); F::ASSIGNABLE_A,
    "tick_labels" => (Applicable::PlotHost, String),
    "ticks" => (Applicable::PlotHost, Bool),
    "title" => (Applicable::Any(&[Applicable::LegendHost, Applicable::Actors(&["Colorbar"])]), String); F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "to" => (Applicable::Actors(&["Arrow", "Callout", "Connector", "Line"]), Vec2); F::SPATIAL_PATH_AI,
    "to_offset" => (Applicable::Callout, Vec2); F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "tolerance" => (Applicable::Actors(&["PlotCurve"]), F32),
    "transform" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Generic, Transform); F::SPATIAL_AI,
    "url" => (Applicable::Actors(&["Image", "Svg"]), String); F::ASSIGNABLE,
    "vertical_align" => (Applicable::Actors(&["Col", "Row"]), String),
    "volume" => (Applicable::Actors(&["Audio", "Video"]), F32); F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "width" => (Applicable::SizedActors, F32); F::ANIMATED_I.union(F::SPATIAL).union(F::PATH_AFFECTING),
    "word_spacing" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), F32); F::ASSIGNABLE_A,
    "x_domain" => (Applicable::Any(&[Applicable::PlotGeometry, Applicable::Actors(&["SurfacePlot"])]), Vec2),
    "x_range" => (Applicable::Actors(&["Graph", "NumberPlane", "PlotCurve"]), Vec2, Any),
    "x_scale" => (Applicable::PlotHost, String),
    "y_domain" => (Applicable::Any(&[Applicable::PlotGeometry, Applicable::Actors(&["SurfacePlot"])]), Vec2),
    "y_range" => (Applicable::Actors(&["Graph", "NumberPlane", "PlotCurve"]), Vec2, Any),
    "y_scale" => (Applicable::PlotHost, String),
    // Backdrop scopes use this for the clipped composite.
    "corner_radius" => (Applicable::Any(&[
        Applicable::Actors(&["Rect", "Connector"]),
        Applicable::ChildProcessing(ChildProcessingKind::Backdrop),
    ]), F32); F::PATH_AI,
    "language" => (Applicable::Actors(&["Code"]), String); F::ASSIGNABLE_A,
    "dash_offset" => (Applicable::AllStrokePaths, F32); F::ASSIGNABLE_AI,
    "dash_pattern" => (Applicable::AllStrokePaths, Generic, NumList); F::ASSIGNABLE_A,
    "blend" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), String); F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "fill_gradient" => (Applicable::Any(&[Applicable::AllShapesExceptLine, Applicable::TextLike]), Generic); F::ASSIGNABLE_A,
    "stroke_gradient" => (Applicable::AllStrokePaths, Generic); F::ASSIGNABLE_A,
    "gradient_extend" => (Applicable::Any(&[Applicable::AllShapes, Applicable::AllStrokePaths]), String); F::ASSIGNABLE_A,
    "gradient_space" => (Applicable::Any(&[Applicable::AllShapes, Applicable::AllStrokePaths]), String); F::ASSIGNABLE_A,
    // Expand named stroke icons at build time; `Generic` matches `BuildTimeOnly`.
    "icon" => (Applicable::Actors(&["Path"]), Generic, Str),
    // Any root can opt out; `Generic` matches the build-time-only binding.
    "camera_follow" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Generic),
    // Parallax multiplier for camera movement on root actors (1.0 normal, 0.0 static).
    "parallax" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32),
    // Connector routing algorithm ("elbow", "l-bend", "straight").
    "routing" => (Applicable::Actors(&["Connector"]), String); F::ASSIGNABLE_AI,
    "arrow" => (Applicable::Actors(&["Connector"]), Bool); F::ASSIGNABLE_AI,
    // Split-text reveal granularity: "char" (default), "word", or "line".
    "split_by" => (Applicable::TextLike, String); F::ASSIGNABLE_A,
    // Split-text stagger between units as a duration fraction (0.0–1.0).
    "split_stagger" => (Applicable::TextLike, F32); F::ASSIGNABLE_A,
    // Vertical offset in scene points from which split text units emerge.
    "split_offset_y" => (Applicable::TextLike, F32); F::ASSIGNABLE_A,
    "split_mask" => (Applicable::TextLike, Bool); F::ASSIGNABLE_A,
    "value" => (Applicable::Actors(&["Counter"]), F32); F::ASSIGNABLE_AI,
    "prefix" => (Applicable::Actors(&["Counter"]), String); F::ASSIGNABLE_AI,
    "suffix" => (Applicable::Actors(&["Counter"]), String); F::ASSIGNABLE_AI,
    "decimals" => (Applicable::Actors(&["Counter"]), U32); F::ASSIGNABLE_AI,
    "comma" => (Applicable::Actors(&["Counter"]), Bool); F::ASSIGNABLE_AI,
    // Declarative idle ambient motion ("float" or "breath").
    "idle" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), String); F::ASSIGNABLE_AI,
    // Instanced Gaussian shadow [offset_x, offset_y, blur, spread].
    "shadow" => (Applicable::Any(&[Applicable::AllShapesExceptLine, Applicable::LayoutContainers]), Vec4, Vec4); F::ASSIGNABLE_AI,
    "shadow_color" => (Applicable::Any(&[Applicable::AllShapesExceptLine, Applicable::LayoutContainers]), Vec4, Color); F::ASSIGNABLE_AI,
    // 2.5D X-axis rotation angle in radians.
    "rotate_x" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32); F::ASSIGNABLE_AI.union(F::SPATIAL),
    // 2.5D Y-axis rotation angle in radians.
    "rotate_y" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32); F::ASSIGNABLE_AI.union(F::SPATIAL),
    // 2.5D perspective projection camera distance in points.
    // Reserved for future perspective projection; keep its stable row/PropertyId.
    "perspective" => (Applicable::Never, F32),
    "shared_id" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), String); F::ASSIGNABLE,
    // Display mode for captions ("block", "karaoke", "pop", "roll").
    "caption_mode" => (Applicable::Actors(&["Captions"]), String); F::ASSIGNABLE_AI,
    "active_color" => (Applicable::Actors(&["Captions", "Cue"]), Vec4, Color); F::ASSIGNABLE_AI,
    "inactive_color" => (Applicable::Actors(&["Captions"]), Vec4, Color); F::ASSIGNABLE_AI,
    "backdrop" => (BACKDROP_ACTORS, Bool); F::ASSIGNABLE_AI,
    "backdrop_color" => (BACKDROP_ACTORS, Vec4, Color); F::ASSIGNABLE_AI,
    "backdrop_radius" => (BACKDROP_ACTORS, F32); F::ASSIGNABLE_AI,
    // Padding (horizontal, vertical) around text inside the backdrop box.
    "backdrop_padding" => (Applicable::Actors(&["Text", "Captions"]), Vec2); F::ASSIGNABLE_AI,
    // Scale multiplier for active word spring pop in "pop" caption mode.
    "pop_scale" => (Applicable::Actors(&["Captions"]), F32); F::ASSIGNABLE_AI,
    "max_lines" => (Applicable::Actors(&["Captions"]), U32); F::ASSIGNABLE_AI,
    // Fade/slide transition duration for captions in seconds.
    "transition_time" => (Applicable::Actors(&["Captions"]), F32); F::ASSIGNABLE_AI,
    // Path to speech transcript file (.json, .vtt, .srt) for Audio or Captions actor.
    "transcript" => (Applicable::Actors(&["Audio", "Captions"]), String); F::ASSIGNABLE,
    // Start time of a caption cue in seconds.
    "start" => (Applicable::Actors(&["Cue"]), F32); F::ASSIGNABLE_AI,
    // End time of a caption cue in seconds.
    "end" => (Applicable::Actors(&["Cue"]), F32); F::ASSIGNABLE_AI,
    // Horizontal text anchor placement relative to 'at' ("left", "center", "right").
    "text_anchor" => (Applicable::TextLike, String); F::ASSIGNABLE_A,
    // Layout item maximum width (distinct from `max_width`, the text wrap width).
    "max_item_width" => (Applicable::SizedActors, F32); F::SPATIAL_AI,
    "role" => (Applicable::Actors(crate::roles::ROLE_ACTORS), String, Role),
    "x_ticks" => (Applicable::PlotHost, Generic, NumList),
    "y_ticks" => (Applicable::PlotHost, Generic, NumList),
    "backdrop_stroke" => (Applicable::Any(&[Applicable::LayoutContainers, Applicable::Actors(&["Text"])]), Vec4, Color); F::ASSIGNABLE_AI,
    "backdrop_stroke_width" => (Applicable::Any(&[Applicable::LayoutContainers, Applicable::Actors(&["Text"])]), F32); F::ASSIGNABLE_AI,
    "fit_min_size" => (Applicable::Actors(&["Text"]), F32),
    "fit_max_height" => (Applicable::Actors(&["Text"]), F32),
    "fit_max_lines" => (Applicable::Actors(&["Text"]), U32),
    "text_file" => (Applicable::Actors(&["Code"]), String),
    "typst_modules" => (Applicable::Never, Generic, Any),
    "tab_width" => (Applicable::Actors(&["Code"]), U32),
    "line_numbers" => (Applicable::Actors(&["Code"]), Bool),
    "first_line" => (Applicable::Actors(&["Code"]), U32),
    "focus_lines" => (Applicable::Actors(&["Code"]), Vec2); F::ASSIGNABLE_AI,
    "unfocused_opacity" => (Applicable::Actors(&["Code"]), F32); F::ASSIGNABLE_AI,
    "caption_pause" => (Applicable::Actors(&["Captions"]), F32); F::ASSIGNABLE_AI,
    "caption_outline" => (Applicable::Actors(&["Captions"]), Vec4, Color); F::ASSIGNABLE_AI,
    "caption_outline_width" => (Applicable::Actors(&["Captions"]), F32); F::ASSIGNABLE_AI,
    "caption_shadow" => (Applicable::Actors(&["Captions"]), Vec2); F::ASSIGNABLE_AI,
    "caption_shadow_color" => (Applicable::Actors(&["Captions"]), Vec4, Color); F::ASSIGNABLE_AI,
    "word_backdrop_color" => (Applicable::Actors(&["Captions"]), Vec4, Color); F::ASSIGNABLE_AI,
    "equation_transition" => (Applicable::Never, F32),
    "fragment_order" => (Applicable::Never, F32),
    "fragment_color" => (Applicable::Never, Vec4, Color),
    "text_spans" => (Applicable::Actors(&["Text"]), Generic, Any),
    "selected_span" => (Applicable::Actors(&["Text"]), String); F::ASSIGNABLE_AI,
    "span_opacity" => (Applicable::Actors(&["Text"]), F32); F::ASSIGNABLE_AI,
    "span_progress" => (Applicable::Actors(&["Text"]), F32); F::ASSIGNABLE_AI,
    "span_color" => (Applicable::Actors(&["Text"]), Vec4, Color); F::ASSIGNABLE_AI,
    "text_cursor" => (Applicable::Actors(&["Text"]), Bool); F::ASSIGNABLE_AI,
    "diff_from" => (Applicable::Actors(&["Code"]), String),
    "diff_file" => (Applicable::Actors(&["Code"]), String),
    "caption_enter" => (Applicable::Actors(&["Captions"]), F32); F::ASSIGNABLE_AI,
    "caption_exit" => (Applicable::Actors(&["Captions"]), F32); F::ASSIGNABLE_AI,
    "caption_page_transition" => (Applicable::Actors(&["Captions"]), F32); F::ASSIGNABLE_AI,
    "shared_text_transition" => (Applicable::Actors(&["Text"]), String); F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "equation_source" => (Applicable::Never, String),
    "clip" => (Applicable::Actors(&["Mask"]), Generic, Actor),
    "isolate_opacity" => (Applicable::Actors(&["Group"]), Bool),
    "in_point" => (Applicable::Actors(&["Video"]), F32, Duration),
    "out_point" => (Applicable::Actors(&["Video"]), F32, Duration),
    "fit" => (Applicable::Actors(&["Video"]), String),
    "crop" => (Applicable::Actors(&["Video"]), Vec4, Vec4),
    "end_behavior" => (Applicable::Actors(&["Video"]), String),
    "rate" => (Applicable::Actors(&["Emitter"]), F32); F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
    "origin" => (Applicable::Actors(&["Emitter"]), Generic),
    "seed" => (Applicable::Actors(&["Emitter"]), F32),
    "lifetime" => (Applicable::Actors(&["Emitter"]), F32),
    "speed" => (Applicable::Actors(&["Emitter"]), F32),
    "jitter" => (Applicable::Actors(&["Emitter"]), F32),
    "particle_style" => (Applicable::Actors(&["Emitter"]), String),
    "particle_size" => (Applicable::Actors(&["Emitter"]), F32),
    "spread" => (Applicable::Actors(&["Emitter"]), F32),
    "heading" => (Applicable::Actors(&["Emitter"]), F32),
    "particle_shape" => (Applicable::Actors(&["Emitter"]), Generic),
    "motion" => (Applicable::Actors(&["Emitter"]), String),
    "particle_scale" => (Applicable::Actors(&["Emitter"]), Vec2),
    "particle_angle" => (Applicable::Actors(&["Emitter"]), Vec2),
    "particle_spin" => (Applicable::Actors(&["Emitter"]), Vec2),
    "particle_animation" => (Applicable::Actors(&["Emitter"]), Generic),
    "particle_exit" => (Applicable::Actors(&["Emitter"]), String),
    "elevation" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), F32); F::ASSIGNABLE_AI.union(F::SPATIAL),
    "contact_shadow" => (Applicable::ExceptActors(POSITION_ONLY_ACTORS), Generic),
    "xyz" => (Applicable::Actors(&["Group", "Anchor", "Plane", "Box3D", "Sphere", "Line", "Arrow", "PlotCurve", "SurfacePlot", "Cylinder", "Tube", "Mesh3D"]), Generic, Vec3); F::SPATIAL_AI,
    "rotate_deg" => (Applicable::Actors(&["Group", "Plane", "Box3D", "Sphere", "Line", "Arrow", "PlotCurve", "SurfacePlot", "Cylinder", "Tube", "Mesh3D"]), Generic, Vec3); F::SPATIAL_AI,
    "view" => (Applicable::Actors(&["Space3D"]), Generic, CameraView); F::SPATIAL_AI,
    "mount" => (Applicable::Actors(&["Plane"]), String); F::INJECTABLE,
    "radius" => (Applicable::Actors(&["Sphere", "Ellipse", "Cylinder", "Tube"]), F32); F::SPATIAL_AI,
    "shade" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D"]), String); F::INJECTABLE,
    "metallic" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D"]), F32); F::SPATIAL_AI,
    "roughness" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D"]), F32); F::SPATIAL_AI,
    "rim" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D"]), F32); F::SPATIAL_AI,
    "emissive" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D"]), F32); F::SPATIAL_AI,
    "surface_pattern" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D"]), String); F::SPATIAL_AI,
    "pattern_phase" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Tube", "Mesh3D"]), F32); F::SPATIAL_AI,
    "taper" => (Applicable::Actors(&["Tube"]), F32); F::SPATIAL_AI,
    "order" => (Applicable::Actors(&["Space3D"]), String); F::INJECTABLE,
    "light_dir" => (Applicable::Actors(&["Space3D"]), Generic, Vec3); F::SPATIAL_AI,
    "double_sided" => (Applicable::Actors(&["Plane"]), Bool); F::INJECTABLE,
    // Dashed color used only for model-stroke spans hidden by opaque solids.
    "hidden_stroke" => (Applicable::Actors(&["Line", "Arrow", "PlotCurve"]), Vec4, Color); F::ASSIGNABLE_AI,
    "section_normal" => (Applicable::Actors(&["Space3D", "Group"]), Generic, Vec3); F::SPATIAL_AI,
    "section_offset" => (Applicable::Actors(&["Space3D", "Group"]), F32); F::SPATIAL_AI,

    "texture" => (Applicable::Actors(&["Mesh3D"]), String),
    "unit_scale" => (Applicable::Actors(&["Mesh3D"]), F32),
    // Optional exact GLB node selector stored with the imported Mesh3D asset.
    "node" => (Applicable::Actors(&["Mesh3D"]), String),
    "relative_to" => (Applicable::Actors(&["Snapshot"]), Generic, Actor),
    "above" => (Applicable::Everything, Generic, Actor); F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "below" => (Applicable::Everything, Generic, Actor); F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "left_of" => (Applicable::Everything, Generic, Actor); F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "right_of" => (Applicable::Everything, Generic, Actor); F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
    "look_at" => (Applicable::Actors(&["Space3D"]), Generic, Vec3); F::SPATIAL_AI,
    "clip_viewport" => (Applicable::Actors(&["Space3D"]), Bool); F::INJECTABLE,
    "acceleration" => (Applicable::Actors(&["Emitter"]), Vec2),
    "drag" => (Applicable::Actors(&["Emitter"]), F32),
    "align_to_velocity" => (Applicable::Actors(&["Emitter"]), Bool),
    "palette" => (Applicable::Actors(&["Colorbar", "ContourSet", "Graph", "Heatmap", "VectorField"]), Generic, Any); F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "color_domain" => (Applicable::Actors(&["Colorbar", "ContourSet", "Graph", "Heatmap", "VectorField"]), Generic, Any); F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "out_of_range" => (Applicable::Actors(&["ContourSet", "Graph", "Heatmap", "VectorField"]), String); F::ASSIGNABLE.union(F::NO_FRAME_OVERRIDE),
    "orientation" => (Applicable::Actors(&["Colorbar"]), String); F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "unit" => (Applicable::Actors(&["Colorbar"]), String); F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
    "tick_count" => (Applicable::Actors(&["Colorbar"]), U32); F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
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

#[cfg(test)]
mod tests {
    use super::*;

    mod macro_test {
        use super::*;

        declare_property_descriptors! {
            "test_prop" => (Applicable::Everything, F32),
            "test_color" => (Applicable::AllDrawables, Vec4),
        }

        #[test]
        fn test_declare_property_descriptors_macro() {
            assert_eq!(PROPERTY_DESCRIPTORS.len(), 2);
            assert_eq!(PROPERTY_DESCRIPTORS[0].name, "test_prop");
            assert_eq!(PROPERTY_DESCRIPTORS[0].value_kind, PropertyValueKind::F32);
            assert_eq!(PROPERTY_DESCRIPTORS[1].name, "test_color");
            assert_eq!(PROPERTY_DESCRIPTORS[1].value_kind, PropertyValueKind::Vec4);
        }
    }
}
