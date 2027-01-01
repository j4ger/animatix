use super::*;
use crate::spatial::SpatialRole;

impl PrimitiveInfo {
    /// Set the placement and child coordinate behavior.
    pub const fn with_spatial(mut self, role: SpatialRole) -> Self {
        self.spatial = role;
        self
    }

    /// Mark this primitive as eligible for direct declaration-time evaluation.
    pub const fn with_direct_decl_eval(mut self) -> Self {
        self.capabilities.direct_decl_eval = true;
        self
    }

    /// A built-in card in `category` with `capabilities`: `Generic` child
    /// processing, no shape/text projection, no stroke, top-level. Refine
    /// with the builders below, or use a kind constructor ([`Self::new_shape`],
    /// [`Self::new_text`]) for the common families.
    pub const fn new(
        type_name: &'static str,
        display_name: &'static str,
        icon: &'static str,
        category: ActorCategory,
        capabilities: PrimitiveCapabilities,
    ) -> Self {
        let archetype = match category {
            ActorCategory::Media => PrimitiveArchetype::Media(None),
            ActorCategory::Container => PrimitiveArchetype::Container,
            _ => PrimitiveArchetype::Generic { stroke_path: false },
        };
        Self {
            type_name: Cow::Borrowed(type_name),
            display_name: Cow::Borrowed(display_name),
            category,
            icon_id: Cow::Borrowed(icon),
            advanced: false,
            capabilities,
            required_features: FeatureMask::NONE,
            child_processing: ChildProcessingKind::Generic,
            spatial: SpatialRole::Planar,
            archetype,
            doc: "",
            default_stub: None,
            positional_keys: &[],
            value_prop: None,
            own_properties: &[],
            named_content_slots: &[],
        }
    }

    /// A vector-shape card: shape capabilities, one [`ShapeKind`] geometry,
    /// stroke rendering.
    pub const fn new_shape(
        type_name: &'static str,
        display_name: &'static str,
        icon: &'static str,
        kind: ShapeKind,
    ) -> Self {
        let stroke_primary = matches!(kind, ShapeKind::Line | ShapeKind::Arrow);
        let mut capabilities = SHAPE_CAPS;
        capabilities.stroke_primary = stroke_primary;
        Self {
            type_name: Cow::Borrowed(type_name),
            display_name: Cow::Borrowed(display_name),
            category: ActorCategory::Shape,
            icon_id: Cow::Borrowed(icon),
            advanced: false,
            capabilities,
            required_features: FeatureMask::NONE,
            child_processing: ChildProcessingKind::Generic,
            spatial: SpatialRole::Planar,
            archetype: PrimitiveArchetype::Shape {
                kind,
                stroke_path: true,
            },
            doc: "",
            default_stub: None,
            positional_keys: &[],
            value_prop: None,
            own_properties: &[],
            named_content_slots: &[],
        }
    }

    /// A text-like card backed by one [`TextKind`] engine.
    pub const fn new_text(
        type_name: &'static str,
        display_name: &'static str,
        icon: &'static str,
        kind: TextKind,
    ) -> Self {
        let mut capabilities = TEXT_CAPS;
        if matches!(kind, TextKind::Counter) {
            capabilities.direct_decl_eval = false;
        }
        Self {
            type_name: Cow::Borrowed(type_name),
            display_name: Cow::Borrowed(display_name),
            category: ActorCategory::Text,
            icon_id: Cow::Borrowed(icon),
            advanced: false,
            capabilities,
            required_features: FeatureMask::NONE,
            child_processing: ChildProcessingKind::Generic,
            spatial: SpatialRole::Planar,
            archetype: PrimitiveArchetype::Text(kind),
            doc: "",
            default_stub: None,
            positional_keys: &[],
            value_prop: None,
            own_properties: &[],
            named_content_slots: &[],
        }
    }

    /// Attach author-facing documentation to this primitive card.
    pub const fn with_doc(mut self, doc: &'static str) -> Self {
        self.doc = doc;
        self
    }

    /// Attach a default snippet/stub to this primitive card.
    pub const fn with_stub(mut self, stub: &'static str) -> Self {
        self.default_stub = Some(stub);
        self
    }

    /// Declare the ordered property keys accepted positionally by `Type(...)`.
    pub const fn with_positional_keys(mut self, keys: &'static [&'static str]) -> Self {
        self.positional_keys = keys;
        self
    }

    /// Declare the primary property targeted by direct assignment `actor = expr`.
    pub const fn with_value_prop(mut self, prop: &'static str) -> Self {
        self.value_prop = Some(prop);
        self
    }

    /// Declare the optional engine feature this primitive needs.
    pub const fn requires(mut self, features: FeatureMask) -> Self {
        self.required_features = features;
        self
    }

    /// Move the card into the palette's "advanced" submenu.
    pub const fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }

    /// Override the structural archetype directly.
    pub const fn with_archetype(mut self, archetype: PrimitiveArchetype) -> Self {
        self.archetype = archetype;
        self
    }

    /// Declare actor-exclusive properties owned directly by this primitive card.
    pub const fn with_own_properties(mut self, props: &'static [&'static str]) -> Self {
        self.own_properties = props;
        self
    }

    /// Declare named non-face content slots accepted by this primitive (e.g. `@clip`, `@label`).
    pub const fn with_named_content_slots(mut self, slots: &'static [&'static str]) -> Self {
        self.named_content_slots = slots;
        self
    }

    /// Mark the card stroke-based.
    pub const fn stroked(mut self) -> Self {
        self.archetype = match self.archetype {
            PrimitiveArchetype::Shape { kind, .. } => PrimitiveArchetype::Shape {
                kind,
                stroke_path: true,
            },
            PrimitiveArchetype::Plot { kind, .. } => PrimitiveArchetype::Plot {
                kind,
                stroke_path: true,
            },
            PrimitiveArchetype::Generic { .. } => PrimitiveArchetype::Generic { stroke_path: true },
            other => other,
        };
        self
    }

    /// Mark the card as one whose declaration properties the generic actor body
    /// writes into the connector geometry lanes (see [`Self::is_connector`]).
    pub const fn connector_geometry(mut self) -> Self {
        self.archetype = PrimitiveArchetype::Connector;
        self
    }

    /// Declare which plot family this card is (see [`Self::plot`]).
    pub const fn plot_kind(mut self, kind: PlotKind) -> Self {
        let stroke_path = self.archetype.is_stroke_path();
        self.archetype = PrimitiveArchetype::Plot { kind, stroke_path };
        self
    }

    /// Declare which built-in media family this card is (see [`Self::media`]).
    pub const fn media_kind(mut self, kind: MediaKind) -> Self {
        self.archetype = PrimitiveArchetype::Media(Some(kind));
        self
    }

    /// Mark the card as primarily stroke-drawn (e.g. Line, Arrow, Callout, PlotCurve, VectorField,
    /// ContourSet).
    pub const fn stroke_primary(mut self) -> Self {
        self.capabilities.stroke_primary = true;
        self
    }

    /// Mark the card as having callout geometry.
    pub const fn callout(mut self) -> Self {
        self.capabilities.callout = true;
        self
    }

    /// Mark the card as hosting a series legend.
    pub const fn legend_host(mut self) -> Self {
        self.capabilities.legend_host = true;
        self
    }

    /// Mark the card as intrinsically time-dependent (evaluation varies over time without keyframes).
    pub const fn time_dependent(mut self) -> Self {
        self.capabilities.time_dependent = true;
        self
    }

    /// Override the child-processing strategy (`Mask`/`Filter`/`Backdrop`/`Captions`).
    pub const fn with_child_processing(mut self, kind: ChildProcessingKind) -> Self {
        self.child_processing = kind;
        self
    }

    /// Attach a shape geometry variant to a card that is not declared through
    /// [`PrimitiveInfo::new_shape`], so a container can draw a surface of its own.
    pub const fn with_shape(mut self, kind: ShapeKind) -> Self {
        let stroke_path = self.archetype.is_stroke_path();
        self.archetype = PrimitiveArchetype::Shape { kind, stroke_path };
        self
    }
}

// ── The identity cards ──────────────────────────────────────────────────

// Shapes
pub static RECT: PrimitiveInfo =
    PrimitiveInfo::new_shape("Rect", "Rectangle", icon_glyphs::SQUARE, ShapeKind::Rect)
        .with_doc("Rectangle shape with fill and stroke.")
        .with_stub("size: (100, 100)")
        .with_positional_keys(&["size"]);
pub static ELLIPSE: PrimitiveInfo =
    PrimitiveInfo::new_shape("Ellipse", "Ellipse", icon_glyphs::CIRCLE_NOTCH, ShapeKind::Ellipse)
        .with_doc("Ellipse, circle, arc, or dot shape.")
        .with_stub("size: (100, 100)")
        .with_positional_keys(&["size"]);
pub static LINE: PrimitiveInfo =
    PrimitiveInfo::new_shape("Line", "Line", icon_glyphs::MINUS, ShapeKind::Line)
        .with_doc("Straight line segment between two endpoints.")
        .with_stub("from: (0, 0), to: (100, 0)")
        .with_positional_keys(&["from", "to"])
        .with_spatial(SpatialRole::Line);
pub static ARROW: PrimitiveInfo =
    PrimitiveInfo::new_shape("Arrow", "Arrow", icon_glyphs::ARROW_RIGHT, ShapeKind::Arrow)
        .with_doc("Directional arrow with customizable head and shaft.")
        .with_stub("from: (0, 0), to: (100, 0)")
        .with_positional_keys(&["from", "to"])
        .with_spatial(SpatialRole::Arrow);
pub static POLYGON: PrimitiveInfo =
    PrimitiveInfo::new_shape("Polygon", "Polygon", icon_glyphs::POLYGON, ShapeKind::Polygon)
        .with_doc("Polygon or regular polygon shape.")
        .with_stub("points: {(0, 0), (100, 0), (50, 80)}")
        .with_positional_keys(&["points"]);
pub static PATH: PrimitiveInfo =
    PrimitiveInfo::new_shape("Path", "Path", icon_glyphs::PEN, ShapeKind::Path)
        .with_doc("SVG path element.")
        .with_stub("commands: \"M 0 0 L 100 0\"")
        .with_positional_keys(&["commands"])
        .with_own_properties(&["icon"]);

// Text
pub static TEXT: PrimitiveInfo =
    PrimitiveInfo::new_text("Text", "Text", icon_glyphs::TEXT_T, TextKind::Text)
        .with_doc("Text element with content and styling properties.")
        .with_stub("text: \"Hello\"")
        .with_positional_keys(&["text"])
        .with_value_prop("text");
pub static CODE: PrimitiveInfo =
    PrimitiveInfo::new_text("Code", "Code", icon_glyphs::CODE, TextKind::Code)
        .requires(FeatureMask::NONE)
        .advanced()
        .with_doc("Code block with syntax highlighting.")
        .with_stub("code: \"let x = 1;\", language: \"rust\"")
        .with_positional_keys(&["text"])
        .with_value_prop("text");
pub static MATH: PrimitiveInfo =
    PrimitiveInfo::new_text("Math", "Math", icon_glyphs::FUNCTION, TextKind::Math)
        .requires(FeatureMask::NONE)
        .advanced()
        .with_doc(
            "Mathematical formula using AsciiMath notation (supports inline @name{...} terms).",
        )
        .with_stub("text: \"E = m @c2{c^2}\"")
        .with_positional_keys(&["text"])
        .with_value_prop("text")
        .with_own_properties(&[
            "highlight_color",
            "highlight_opacity",
            "highlight_padding",
            "highlight_radius",
        ]);
pub static COUNTER: PrimitiveInfo =
    PrimitiveInfo::new_text("Counter", "Counter", icon_glyphs::HASH, TextKind::Counter)
        .with_doc("Animated numerical counter with formatting and decimals.")
        .with_stub("value: 100")
        .with_positional_keys(&["value"])
        .with_value_prop("value")
        .with_own_properties(&["value", "prefix", "suffix", "decimals", "comma", "roll"]);

// Media
pub static IMAGE: PrimitiveInfo =
    PrimitiveInfo::new("Image", "Image", icon_glyphs::IMAGE, ActorCategory::Media, IMAGE_CAPS)
        .media_kind(MediaKind::Image)
        .requires(FeatureMask::IMAGE_DECODE)
        .with_doc("Raster image element.")
        .with_stub("source: \"image.png\"")
        .with_positional_keys(&["source"])
        .with_value_prop("source");
pub static SVG: PrimitiveInfo =
    PrimitiveInfo::new("Svg", "SVG", icon_glyphs::VECTOR_THREE, ActorCategory::Media, SVG_CAPS)
        .media_kind(MediaKind::Svg)
        .requires(FeatureMask::SVG)
        .advanced()
        .with_doc("SVG image element.")
        .with_stub("source: \"graphic.svg\"")
        .with_positional_keys(&["source"])
        .with_value_prop("source");
pub static AUDIO: PrimitiveInfo = PrimitiveInfo::new(
    "Audio",
    "Audio",
    icon_glyphs::SPEAKER_HIGH,
    ActorCategory::Media,
    AUDIO_CAPS,
)
.media_kind(MediaKind::Audio)
.advanced()
.with_doc("Audio track playback and synchronization element.")
.with_stub("source: \"sound.mp3\"")
.with_positional_keys(&["source"])
.with_value_prop("source");

pub static VIDEO: PrimitiveInfo = PrimitiveInfo::new(
    "Video",
    "Video",
    icon_glyphs::IMAGE,
    ActorCategory::Media,
    caps!(has_visual_content, time_dependent),
)
.media_kind(MediaKind::Video)
.with_doc("Timeline-scheduled local video clip.")
.with_stub("source: \"recording.mp4\"")
.with_positional_keys(&["source"])
.with_value_prop("source");

// Plots
pub static GRAPH: PrimitiveInfo =
    PrimitiveInfo::new("Graph", "Graph", icon_glyphs::CHART_BAR, ActorCategory::Plot, GRAPH_CAPS)
        .stroked()
        .with_doc("2D coordinate host with customizable axis domains and ticks.")
        .with_stub("x_domain: (0, 10), y_domain: (0, 10)");
pub static PLOT_CURVE: PrimitiveInfo = PrimitiveInfo::new(
    "PlotCurve",
    "Plot Curve",
    icon_glyphs::CHART_LINE_UP,
    ActorCategory::Plot,
    PLOT_CAPS,
)
.plot_kind(PlotKind::Curve)
.advanced()
.stroked()
.stroke_primary()
.with_doc("Plot curve with configurable sampling kind.")
.with_stub("func: (x) => sin(x)")
.with_positional_keys(&["func", "domain"])
.with_spatial(SpatialRole::Curve)
.with_own_properties(&["kind", "tolerance"]);
pub static VECTOR_FIELD: PrimitiveInfo = PrimitiveInfo::new(
    "VectorField",
    "Vector Field",
    icon_glyphs::ARROWS_OUT_CARDINAL,
    ActorCategory::Plot,
    PLOT_CAPS,
)
.plot_kind(PlotKind::VectorField)
.advanced()
.stroked()
.stroke_primary()
.with_doc("2D vector direction field visualization.")
.with_stub("func: (x, y) => (y, -x)")
.with_own_properties(&["density"]);
pub static HEATMAP: PrimitiveInfo =
    PrimitiveInfo::new("Heatmap", "Heatmap", icon_glyphs::GRADIENT, ActorCategory::Plot, PLOT_CAPS)
        .plot_kind(PlotKind::Heatmap)
        .advanced()
        .stroked()
        .with_doc("2D scalar density heatmap plot.")
        .with_stub("func: (x, y) => sin(x) * cos(y)");
pub static CONTOUR_SET: PrimitiveInfo = PrimitiveInfo::new(
    "ContourSet",
    "Contour Set",
    icon_glyphs::CHART_DONUT,
    ActorCategory::Plot,
    PLOT_CAPS,
)
.plot_kind(PlotKind::ContourSet)
.advanced()
.stroked()
.stroke_primary()
.with_doc("2D isocontour line plot.")
.with_stub("func: (x, y) => x^2 + y^2")
.with_own_properties(&["levels"]);
pub static NUMBER_PLANE: PrimitiveInfo = PrimitiveInfo::new(
    "NumberPlane",
    "Number Plane",
    icon_glyphs::SQUARES_FOUR,
    ActorCategory::Plot,
    PLOT_CAPS,
)
.plot_kind(PlotKind::NumberPlane)
.stroked()
.with_doc("Cartesian coordinate plane with grid lines and axes.")
.with_stub("x_domain: (-5, 5), y_domain: (-5, 5)");
pub static BAR_CHART: PrimitiveInfo = PrimitiveInfo::new(
    "BarChart",
    "Bar Chart",
    icon_glyphs::CHART_BAR,
    ActorCategory::Plot,
    PLOT_CAPS,
)
.plot_kind(PlotKind::BarChart)
.with_doc("Categorical bar chart visualization.")
.with_stub("data: {(\"A\", 10), (\"B\", 20)}")
.with_positional_keys(&["data"])
.with_own_properties(&[
    "bar_colors",
    "bar_width",
    "data",
    "direction",
    "max_value",
    "show_axis",
    "show_labels",
]);

// Containers
pub static ROW: PrimitiveInfo =
    PrimitiveInfo::new("Row", "Row", icon_glyphs::ROWS, ActorCategory::Container, CONTAINER_CAPS)
        .with_doc("Horizontal flex-like container for child actors.")
        .with_stub("gap: 10");
pub static COL: PrimitiveInfo = PrimitiveInfo::new(
    "Col",
    "Column",
    icon_glyphs::COLUMNS,
    ActorCategory::Container,
    CONTAINER_CAPS,
)
.with_doc("Vertical flex-like container for child actors.")
.with_stub("gap: 10");
pub static GRID: PrimitiveInfo = PrimitiveInfo::new(
    "Grid",
    "Grid",
    icon_glyphs::SQUARES_FOUR,
    ActorCategory::Container,
    CONTAINER_CAPS,
)
.with_doc("2D grid container with configurable columns and spacing.")
.with_stub("cols: 3, gap: 10")
.with_own_properties(&["cols"]);
pub static STACK: PrimitiveInfo = PrimitiveInfo::new(
    "Stack",
    "Stack",
    icon_glyphs::STACK,
    ActorCategory::Container,
    CONTAINER_CAPS,
)
.with_doc("Z-ordered overlapping layout container.");
pub static GROUP: PrimitiveInfo =
    PrimitiveInfo::new("Group", "Group", icon_glyphs::FOLDER, ActorCategory::Container, GROUP_CAPS)
        .with_direct_decl_eval()
        .with_doc("Structural grouping and transform inheritance without arranging children.")
        .with_spatial(SpatialRole::Group);
pub static ANCHOR: PrimitiveInfo = PrimitiveInfo::new(
    "Anchor",
    "Anchor",
    icon_glyphs::ARROWS_OUT_CARDINAL,
    ActorCategory::Annotation,
    PrimitiveCapabilities::NONE,
)
.with_doc("A named, non-visual point in canvas, model, or surface coordinates.")
.with_spatial(SpatialRole::Anchor);
pub static SPACE3D: PrimitiveInfo = PrimitiveInfo::new(
    "Space3D",
    "Space3D",
    icon_glyphs::FOLDER,
    ActorCategory::Container,
    GROUP_CAPS,
)
.with_doc("A model space with an orthographic or perspective view on the 2D canvas.")
.with_spatial(SpatialRole::Space);
const LIGHT_CAPS: crate::caps::PrimitiveCapabilities = crate::caps::PrimitiveCapabilities {
    has_visual_content: true,
    is_container: false,
    ..GROUP_CAPS
};
pub static LIGHT: PrimitiveInfo = PrimitiveInfo::new(
    "Light",
    "Light",
    icon_glyphs::GRADIENT,
    ActorCategory::Shape,
    LIGHT_CAPS,
)
.with_doc("An unshadowed local light inside Space3D (omnidirectional by default; set cone > 0 for a directional spotlight).")
.with_spatial(SpatialRole::Light)
.with_direct_decl_eval();
pub static PLANE: PrimitiveInfo =
    PrimitiveInfo::new("Plane", "Plane", icon_glyphs::FOLDER, ActorCategory::Container, GROUP_CAPS)
        .with_doc("A flat drawing surface in model coordinates.")
        .with_spatial(SpatialRole::Plane)
        .with_direct_decl_eval();
pub static BOX3D: PrimitiveInfo = PrimitiveInfo::new(
    "Box3D",
    "Box3D",
    icon_glyphs::FOLDER,
    ActorCategory::Container,
    crate::caps::PrimitiveCapabilities {
        has_visual_content: true,
        ..GROUP_CAPS
    },
)
.with_doc("A solid box with width, depth and height and six named artwork faces.")
.with_positional_keys(&["size"])
.with_spatial(SpatialRole::Box)
.with_direct_decl_eval();
pub static SPHERE: PrimitiveInfo = PrimitiveInfo::new(
    "Sphere",
    "Sphere",
    icon_glyphs::FOLDER,
    ActorCategory::Container,
    crate::caps::PrimitiveCapabilities {
        has_visual_content: true,
        ..GROUP_CAPS
    },
)
.with_doc("A solid sphere centered at `at`.")
.with_positional_keys(&["radius"])
.with_spatial(SpatialRole::Sphere)
.with_direct_decl_eval();
pub static CYLINDER: PrimitiveInfo = PrimitiveInfo::new(
    "Cylinder",
    "Cylinder",
    icon_glyphs::FOLDER,
    ActorCategory::Container,
    crate::caps::PrimitiveCapabilities {
        has_visual_content: true,
        ..GROUP_CAPS
    },
)
.with_doc("An upright solid cylinder with radius, axial height, and top and bottom artwork caps.")
.with_stub("radius: 30, height: 60")
.with_positional_keys(&["radius", "height"])
.with_spatial(SpatialRole::Cylinder)
.with_direct_decl_eval();
pub static TUBE: PrimitiveInfo = PrimitiveInfo::new(
    "Tube",
    "Tube",
    icon_glyphs::CHART_LINE_UP,
    ActorCategory::Plot,
    caps!(has_visual_content),
)
.with_doc("A circular solid swept along a parametric model-space curve in Space3D.")
.with_stub("func: (u) => (cos(u) * 16, sin(u) * 16, u * 2), domain: (0, 12.56), radius: 2")
.with_positional_keys(&["func", "domain"])
.with_spatial(SpatialRole::Tube);
pub static SURFACE_PLOT: PrimitiveInfo = PrimitiveInfo::new(
    "SurfacePlot",
    "Surface Plot",
    icon_glyphs::CHART_LINE_UP,
    ActorCategory::Plot,
    caps!(has_visual_content),
)
.with_doc(
    "Samples a height function (x, y) => z or a parametric surface (u, v) => (x, y, z) in Space3D.",
)
.with_spatial(SpatialRole::HeightField);
pub static MESH3D: PrimitiveInfo = PrimitiveInfo::new(
    "Mesh3D",
    "Mesh 3D",
    icon_glyphs::FOLDER,
    ActorCategory::Shape,
    caps!(is_container, has_visual_content),
)
.with_doc("A static STL or GLB model, or a named GLB mesh node, placed inside Space3D.")
.with_stub("source: \"model.glb\"")
.with_spatial(SpatialRole::Mesh)
.with_direct_decl_eval()
.requires(FeatureMask::IMAGE_DECODE);
pub static TORUS: PrimitiveInfo = PrimitiveInfo::new(
    "Torus",
    "Torus",
    icon_glyphs::FOLDER,
    ActorCategory::Container,
    crate::caps::PrimitiveCapabilities {
        has_visual_content: true,
        ..GROUP_CAPS
    },
)
.with_doc("A solid torus in the XY plane with major radius and tube radius.")
.with_stub("radius: 60, tube_radius: 18")
.with_spatial(SpatialRole::Torus)
.with_direct_decl_eval();
pub static EXTRUDE: PrimitiveInfo = PrimitiveInfo::new(
    "Extrude",
    "Extrude",
    icon_glyphs::FOLDER,
    ActorCategory::Container,
    crate::caps::PrimitiveCapabilities {
        has_visual_content: true,
        ..GROUP_CAPS
    },
)
.with_doc("Extrudes 2D child shapes along Z into a 3D solid with optional bevel.")
.with_stub("depth: 40")
.with_spatial(SpatialRole::Extrude);
pub static LATHE: PrimitiveInfo = PrimitiveInfo::new(
    "Lathe",
    "Lathe",
    icon_glyphs::FOLDER,
    ActorCategory::Container,
    crate::caps::PrimitiveCapabilities {
        has_visual_content: true,
        ..GROUP_CAPS
    },
)
.with_doc("Revolves a 2D child profile around the Z axis into a 3D solid.")
.with_stub("sweep: 360deg")
.with_spatial(SpatialRole::Lathe);
pub static SWEEP: PrimitiveInfo = PrimitiveInfo::new(
    "Sweep",
    "Sweep",
    icon_glyphs::FOLDER,
    ActorCategory::Container,
    crate::caps::PrimitiveCapabilities {
        has_visual_content: true,
        ..GROUP_CAPS
    },
)
.with_doc(
    "Sweeps a 2D closed child profile along a 3D spine curve using rotation-minimizing frames.",
)
.with_stub("segments: 32")
.with_spatial(SpatialRole::Sweep);
pub static LOFT: PrimitiveInfo = PrimitiveInfo::new(
    "Loft",
    "Loft",
    icon_glyphs::FOLDER,
    ActorCategory::Container,
    crate::caps::PrimitiveCapabilities {
        has_visual_content: true,
        ..GROUP_CAPS
    },
)
.with_doc("Smoothly lofts a watertight 3D solid across two or more ordered 2D profile children placed at 3D poses.")
.with_stub("segments: 16")
.with_spatial(SpatialRole::Loft);
pub static BOOLEAN: PrimitiveInfo = PrimitiveInfo::new(
    "Boolean",
    "Boolean",
    icon_glyphs::SQUARES_FOUR,
    ActorCategory::Container,
    crate::caps::PrimitiveCapabilities {
        has_visual_content: true,
        ..GROUP_CAPS
    },
)
.with_archetype(PrimitiveArchetype::Generic { stroke_path: true })
.with_doc("Domain-adaptive 2D/3D CSG boolean container (union, subtract, intersect).")
.with_stub("op: subtract")
.with_spatial(SpatialRole::Boolean)
.with_own_properties(&["op"]);
pub static MASK: PrimitiveInfo = PrimitiveInfo::new(
    "Mask",
    "Mask",
    icon_glyphs::MASK_HAPPY,
    ActorCategory::Container,
    GROUP_CAPS,
)
.advanced()
.with_child_processing(ChildProcessingKind::Mask)
.with_doc("Masking container that clips or mattes children via hard/feathered geometry, alpha, or luminance.")
.with_own_properties(&["clip", "invert", "keep_clip", "feather", "mask_mode"])
.with_named_content_slots(&["clip"]);
pub static FILTER: PrimitiveInfo = PrimitiveInfo::new(
    "Filter",
    "Filter",
    icon_glyphs::FILTERS,
    ActorCategory::Container,
    CONTAINER_CAPS,
)
.with_child_processing(ChildProcessingKind::Filter)
.with_doc("Applies a GPU effect chain to content or to the rendered backdrop.");

// Captions container & Cue sub-item
pub static CAPTIONS: PrimitiveInfo = PrimitiveInfo::new(
    "Captions",
    "Captions",
    icon_glyphs::ARTICLE,
    ActorCategory::Container,
    CAPTIONS_CAPS,
)
.with_child_processing(ChildProcessingKind::Captions)
.with_doc("Aggregates speech-synced subtitle cues with karaoke and kinetic styling.");

pub static CUE: PrimitiveInfo =
    PrimitiveInfo::new("Cue", "Cue", icon_glyphs::TEXT_T, ActorCategory::Text, CUE_CAPS)
        .with_doc("Individual timed subtitle cue inside a Captions container.")
        .with_stub("text: \"Subtitle\", start: 0s, end: 2s");

// Annotations
pub static CALLOUT: PrimitiveInfo = PrimitiveInfo::new(
    "Callout",
    "Callout",
    icon_glyphs::TEXT_T,
    ActorCategory::Annotation,
    ANNOTATION_CAPS,
)
.stroked()
.stroke_primary()
.callout()
.with_doc("Targeted leader line and annotation callout.")
.with_stub("to: (100, 100)")
.with_named_content_slots(&["label"]);
pub static COLORBAR: PrimitiveInfo = PrimitiveInfo::new(
    "Colorbar",
    "Colorbar",
    icon_glyphs::CHART_LINE_UP,
    ActorCategory::Annotation,
    PrimitiveCapabilities {
        colorbar: true,
        ..ANNOTATION_CAPS
    },
)
.with_doc("Continuous scientific color scale bar synchronized with a target plot or Graph.")
.with_stub("orientation: vertical");
pub static LEGEND: PrimitiveInfo = PrimitiveInfo::new(
    "Legend",
    "Legend",
    icon_glyphs::CHART_LINE_UP,
    ActorCategory::Annotation,
    ANNOTATION_CAPS,
)
.legend_host()
.with_doc("Color and series legend for plot and chart elements.");
pub static CONNECTOR: PrimitiveInfo = PrimitiveInfo::new(
    "Connector",
    "Connector",
    icon_glyphs::ARROW_RIGHT,
    ActorCategory::Annotation,
    ANNOTATION_CAPS,
)
.stroked()
.stroke_primary()
.connector_geometry()
.with_doc("Connecting line or curve between two actor anchors.")
.with_positional_keys(&["from", "to"])
.with_own_properties(&["routing", "arrow"]);

pub static SNAPSHOT: PrimitiveInfo = PrimitiveInfo::new(
    "Snapshot",
    "Snapshot",
    icon_glyphs::CIRCLE_NOTCH,
    ActorCategory::Shape,
    caps!(has_visual_content, time_dependent, snapshot_host),
)
.with_doc("A frozen vector exposure of a 2D actor. Refresh it with capture().")
.with_stub("source: subject");

pub static EMITTER: PrimitiveInfo = PrimitiveInfo::new(
    "Emitter",
    "Particle emitter",
    icon_glyphs::CIRCLE_NOTCH,
    ActorCategory::Shape,
    caps!(has_visual_content, time_dependent, particle_emitter),
)
.with_doc("Deterministic burst, stream and pulse particles, sampled at their birth positions.")
.with_stub("rate: 8, lifetime: 2s");

pub static SCATTER_PLOT: PrimitiveInfo = PrimitiveInfo::new(
    "ScatterPlot",
    "Scatter Plot",
    icon_glyphs::CIRCLE_NOTCH,
    ActorCategory::Plot,
    PLOT_CAPS,
)
.plot_kind(PlotKind::ScatterPlot)
.with_doc("2D scatter plot driven by points or (x, y[, value]) data tuples.")
.with_stub("points: {(0, 0), (1, 2), (2, 1)}")
.with_spatial(SpatialRole::Curve)
.with_own_properties(&["data"]);

pub static BRACE: PrimitiveInfo = PrimitiveInfo::new(
    "Brace",
    "Brace",
    icon_glyphs::MINUS,
    ActorCategory::Annotation,
    caps!(vector_paths, has_visual_content, direct_decl_eval),
)
.stroked()
.stroke_primary()
.with_doc("Symmetric curly brace annotation between two points with an optional label.")
.with_stub("from: (0, 0), to: (120, 0)")
.with_positional_keys(&["from", "to"])
.with_own_properties(&["direction"])
.with_named_content_slots(&["label"]);

/// The built-in primitive catalog.
///
/// The order here is presentation-only (palette grouping and docs tables).
/// The engine pairs behaviours with these cards by symbol in
/// `animatix::primitives::BUILT_INS`, so this list and that one cannot
/// drift positionally — only name-set drift is possible, which the
/// engine's `registry_matches_primitives` test pins.
pub static CATALOG: &[&PrimitiveInfo] = &[
    // Shapes
    &RECT,
    &ELLIPSE,
    &LINE,
    &ARROW,
    &POLYGON,
    &PATH,
    // Text
    &TEXT,
    &CODE,
    &MATH,
    &COUNTER,
    // Media
    &IMAGE,
    &SVG,
    &AUDIO,
    // Plots
    &GRAPH,
    &PLOT_CURVE,
    &VECTOR_FIELD,
    &HEATMAP,
    &CONTOUR_SET,
    &NUMBER_PLANE,
    &BAR_CHART,
    &SCATTER_PLOT,
    // Containers
    &ROW,
    &COL,
    &GRID,
    &STACK,
    &GROUP,
    &MASK,
    &FILTER,
    // Captions container & Cue sub-item
    &CAPTIONS,
    &CUE,
    // Annotations
    &CALLOUT,
    &LEGEND,
    &CONNECTOR,
    &BRACE,
    &VIDEO,
    &EMITTER,
    &SNAPSHOT,
    &SPACE3D,
    &LIGHT,
    &PLANE,
    &BOX3D,
    &SPHERE,
    &SURFACE_PLOT,
    &CYLINDER,
    &TUBE,
    &ANCHOR,
    &MESH3D,
    &TORUS,
    &EXTRUDE,
    &LATHE,
    &SWEEP,
    &LOFT,
    &BOOLEAN,
    &COLORBAR,
];

/// Built-in actor type aliases that lower to canonical [`CATALOG`] primitives.
pub static CIRCLE_ALIAS: ActorAliasInfo = ActorAliasInfo {
    alias_name: "Circle",
    target_type: "Ellipse",
    positional_keys: &["radius"],
    value_prop: None,
    doc: "Circle shape (alias of Ellipse; accepts positional radius).",
    default_stub: Some("radius: 50"),
    default_num_props: &[],
};

pub static CONE_ALIAS: ActorAliasInfo = ActorAliasInfo {
    alias_name: "Cone",
    target_type: "Cylinder",
    positional_keys: &["radius", "height"],
    value_prop: None,
    doc: "Cone 3D solid (alias of Cylinder with top_radius defaulted to 0).",
    default_stub: Some("radius: 30, height: 60"),
    default_num_props: &[("top_radius", 0.0)],
};

/// All built-in actor type aliases.
pub static ACTOR_ALIASES: &[&ActorAliasInfo] = &[&CIRCLE_ALIAS, &CONE_ALIAS];
