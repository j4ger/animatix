/// The set of all value types a property can carry: drives parsing,
/// interpolation, default selection, and injection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValueType {
    /// 32-bit floating-point value.
    F32,
    /// 32-bit unsigned integer value.
    U32,
    /// 2D vector value.
    Vec2,
    /// 3D model coordinates.
    Vec3,
    /// 4D vector value.
    Vec4,
    /// Color value (RGBA).
    Color,
    /// String value.
    String,
    /// Boolean value.
    Bool,
    /// Shape kind identifier.
    ShapeType,
    /// Placement mode for layout positioning.
    PlacementMode,
    /// Scene anchor point.
    SceneAnchor,
    /// Position binding configuration.
    PositionBinding,
    /// Morphing animation options.
    MorphOptions,
    /// Callout placement side.
    CalloutPlace,
    /// List of 2D points.
    PointList,
    /// List of floats (stroke dash pattern).
    F32List,
    /// A color ramp authored as a gradient paint.
    Gradient,
    /// List of drawing commands.
    CommandList,
    /// 2D affine transform.
    Transform,
    /// A property that produces builder-time side effects (no animated value).
    BuildTimeOnly,
    /// A tagged union of basic value types. Variants are tried in order.
    Union(&'static [ValueType]),
    /// A named sum type with optional payloads, e.g. `Bool | Str` choices.
    Sum(&'static [SumVariant]),
    /// A fixed set of allowed string choices.
    Enum(&'static [&'static str]),
}

/// Exact literal used to select a named sum variant before payload parsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SumLiteral {
    /// Boolean literal discriminator.
    Bool(bool),
    /// String literal discriminator.
    Str(&'static str),
}

/// One named variant in a [`ValueType::Sum`] schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SumVariant {
    /// Canonical variant name.
    pub name: &'static str,
    /// Payload type carried by this variant.
    pub value_type: ValueType,
    /// Optional exact literal that selects this variant before generic parsing.
    pub literal: Option<SumLiteral>,
}

/// Named variants for the generic `legend` property.
pub static LEGEND_SUM_VARIANTS: &[SumVariant] = &[
    SumVariant {
        name: "auto",
        value_type: ValueType::Bool,
        literal: Some(SumLiteral::Bool(true)),
    },
    SumVariant {
        name: "hidden",
        value_type: ValueType::Bool,
        literal: Some(SumLiteral::Bool(false)),
    },
    SumVariant {
        name: "label",
        value_type: ValueType::String,
        literal: None,
    },
];

pub use animatix_core::property::PropertyFlags;

impl ValueType {
    /// Whether a track of this kind blends continuously between keyframes.
    ///
    /// Only these kinds have a meaningful tween: discrete values (strings,
    /// booleans, integer enums, placement modes) snap, so a `yoyo` over one
    /// cannot show a round trip.
    pub fn is_interpolatable(self) -> bool {
        matches!(
            self,
            ValueType::F32
                | ValueType::Vec2
                | ValueType::Vec3
                | ValueType::Vec4
                | ValueType::Color
                | ValueType::Transform
                | ValueType::F32List
        )
    }
}

/// Declares how a property's value is READ at frame time (environment
/// injection, `_animating_*` flags), separate from how it is WRITTEN at build
/// time (parsing, keyframing via `field`). Most properties use `Field(field)`
/// matching the write target; aliases and derived sub-properties use the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReadSource {
    /// Read directly from the given track field. Default for most properties.
    Field(ActorField),
    /// Read from a track field and scale its numeric/Vec2 value (e.g. half-size -> full size).
    ScaledField {
        /// The storage field to read.
        field: ActorField,
        /// Multiplier applied to the read value.
        scale: f64,
    },
    /// Extract one component (0 = x, 1 = y) from a Vec2 field, optionally scaled.
    Component {
        /// The Vec2 storage field (e.g. Size).
        field: ActorField,
        /// Component index: 0 for x, 1 for y.
        index: usize,
        /// Multiplier applied after extraction (e.g. 2.0 for width = size.x * 2).
        scale: f64,
    },
    /// Sample the emitter's scheduled rate curve rather than a property track.
    EmitterRate,
    /// Read from a different field than the write target, e.g. write target
    /// `at` (a group handler) but frame-time value in `Position`.
    Alias(ActorField),
    /// Not readable from the track at frame time.
    None_,
}

impl ReadSource {
    /// Current frame-time value; `None` for `None_` or a field the entity lacks.
    pub fn read(
        &self,
        id: crate::timeline::EntityId,
        world: &crate::timeline::World,
        time_ms: u64,
    ) -> Option<crate::timeline::PropertyValue> {
        let read = |field| world.read_property_value(id, field, time_ms);
        match self {
            ReadSource::Field(f) | ReadSource::Alias(f) => read(*f),
            ReadSource::ScaledField { field, scale } => read(*field).map(|pv| match pv {
                crate::timeline::PropertyValue::Vec2(v) => crate::timeline::PropertyValue::Vec2([
                    v[0] * *scale as f32,
                    v[1] * *scale as f32,
                ]),
                crate::timeline::PropertyValue::F32(v) => {
                    crate::timeline::PropertyValue::F32(v * *scale as f32)
                },
                other => other,
            }),
            ReadSource::Component {
                field,
                index,
                scale,
            } => read(*field).map(|pv| {
                if let crate::timeline::PropertyValue::Vec2(v) = pv {
                    crate::timeline::PropertyValue::F32(v[*index] * *scale as f32)
                } else {
                    pv
                }
            }),
            ReadSource::EmitterRate => {
                world.emitter_rate_at(id, time_ms).map(crate::timeline::PropertyValue::F32)
            },
            ReadSource::None_ => None,
        }
    }

    /// Underlying storage field for `_animating_*` checks (`None` for `None_`).
    pub fn storage_field(&self) -> Option<ActorField> {
        match self {
            ReadSource::Field(f) | ReadSource::Alias(f) => Some(*f),
            ReadSource::ScaledField { field, .. } | ReadSource::Component { field, .. } => {
                Some(*field)
            },
            ReadSource::EmitterRate => None,
            ReadSource::None_ => None,
        }
    }
}

/// Identifies which storage location a property maps to. A flat enum over all
/// fields across every tier; the engine dispatches reads/writes by matching it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActorField {
    /// Absolute position in scene coordinates.
    Position,
    /// Offset applied during motion animations.
    MotionOffset,
    /// Local 2D pivot point for rotation, scale, tilt, and affine transforms.
    Pivot,
    /// Explicitly set size (may differ from layout size).
    Size,
    /// Size computed by the layout engine.
    LayoutSize,
    /// Rotation angle in radians.
    Rotation,
    /// Uniform scale factor.
    Scale,
    /// How the actor is placed relative to its container.
    PlacementMode,
    /// Binding that ties position to another actor or anchor.
    PositionBinding,

    /// Fill color.
    Color,
    /// Overall opacity multiplier.
    Opacity,
    /// Width of the stroke outline.
    StrokeWidth,
    /// Color of the stroke outline.
    StrokeColor,
    /// Optional color for hidden spans of a model-space stroke.
    HiddenStrokeColor,
    /// How much of the stroke is drawn (0–1).
    StrokeProgress,
    /// Opacity of the fill interior.
    FillOpacity,
    /// Options for shape morphing.
    MorphOptions,

    /// Kind of shape (line, circle, rectangle, etc.).
    ShapeType,
    /// Start point of a line shape.
    LineFrom,
    /// End point of a line shape.
    LineTo,
    /// Start and sweep angles for arc shapes.
    ArcAngles,
    /// Corner rounding radius for rectangles, in scene pixels.
    CornerRadius,
    /// Vertices for polygon shapes.
    Points,
    /// Drawing commands for path shapes.
    Commands,
    /// Cached vector paths after tessellation.
    VectorPaths,
    /// Arrowhead size for arrow shapes.
    HeadSize,
    /// Line cap style (butt = 0, round = 1, square = 2).
    LineCap,
    /// Line join style (miter = 0, round = 1, bevel = 2).
    LineJoin,
    /// Stroke dash pattern (segment/gap lengths in scene pixels).
    DashPattern,
    /// Phase offset into the dash pattern.
    DashOffset,
    /// Sibling drawing order within the same parent container (default 0; higher draws on top).
    ZIndex,
    /// Compositing blend mode for the node's subtree ("normal", "screen", …).
    Blend,
    /// Fill paint that ramps between colors.
    FillGradient,
    /// Stroke paint that ramps between colors.
    StrokeGradient,
    /// How a gradient behaves past its end stops.
    GradientExtend,
    /// Color space a gradient ramps through.
    GradientSpace,

    /// Raw text content.
    TextContent,
    /// Cached text glyph paths.
    TextPaths,
    /// Font family name.
    FontFamily,
    /// Font size in points.
    FontSize,
    /// Font weight (100–900).
    FontWeight,
    /// Font style ("normal" | "italic").
    FontStyle,
    /// Line height multiplier.
    LineHeight,
    /// Letter spacing in points.
    LetterSpacing,
    /// Word spacing in points.
    WordSpacing,
    /// Max width for text wrapping (0 = no wrap).
    TextMaxWidth,
    /// Text alignment ("left", "center", "right", "justify").
    TextAlign,
    /// Text anchor placement relative to 'at' ("left", "center", "right").
    TextAnchor,
    /// Overflow behavior ("visible", "clip", "ellipsis").
    Overflow,
    /// Highlighting language tag for `Code` actors (e.g. "rust"); empty = none.
    Language,

    /// Character reveal progress (0-1) for typewriter effect.
    CharProgress,

    /// Loaded image or video data.
    ImageData,
    /// Cached SVG tessellation paths.
    SvgPaths,
    /// Audio file path or URL.
    AudioSource,
    /// Audio volume multiplier.
    AudioVolume,

    /// Label position offset for callouts.
    LabelAt,
    /// Target actor path for targeted callout mode.
    CalloutTarget,
    /// Placement hint string for targeted callout.
    CalloutPlace,
    /// Standoff distance from tip to target.
    CalloutStandoff,
    /// Offset on the target side of the callout anchor.
    CalloutToOffset,

    /// Font ascent in scene units.
    Ascent,
    /// Font descent in scene units.
    Descent,
    /// Baseline offset from text center.
    Baseline,

    /// Highlight background color for equation fragments.
    HighlightColor,
    /// Highlight opacity for equation fragments.
    HighlightOpacity,
    /// Highlight padding for equation fragments.
    HighlightPadding,
    /// Highlight corner radius for equation fragments.
    HighlightRadius,

    /// 2D affine transform matrix.
    Transform,

    /// Minimum width constraint.
    MinWidth,
    /// Minimum height constraint.
    MinHeight,
    /// Maximum width constraint (layout item width; not the text wrap width).
    MaxItemWidth,
    /// Maximum height constraint.
    MaxHeight,

    /// Compound group for position binding resolution.
    PositionBindingGroup,
    /// Compound group for vector shape state resolution.
    VectorShapeGroup,
    /// Compound group for plot domain resolution.
    PlotDomainGroup,
    /// Compound group for container layout resolution.
    ContainerLayoutGroup,
    /// Generic tagged union storage, keyed by canonical property name.
    Tagged(&'static str),
    /// No storage field (build-time only, props-backed).
    NoStorage,
}

impl ActorField {
    /// Default `PropertyValue` for this field, or `None` for fields that cannot
    /// be keyframed directly (groups, compound types, generated paths).
    pub fn default_value(self) -> Option<crate::timeline::property_engine::PropertyValue> {
        use crate::timeline::animation_track::{DEFAULT_LAYOUT_HALF_SIZE, DEFAULT_WHITE};
        use crate::timeline::property_engine::PropertyValue;
        Some(match self {
            ActorField::Position => PropertyValue::Vec2([0.0, 0.0]),
            ActorField::MotionOffset => PropertyValue::Vec2([0.0, 0.0]),
            ActorField::Pivot => PropertyValue::Vec2([0.0, 0.0]),
            ActorField::Size => PropertyValue::Vec2(DEFAULT_LAYOUT_HALF_SIZE),
            ActorField::LayoutSize => PropertyValue::Vec2(DEFAULT_LAYOUT_HALF_SIZE),
            ActorField::Rotation => PropertyValue::F32(0.0),
            ActorField::Scale => PropertyValue::F32(1.0),
            ActorField::PlacementMode => return None,
            ActorField::PositionBinding => return None,

            ActorField::Color => PropertyValue::Vec4(DEFAULT_WHITE),
            ActorField::Opacity => PropertyValue::F32(1.0),
            ActorField::StrokeWidth => PropertyValue::F32(2.0),
            ActorField::StrokeColor => PropertyValue::Vec4(DEFAULT_WHITE),
            ActorField::HiddenStrokeColor => PropertyValue::Vec4([0.0; 4]),
            ActorField::StrokeProgress => PropertyValue::F32(1.0),
            ActorField::FillOpacity => PropertyValue::F32(1.0),
            ActorField::MorphOptions => return None,

            ActorField::Transform => PropertyValue::Transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),

            ActorField::ShapeType => PropertyValue::U32(0),
            ActorField::LineFrom => PropertyValue::Vec2([-50.0, 0.0]),
            ActorField::LineTo => PropertyValue::Vec2([50.0, 0.0]),

            ActorField::CornerRadius => PropertyValue::F32(0.0),
            ActorField::ArcAngles => PropertyValue::Vec2([0.0, std::f32::consts::PI]),
            ActorField::Points => PropertyValue::PointList(Vec::new()),
            ActorField::Commands => PropertyValue::CommandList(String::new()),
            ActorField::HeadSize => PropertyValue::F32(10.0),
            ActorField::LineCap => PropertyValue::U32(0),
            ActorField::DashPattern => PropertyValue::F32List(Vec::new()),
            ActorField::DashOffset => PropertyValue::F32(0.0),
            ActorField::ZIndex => PropertyValue::F32(0.0),
            ActorField::Blend => PropertyValue::Enum("normal".to_string()),
            ActorField::FillGradient | ActorField::StrokeGradient => {
                PropertyValue::Gradient(Default::default())
            },
            ActorField::GradientExtend => PropertyValue::Enum("pad".to_string()),
            ActorField::GradientSpace => PropertyValue::Enum("oklab".to_string()),
            ActorField::LineJoin => PropertyValue::U32(0),
            ActorField::VectorPaths => return None,

            ActorField::TextContent => PropertyValue::String(String::new()),
            ActorField::TextPaths => return None,
            ActorField::CharProgress => PropertyValue::F32(1.0),
            ActorField::FontFamily => PropertyValue::String(String::new()),
            ActorField::FontSize => PropertyValue::F32(48.0),
            ActorField::FontWeight => PropertyValue::F32(400.0),
            ActorField::FontStyle => PropertyValue::Enum("normal".to_string()),
            ActorField::LineHeight => PropertyValue::F32(1.2),
            ActorField::LetterSpacing => PropertyValue::F32(0.0),
            ActorField::TextMaxWidth => PropertyValue::F32(0.0),
            ActorField::TextAlign => PropertyValue::Enum("left".to_string()),
            ActorField::TextAnchor => PropertyValue::Enum("center".to_string()),
            ActorField::Overflow => PropertyValue::Enum("visible".to_string()),
            ActorField::Language => PropertyValue::String(String::new()),
            ActorField::WordSpacing => PropertyValue::F32(0.0),

            ActorField::Ascent => PropertyValue::F32(0.0),
            ActorField::Descent => PropertyValue::F32(0.0),
            ActorField::Baseline => PropertyValue::F32(0.0),

            ActorField::LabelAt => PropertyValue::Vec2([0.0, 0.0]),
            ActorField::CalloutTarget => PropertyValue::String(String::new()),
            ActorField::CalloutPlace => PropertyValue::Enum("right".to_string()),
            ActorField::CalloutStandoff => PropertyValue::F32(40.0),
            ActorField::CalloutToOffset => PropertyValue::Vec2([0.0, 0.0]),

            ActorField::HighlightColor => PropertyValue::Vec4([0.3, 0.5, 1.0, 1.0]),
            ActorField::HighlightOpacity => PropertyValue::F32(0.0),
            ActorField::HighlightPadding => PropertyValue::F32(4.0),
            ActorField::HighlightRadius => PropertyValue::F32(3.0),

            ActorField::ImageData => return None,
            ActorField::SvgPaths => return None,
            ActorField::AudioSource => return None,
            ActorField::AudioVolume => PropertyValue::F32(1.0),

            ActorField::MinWidth => PropertyValue::F32(0.0),
            ActorField::MinHeight => PropertyValue::F32(0.0),
            ActorField::MaxItemWidth => PropertyValue::F32(f32::INFINITY),
            ActorField::MaxHeight => PropertyValue::F32(f32::INFINITY),

            ActorField::PositionBindingGroup
            | ActorField::VectorShapeGroup
            | ActorField::PlotDomainGroup
            | ActorField::ContainerLayoutGroup
            | ActorField::Tagged(_)
            | ActorField::NoStorage => return None,
        })
    }
}

/// Which actors a property applies to. The predicate vocabulary lives in
/// `animatix-core::caps::Applicable`; re-exported here for registry/inspector use.
pub use animatix_core::caps::Applicable;

/// The complete description of one property. Defaults are table data; only
/// capability-dependent rows carry a function pointer.
#[derive(Clone, Copy, Debug)]
pub struct PropertySchema {
    /// Canonical name as it appears in source text.
    pub name: &'static str,

    /// The value type determines parsing, interpolation, default, and injection.
    pub value_type: ValueType,

    /// Feature flags.
    pub flags: PropertyFlags,

    /// Which storage field or side-effect handler this property maps to.
    pub field: ActorField,

    /// Which actor kinds this property is applicable to.
    pub applicable: Applicable,

    /// Default when the actor does not declare it; runtime-computed because some
    /// defaults depend on actor kind (`font_size`: 48 Text and Math, 24 Code).
    pub default_value: super::DefaultValue,
    /// How this property is read at frame time (env injection, `_animating` flags).
    pub read_source: ReadSource,
}

impl PropertySchema {
    /// Materialize the default value for an actor with these capabilities.
    pub fn default_value(
        &self,
        caps: &crate::timeline::ActorCaps,
    ) -> crate::timeline::property_engine::PropertyValue {
        self.default_value.resolve(caps)
    }

    /// Value type in the receiving actor's own coordinate domain.
    pub fn value_type_for_actor(&self, actor_type: &str) -> ValueType {
        if self.name == "size"
            && animatix_core::spatial::role_for_type(actor_type)
                == animatix_core::spatial::SpatialRole::Box
        {
            ValueType::Vec3
        } else if self.name == "source"
            && animatix_core::builtins::caps_for_type(actor_type)
                .is_some_and(|c| c.is_actor_source_owner())
        {
            ValueType::BuildTimeOnly
        } else {
            self.value_type
        }
    }
    /// Whether the actor samples an override from `always` for this property.
    pub(crate) fn supports_frame_override(
        &self,
        actor_type: &str,
        caps: crate::timeline::ActorCaps,
        domain: Option<animatix_core::spatial::Domain>,
    ) -> bool {
        animatix_core::property::descriptor(self.name).is_some_and(|property| {
            animatix_core::actor_query::frame_override(actor_type, caps, domain, property)
        })
    }

    /// `true` if this property affects spatial placement, dimensions, or transform.
    pub fn is_spatial(&self) -> bool {
        self.flags.contains(PropertyFlags::SPATIAL)
    }

    /// Resolve this binding's storage field for a concrete actor.
    ///
    /// One descriptor serves two storage domains: `text_max_width` is the
    /// canonical text wrap width (`TextTracks::text_max_width`) for text-like
    /// actors and `Captions`, while `Legend` owns a tagged
    /// `legend_text_max_width` lane. The static binding names the canonical
    /// text lane; plan building and every read/write path call this resolver
    /// with the actor identity so Legend keeps its own tagged storage.
    pub fn field_for_actor(
        &self,
        caps: &crate::timeline::ActorCaps,
        _actor_type: &str,
    ) -> ActorField {
        if caps.legend_host || caps.colorbar {
            match self.name {
                "font_size" => return ActorField::Tagged("legend_font_size"),
                "gap" => return ActorField::Tagged("legend_gap"),
                "text_max_width" => return ActorField::Tagged("legend_text_max_width"),
                _ => {},
            }
        }
        if self.name == "text_max_width" {
            ActorField::TextMaxWidth
        } else if self.name == "overflow" && caps.text.is_none() {
            ActorField::Tagged("overflow")
        } else if self.name == "language"
            && caps.text != Some(animatix_core::caps::TextKind::Code)
        {
            ActorField::Tagged("language")
        } else if self.name == "source" && caps.is_captions() {
            ActorField::Tagged("source")
        } else if self.name == "radius"
            && caps.shape == Some(animatix_core::caps::ShapeKind::Ellipse)
        {
            ActorField::Size
        } else {
            self.field
        }
    }

    /// Frame-time read source for a concrete actor.
    ///
    /// Only `ReadSource::Field` needs per-actor resolution; `Component` and
    /// alias reads already name a shared storage lane.
    pub fn read_source_for_actor(
        &self,
        caps: &crate::timeline::ActorCaps,
        actor_type: &str,
    ) -> ReadSource {
        match self.read_source {
            ReadSource::Field(_) => ReadSource::Field(self.field_for_actor(caps, actor_type)),
            other => other,
        }
    }

    /// Returns `true` if this property controls presence or visibility (e.g. opacity).
    pub fn is_presence(&self) -> bool {
        self.flags.contains(PropertyFlags::PRESENCE)
    }

    /// `true` if runtime changes alter position, extents, or presence, and thus
    /// invalidate build-time scene statistics (`scene.stats.*`).
    pub fn affects_scene_statistics(&self) -> bool {
        self.is_spatial() || self.is_presence()
    }

    /// `true` if keyframing this property requires regenerating cached vector paths.
    pub fn affects_vector_paths(&self) -> bool {
        self.flags.contains(PropertyFlags::PATH_AFFECTING)
    }
}
