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
        }
    }

    /// Override the authoring-time type inferred from `value_kind`.
    pub const fn with_authored_type(mut self, authored_type: AuthoredTypeHint) -> Self {
        self.authored_type = authored_type;
        self
    }
}

/// Declarative macro defining canonical built-in property descriptor tables.
#[macro_export]
macro_rules! declare_property_descriptors {
    ($(
        $(#[$doc:meta])*
        $name:literal => ($applicable:expr, $val_kind:ident $(, $authored_type:ident)?)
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
                ) $(.with_authored_type($crate::property::AuthoredTypeHint::$authored_type))?,
            )*
        ];
    };
}

const BACKDROP_ACTORS: Applicable = Applicable::Any(&[
    Applicable::LayoutContainers,
    Applicable::Actors(&["Text", "Captions"]),
]);

declare_property_descriptors! {
    "align" => (Applicable::LayoutContainers, String),
    "anchor" => (Applicable::Everything, Generic),
    "ascent" => (Applicable::Never, F32),
    "at" => (Applicable::Everything, Vec2),
    "background_color" => (Applicable::Never, Vec4, Color),
    "bar_colors" => (Applicable::Actors(&["BarChart"]), Generic),
    "bar_width" => (Applicable::Actors(&["BarChart"]), F32, NumOrStr),
    "baseline" => (Applicable::Never, F32),
    "bounds" => (Applicable::ChildProcessing(ChildProcessingKind::Filter), Vec4, Vec4),
    "char_progress" => (Applicable::TextLike, F32),
    "code" => (Applicable::Actors(&["Code"]), String),
    // Exclude surface-less Filter and Mask scopes: a scope color would be ignored.
    "color" => (Applicable::AllDrawables, Vec4, Color),
    "cols" => (Applicable::Actors(&["Grid"]), U32),
    "commands" => (Applicable::ShapeKinds(&[ShapeKind::Path]), Generic),
    "data" => (Applicable::Actors(&["BarChart"]), Generic),
    "density" => (Applicable::Actors(&["VectorField"]), F32),
    "descent" => (Applicable::Never, F32),
    "direction" => (Applicable::Actors(&["BarChart"]), String),
    "fill_opacity" => (Applicable::AllShapesExceptLine, F32),
    "font_family" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), String),
    "font_size" => (// `Legend` and `Counter` render through the text path and read
        // `font_size`, so the row must list them or the applicability lint warns.
        Applicable::Actors(&[
            "Captions", "Code", "Counter", "Cue", "Equation", "Legend", "Math", "Text", "Typst",
        ]), F32),
    "font_style" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), String),
    "font_weight" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), F32, NumOrStr),
    "from" => (Applicable::Actors(&["Arrow", "Callout", "Connector", "Line"]), Vec2),
    "func" => (Applicable::Actors(&["ContourSet", "Heatmap", "PlotCurve", "SurfacePlot", "VectorField"]), Generic),
    "gap" => (// `BarChart` bar spacing and container child gap: one row, two consumers.
        Applicable::Actors(&[
            "BarChart", "Col", "Grid", "Group", "Legend", "Mask", "Row", "Stack",
        ]), F32, NumOrStr),
    "grid" => (Applicable::PlotHost, Bool),
    "head_size" => (Applicable::Any(&[
            Applicable::ShapeKinds(&[ShapeKind::Arrow]),
            Applicable::Callout,
        ]), F32),
    "height" => (Applicable::Any(&[Applicable::SizedActors, Applicable::Actors(&["Cylinder"])]), F32),
    "highlight_color" => (Applicable::Actors(&["Equation", "Fragment", "Typst"]), Vec4, Color),
    "highlight_opacity" => (Applicable::Actors(&["Equation", "Fragment", "Typst"]), F32),
    "highlight_padding" => (Applicable::Actors(&["Equation", "Fragment", "Typst"]), F32),
    "highlight_radius" => (Applicable::Actors(&["Equation", "Fragment", "Typst"]), F32),
    "kind" => (Applicable::Actors(&["PlotCurve"]), String),
    "label" => (Applicable::Callout, String),
    "label_at" => (Applicable::Callout, Vec2),
    "label_color" => (Applicable::LegendHost, Vec4, Color),
    "legend" => (Applicable::Everything, Generic, BoolOrStr),
    // Layout containers do not consume this text property.
    "letter_spacing" => (Applicable::Actors(&[
            "Captions", "Code", "Math", "Text", "Typst",
        ]), F32),
    "levels" => (Applicable::Actors(&["ContourSet"]), Vec2, Any),
    "line_cap" => (Applicable::AllShapes, U32),
    "line_height" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), F32),
    "line_join" => (Applicable::AllShapes, U32),
    "max_depth" => (Applicable::Actors(&["ContourSet", "PlotCurve"]), F32),
    "max_height" => (Applicable::SizedActors, F32),
    "max_value" => (Applicable::Actors(&["BarChart"]), F32, NumOrStr),
    // Like letter spacing, this applies to text rather than layout.
    "max_width" => (Applicable::Actors(&[
            "Code", "Math", "Text", "Typst",
        ]), F32),
    "min_height" => (Applicable::SizedActors, F32),
    "min_width" => (Applicable::SizedActors, F32),
    "offset" => (Applicable::Everything, Vec2),
    "opacity" => (Applicable::Everything, F32),
    "overflow" => (Applicable::TextLike, String),
    "padding" => (Applicable::Actors(&["Col", "Graph", "Grid", "Row", "Stack"]), F32),
    "place" => (Applicable::Callout, Generic, Str),
    "points" => (Applicable::ShapeKinds(&[ShapeKind::Polygon]), PointList, Vec2List),
    "position" => (Applicable::Everything, Vec2),
    "radius_x" => (Applicable::ShapeKinds(&[ShapeKind::Ellipse]), F32),
    "radius_y" => (Applicable::ShapeKinds(&[ShapeKind::Ellipse]), F32),
    "resolution" => (Applicable::Actors(&["ContourSet", "Heatmap", "PlotCurve", "SurfacePlot"]), F32),
    "rotation" => (Applicable::Everything, F32),
    "scale" => (Applicable::Everything, F32),
    "shift" => (Applicable::Everything, Vec2),
    "show_axis" => (Applicable::Actors(&["BarChart"]), Generic, BoolOrStr),
    "show_labels" => (Applicable::Actors(&["BarChart"]), Generic, BoolOrStr),
    "size" => (Applicable::ExceptTextLike, Vec2),
    // Solo hides unrelated subtrees in preview and export.
    "solo" => (Applicable::Everything, Bool),
    "source" => (Applicable::Actors(&["Audio", "Captions", "Video", "Mesh3D"]), String),
    "standoff" => (Applicable::Callout, F32),
    "stroke" => (Applicable::AllStrokePaths, Vec4, Color),
    "stroke_progress" => (Applicable::AllStrokePaths, F32),
    "stroke_width" => (Applicable::AllStrokePaths, F32),
    "swatch_size" => (Applicable::LegendHost, F32),
    "t_domain" => (Applicable::Actors(&["PlotCurve"]), Vec2),
    "target" => (Applicable::Callout, Generic),
    // Uniform body property for every text-like actor; `code` is the `Code` spelling.
    "text" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Fragment", "Cue"])]), String),
    "text_align" => (Applicable::TextLike, String),
    // Canonical wrap width; `max_width` remains its legacy alias.
    "text_max_width" => (
        Applicable::Any(&[
            Applicable::LegendHost,
            Applicable::TextLike,
            Applicable::Actors(&["Captions"]),
        ]), F32),
    "tick_labels" => (Applicable::PlotHost, String),
    "ticks" => (Applicable::PlotHost, Bool),
    "title" => (Applicable::LegendHost, String),
    "to" => (Applicable::Actors(&["Arrow", "Callout", "Connector", "Line"]), Vec2),
    "to_offset" => (Applicable::Callout, Vec2),
    "tolerance" => (Applicable::Actors(&["PlotCurve"]), F32),
    "transform" => (Applicable::Everything, Generic, Transform),
    "url" => (Applicable::Actors(&["Image", "Svg"]), String),
    "vertical_align" => (Applicable::Actors(&["Col", "Row"]), String),
    "volume" => (Applicable::Actors(&["Audio", "Video"]), F32),
    "width" => (Applicable::SizedActors, F32),
    "word_spacing" => (Applicable::Any(&[Applicable::TextLike, Applicable::Actors(&["Captions"])]), F32),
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
    ]), F32),
    "language" => (Applicable::Actors(&["Code"]), String),
    "dash_offset" => (Applicable::AllStrokePaths, F32),
    "dash_pattern" => (Applicable::AllStrokePaths, Generic, NumList),
    "blend" => (Applicable::Everything, String),
    "fill_gradient" => (Applicable::Any(&[Applicable::AllShapesExceptLine, Applicable::TextLike]), Generic),
    "stroke_gradient" => (Applicable::AllStrokePaths, Generic),
    "gradient_extend" => (Applicable::Any(&[Applicable::AllShapes, Applicable::AllStrokePaths]), String),
    "gradient_space" => (Applicable::Any(&[Applicable::AllShapes, Applicable::AllStrokePaths]), String),
    // Expand named stroke icons at build time; `Generic` matches `BuildTimeOnly`.
    "icon" => (Applicable::Actors(&["Path"]), Generic, Str),
    // Any root can opt out; `Generic` matches the build-time-only binding.
    "camera_follow" => (Applicable::Everything, Generic),
    // Parallax multiplier for camera movement on root actors (1.0 normal, 0.0 static).
    "parallax" => (Applicable::Everything, F32),
    // Connector routing algorithm ("elbow", "l-bend", "straight").
    "routing" => (Applicable::Actors(&["Connector"]), String),
    "arrow" => (Applicable::Actors(&["Connector"]), Bool),
    // Split-text reveal granularity: "char" (default), "word", or "line".
    "split_by" => (Applicable::TextLike, String),
    // Split-text stagger between units as a duration fraction (0.0–1.0).
    "split_stagger" => (Applicable::TextLike, F32),
    // Vertical offset in scene points from which split text units emerge.
    "split_offset_y" => (Applicable::TextLike, F32),
    "split_mask" => (Applicable::TextLike, Bool),
    "value" => (Applicable::Actors(&["Counter"]), F32),
    "prefix" => (Applicable::Actors(&["Counter"]), String),
    "suffix" => (Applicable::Actors(&["Counter"]), String),
    "decimals" => (Applicable::Actors(&["Counter"]), U32),
    "comma" => (Applicable::Actors(&["Counter"]), Bool),
    // Declarative idle ambient motion ("float" or "breath").
    "idle" => (Applicable::Everything, String),
    // Instanced Gaussian shadow [offset_x, offset_y, blur, spread].
    "shadow" => (Applicable::Any(&[Applicable::AllShapesExceptLine, Applicable::LayoutContainers]), Vec4, Vec4),
    "shadow_color" => (Applicable::Any(&[Applicable::AllShapesExceptLine, Applicable::LayoutContainers]), Vec4, Color),
    // 2.5D X-axis rotation angle in radians.
    "rotate_x" => (Applicable::Everything, F32),
    // 2.5D Y-axis rotation angle in radians.
    "rotate_y" => (Applicable::Everything, F32),
    // 2.5D perspective projection camera distance in points.
    "perspective" => (Applicable::Everything, F32),
    "shared_id" => (Applicable::Everything, String),
    // Display mode for captions ("block", "karaoke", "pop", "roll").
    "caption_mode" => (Applicable::Actors(&["Captions"]), String),
    "active_color" => (Applicable::Actors(&["Captions", "Cue"]), Vec4, Color),
    "inactive_color" => (Applicable::Actors(&["Captions"]), Vec4, Color),
    "backdrop" => (BACKDROP_ACTORS, Bool),
    "backdrop_color" => (BACKDROP_ACTORS, Vec4, Color),
    "backdrop_radius" => (BACKDROP_ACTORS, F32),
    // Padding (horizontal, vertical) around text inside the backdrop box.
    "backdrop_padding" => (Applicable::Actors(&["Text", "Captions"]), Vec2),
    // Scale multiplier for active word spring pop in "pop" caption mode.
    "pop_scale" => (Applicable::Actors(&["Captions"]), F32),
    "max_lines" => (Applicable::Actors(&["Captions"]), U32),
    // Fade/slide transition duration for captions in seconds.
    "transition_time" => (Applicable::Actors(&["Captions"]), F32),
    // Path to speech transcript file (.json, .vtt, .srt) for Audio or Captions actor.
    "transcript" => (Applicable::Actors(&["Audio", "Captions"]), String),
    // Start time of a caption cue in seconds.
    "start" => (Applicable::Actors(&["Cue"]), F32),
    // End time of a caption cue in seconds.
    "end" => (Applicable::Actors(&["Cue"]), F32),
    // Horizontal text anchor placement relative to 'at' ("left", "center", "right").
    "text_anchor" => (Applicable::TextLike, String),
    // Layout item maximum width (distinct from `max_width`, the text wrap width).
    "max_item_width" => (Applicable::SizedActors, F32),
    "role" => (Applicable::Actors(crate::roles::ROLE_ACTORS), String, Role),
    "x_ticks" => (Applicable::PlotHost, Generic, NumList),
    "y_ticks" => (Applicable::PlotHost, Generic, NumList),
    "backdrop_stroke" => (Applicable::Any(&[Applicable::LayoutContainers, Applicable::Actors(&["Text"])]), Vec4, Color),
    "backdrop_stroke_width" => (Applicable::Any(&[Applicable::LayoutContainers, Applicable::Actors(&["Text"])]), F32),
    "fit_min_size" => (Applicable::Actors(&["Text"]), F32),
    "fit_max_height" => (Applicable::Actors(&["Text"]), F32),
    "fit_max_lines" => (Applicable::Actors(&["Text"]), U32),
    "text_file" => (Applicable::Actors(&["Code", "Typst"]), String),
    "typst_modules" => (Applicable::Actors(&["Typst"]), Generic, Any),
    "tab_width" => (Applicable::Actors(&["Code"]), U32),
    "line_numbers" => (Applicable::Actors(&["Code"]), Bool),
    "first_line" => (Applicable::Actors(&["Code"]), U32),
    "focus_lines" => (Applicable::Actors(&["Code"]), Vec2),
    "unfocused_opacity" => (Applicable::Actors(&["Code"]), F32),
    "caption_pause" => (Applicable::Actors(&["Captions"]), F32),
    "caption_outline" => (Applicable::Actors(&["Captions"]), Vec4, Color),
    "caption_outline_width" => (Applicable::Actors(&["Captions"]), F32),
    "caption_shadow" => (Applicable::Actors(&["Captions"]), Vec2),
    "caption_shadow_color" => (Applicable::Actors(&["Captions"]), Vec4, Color),
    "word_backdrop_color" => (Applicable::Actors(&["Captions"]), Vec4, Color),
    "equation_transition" => (Applicable::Actors(&["Equation"]), F32),
    "fragment_order" => (Applicable::Actors(&["Fragment"]), F32),
    "fragment_color" => (Applicable::Actors(&["Fragment"]), Vec4, Color),
    "text_spans" => (Applicable::Actors(&["Text"]), Generic, Any),
    "selected_span" => (Applicable::Actors(&["Text"]), String),
    "span_opacity" => (Applicable::Actors(&["Text"]), F32),
    "span_progress" => (Applicable::Actors(&["Text"]), F32),
    "span_color" => (Applicable::Actors(&["Text"]), Vec4, Color),
    "text_cursor" => (Applicable::Actors(&["Text"]), Bool),
    "diff_from" => (Applicable::Actors(&["Code"]), String),
    "diff_file" => (Applicable::Actors(&["Code"]), String),
    "caption_enter" => (Applicable::Actors(&["Captions"]), F32),
    "caption_exit" => (Applicable::Actors(&["Captions"]), F32),
    "caption_page_transition" => (Applicable::Actors(&["Captions"]), F32),
    "shared_text_transition" => (Applicable::Actors(&["Text"]), String),
    "equation_source" => (Applicable::Actors(&["Equation"]), String),
    "clip" => (Applicable::Actors(&["Mask"]), Generic, Actor),
    "isolate_opacity" => (Applicable::Actors(&["Group"]), Bool),
    "in_point" => (Applicable::Actors(&["Video"]), F32, Duration),
    "out_point" => (Applicable::Actors(&["Video"]), F32, Duration),
    "fit" => (Applicable::Actors(&["Video"]), String),
    "crop" => (Applicable::Actors(&["Video"]), Vec4, Vec4),
    "end_behavior" => (Applicable::Actors(&["Video"]), String),
    "rate" => (Applicable::Actors(&["Emitter"]), F32),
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
    "elevation" => (Applicable::Everything, F32),
    "contact_shadow" => (Applicable::Everything, Generic),
    "xyz" => (Applicable::Actors(&["Group", "Plane", "Box3D", "Sphere", "Line", "Arrow", "PlotCurve", "SurfacePlot", "Cylinder", "Mesh3D"]), Generic, Vec3),
    "rotate_deg" => (Applicable::Actors(&["Group", "Plane", "Box3D", "Sphere", "Line", "Arrow", "PlotCurve", "SurfacePlot", "Cylinder", "Mesh3D"]), Generic, Vec3),
    "view" => (Applicable::Actors(&["Space3D"]), Generic),
    "mount" => (Applicable::Actors(&["Plane"]), String),
    "radius" => (Applicable::Actors(&["Sphere", "Ellipse", "Cylinder"]), F32),
    "shade" => (Applicable::Actors(&["Box3D", "Sphere", "SurfacePlot", "Cylinder", "Mesh3D"]), String),
    "order" => (Applicable::Actors(&["Space3D"]), String),
    "light_dir" => (Applicable::Actors(&["Space3D"]), Generic, Vec3),
    "double_sided" => (Applicable::Actors(&["Plane"]), Bool),
    "texture" => (Applicable::Actors(&["Mesh3D"]), String),
    "unit_scale" => (Applicable::Actors(&["Mesh3D"]), F32),
}

/// The descriptor for `name`, when it is a built-in property.
pub fn descriptor(name: &str) -> Option<&'static PropertyDescriptor> {
    PROPERTY_DESCRIPTORS.iter().find(|d| d.name == name)
}

/// The [`PropertyId`] for `name` — its index in [`PROPERTY_DESCRIPTORS`].
pub fn descriptor_id(name: &str) -> Option<PropertyId> {
    PROPERTY_DESCRIPTORS
        .iter()
        .position(|d| d.name == name)
        .map(|index| PropertyId(index as u32))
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
