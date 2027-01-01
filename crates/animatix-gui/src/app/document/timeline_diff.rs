//! Diff compiled builds so compatible edits preserve the playhead, scene and selection.

use super::DocumentSession;
use animatix::timeline::ActorField;
use std::collections::{BTreeMap, BTreeSet};
/// Stable identity of a keyframe selection.
///
/// `scene` is `None` for a single-scene document. `time_ms` is scene-local.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyframeId {
    pub scene: Option<String>,
    pub actor: String,
    pub property: String,
    pub time_ms: u64,
}
/// Keyframe times shared by selection and rebuild diff. Enumerate typed
/// storage fields so registry aliases (e.g. `background_color`) cannot duplicate IDs.
pub(crate) fn collect_per_property_keyframes(
    geometry: &animatix::timeline::animation_track::GeometryTracks,
    style: &animatix::timeline::animation_track::StyleTracks,
    shape: &animatix::timeline::animation_track::ShapeTracks,
    text: &animatix::timeline::animation_track::TextTracks,
    effects: Option<&animatix::timeline::effects::EffectChainTrack>,
) -> Vec<(String, Vec<u64>)> {
    let mut result = Vec::new();
    result.extend(
        geometry
            .model_keyframes()
            .filter(|(_, v)| !v.is_empty())
            .map(|(n, v)| (n.to_string(), v)),
    );
    let mut collect = |name: &'static str, times: &[u64]| {
        if !times.is_empty() {
            result.push((name.to_string(), times.to_vec()));
        }
    };
    geometry.for_each_track_lane(&mut collect);
    style.for_each_track_lane(&mut collect);
    shape.for_each_track_lane(&mut collect);
    text.for_each_track_lane(&mut collect);
    // Effect stages: one lane per declared parameter plus the implicit `enabled`.
    if let Some(effects) = effects {
        for stage in &effects.stages {
            let Some(effect) = animatix::timeline::effects::effect(&stage.kind) else {
                continue;
            };
            for spec in effect.params() {
                let times = stage
                    .params
                    .get(spec.name.as_ref())
                    .map(|param| param.keyframe_times())
                    .unwrap_or_default();
                if !times.is_empty() {
                    result.push((format!("{}.{}", stage.label, spec.name), times));
                }
            }
            let enabled_times = stage.enabled.keyframe_times();
            if !enabled_times.is_empty() {
                result.push((format!("{}.enabled", stage.label), enabled_times));
            }
        }
    }
    result
}
/// Property lanes in display order: a curated subset of the tier tracks, one
/// per storage field. Completeness for keyframe ids comes from each tier's
/// `for_each_track_lane`; adding a field here only adds a GUI lane.
/// [`collect_per_property_keyframes`] is the source for the emitted keyframe
/// times.
const PROPERTY_LANES: &[(&str, ActorField)] = &[
    ("position", ActorField::Position),
    ("motion_offset", ActorField::MotionOffset),
    ("rotation", ActorField::Rotation),
    ("scale", ActorField::Scale),
    ("size", ActorField::Size),
    ("layout_size", ActorField::LayoutSize),
    ("color", ActorField::Color),
    ("opacity", ActorField::Opacity),
    ("stroke_width", ActorField::StrokeWidth),
    ("stroke_color", ActorField::StrokeColor),
    ("stroke_progress", ActorField::StrokeProgress),
    ("fill_opacity", ActorField::FillOpacity),
    ("line_cap", ActorField::LineCap),
    ("line_join", ActorField::LineJoin),
    ("shape_type", ActorField::ShapeType),
    ("line_from", ActorField::LineFrom),
    ("line_to", ActorField::LineTo),
    ("arc_angles", ActorField::ArcAngles),
    ("points", ActorField::Points),
    ("commands", ActorField::Commands),
    ("vector_paths", ActorField::VectorPaths),
    ("head_size", ActorField::HeadSize),
    ("text_content", ActorField::TextContent),
    ("font_family", ActorField::FontFamily),
    ("font_size", ActorField::FontSize),
];

/// Tier tracks with no GUI display lane by design (internal geometry, gradients,
/// reveal lanes, …). Every lane emitted by `for_each_track_lane` must appear
/// here or in [`PROPERTY_LANES`]; `every_track_lane_is_classified_for_display`
/// fails otherwise, so a new field cannot silently miss a decision.
#[cfg(test)]
const NO_DISPLAY_LANES: &[&str] = &[
    "transform",
    "pivot",
    "placement_mode",
    "position_binding",
    "min_width",
    "min_height",
    "max_item_width",
    "max_height",
    "label_at",
    "callout_target",
    "callout_place",
    "callout_standoff",
    "callout_to_offset",
    "connector_from",
    "connector_to",
    "connector_routing",
    "connector_arrow",
    "volume",
    "hidden_stroke",
    "dash_pattern",
    "dash_offset",
    "blend",
    "fill_gradient",
    "stroke_gradient",
    "gradient_extend",
    "gradient_space",
    "morph_options",
    "z_index",
    "from_anchor",
    "to_anchor",
    "corner_radius",
    "font_weight",
    "font_style",
    "line_height",
    "letter_spacing",
    "word_spacing",
    "max_width",
    "text_align",
    "text_anchor",
    "text_max_width",
    "overflow",
    "language",
    "text_paths",
    "char_progress",
    "wipe_reveal",
    "wipe_direction",
    "split_reverse",
    "ascent",
    "descent",
    "baseline",
    "split_by",
    "split_stagger",
    "split_offset_y",
    "split_mask",
];
/// Read keyframe times from the supplied World tiers, or the entity field view
/// for other fields.
fn lane_keyframe_times(
    world: &animatix::timeline::World,
    id: animatix::timeline::EntityId,
    geometry: &animatix::timeline::animation_track::GeometryTracks,
    style: &animatix::timeline::animation_track::StyleTracks,
    shape: &animatix::timeline::animation_track::ShapeTracks,
    text: &animatix::timeline::animation_track::TextTracks,
    field: ActorField,
) -> Vec<u64> {
    use animatix::timeline::Interpolate;
    trait OptTrack<T> {
        fn as_track(&self) -> Option<&animatix::timeline::PropertyTrack<T>>;
    }
    impl<T> OptTrack<T> for Option<animatix::timeline::PropertyTrack<T>> {
        fn as_track(&self) -> Option<&animatix::timeline::PropertyTrack<T>> {
            self.as_ref()
        }
    }
    impl<T> OptTrack<T> for Option<Box<animatix::timeline::PropertyTrack<T>>> {
        fn as_track(&self) -> Option<&animatix::timeline::PropertyTrack<T>> {
            self.as_deref()
        }
    }
    fn times<T: Interpolate>(opt: &impl OptTrack<T>) -> Vec<u64> {
        opt.as_track()
            .map(|pt| pt.keyframes().keys().copied().collect())
            .unwrap_or_default()
    }
    match field {
        ActorField::Position => times(&geometry.position),
        ActorField::MotionOffset => times(&geometry.motion_offset),
        ActorField::Rotation => times(&geometry.rotation),
        ActorField::Scale => times(&geometry.scale),
        ActorField::Size => times(&geometry.size),
        ActorField::LayoutSize => times(&geometry.layout_size),
        ActorField::Color => times(&style.color),
        ActorField::Opacity => times(&style.opacity),
        ActorField::StrokeWidth => times(&style.stroke_width),
        ActorField::StrokeColor => times(&style.stroke_color),
        ActorField::StrokeProgress => times(&style.stroke_progress),
        ActorField::FillOpacity => times(&style.fill_opacity),
        ActorField::LineCap => style.extras().map_or_else(Vec::new, |e| times(&e.line_cap)),
        ActorField::LineJoin => style.extras().map_or_else(Vec::new, |e| times(&e.line_join)),
        ActorField::DashPattern => style.extras().map_or_else(Vec::new, |e| times(&e.dash_pattern)),
        ActorField::DashOffset => style.extras().map_or_else(Vec::new, |e| times(&e.dash_offset)),
        ActorField::Blend => style.extras().map_or_else(Vec::new, |e| times(&e.blend)),
        ActorField::FillGradient => {
            style.extras().map_or_else(Vec::new, |e| times(&e.fill_gradient))
        },
        ActorField::StrokeGradient => {
            style.extras().map_or_else(Vec::new, |e| times(&e.stroke_gradient))
        },
        ActorField::GradientExtend => {
            style.extras().map_or_else(Vec::new, |e| times(&e.gradient_extend))
        },
        ActorField::GradientSpace => {
            style.extras().map_or_else(Vec::new, |e| times(&e.gradient_space))
        },
        ActorField::MorphOptions => {
            style.extras().map_or_else(Vec::new, |e| times(&e.morph_options))
        },
        ActorField::ShapeType => times(&shape.shape_type),
        ActorField::LineFrom => times(&shape.line_from),
        ActorField::LineTo => times(&shape.line_to),
        ActorField::HeadSize => times(&shape.head_size),
        ActorField::ArcAngles => times(&shape.arc_angles),
        ActorField::CornerRadius => times(&shape.corner_radius),
        ActorField::Points => times(&shape.points),
        ActorField::Commands => times(&shape.commands),
        ActorField::VectorPaths => times(&shape.vector_paths),
        ActorField::TextContent => times(&text.text_content),
        ActorField::FontFamily => times(&text.font_family),
        ActorField::FontSize => times(&text.font_size),
        _ => world.property_keyframe_times(id, field),
    }
}
/// Include applicable or already keyed lanes. Unkeyed lanes are empty; lane
/// names match [`collect_per_property_keyframes`].
pub(crate) fn collect_property_lanes(
    world: &animatix::timeline::World,
    id: animatix::timeline::EntityId,
    geometry: &animatix::timeline::animation_track::GeometryTracks,
    style: &animatix::timeline::animation_track::StyleTracks,
    shape: &animatix::timeline::animation_track::ShapeTracks,
    text: &animatix::timeline::animation_track::TextTracks,
    effects: Option<&animatix::timeline::effects::EffectChainTrack>,
) -> Vec<(String, Vec<u64>)> {
    use animatix::timeline::{PROPERTY_REGISTRY, allowed_property_indices};

    let actor_type = world.actor_type(id);
    // Allowed storage fields for this actor kind; keying by field dedupes aliases.
    let caps = animatix::timeline::caps_for_type(actor_type).unwrap_or_default();
    let allowed_fields: Vec<ActorField> = allowed_property_indices(&caps, actor_type)
        .into_iter()
        .map(|idx| PROPERTY_REGISTRY[idx].field)
        .collect();
    // Keyframed fields keep a lane even if the registry does not expose them directly.
    let keyframed: Vec<String> =
        collect_per_property_keyframes(geometry, style, shape, text, effects)
            .into_iter()
            .map(|(property, _)| property)
            .collect();

    let mut lanes: Vec<(String, Vec<u64>)> = PROPERTY_LANES
        .iter()
        .filter(|(property, field)| {
            world.coordinate_property_error(id, property).is_none()
                && (allowed_fields.contains(field) || keyframed.iter().any(|name| name == property))
        })
        .map(|&(property, field)| {
            (
                property.to_string(),
                lane_keyframe_times(world, id, geometry, style, shape, text, field),
            )
        })
        .collect();

    for (name, times) in geometry.model_keyframes() {
        lanes.retain(|(existing, _)| existing != name);
        lanes.push((name.into(), times));
    }
    // Effect stage lanes exist whenever the scope declares the stage.
    if let Some(effects) = effects {
        for stage in &effects.stages {
            let Some(effect) = animatix::timeline::effects::effect(&stage.kind) else {
                continue;
            };
            for spec in effect.params() {
                let times = stage
                    .params
                    .get(spec.name.as_ref())
                    .map(|param| param.keyframe_times())
                    .unwrap_or_default();
                lanes.push((format!("{}.{}", stage.label, spec.name), times));
            }
            lanes.push((format!("{}.enabled", stage.label), stage.enabled.keyframe_times()));
        }
    }

    lanes
}

/// Compiled-target baseline captured before rebuild replaces the session data.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimelineFingerprint {
    actors: BTreeSet<String>,
    actors_by_scene: BTreeMap<Option<String>, BTreeSet<String>>,
    scenes: BTreeSet<String>,
    duration_ms: i64,
    keyframes: BTreeSet<KeyframeId>,
}

impl TimelineFingerprint {
    /// Capture the current compiled actor/scene/keyframe identity.
    pub fn from_document(document: &DocumentSession) -> Self {
        let mut actors = BTreeSet::new();
        let mut actors_by_scene: BTreeMap<Option<String>, BTreeSet<String>> = BTreeMap::new();
        let mut keyframes = BTreeSet::new();

        if let Some(timeline) = &document.timeline {
            actors.extend(timeline.tracks().keys().map(str::to_string));
            actors_by_scene.insert(None, timeline.tracks().keys().map(str::to_string).collect());
            for (_label, id) in timeline.tracks().iter() {
                for (property, times) in collect_per_property_keyframes(
                    timeline.world().geometry(id),
                    timeline.world().style(id),
                    timeline.world().shape_or_default(id),
                    timeline.world().text_or_default(id),
                    None,
                ) {
                    for time_ms in times {
                        keyframes.insert(KeyframeId {
                            scene: None,
                            actor: timeline.world().label(id).unwrap_or("").to_string(),
                            property: property.to_string(),
                            time_ms,
                        });
                    }
                }
            }
        } else if let Some(composition) = &document.composition {
            for scene_name in &composition.declaration_order {
                let Some(scene) = composition.scenes.get(scene_name) else {
                    continue;
                };
                let scene_actors: BTreeSet<String> =
                    scene.timeline.tracks().keys().map(str::to_string).collect();
                actors.extend(scene_actors.iter().cloned());
                actors_by_scene.insert(Some(scene_name.clone()), scene_actors);
                for (_label, id) in scene.timeline.tracks().iter() {
                    for (property, times) in collect_per_property_keyframes(
                        scene.timeline.world().geometry(id),
                        scene.timeline.world().style(id),
                        scene.timeline.world().shape_or_default(id),
                        scene.timeline.world().text_or_default(id),
                        None,
                    ) {
                        for time_ms in times {
                            keyframes.insert(KeyframeId {
                                scene: Some(scene_name.clone()),
                                actor: scene.timeline.world().label(id).unwrap_or("").to_string(),
                                property: property.to_string(),
                                time_ms,
                            });
                        }
                    }
                }
            }
        }

        let scenes = document
            .composition
            .as_ref()
            .map(|composition| composition.declaration_order.iter().cloned().collect())
            .unwrap_or_default();

        Self {
            actors,
            actors_by_scene,
            scenes,
            duration_ms: (document.duration_s * 1000.0).round() as i64,
            keyframes,
        }
    }

    pub fn has_actor(&self, scene: Option<&str>, label: &str) -> bool {
        self.actors_by_scene
            .get(&scene.map(str::to_owned))
            .is_some_and(|actors| actors.contains(label))
    }

    /// Keyframes that still exist in the current build.
    pub fn surviving_keyframes(
        &self,
        keyframes: impl IntoIterator<Item = KeyframeId>,
    ) -> Vec<KeyframeId> {
        keyframes
            .into_iter()
            .filter(|keyframe| self.keyframes.contains(keyframe))
            .collect()
    }
}

/// Structural difference between two timeline builds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimelineDiff {
    pub added_actors: Vec<String>,
    pub removed_actors: Vec<String>,
    pub added_scenes: Vec<String>,
    pub removed_scenes: Vec<String>,
    /// New duration minus previous duration, in milliseconds.
    pub duration_ms_delta: i64,
    pub added_keyframes: Vec<KeyframeId>,
    pub removed_keyframes: Vec<KeyframeId>,
}

impl TimelineDiff {
    /// Compute the difference between two fingerprints.
    pub fn between(previous: &TimelineFingerprint, current: &TimelineFingerprint) -> Self {
        Self {
            added_actors: current.actors.difference(&previous.actors).cloned().collect(),
            removed_actors: previous.actors.difference(&current.actors).cloned().collect(),
            added_scenes: current.scenes.difference(&previous.scenes).cloned().collect(),
            removed_scenes: previous.scenes.difference(&current.scenes).cloned().collect(),
            duration_ms_delta: current.duration_ms - previous.duration_ms,
            added_keyframes: current.keyframes.difference(&previous.keyframes).cloned().collect(),
            removed_keyframes: previous.keyframes.difference(&current.keyframes).cloned().collect(),
        }
    }
}

/// Keep valid playhead times. Otherwise pick the nearest surviving keyframe
/// (in composition time) or the new duration if none remain.
pub fn preserved_time_s(previous_time_s: f64, document: &DocumentSession) -> f64 {
    let duration_s = document.duration_s.max(0.1);
    if previous_time_s <= duration_s {
        return previous_time_s;
    }

    let times = if document.is_composition() {
        super::timeline_keyframe_times_s(None, document.composition.as_ref())
    } else {
        document
            .active_timeline()
            .map(|timeline| timeline.keyframe_times_s())
            .unwrap_or_default()
    };
    times
        .into_iter()
        .filter(|time_s| *time_s <= duration_s)
        .min_by(|a, b| (a - previous_time_s).abs().total_cmp(&(b - previous_time_s).abs()))
        .unwrap_or(duration_s)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::DocumentSession;
    use super::*;

    fn load_session(source: &str) -> DocumentSession {
        let mut session =
            DocumentSession::from_source(PathBuf::from("test.amx"), source.to_string()).unwrap();
        session.rebuild().expect("valid source should rebuild");
        session
    }

    fn id(scene: Option<&str>, actor: &str, property: &str, time_ms: u64) -> KeyframeId {
        KeyframeId {
            scene: scene.map(ToOwned::to_owned),
            actor: actor.to_string(),
            property: property.to_string(),
            time_ms,
        }
    }

    #[test]
    fn diff_reports_added_and_removed_actors() {
        let previous =
            TimelineFingerprint::from_document(&load_session("#0s\nbox: Rect, size: (100, 100)\n"));
        let current = TimelineFingerprint::from_document(&load_session(
            "#0s\nbox: Rect, size: (100, 100)\ncircle: Ellipse, size: (40, 40)\n",
        ));

        let diff = TimelineDiff::between(&previous, &current);
        assert_eq!(diff.added_actors, vec!["circle"]);
        assert!(diff.removed_actors.is_empty());
    }

    #[test]
    fn diff_reports_removed_actors_and_duration_delta() {
        let previous = TimelineFingerprint::from_document(&load_session(
            "#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.color = red\n",
        ));
        let current = TimelineFingerprint::from_document(&load_session("#0s\n"));

        let diff = TimelineDiff::between(&previous, &current);
        assert_eq!(diff.removed_actors, vec!["box"]);
        assert_eq!(diff.duration_ms_delta, -1900);
    }

    #[test]
    fn diff_reports_scene_changes() {
        let previous = TimelineFingerprint::from_document(&load_session(
            "# Intro\n#0s\ntitle: Text, text: \"Hi\"\n# Diagram\n#0s\ngraph: Rect\n",
        ));
        let current = TimelineFingerprint::from_document(&load_session(
            "# Intro\n#0s\ntitle: Text, text: \"Hi\"\n",
        ));

        let diff = TimelineDiff::between(&previous, &current);
        assert_eq!(diff.removed_scenes, vec!["Diagram"]);
        assert!(diff.removed_actors.iter().any(|label| label == "graph"));
    }

    #[test]
    fn no_op_build_has_empty_diff() {
        let source = "#0s\nbox: Rect, size: (100, 100)\n";
        let previous = TimelineFingerprint::from_document(&load_session(source));
        let current = TimelineFingerprint::from_document(&load_session(source));
        let diff = TimelineDiff::between(&previous, &current);

        assert_eq!(diff, TimelineDiff::default());
    }

    #[test]
    fn surviving_keyframes_filter_removed_actors_and_properties() {
        let current = TimelineFingerprint::from_document(&load_session(
            "#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.color = red\n",
        ));

        let kept = current.surviving_keyframes(vec![
            id(None, "box", "size", 0),
            id(None, "box", "color", 2000),
            id(None, "box", "position", 2000),
            id(None, "gone", "color", 2000),
        ]);

        assert_eq!(kept, vec![id(None, "box", "size", 0), id(None, "box", "color", 2000)]);
    }

    #[test]
    fn diff_reports_removed_property_keyframe_identity() {
        let previous = TimelineFingerprint::from_document(&load_session(
            "#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.color = red\n",
        ));
        let current = TimelineFingerprint::from_document(&load_session(
            "#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.position = (200, 0)\n",
        ));

        let diff = TimelineDiff::between(&previous, &current);
        assert!(diff.removed_keyframes.iter().any(|keyframe| {
            keyframe.scene.is_none()
                && keyframe.actor == "box"
                && keyframe.property == "color"
                && keyframe.time_ms == 2000
        }));
        assert!(diff.added_keyframes.iter().any(|keyframe| {
            keyframe.scene.is_none()
                && keyframe.actor == "box"
                && keyframe.property == "position"
                && keyframe.time_ms == 2000
        }));
    }

    #[test]
    fn fingerprint_does_not_emit_registry_alias_keyframes() {
        let current = TimelineFingerprint::from_document(&load_session(
            "#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.color = red\n",
        ));

        assert!(
            current
                .surviving_keyframes(vec![id(None, "box", "background_color", 2000)])
                .is_empty(),
            "background_color aliases ActorField::Color and must not create a separate identity"
        );
        assert_eq!(
            current.surviving_keyframes(vec![id(None, "box", "color", 2000)]),
            vec![id(None, "box", "color", 2000)]
        );
    }

    #[test]
    fn composition_fingerprint_qualifies_keyframes_by_scene() {
        let fingerprint = TimelineFingerprint::from_document(&load_session(
            "# A\n#0s\nbox: Rect, size: (100, 100)\n# B\n#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.color = red\n",
        ));

        let kept = fingerprint.surviving_keyframes(vec![
            id(Some("A"), "box", "size", 0),
            id(Some("B"), "box", "size", 0),
            id(Some("B"), "box", "color", 2000),
            id(None, "box", "color", 2000),
        ]);

        assert_eq!(
            kept,
            vec![
                id(Some("A"), "box", "size", 0),
                id(Some("B"), "box", "size", 0),
                id(Some("B"), "box", "color", 2000),
            ]
        );
    }

    #[test]
    fn composition_diff_drops_only_removed_scene_keyframes() {
        let previous = TimelineFingerprint::from_document(&load_session(
            "# A\n#0s\nbox: Rect, size: (100, 100)\n# B\n#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.color = red\n",
        ));
        let current = TimelineFingerprint::from_document(&load_session(
            "# A\n#0s\nbox: Rect, size: (100, 100)\n",
        ));

        let diff = TimelineDiff::between(&previous, &current);
        assert_eq!(diff.removed_scenes, vec!["B"]);
        assert!(diff.removed_keyframes.iter().all(|id| id.scene.as_deref() == Some("B")));
        assert!(
            diff.removed_keyframes
                .iter()
                .any(|id| { id.actor == "box" && id.property == "color" && id.time_ms == 2000 })
        );
        assert!(diff.removed_actors.iter().all(|actor| actor != "box"));
    }

    #[test]
    fn property_lanes_are_unique_and_cover_unkeyframed_properties() {
        let document = load_session("#0s\nbox: Rect, size: (100, 100)\n#2s\nbox.color = red\n");
        let timeline = document.active_timeline().expect("single-scene timeline");
        let id = timeline.get_entity_id("box").expect("box entity");

        let lanes = collect_property_lanes(
            timeline.world(),
            id,
            timeline.world().geometry(id),
            timeline.world().style(id),
            timeline.world().shape_or_default(id),
            timeline.world().text_or_default(id),
            None,
        );

        let mut names: Vec<String> = lanes.iter().map(|(name, _)| name.clone()).collect();
        let lane_count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), lane_count, "lane names must be unique");

        // Every keyframed property that owns a display lane matches the typed
        // collector. Projection/effect lanes are not tier tracks; tier fields
        // outside `PROPERTY_LANES` must be classified in `NO_DISPLAY_LANES`.
        let mut tier_lanes = std::collections::BTreeSet::new();
        timeline.world().geometry(id).for_each_track_lane(&mut |name, _| {
            tier_lanes.insert(name);
        });
        timeline.world().style(id).for_each_track_lane(&mut |name, _| {
            tier_lanes.insert(name);
        });
        timeline.world().shape_or_default(id).for_each_track_lane(&mut |name, _| {
            tier_lanes.insert(name);
        });
        timeline.world().text_or_default(id).for_each_track_lane(&mut |name, _| {
            tier_lanes.insert(name);
        });
        for (property, times) in collect_per_property_keyframes(
            timeline.world().geometry(id),
            timeline.world().style(id),
            timeline.world().shape_or_default(id),
            timeline.world().text_or_default(id),
            None,
        ) {
            if !tier_lanes.contains(property.as_str()) {
                continue;
            }
            if !PROPERTY_LANES.iter().any(|(name, _)| *name == property) {
                assert!(
                    NO_DISPLAY_LANES.contains(&property.as_str()),
                    "keyframed property '{property}' has no display lane and is not classified internal"
                );
                continue;
            }
            let lane = lanes
                .iter()
                .find(|(name, _)| *name == property)
                .unwrap_or_else(|| panic!("missing lane for keyframed property '{property}'"));
            assert_eq!(lane.1, times, "lane '{property}' times must match typed collector");
        }

        // An unkeyframed but animatable property still gets an empty lane.
        let rotation = lanes
            .iter()
            .find(|(name, _)| *name == "rotation")
            .expect("rotation lane must exist for a Rect");
        assert!(rotation.1.is_empty(), "unkeyframed rotation lane must be empty");
    }

    #[test]
    fn every_track_lane_is_classified_for_display() {
        use std::collections::BTreeSet;

        let mut seen = BTreeSet::new();
        animatix::timeline::animation_track::GeometryTracks::default().for_each_track_lane(
            &mut |name, _| {
                seen.insert(name);
            },
        );
        animatix::timeline::animation_track::StyleTracks::default().for_each_track_lane(
            &mut |name, _| {
                seen.insert(name);
            },
        );
        animatix::timeline::animation_track::ShapeTracks::default().for_each_track_lane(
            &mut |name, _| {
                seen.insert(name);
            },
        );
        animatix::timeline::animation_track::TextTracks::default().for_each_track_lane(
            &mut |name, _| {
                seen.insert(name);
            },
        );

        for name in seen {
            assert!(
                PROPERTY_LANES.iter().any(|(property, _)| *property == name)
                    || NO_DISPLAY_LANES.contains(&name),
                "track lane '{name}' must get a display lane or be classified in NO_DISPLAY_LANES"
            );
        }
    }

    #[test]
    fn property_lanes_dedupe_registry_alias_fields() {
        let document = load_session("#0s\nbox: Rect\n");
        let timeline = document.active_timeline().expect("single-scene timeline");
        let id = timeline.get_entity_id("box").expect("box entity");

        // `background_color` aliases `ActorField::Color`; it must not be its own lane.
        assert!(
            !collect_property_lanes(
                timeline.world(),
                id,
                timeline.world().geometry(id),
                timeline.world().style(id),
                timeline.world().shape_or_default(id),
                timeline.world().text_or_default(id),
                None,
            )
            .iter()
            .any(|(name, _)| *name == "background_color"),
            "registry aliases must collapse onto the storage field's lane"
        );
    }

    #[test]
    fn preserved_time_uses_global_composition_keyframes() {
        let document =
            load_session("# A\n#0s\nbox: Rect\n# B\n#0s\nbox: Rect\n#2s\nbox.color = red\n");

        // Global keyframes: A at 0s and B at ~2.0167s (A is floored to one frame,
        // and the instant `2s` color assignment is pre-seeded 1 ms early). A
        // playhead past the composition duration must land on that global keyframe,
        // not on scene-local time.
        let preserved = preserved_time_s(5.0, &document);
        assert!(preserved > 2.0, "expected a global keyframe after 2s, got {preserved}");
        assert!(
            preserved <= 2.0 + 1.0 / 60.0 + 0.01,
            "expected the ~2.0167s global keyframe, got {preserved}"
        );
    }

    #[test]
    fn preserved_time_keeps_in_bounds_playhead() {
        let document = load_session("#0s\nbox: Rect\n#2s\nbox.color = red\n");
        assert_eq!(preserved_time_s(1.5, &document), 1.5);
    }

    #[test]
    fn preserved_time_uses_nearest_keyframe_after_shrink() {
        let document = load_session("#0s\nbox: Rect\n#2s\nbox.color = red\n");
        assert_eq!(preserved_time_s(3.5, &document), 2.0);
    }

    #[test]
    fn preserved_time_uses_default_keyframe_when_no_authored_keyframes() {
        let document = load_session("");
        assert_eq!(preserved_time_s(5.0, &document), 0.0);
    }
}
