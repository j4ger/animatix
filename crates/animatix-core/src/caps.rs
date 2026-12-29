//! The capability vocabulary shared by the built-in catalog, engine, and tooling.
//! These enums grow only when the engine learns a new *behaviour*; primitives
//! are data, not variants.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

/// Engine capabilities that determine which subsystems consume a primitive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrimitiveCapabilities {
    /// Emits text glyph paths.
    pub text_paths: bool,
    /// Emits vector paths.
    pub vector_paths: bool,
    /// Carries raster image payload.
    pub image_payload: bool,
    /// Participates in layout containers.
    pub layout_container: bool,
    /// Emits plot geometry.
    pub plot_geometry: bool,
    /// Hosts plot-curve children in a math coordinate system.
    pub plot_host: bool,
    /// Is a container primitive.
    pub is_container: bool,
    /// Is a vector shape.
    pub is_shape: bool,
    /// Directly emits visual ink or content (stroke, fill, glyphs, raster pixels, or plot marks).
    pub has_visual_content: bool,
    /// Primarily drawn via stroke rather than fill (e.g. Line, Arrow, PlotCurve).
    pub stroke_primary: bool,
    /// Has callout-style targeted leader line and label geometry.
    pub callout: bool,
    /// Manages and displays a series legend.
    pub legend_host: bool,
    /// Intrinsically time-dependent evaluation (e.g. Captions, Cue).
    pub time_dependent: bool,
    /// Carries a `transcript` file property parsed by the speech pre-pass (Audio, Captions).
    pub transcript: bool,
    /// Supports direct declaration-time property evaluation without a full scene environment.
    pub direct_decl_eval: bool,
    /// Emits procedural particle streams (`Emitter`).
    pub particle_emitter: bool,
    /// Captures a frozen 2D actor exposure refreshed via `capture()` (`Snapshot`).
    pub snapshot_host: bool,
    /// Continuous color scale bar targeting an actor label (`Colorbar`), distinct from `legend_host`.
    pub colorbar: bool,
    /// Individual timed subtitle cue inside a `Captions` container (`Cue`).
    pub caption_cue: bool,
}

impl PrimitiveCapabilities {
    /// No capabilities at all: every flag is `false`.
    ///
    /// This is the `const` base for struct-update syntax (`..PrimitiveCapabilities::NONE`)
    /// in catalog tables; [`Default`] is equivalent but not usable in const contexts.
    pub const NONE: Self = Self {
        text_paths: false,
        vector_paths: false,
        image_payload: false,
        layout_container: false,
        plot_geometry: false,
        plot_host: false,
        is_container: false,
        is_shape: false,
        has_visual_content: false,
        stroke_primary: false,
        callout: false,
        legend_host: false,
        time_dependent: false,
        transcript: false,
        direct_decl_eval: false,
        particle_emitter: false,
        snapshot_host: false,
        colorbar: false,
        caption_cue: false,
    };

    /// Whether a primitive with these capabilities and category emits visual
    /// content, including the default inference for non-container primitives.
    pub const fn inferred_has_visual_content(self, category: ActorCategory) -> bool {
        self.has_visual_content
            || (!self.is_container
                && (self.is_shape
                    || self.text_paths
                    || self.image_payload
                    || self.vector_paths
                    || self.plot_geometry
                    || self.plot_host
                    || matches!(
                        category,
                        ActorCategory::Shape
                            | ActorCategory::Text
                            | ActorCategory::Plot
                            | ActorCategory::Annotation
                    )))
    }
}

/// Canonical `.amx` type names of the generic layout containers.
pub const LAYOUT_CONTAINER_TYPES: [&str; 4] = ["Row", "Col", "Grid", "Stack"];

/// Layout strategy for built-in layout container primitives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum LayoutKind {
    /// Horizontal flow container (`Row`).
    Row,
    /// Vertical flow container (`Col`).
    Col,
    /// 2D grid flow container (`Grid`).
    Grid,
    /// Z-ordered overlapping stack container (`Stack`).
    Stack,
}

impl LayoutKind {
    /// Canonical `.amx` type name for this layout container.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Row => "Row",
            Self::Col => "Col",
            Self::Grid => "Grid",
            Self::Stack => "Stack",
        }
    }

    /// Resolve a canonical `.amx` container type name to its [`LayoutKind`].
    pub fn from_type_name(name: &str) -> Option<Self> {
        match name {
            "Row" => Some(Self::Row),
            "Col" => Some(Self::Col),
            "Grid" => Some(Self::Grid),
            "Stack" => Some(Self::Stack),
            _ => None,
        }
    }

    /// Returns `true` for flow/grid layout containers (`Row`, `Col`, `Grid`) that arrange siblings without intentional overlap.
    pub const fn is_flow(self) -> bool {
        matches!(self, Self::Row | Self::Col | Self::Grid)
    }

    /// Returns `true` for the z-ordered overlapping stack container (`Stack`).
    pub const fn is_stack(self) -> bool {
        matches!(self, Self::Stack)
    }
}

/// Child-rendering strategy selected by a primitive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ChildProcessingKind {
    /// Render children through the normal scene graph recursion.
    #[default]
    Generic,
    /// Render children to an offscreen texture and apply an effect chain.
    Filter,
    /// Apply a chain to the rendered backdrop and composite the children above it.
    Backdrop,
    /// Clip children to a mask shape.
    Mask,
    /// Aggregate Cue children and speech-synced text rendering.
    Captions,
}

/// Specific shape geometry variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ShapeKind {
    /// Axis-aligned rectangle.
    Rect,
    /// Ellipse (or circle).
    Ellipse,
    /// Straight line segment.
    Line,
    /// Closed polygon.
    Polygon,
    /// Arbitrary Bézier path.
    Path,
    /// Arrow with a dedicated arrowhead.
    Arrow,
}

impl ShapeKind {
    /// All six built-in vector shape kinds in canonical catalog order.
    pub const ALL: [Self; 6] = [
        Self::Rect,
        Self::Ellipse,
        Self::Line,
        Self::Arrow,
        Self::Polygon,
        Self::Path,
    ];

    /// Canonical `.amx` primitive type name for this vector shape kind.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rect => "Rect",
            Self::Ellipse => "Ellipse",
            Self::Line => "Line",
            Self::Polygon => "Polygon",
            Self::Path => "Path",
            Self::Arrow => "Arrow",
        }
    }

    /// Resolve a canonical `.amx` vector shape type name to its [`ShapeKind`].
    pub fn from_type_name(name: &str) -> Option<Self> {
        match name {
            "Rect" => Some(Self::Rect),
            "Ellipse" => Some(Self::Ellipse),
            "Line" => Some(Self::Line),
            "Polygon" => Some(Self::Polygon),
            "Path" => Some(Self::Path),
            "Arrow" => Some(Self::Arrow),
            _ => None,
        }
    }

    /// True when the primitive paints from `stroke_color` alone, so an authored
    /// `color:` inherits from it; `Arrow` qualifies despite its filled head.
    pub fn is_stroke_only(self) -> bool {
        matches!(self, Self::Line | Self::Arrow)
    }
}

/// Which plot family a plot primitive belongs to, carried to the engine through
/// `PrimitiveFamilyDescriptor` — no `ty == "VectorField"` string compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum PlotKind {
    /// A sampled function curve (cartesian/polar/parametric/implicit).
    Curve,
    /// A 2-argument vector field `(x, y) => (u, v)`.
    VectorField,
    /// A 2-argument scalar field drawn as a density map.
    Heatmap,
    /// A 2-argument scalar field drawn as iso-contour lines.
    ContourSet,
    /// A Cartesian coordinate plane with grid lines and axes.
    NumberPlane,
    /// A categorical bar chart driven by a `data` dataset.
    BarChart,
    /// A 2D scatter plot driven by `points` or `data`.
    ScatterPlot,
}

/// The text engine backing a text-like actor; mirrors the renderer's
/// `text`-feature-gated kinds so capabilities work in render-independent builds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum TextKind {
    /// Plain styled text.
    #[default]
    Text,
    /// Prebaked rolling counter (`Counter`): the digit strip is prebaked at build.
    Counter,
    /// Mathematical formula (`Math` primitive, AsciiMath).
    Math,
    /// Code block.
    Code,
}

impl TextKind {
    /// Canonical `.amx` type name for this text primitive.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Counter => "Counter",
            Self::Math => "Math",
            Self::Code => "Code",
        }
    }
}

/// Built-in media payload kind carried through [`PrimitiveArchetype::Media`] and [`ActorCaps::media`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum MediaKind {
    /// Raster image (`Image`).
    Image,
    /// Vector SVG asset (`Svg`).
    Svg,
    /// Audio track (`Audio`).
    Audio,
    /// Timeline-scheduled video clip (`Video`).
    Video,
}

/// Mutually exclusive structural role of a primitive.
///
/// Replaces ad-hoc `shape`/`text`/`plot`/`stroke_path`/`connector` fields on
/// [`crate::builtins::PrimitiveInfo`] so impossible combinations (such as a
/// primitive being both a shape and a plot) cannot be represented.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum PrimitiveArchetype {
    /// Vector shape with concrete geometry and stroke-path flag.
    Shape { kind: ShapeKind, stroke_path: bool },
    /// Text-engine-backed actor (`Text`, `Code`, `Math`, `Counter`).
    Text(TextKind),
    /// Plot family member (`PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`).
    Plot { kind: PlotKind, stroke_path: bool },
    /// Smart connector whose declaration properties populate connector geometry lanes.
    Connector,
    /// Media payload actor (`Image`, `Svg`, `Audio`, `Video`, or `None` for custom media extensions).
    Media(Option<MediaKind>),
    /// Layout, structural, spatial, or effect container.
    Container,
    /// General-purpose, annotation, plot-host, or custom extension primitive.
    Generic { stroke_path: bool },
}

impl Default for PrimitiveArchetype {
    fn default() -> Self {
        Self::Generic { stroke_path: false }
    }
}

impl PrimitiveArchetype {
    /// Concrete shape geometry, when this archetype is [`Self::Shape`].
    pub const fn shape_kind(self) -> Option<ShapeKind> {
        match self {
            Self::Shape { kind, .. } => Some(kind),
            _ => None,
        }
    }

    /// Backing text engine kind, when this archetype is [`Self::Text`].
    pub const fn text_kind(self) -> Option<TextKind> {
        match self {
            Self::Text(kind) => Some(kind),
            _ => None,
        }
    }

    /// Plot family kind, when this archetype is [`Self::Plot`].
    pub const fn plot_kind(self) -> Option<PlotKind> {
        match self {
            Self::Plot { kind, .. } => Some(kind),
            _ => None,
        }
    }

    /// Concrete media family kind, when this archetype is [`Self::Media`].
    pub const fn media_kind(self) -> Option<MediaKind> {
        match self {
            Self::Media(kind) => kind,
            _ => None,
        }
    }

    /// Whether this archetype renders as a stroke-based path.
    pub const fn is_stroke_path(self) -> bool {
        match self {
            Self::Shape { stroke_path, .. }
            | Self::Plot { stroke_path, .. }
            | Self::Generic { stroke_path } => stroke_path,
            Self::Connector => true,
            Self::Text(_) | Self::Media(_) | Self::Container => false,
        }
    }

    /// Whether declaration properties populate the connector geometry lanes.
    pub const fn is_connector(self) -> bool {
        matches!(self, Self::Connector)
    }
}

/// High-level category for grouping actors in UI palettes and docs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ActorCategory {
    /// Geometric shapes (rect, ellipse, etc.).
    #[default]
    Shape,
    /// Text and typographic actors.
    Text,
    /// Image, SVG, and audio actors.
    Media,
    /// Plot and graph actors.
    Plot,
    /// Layout containers (row, column, grid, etc.).
    Container,
    /// Annotations and callouts.
    Annotation,
}

impl ActorCategory {
    /// Human-readable label for this category.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Shape => "Shapes",
            Self::Text => "Text",
            Self::Media => "Media",
            Self::Plot => "Plots",
            Self::Container => "Containers",
            Self::Annotation => "Annotations",
        }
    }
}

/// What the engine needs to know about an actor's kind. Derived once at identity
/// time, so frame-time checks are `Copy` field reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ActorCaps {
    /// UI category (Shapes, Text, Media, Plots, Containers, Annotations).
    pub category: ActorCategory,
    /// How children of this actor are processed (generic/mask/filter/backdrop/captions).
    pub child_processing: ChildProcessingKind,
    /// The concrete shape geometry, for the six shape primitives.
    pub shape: Option<ShapeKind>,
    /// The text engine backing this actor, for text-like primitives.
    pub text: Option<TextKind>,
    /// The layout strategy for layout container primitives (`Row`, `Col`, `Grid`, `Stack`).
    pub layout: Option<LayoutKind>,
    /// Coordinate-domain and 3D/container spatial role.
    pub spatial: crate::spatial::SpatialRole,
    /// Plot family kind, for plot primitives.
    pub plot: Option<PlotKind>,
    /// Media payload kind, for built-in media primitives (`Image`, `Svg`, `Audio`, `Video`).
    pub media: Option<MediaKind>,
    /// Renders as a vector shape.
    pub is_shape: bool,
    /// Renders as a stroke-based path (shapes and `PlotCurve`).
    pub stroke_path: bool,
    /// Produces text paths (text, code, math).
    pub text_paths: bool,
    /// Produces morphable vector paths.
    pub vector_paths: bool,
    /// Carries a raster image payload (`Image`).
    pub image_payload: bool,
    /// Participates in parent layout as a row/column/grid/stack.
    pub layout_container: bool,
    /// Is a container of children.
    pub is_container: bool,
    /// Hosts time-varying plot geometry.
    pub plot_geometry: bool,
    /// Is the `Graph` coordinate host.
    pub plot_host: bool,
    /// Directly renders visual stroke, fill, glyphs, raster pixels, or plot marks.
    pub has_visual_content: bool,
    /// Primarily drawn via stroke rather than fill (e.g. Line, Arrow, PlotCurve).
    pub stroke_primary: bool,
    /// Has callout-style targeted leader line and label geometry.
    pub callout: bool,
    /// Has smart connector geometry lanes.
    pub connector: bool,
    /// Manages and displays a series legend.
    pub legend_host: bool,
    /// Intrinsically time-dependent evaluation (e.g. Captions, Cue).
    pub time_dependent: bool,
    /// Carries a `transcript` file property parsed by the speech pre-pass (Audio, Captions).
    pub transcript: bool,
    /// Emits procedural particle streams (`Emitter`).
    pub particle_emitter: bool,
    /// Captures a frozen 2D actor exposure refreshed via `capture()` (`Snapshot`).
    pub snapshot_host: bool,
    /// Continuous color scale bar targeting an actor label (`Colorbar`).
    pub colorbar: bool,
    /// Individual timed subtitle cue inside a `Captions` container (`Cue`).
    pub caption_cue: bool,
}

impl ActorCaps {
    /// Whether this actor applies an effect chain to its children or backdrop.
    pub fn is_effect_scope(&self) -> bool {
        matches!(
            self.child_processing,
            ChildProcessingKind::Filter | ChildProcessingKind::Backdrop
        )
    }

    /// `true` when the GUI should offer to nest new actors inside this container:
    /// a container whose children render through generic recursion.
    pub fn is_nestable_container(&self) -> bool {
        self.is_container && self.child_processing == ChildProcessingKind::Generic
    }

    /// Returns `true` if this actor is a plain structural group (no layout semantics).
    #[inline]
    pub fn is_group_like(&self) -> bool {
        self.is_container
            && !self.layout_container
            && self.child_processing == ChildProcessingKind::Generic
    }

    /// Returns `true` if this actor directly renders visual ink of its own.
    pub fn renders_visual_content(&self) -> bool {
        self.has_visual_content
    }

    /// Default stroke width: 2.0 for stroke-primary actors (visible outline),
    /// 0.0 for filled shapes (avoids edge artifacts).
    pub fn default_stroke_width(&self) -> f32 {
        if self.stroke_primary { 2.0 } else { 0.0 }
    }

    /// Returns `true` if this actor is a layout container (e.g. Row, Col, Grid, Stack).
    #[inline]
    pub fn is_layout_container(&self) -> bool {
        self.layout_container
    }

    /// Returns `true` if this actor is a flow/grid layout container (`Row`, `Col`, `Grid`).
    #[inline]
    pub fn is_flow_layout_container(&self) -> bool {
        self.layout.is_some_and(LayoutKind::is_flow)
    }

    /// Returns `true` if this actor is an overlapping `Stack` layout container.
    #[inline]
    pub fn is_stack_container(&self) -> bool {
        self.layout.is_some_and(LayoutKind::is_stack)
    }

    /// Returns `true` if this actor renders speech-synced captions (`Captions`).
    #[inline]
    pub fn is_captions(&self) -> bool {
        self.child_processing == ChildProcessingKind::Captions
    }

    /// Returns `true` if this actor is a procedural particle emitter (`Emitter`).
    #[inline]
    pub fn is_particle_emitter(&self) -> bool {
        self.particle_emitter
    }

    /// Returns `true` if this actor is a built-in `Audio` media track.
    #[inline]
    pub fn is_audio(&self) -> bool {
        self.media == Some(MediaKind::Audio)
    }

    /// Returns `true` if this actor is a built-in `Video` media clip.
    #[inline]
    pub fn is_video(&self) -> bool {
        self.media == Some(MediaKind::Video)
    }

    /// Returns `true` if this actor is a built-in `Svg` media element.
    #[inline]
    pub fn is_svg(&self) -> bool {
        self.media == Some(MediaKind::Svg)
    }

    /// Returns `true` if this actor is a URL-backed visual media element (`Image` or `Svg`).
    #[inline]
    pub fn is_url_media(&self) -> bool {
        matches!(self.media, Some(MediaKind::Image | MediaKind::Svg))
    }

    /// Canonical `(type_name, default_unnamed_label)` for primitives that accept
    /// `{ prop: value }` block-property shorthand declarations (`Svg`, `Image`, `Callout`).
    #[inline]
    pub const fn block_prop_shorthand(&self) -> Option<(&'static str, &'static str)> {
        match self.media {
            Some(MediaKind::Svg) => Some(("Svg", "unnamed_svg")),
            Some(MediaKind::Image) => Some(("Image", "unnamed_image")),
            _ if self.callout => Some(("Callout", "unnamed_callout")),
            _ => None,
        }
    }

    /// Returns `true` if this actor references another actor via a string `target` label (`Callout`, `Colorbar`).
    #[inline]
    pub fn targets_actor_label(&self) -> bool {
        self.callout || self.colorbar
    }

    /// Returns `true` if this actor takes a declaration-time `source: Actor` binding (`Snapshot`, `Space3D`).
    #[inline]
    pub fn is_actor_source_owner(&self) -> bool {
        self.snapshot_host || self.spatial == crate::spatial::SpatialRole::Space
    }

    /// Returns `true` if this actor hosts plot curves in a math coordinate system (`Graph`).
    #[inline]
    pub fn is_graph_host(&self) -> bool {
        self.plot_host
    }

    /// Returns `true` if this actor is a plot or chart primitive.
    #[inline]
    pub fn is_plot(&self) -> bool {
        self.plot_geometry || self.plot_host
    }

    /// Returns `true` if this actor is a plot curve (not the coordinate host).
    #[inline]
    pub fn is_plot_curve(&self) -> bool {
        self.plot_geometry && !self.plot_host
    }

    /// Returns `true` if this container recurses into children for action expansion.
    #[inline]
    pub fn is_recursive_container(&self) -> bool {
        self.layout_container || self.is_container
    }

    /// Whether this actor has a visual or structural box that should occupy a
    /// place in a parent layout. Geometry-free markers such as Anchor are
    /// excluded without relying on their authored type name.
    pub fn participates_in_layout(&self) -> bool {
        self.has_visual_content || self.is_container
    }
}

/// Declares which actors a property applies to. Capability variants read
/// [`ActorCaps`]; [`Applicable::Actors`] matches authored type names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applicable {
    /// Applies to every actor kind including Group.
    Everything,
    /// Applies to all shape kinds.
    AllShapes,
    /// All actors with stroke-based path rendering (shapes + `PlotCurve`).
    AllStrokePaths,
    /// Applies to all shapes except Line (fill-related properties).
    AllShapesExceptLine,
    /// Applies to shapes and text-like actors with fillable/colorable content.
    AllDrawables,
    /// Applies to shapes, image, plots, layout containers, and effect scopes.
    SizedActors,
    /// Applies to specific shape kinds.
    ShapeKinds(&'static [ShapeKind]),
    /// Applies to the listed authored actor type names.
    Actors(&'static [&'static str]),
    /// Applies to scopes with this resolved child-rendering strategy.
    ChildProcessing(ChildProcessingKind),
    /// Applies to text-engine actors (Text, Code, Math).
    TextLike,
    /// Applies to every actor except text-engine actors.
    ExceptTextLike,
    /// Applies to every actor except the listed authored types.
    ExceptActors(&'static [&'static str]),
    /// Applies to non-text actors except the listed authored types.
    ExceptTextLikeExceptActors(&'static [&'static str]),
    /// Applies to actors hosting time-varying plot geometry.
    PlotGeometry,
    /// Applies to the math coordinate host (Graph).
    PlotHost,
    /// Applies to series legend hosts.
    LegendHost,
    /// Applies to callouts with targeted leader line and label geometry.
    Callout,
    /// Applies to layout containers (Row, Col, Stack, Grid).
    LayoutContainers,
    /// Applies when any child applicability matches.
    Any(&'static [Applicable]),
    /// Declared on the owning primitive card(s)' [`crate::builtins::PrimitiveInfo::own_properties`].
    PrimitiveOwned,
    /// Never shown in the inspector (build-time only, aliases, compounds).
    Never,
}

impl Applicable {
    pub fn includes(self, caps: &ActorCaps, actor_type: &str) -> bool {
        match self {
            Applicable::Everything => true,
            Applicable::AllShapes => caps.shape.is_some(),
            Applicable::AllStrokePaths => caps.stroke_path,
            Applicable::AllShapesExceptLine => caps.shape.is_some_and(|sk| sk != ShapeKind::Line),
            Applicable::AllDrawables => caps.has_visual_content,
            Applicable::SizedActors => {
                caps.is_shape
                    || caps.image_payload
                    || caps.plot_geometry
                    || (caps.layout_container
                        && caps.child_processing == ChildProcessingKind::Generic)
                    || caps.is_effect_scope()
            },
            Applicable::ShapeKinds(kinds) => caps.shape.is_some_and(|sk| kinds.contains(&sk)),
            Applicable::Actors(actors) => actors.contains(&actor_type),
            Applicable::ChildProcessing(kind) => caps.child_processing == kind,
            Applicable::TextLike => caps.text.is_some(),
            Applicable::ExceptTextLike => caps.text.is_none(),
            Applicable::ExceptActors(actors) => !actors.contains(&actor_type),
            Applicable::ExceptTextLikeExceptActors(actors) => {
                caps.text.is_none() && !actors.contains(&actor_type)
            },
            Applicable::PlotGeometry => caps.plot_geometry,
            Applicable::PlotHost => caps.plot_host,
            Applicable::LegendHost => caps.legend_host,
            Applicable::Callout => caps.callout,
            Applicable::LayoutContainers => {
                caps.layout_container && caps.child_processing == ChildProcessingKind::Generic
            },
            Applicable::Any(children) => {
                children.iter().any(|child| child.includes(caps, actor_type))
            },
            Applicable::PrimitiveOwned | Applicable::Never => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_visual_content_classification() {
        let visual = ActorCaps {
            has_visual_content: true,
            ..Default::default()
        };
        assert!(visual.renders_visual_content());

        let non_visual = ActorCaps {
            has_visual_content: false,
            ..Default::default()
        };
        assert!(!non_visual.renders_visual_content());
    }

    #[test]
    fn default_stroke_width_classification() {
        let stroke_primary = ActorCaps {
            stroke_primary: true,
            ..Default::default()
        };
        assert_eq!(stroke_primary.default_stroke_width(), 2.0);

        let fill_primary = ActorCaps {
            stroke_primary: false,
            ..Default::default()
        };
        assert_eq!(fill_primary.default_stroke_width(), 0.0);
    }

    #[test]
    fn group_like_classification() {
        let group = ActorCaps {
            is_container: true,
            layout_container: false,
            child_processing: ChildProcessingKind::Generic,
            ..Default::default()
        };
        assert!(group.is_group_like());

        let layout = ActorCaps {
            is_container: true,
            layout_container: true,
            child_processing: ChildProcessingKind::Generic,
            ..Default::default()
        };
        assert!(!layout.is_group_like());

        let filter = ActorCaps {
            is_container: true,
            layout_container: false,
            child_processing: ChildProcessingKind::Filter,
            ..Default::default()
        };
        assert!(!filter.is_group_like());
    }

    #[test]
    fn applicable_capability_variants() {
        let plot_host = ActorCaps {
            plot_host: true,
            ..Default::default()
        };
        assert!(Applicable::PlotHost.includes(&plot_host, "Graph"));
        assert!(!Applicable::PlotHost.includes(&ActorCaps::default(), "Rect"));

        let legend = ActorCaps {
            legend_host: true,
            ..Default::default()
        };
        assert!(Applicable::LegendHost.includes(&legend, "Legend"));
        assert!(!Applicable::LegendHost.includes(&ActorCaps::default(), "Rect"));

        let callout = ActorCaps {
            callout: true,
            ..Default::default()
        };
        assert!(Applicable::Callout.includes(&callout, "Callout"));
        assert!(!Applicable::Callout.includes(&ActorCaps::default(), "Line"));

        let row = ActorCaps {
            layout_container: true,
            child_processing: ChildProcessingKind::Generic,
            ..Default::default()
        };
        assert!(Applicable::LayoutContainers.includes(&row, "Row"));

        let backdrop = ActorCaps {
            layout_container: true,
            child_processing: ChildProcessingKind::Backdrop,
            ..Default::default()
        };
        assert!(!Applicable::LayoutContainers.includes(&backdrop, "Filter"));
    }
}
