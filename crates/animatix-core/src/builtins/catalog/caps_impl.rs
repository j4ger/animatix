use super::*;

impl PrimitiveInfo {
    /// A baseline identity card for an extension primitive: generic child
    /// processing, no capabilities, display name = type name. Callers mutate
    /// the fields for text-like/shape-like/layout extensions — the same data
    /// the native ABI descriptor carries.
    pub fn extension(type_name: impl Into<Cow<'static, str>>, category: ActorCategory) -> Self {
        let type_name = type_name.into();
        let archetype = match category {
            ActorCategory::Media => PrimitiveArchetype::Media(None),
            ActorCategory::Container => PrimitiveArchetype::Container,
            _ => PrimitiveArchetype::Generic { stroke_path: false },
        };
        Self {
            type_name: type_name.clone(),
            display_name: type_name,
            category,
            icon_id: Cow::Borrowed("extension"),
            advanced: false,
            capabilities: PrimitiveCapabilities::default(),
            required_features: FeatureMask::UNKNOWN,
            child_processing: ChildProcessingKind::Generic,
            spatial: crate::spatial::SpatialRole::Planar,
            archetype,
            doc: "",
            default_stub: None,
            positional_keys: &[],
            value_prop: None,
            own_properties: &[],
            named_content_slots: &[],
        }
    }

    /// Named non-face content slots accepted by this primitive (e.g. `clip`, `label`).
    pub const fn named_content_slots(&self) -> &'static [&'static str] {
        self.named_content_slots
    }

    /// Concrete shape geometry, when this card's archetype is [`PrimitiveArchetype::Shape`].
    pub const fn shape(&self) -> Option<ShapeKind> {
        self.archetype.shape_kind()
    }

    /// Backing text engine kind, when this card's archetype is [`PrimitiveArchetype::Text`].
    pub const fn text(&self) -> Option<TextKind> {
        self.archetype.text_kind()
    }

    /// Plot family kind, when this card's archetype is [`PrimitiveArchetype::Plot`].
    pub const fn plot(&self) -> Option<PlotKind> {
        self.archetype.plot_kind()
    }

    /// Media family kind, when this card's archetype is [`PrimitiveArchetype::Media`].
    pub const fn media(&self) -> Option<MediaKind> {
        self.archetype.media_kind()
    }

    /// Whether this card renders as a stroke-based path.
    pub const fn is_stroke_path(&self) -> bool {
        self.archetype.is_stroke_path()
    }

    /// Whether declaration properties populate the connector geometry lanes.
    pub const fn is_connector(&self) -> bool {
        self.archetype.is_connector()
    }
}

impl PrimitiveInfo {
    /// The authored type name as a `'static` string.
    ///
    /// Always `Some` for catalog rows (their names are string literals) and
    /// `None` for extension rows, whose names are heap-allocated. Callers that
    /// need a `'static` table (the parser's contract tables) use this to skip
    /// extension rows explicitly instead of leaking.
    pub fn static_type_name(&self) -> Option<&'static str> {
        match &self.type_name {
            Cow::Borrowed(name) => Some(name),
            Cow::Owned(_) => None,
        }
    }

    /// The icon glyph as a `'static` string, for built-in rows only (see
    /// [`Self::static_type_name`]).
    pub fn static_icon_id(&self) -> Option<&'static str> {
        match &self.icon_id {
            Cow::Borrowed(icon) => Some(icon),
            Cow::Owned(_) => None,
        }
    }
}
