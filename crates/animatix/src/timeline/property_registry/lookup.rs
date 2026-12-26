use super::*;

/// Look up a property schema by name.
///
/// Goes through the process-wide `Resolved` map, so the name → index join is
/// computed once. Returns `None` if no property with that name exists.
pub fn lookup_property(name: &str) -> Option<&'static PropertySchema> {
    resolved().schemas.get(name).map(|(index, _)| &PROPERTY_REGISTRY[*index])
}

/// Query whether a property name (or synthetic component accessor like `x`/`y`/`radius`)
/// affects scene statistics (geometry or presence).
pub fn property_affects_scene_statistics(property: &str) -> bool {
    if let Some(schema) = lookup_property(property) {
        schema.affects_scene_statistics()
    } else {
        // Fallback for sub-field accessors or syntactic aliases not registered as standalone
        // properties:
        // - `x`, `y`: components of position / motion offset
        // - `radius`: DSL convenience shorthand for ellipse/circle size
        matches!(property, "x" | "y" | "radius")
    }
}

/// Resolve a property name to its stable shared-schema [`animatix_syntax::schema::PropertyId`].
///
/// The id comes from the shared schema declaration order, so analyzer,
/// typechecker, and runtime plans all address the same property namespace.
pub fn property_id(name: &str) -> Option<animatix_syntax::schema::PropertyId> {
    resolved().ids.get(name).copied()
}

/// Descriptors for the built-in properties, in shared-schema order.
///
/// Materialized from the shared spec table plus the runtime `INJECTABLE` flag;
/// this is the tooling view, not a second registry. Extensions append their own
/// descriptors through [`crate::extension_context::PropertyRegistry`].
pub fn builtin_descriptors() -> Vec<animatix_syntax::schema::PropertyDescriptor> {
    animatix_syntax::schema::property_specs()
        .into_iter()
        .map(|spec| {
            let injectable = lookup_property(spec.name)
                .is_some_and(|schema| schema.flags.contains(PropertyFlags::INJECTABLE));
            animatix_syntax::schema::PropertyDescriptor::from_spec(&spec, injectable)
        })
        .collect()
}

/// The one `property name → ActorField` table for the string-keyed introspection
/// APIs (keyframe queries, GUI property edits).
///
/// Canonical names resolve through [`PROPERTY_REGISTRY`]; the match below adds
/// only the internal typed-lane aliases that address a storage field directly
/// and are not canonical source properties (`motion_offset` is written as
/// `shift`, `line_from` as `from`, and the cached `vector_paths`/`text_paths`
/// have no source name at all). Three introspection queries (`has_keyframe_at`,
/// `has_keyframes_for`, `list_keyframes`) share this table so they cannot
/// disagree.
/// Resolve a property name to its storage field for a specific actor family.
///
/// Honors actor-relative overrides (`text_max_width` on `Legend`, `source` on
/// `Captions`, `font_size`/`gap` on `Legend`) before falling back to
/// [`field_for_property`] for internal typed-lane aliases.
pub fn field_for_actor_property(
    property: &str,
    caps: &crate::timeline::ActorCaps,
    actor_type: &str,
) -> Option<ActorField> {
    match lookup_property(property) {
        Some(schema) => Some(schema.field_for_actor(caps, actor_type)),
        None => field_for_property(property),
    }
}

/// Resolve a property name (or internal typed-lane alias) to its canonical [`ActorField`].
pub fn field_for_property(property: &str) -> Option<ActorField> {
    if let Some(schema) = lookup_property(property) {
        return Some(schema.field);
    }
    use ActorField::*;
    Some(match property {
        "motion_offset" => MotionOffset,
        "pivot" => Pivot,
        "layout_size" => LayoutSize,
        "shape_type" => ShapeType,
        "line_from" => LineFrom,
        "line_to" => LineTo,
        "arc_angles" => ArcAngles,
        "text_content" => TextContent,
        "placement_mode" => PlacementMode,
        "morph_options" => MorphOptions,
        "stroke_color" => StrokeColor,
        "hidden_stroke" => HiddenStrokeColor,
        "vector_paths" => VectorPaths,
        "text_paths" => TextPaths,
        _ => return None,
    })
}

/// Resolve a property name to its schema *and* the runtime plan slot id in one
/// lookup.
///
/// `effective_*` needs both on every property read — at least five per actor
/// per frame — and separate lookups would hash the name once for the schema and
/// once for the id. The one `Resolved` table carries both.
pub fn resolve_property(
    name: &str,
) -> Option<(&'static PropertySchema, Option<animatix_syntax::schema::PropertyId>)> {
    let (index, slot) = *resolved().schemas.get(name)?;
    Some((&PROPERTY_REGISTRY[index], slot))
}

/// A registry entry pre-resolved to its schema and plan-slot id.
pub(crate) type ResolvedPropertyRead =
    Option<(&'static PropertySchema, Option<animatix_syntax::schema::PropertyId>)>;

/// Pre-resolved registry entries for the fixed transform-path property set
/// (`rotation`, `scale`, `opacity`, `size`, `transform`).
///
/// `evaluate_node_transform` reads these five per node per frame; resolving
/// them once per process removes a string-hash lookup per property per node
/// while leaving the read itself (`read_property_value_resolved`) and the
/// modifier-override check untouched. `None` (property absent from the
/// registry) is preserved verbatim so behavior matches a failed
/// `resolve_property` exactly.
pub(crate) struct TransformPropertyReads {
    pub rotation: ResolvedPropertyRead,
    pub elevation: ResolvedPropertyRead,
    pub scale: ResolvedPropertyRead,
    pub opacity: ResolvedPropertyRead,
    pub size: ResolvedPropertyRead,
    pub transform: ResolvedPropertyRead,
}

/// Pre-resolved registry entries, built once per process.
///
/// All name-keyed lookups walk the same two tables, so one table keeps the
/// schema map, the id map, and the pre-resolved transform reads coherent
/// instead of adding another process-wide cache for each new lookup.
struct Resolved {
    /// Every shared-schema row: name → stable id (the descriptor row index).
    ids: std::collections::HashMap<&'static str, animatix_syntax::schema::PropertyId>,
    /// Every composed registry row: name → registry index + plan slot id.
    schemas: std::collections::HashMap<
        &'static str,
        (usize, Option<animatix_syntax::schema::PropertyId>),
    >,
    /// Stable id → composed schema, for id-keyed lookups.
    by_id: std::collections::HashMap<animatix_syntax::schema::PropertyId, &'static PropertySchema>,
    /// Tagged storage name → stable property id.
    ///
    /// Some schemas deliberately use a different tagged storage name from their
    /// canonical source name (`title` → `legend_title`, `bounds` →
    /// `filter_bounds`), and a few resolve per actor kind (`source` is tagged
    /// only on `Captions`, Legend routes `font_size`/`gap`/`text_max_width`
    /// through `legend_*` lanes), so plan reads and writes cannot look the id
    /// up by the storage name alone.
    tagged_slots: std::collections::HashMap<&'static str, animatix_syntax::schema::PropertyId>,
    /// Transform-path reads resolved once, alongside the maps they come from.
    transform: TransformPropertyReads,
}

fn resolved() -> &'static Resolved {
    static CACHE: std::sync::OnceLock<Resolved> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let ids: std::collections::HashMap<_, _> = animatix_syntax::schema::property_specs()
            .into_iter()
            .map(|spec| (spec.name, spec.id))
            .collect();
        let schemas: std::collections::HashMap<_, _> = PROPERTY_REGISTRY
            .iter()
            .enumerate()
            .map(|(index, schema)| (schema.name, (index, plan_slot_id(schema, &ids))))
            .collect();
        let mut by_id = std::collections::HashMap::new();
        let mut tagged_slots = std::collections::HashMap::new();
        let actor_caps: Vec<(&str, crate::timeline::ActorCaps)> = animatix_core::builtins::CATALOG
            .iter()
            .map(|info| (info.type_name.as_ref(), animatix_core::builtins::caps_from_info(info)))
            .collect();
        for schema in PROPERTY_REGISTRY.iter() {
            if let Some(id) = ids.get(schema.name) {
                by_id.insert(*id, schema);
                if let ActorField::Tagged(name) = schema.field
                    && name != "callout_place"
                {
                    tagged_slots.insert(name, *id);
                    // Callers that address a registered tagged property by its
                    // canonical name must resolve to the same slot as the
                    // schema's storage name.
                    tagged_slots.insert(schema.name, *id);
                }
                for &(actor_type, caps) in &actor_caps {
                    if let ActorField::Tagged(name) = schema.field_for_actor(&caps, actor_type)
                        && name != "callout_place"
                    {
                        tagged_slots.insert(name, *id);
                    }
                }
            }
        }
        let resolve = |name: &str| {
            let (index, slot) = *schemas.get(name)?;
            Some((&PROPERTY_REGISTRY[index], slot))
        };
        let transform = TransformPropertyReads {
            rotation: resolve("rotation"),
            elevation: resolve("elevation"),
            scale: resolve("scale"),
            opacity: resolve("opacity"),
            size: resolve("size"),
            transform: resolve("transform"),
        };
        Resolved {
            ids,
            schemas,
            by_id,
            tagged_slots,
            transform,
        }
    })
}

pub(crate) fn transform_property_reads() -> &'static TransformPropertyReads {
    &resolved().transform
}

/// The plan-slot id for a property's storage field, or `None` when the field is
/// not a tagged slot the runtime plan can serve.
///
/// `callout_place` is tagged in the schema but has a dedicated typed geometry
/// lane, so it is deliberately excluded from plan reads. Every other tagged
/// property (`legend`, extension tags) is served by the property plan.
fn plan_slot_id(
    schema: &PropertySchema,
    ids: &std::collections::HashMap<&'static str, animatix_syntax::schema::PropertyId>,
) -> Option<animatix_syntax::schema::PropertyId> {
    let ActorField::Tagged(name) = schema.field else {
        return None;
    };
    if name == "callout_place" {
        return None;
    }
    ids.get(schema.name).copied()
}

/// Resolve a tagged storage name to its runtime plan slot id.
pub(crate) fn plan_slot_id_for_tagged(name: &str) -> Option<animatix_syntax::schema::PropertyId> {
    resolved().tagged_slots.get(name).copied()
}

/// Look up a property schema by stable shared-schema [`animatix_syntax::schema::PropertyId`].
pub fn property_schema_by_id(
    id: animatix_syntax::schema::PropertyId,
) -> Option<&'static PropertySchema> {
    resolved().by_id.get(&id).copied()
}
/// Look up the canonical name for a stable shared-schema [`animatix_syntax::schema::PropertyId`].
pub fn property_name(id: animatix_syntax::schema::PropertyId) -> Option<&'static str> {
    property_schema_by_id(id).map(|schema| schema.name)
}

/// Typed extraction of a concrete Rust value from a sampled [`PropertyValue`].
pub trait PropertyValueDecode: Sized {
    /// Extract `Self` when `value` carries a compatible variant.
    fn decode_property_value(value: PropertyValue) -> Option<Self>;
}

impl PropertyValueDecode for f32 {
    fn decode_property_value(value: PropertyValue) -> Option<Self> {
        match value {
            PropertyValue::F32(v) => Some(v),
            _ => None,
        }
    }
}

impl PropertyValueDecode for u32 {
    fn decode_property_value(value: PropertyValue) -> Option<Self> {
        match value {
            PropertyValue::U32(v) => Some(v),
            _ => None,
        }
    }
}

impl PropertyValueDecode for bool {
    fn decode_property_value(value: PropertyValue) -> Option<Self> {
        match value {
            PropertyValue::Bool(v) => Some(v),
            _ => None,
        }
    }
}

impl PropertyValueDecode for [f32; 2] {
    fn decode_property_value(value: PropertyValue) -> Option<Self> {
        match value {
            PropertyValue::Vec2(v) => Some(v),
            _ => None,
        }
    }
}

impl PropertyValueDecode for [f32; 4] {
    fn decode_property_value(value: PropertyValue) -> Option<Self> {
        match value {
            PropertyValue::Vec4(v) | PropertyValue::Color(v) => Some(v),
            _ => None,
        }
    }
}

impl PropertyValueDecode for String {
    fn decode_property_value(value: PropertyValue) -> Option<Self> {
        match value {
            PropertyValue::String(v) | PropertyValue::Enum(v) => Some(v),
            _ => None,
        }
    }
}

/// Look up a property schema directly by its strongly-typed [`animatix_core::property::PropKey`].
pub fn lookup_property_key<T>(
    key: animatix_core::property::PropKey<T>,
) -> Option<&'static PropertySchema> {
    property_schema_by_id(key.id)
}

impl crate::timeline::plan::PropertyPlan {
    /// Sample a strongly-typed tagged property directly by [`animatix_core::property::PropKey`].
    pub fn read_key<T: PropertyValueDecode>(
        &self,
        key: animatix_core::property::PropKey<T>,
        time_ms: u64,
    ) -> Option<T> {
        self.get(key.id)
            .and_then(|slot| slot.track.sample(time_ms))
            .and_then(T::decode_property_value)
    }
}

impl<'a> crate::timeline::world::TrackFields<'a> {
    /// Sample a strongly-typed tagged property from this entity's property plan.
    pub fn read_tagged_key<T: PropertyValueDecode>(
        &self,
        key: animatix_core::property::PropKey<T>,
        time_ms: u64,
    ) -> Option<T> {
        self.property_plan?.read_key(key, time_ms)
    }
}

// Per-actor-kind allowed property indices

/// Convenience: build a sorted set of allowed property indices for an actor.
/// Returns indices into PROPERTY_REGISTRY.
pub fn allowed_property_indices(caps: &crate::timeline::ActorCaps, actor_type: &str) -> Vec<usize> {
    let own = animatix_core::builtins::catalog_lookup(actor_type)
        .map_or(&[][..], |info| info.own_properties);
    PROPERTY_REGISTRY
        .iter()
        .enumerate()
        .filter(|(_, schema)| {
            schema.applicable.includes(caps, actor_type) || own.contains(&schema.name)
        })
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verify the registry is name-sorted.
    ///
    /// Lookups go through the name map, but the sorted order keeps the table
    /// reviewable (and `allowed_property_indices` returns registry order), so a
    /// new row still has an obvious place.
    #[test]
    fn registry_is_sorted() {
        for window in PROPERTY_REGISTRY.windows(2) {
            assert!(
                window[0].name <= window[1].name,
                "PROPERTY_REGISTRY is not sorted: '{}' should come before '{}'",
                window[0].name,
                window[1].name
            );
        }
    }

    /// Verify every property can be looked up by name.
    #[test]
    fn every_property_is_lookupable() {
        for schema in PROPERTY_REGISTRY.iter() {
            let found = lookup_property(schema.name);
            assert!(found.is_some(), "Property '{}' cannot be looked up by name", schema.name);
            assert_eq!(found.unwrap().name, schema.name);
        }
    }

    /// Verify that no property name is duplicated.
    #[test]
    fn no_duplicate_names() {
        let mut names: Vec<&str> = PROPERTY_REGISTRY.iter().map(|s| s.name).collect();
        let original_len = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), original_len, "Duplicate property names detected");
    }

    /// The canonical `name → field` mapping is derived from the registry; only
    /// typed-lane aliases (names with no source property) are spelled out. This
    /// pins both halves so a new binding cannot silently fall out of the
    /// keyframe-introspection table.
    #[test]
    fn field_for_property_agrees_with_the_registry() {
        for schema in PROPERTY_REGISTRY.iter() {
            assert_eq!(
                field_for_property(schema.name),
                Some(schema.field),
                "`{}` must resolve to its registered field",
                schema.name
            );
        }

        for (alias, field) in [
            ("motion_offset", ActorField::MotionOffset),
            ("layout_size", ActorField::LayoutSize),
            ("shape_type", ActorField::ShapeType),
            ("line_from", ActorField::LineFrom),
            ("line_to", ActorField::LineTo),
            ("arc_angles", ActorField::ArcAngles),
            ("text_content", ActorField::TextContent),
            ("placement_mode", ActorField::PlacementMode),
            ("morph_options", ActorField::MorphOptions),
            ("stroke_color", ActorField::StrokeColor),
            ("vector_paths", ActorField::VectorPaths),
            ("text_paths", ActorField::TextPaths),
        ] {
            assert_eq!(field_for_property(alias), Some(field), "`{alias}` alias");
        }

        assert_eq!(field_for_property("not_a_property"), None);
    }

    #[test]
    fn property_ids_roundtrip_through_registry() {
        for schema in PROPERTY_REGISTRY.iter() {
            let id = property_id(schema.name).expect("runtime property must have a schema id");
            assert_eq!(property_schema_by_id(id).map(|s| s.name), Some(schema.name));
            assert_eq!(property_name(id), Some(schema.name));
        }
    }

    /// Every engine binding must have a shared descriptor: the composed
    /// registry panics otherwise, and a test failure names the offender instead
    /// of surfacing at first render.
    #[test]
    fn every_binding_has_a_descriptor() {
        for binding in BINDINGS {
            assert!(
                animatix_core::property::descriptor(binding.name).is_some(),
                "binding `{}` has no descriptor in animatix_core::property::PROPERTY_DESCRIPTORS",
                binding.name
            );
        }
    }

    /// Properties the per-frame override path actually consumes.
    ///
    /// `primitives::apply_text_style_overrides` (and the shape equivalent) read
    /// exactly these keys out of the frame override map an `always` block
    /// writes. Each must therefore be flagged `ANIMATED`, or the engine tells
    /// the author "the per-frame write is ignored" about a write that works.
    ///
    /// Adding a key here without flagging it ANIMATED, or flagging a property
    /// ANIMATED that no frame path reads, both fail this test.
    #[test]
    fn frame_consumed_properties_are_flagged_animated() {
        const FRAME_READ: &[&str] = &[
            "text",
            "caption_enter",
            "caption_exit",
            "caption_page_transition",
            "word_backdrop_transition",
            "code",
            "font_family",
            "font_size",
            "font_weight",
            "font_style",
            "line_height",
            "letter_spacing",
            "word_spacing",
            "text_max_width",
            "text_align",
            "text_anchor",
            "overflow",
            "invert",
            "keep_clip",
            "feather",
            "mask_mode",
            "color",
            "stroke",
            "stroke_width",
            "stroke_progress",
            "width",
            "fill_opacity",
            "language",
            "at",
            "position",
            "shift",
            "rotation",
            "scale",
            "opacity",
            "size",
            "radius_x",
            "radius_y",
            "transform",
            "corner_radius",
            "backdrop",
            "backdrop_color",
            "backdrop_radius",
            "backdrop_padding",
            "backdrop_stroke",
            "backdrop_stroke_width",
            "shadow",
            "shadow_color",
            "from",
            "to",
            "head_size",
            "value",
            "decimals",
            "comma",
            "roll",
            "prefix",
            "suffix",
        ];
        for name in FRAME_READ {
            let schema = lookup_property(name).unwrap_or_else(|| {
                panic!("`{name}` is read by a frame override path but has no binding")
            });
            assert!(
                schema.flags.contains(PropertyFlags::ANIMATED),
                "`{name}` is consumed by the per-frame override path but is not flagged \
                 ANIMATED, so `always` writes to it are wrongly reported as ignored"
            );
        }
    }

    /// Descriptors the runtime deliberately does not bind.
    ///
    /// Mesh3D stores its model settings at declaration. Snapshot resolves its reference to an entity.
    /// Retired descriptors (`typst_modules`, `equation_transition`, `fragment_order`,
    /// `fragment_color`, `equation_source`, `max_width`, and legacy `point_light_{1,2}_*`)
    /// are `Applicable::Never` and kept for `PropertyId` stability.
    const UNBOUND_DESCRIPTORS: &[&str] = &[
        "equation_source",
        "equation_transition",
        "fragment_color",
        "fragment_order",
        "max_width",
        "node",
        "point_light_1_color",
        "point_light_1_intensity",
        "point_light_1_pos",
        "point_light_1_radius",
        "point_light_2_color",
        "point_light_2_intensity",
        "point_light_2_pos",
        "point_light_2_radius",
        "relative_to",
        "texture",
        "typst_modules",
        "unit_scale",
    ];

    #[test]
    fn unbound_descriptors_are_pinned() {
        let bound: std::collections::HashSet<&str> = BINDINGS.iter().map(|b| b.name).collect();
        let unbound: Vec<&str> = animatix_core::property::PROPERTY_DESCRIPTORS
            .iter()
            .map(|descriptor| descriptor.name)
            .filter(|name| !bound.contains(name))
            .collect();
        let mut unbound = unbound;
        unbound.sort_unstable();
        let mut expected = UNBOUND_DESCRIPTORS.to_vec();
        expected.sort_unstable();
        assert_eq!(
            unbound, expected,
            "the set of descriptors without an engine binding changed; add the binding \
             (or extend UNBOUND_DESCRIPTORS with a reason)"
        );
    }

    /// `ValueType` is finer than the shared `PropertyValueKind`, so the mapping
    /// is total here (no `_ => Generic` catch-all, which is exactly what let
    /// `solo`'s `Bool`/`Generic` disagreement hide) and must match the
    /// descriptor for every bound property.
    #[test]
    fn value_kinds_agree_with_descriptors() {
        use animatix_core::property::PropertyValueKind as Kind;

        fn kind_of(value_type: ValueType) -> Kind {
            match value_type {
                ValueType::F32 => Kind::F32,
                ValueType::U32 => Kind::U32,
                ValueType::Vec3 => Kind::Generic,
                ValueType::Vec2 => Kind::Vec2,
                ValueType::Vec4 | ValueType::Color => Kind::Vec4,
                ValueType::String => Kind::String,
                ValueType::Bool => Kind::Bool,
                ValueType::PointList => Kind::PointList,
                ValueType::F32List => Kind::Generic,
                ValueType::ShapeType
                | ValueType::PlacementMode
                | ValueType::SceneAnchor
                | ValueType::PositionBinding
                | ValueType::MorphOptions
                | ValueType::CalloutPlace
                | ValueType::CommandList
                | ValueType::BuildTimeOnly
                | ValueType::Gradient
                | ValueType::Enum(_)
                | ValueType::Union(_)
                | ValueType::Sum(_)
                | ValueType::Transform => Kind::Generic,
            }
        }

        for schema in PROPERTY_REGISTRY.iter() {
            let descriptor = animatix_core::property::descriptor(schema.name)
                .expect("binding without descriptor");
            if let ValueType::Enum(variants) = schema.value_type {
                assert!(
                    matches!(descriptor.value_kind, Kind::String | Kind::U32 | Kind::Generic),
                    "`{}` is ValueType::Enum in the engine but {:?} in the shared descriptor",
                    schema.name,
                    descriptor.value_kind
                );
                assert_eq!(
                    descriptor.authored_type,
                    animatix_core::property::AuthoredTypeHint::Enum(variants),
                    "`{}` enum variants disagree with the shared descriptor",
                    schema.name
                );
                continue;
            }
            assert_eq!(
                kind_of(schema.value_type),
                descriptor.value_kind,
                "`{}` stores as {:?} in the engine but {:?} in the shared descriptor",
                schema.name,
                schema.value_type,
                descriptor.value_kind
            );
        }
    }

    /// The composed registry must expose the applicability from the descriptor
    /// table (the engine takes it from there), for every bound property.
    #[test]
    fn applicability_comes_from_the_descriptor_table() {
        for schema in PROPERTY_REGISTRY.iter() {
            let descriptor = animatix_core::property::descriptor(schema.name)
                .expect("binding without descriptor");
            assert_eq!(
                schema.applicable, descriptor.applicable,
                "`{}` applicability disagrees with the descriptor table",
                schema.name
            );
        }
    }

    #[test]
    fn unknown_property_has_no_id() {
        assert_eq!(property_id("definitely_not_a_property"), None);
        assert!(property_schema_by_id(animatix_syntax::schema::PropertyId(u32::MAX)).is_none());
    }

    #[test]
    fn scene_statistics_property_classification() {
        // Spatial and presence properties MUST affect scene statistics
        let spatial_and_presence = [
            "at",
            "position",
            "size",
            "width",
            "height",
            "radius_x",
            "radius_y",
            "from",
            "to",
            "shift",
            "offset",
            "rotation",
            "scale",
            "transform",
            "opacity",
        ];
        for prop in spatial_and_presence {
            assert!(
                property_affects_scene_statistics(prop),
                "Property '{prop}' should affect scene statistics"
            );
            let schema = lookup_property(prop).expect("known property must exist in registry");
            assert!(
                schema.affects_scene_statistics(),
                "Schema for '{prop}' must report affects_scene_statistics() = true"
            );
        }

        // Sub-field accessors and DSL aliases
        assert!(property_affects_scene_statistics("x"));
        assert!(property_affects_scene_statistics("y"));
        assert!(property_affects_scene_statistics("radius"));

        // Styling and non-spatial properties MUST NOT affect scene statistics
        let non_spatial = [
            "color",
            "stroke",
            "stroke_width",
            "stroke_progress",
            "fill_opacity",
            "font_size",
            "char_progress",
            "dash_offset",
            "z_index",
            "line_cap",
            "corner_radius",
            "head_size",
        ];
        for prop in non_spatial {
            assert!(
                !property_affects_scene_statistics(prop),
                "Property '{prop}' should NOT affect scene statistics"
            );
            let schema = lookup_property(prop).expect("known property must exist in registry");
            assert!(
                !schema.affects_scene_statistics(),
                "Schema for '{prop}' must report affects_scene_statistics() = false"
            );
        }
    }

    #[test]
    fn affects_vector_paths_classification() {
        let path_affecting = [
            "size",
            "radius_x",
            "radius_y",
            "from",
            "to",
            "points",
            "commands",
            "corner_radius",
            "head_size",
        ];
        for prop in path_affecting {
            let schema = lookup_property(prop).expect("known property must exist in registry");
            assert!(schema.affects_vector_paths(), "Property '{prop}' should affect vector paths");
        }

        let non_path_affecting = ["color", "opacity", "at", "position", "font_size", "shift"];
        for prop in non_path_affecting {
            let schema = lookup_property(prop).expect("known property must exist in registry");
            assert!(
                !schema.affects_vector_paths(),
                "Property '{prop}' should NOT affect vector paths"
            );
        }
    }

    #[test]
    fn tagged_plan_slots_cover_actor_relative_storage_names() {
        for (tagged, canonical) in [
            ("source", "source"),
            ("filter_bounds", "bounds"),
            ("legend_title", "title"),
            ("legend_font_size", "font_size"),
            ("legend_gap", "gap"),
            ("legend_text_max_width", "text_max_width"),
            ("legend_swatch_size", "swatch_size"),
            ("legend_label_color", "label_color"),
        ] {
            assert_eq!(
                plan_slot_id_for_tagged(tagged),
                property_id(canonical),
                "tagged storage `{tagged}` must resolve to `{canonical}`"
            );
        }
        assert_eq!(plan_slot_id_for_tagged("callout_place"), None);
    }

    #[test]
    fn typed_prop_keys_resolve_schemas_and_read_plan_values() {
        use animatix_core::property::keys;

        assert_eq!(lookup_property_key(keys::ELEVATION).map(|s| s.name), Some("elevation"));
        assert_eq!(lookup_property_key(keys::SOLO).map(|s| s.name), Some("solo"));
        assert_eq!(lookup_property_key(keys::SHADOW_COLOR).map(|s| s.name), Some("shadow_color"));
        assert_eq!(lookup_property_key(keys::IDLE).map(|s| s.name), Some("idle"));

        let mut timeline = crate::timeline::Timeline::new();
        let id = timeline.world_mut().spawn("card", "Rect");
        use crate::timeline::plan::PropertyKind;
        let plan = timeline.world_mut().property_plan_mut(id);
        plan.ensure_slot(keys::ELEVATION.id, PropertyKind::F32)
            .track
            .add_keyframe(0, PropertyValue::F32(12.5));
        plan.ensure_slot(keys::SOLO.id, PropertyKind::Bool)
            .track
            .add_keyframe(0, PropertyValue::Bool(true));
        plan.ensure_slot(keys::SHADOW_COLOR.id, PropertyKind::Vec4)
            .track
            .add_keyframe(0, PropertyValue::Vec4([0.1, 0.2, 0.3, 0.4]));
        plan.ensure_slot(keys::IDLE.id, PropertyKind::String)
            .track
            .add_keyframe(0, PropertyValue::String("float".to_owned()));

        let fields = timeline.world().fields(id).expect("spawned entity fields");
        assert_eq!(fields.read_tagged_key(keys::ELEVATION, 0), Some(12.5));
        assert_eq!(fields.read_tagged_key(keys::SOLO, 0), Some(true));
        assert_eq!(fields.read_tagged_key(keys::SHADOW_COLOR, 0), Some([0.1, 0.2, 0.3, 0.4]));
        assert_eq!(fields.read_tagged_key(keys::IDLE, 0).as_deref(), Some("float"));
        assert_eq!(fields.read_tagged_key(keys::ROTATE_X, 0), None);
    }
}
