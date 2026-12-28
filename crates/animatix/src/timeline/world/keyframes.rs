//! Property-name keyed keyframe introspection over one entity.
//!
//! The GUI, build diagnostics and action verbs ask questions like "does
//! `card` have an `opacity` keyframe at 1s" by property *name*; inside the
//! engine everything is an [`ActorField`] on an [`EntityId`]. This module is
//! the boundary conversion, layered on the id-keyed queries in
//! `world/fields.rs`.

use super::{EntityId, World};

impl World {
    /// Resolve a source property name to its storage field for this entity.
    ///
    /// Canonical properties use the per-actor binding (`text_max_width` stores
    /// on `TextTracks` for text actors and on Legend's tagged lane); typed-lane
    /// aliases with no source name fall back to the static lookup table.
    fn field_for_actor_property(
        &self,
        id: EntityId,
        property: &str,
    ) -> Option<crate::timeline::property_registry::ActorField> {
        crate::timeline::property_registry::field_for_actor_property(
            property,
            &self.caps(id),
            self.actor_type(id),
        )
    }

    /// Check whether a property is supported in this entity's coordinate domain.
    pub fn coordinate_property_error(&self, id: EntityId, property: &str) -> Option<&'static str> {
        self.placement_domain(id)?.property_error(property)
    }

    /// Inspect the value type after a property is bound to an entity.
    pub fn property_value_type(
        &self,
        id: EntityId,
        schema: &crate::timeline::PropertySchema,
    ) -> crate::timeline::ValueType {
        if self.placement_domain(id) == Some(animatix_core::spatial::Domain::Model)
            && animatix_core::actor_query::model_property_type(self.actor_type(id), schema.name)
                == Some(animatix_core::actor_query::ModelPropertyType::Vec3)
        {
            crate::timeline::ValueType::Vec3
        } else {
            schema.value_type_for_actor(self.actor_type(id))
        }
    }
    /// Read a property value, falling back to the schema default if the
    /// entity has no value for this property.
    ///
    /// The actor type is resolved from the entity itself: it is only needed
    /// for the schema default, whose caps projection is identity-derived.
    pub fn read_property_value_or_default(
        &self,
        id: EntityId,
        schema: &crate::timeline::property_registry::PropertySchema,
        time_ms: u64,
    ) -> crate::timeline::PropertyValue {
        if let Some(v) =
            self.geometry(id).projection.as_ref().and_then(|g| g.read(schema.name, time_ms))
        {
            use crate::timeline::{PropertyValue, Value};
            return match v {
                Value::Num(n) => PropertyValue::F32(n as f32),
                Value::Vec3(v) => PropertyValue::Vec3(v.map(|n| n as f32)),
                Value::Vec2(v) => PropertyValue::Vec2(v.map(|n| n as f32)),
                Value::Color(c) | Value::Vec4(c) => PropertyValue::Vec4(c.map(|n| n as f32)),
                Value::Bool(b) => PropertyValue::Bool(b),
                Value::Str(s) => PropertyValue::String(s),
                _ => unreachable!("scalar, vector, and color spatial properties"),
            };
        }
        let caps = self.caps(id);
        let actor_type = self.actor_type(id);
        let slot = (schema.field
            != crate::timeline::property_registry::ActorField::Tagged("callout_place"))
        .then(|| crate::timeline::property_registry::property_id(schema.name))
        .flatten();
        crate::timeline::property_engine::read_property_value_resolved(
            self.fields(id).as_ref(),
            actor_type,
            schema,
            slot,
            time_ms,
        )
        .or_else(|| match schema.name {
            "radius" if caps.shape == Some(animatix_core::caps::ShapeKind::Ellipse) => {
                use crate::timeline::TrackAccessor as _;
                let [rx, ry] =
                    self.geometry(id).size.get(time_ms, crate::timeline::DEFAULT_LAYOUT_HALF_SIZE);
                Some(crate::timeline::PropertyValue::F32(rx.min(ry)))
            },
            "bar_width" => self.bar_layout(id)?.spacing_property(schema.name),
            "gap" => self.bar_layout(id).and_then(|layout| layout.spacing_property("gap")).or_else(
                || self.legend(id).map(|legend| crate::timeline::PropertyValue::F32(legend.gap)),
            ),
            _ => None,
        })
        .unwrap_or_else(|| schema.default_value(&caps))
    }

    /// Easing into the keyframe on an authored property.
    pub fn keyframe_easing_for(
        &self,
        id: EntityId,
        property: &str,
        t: u64,
    ) -> Option<crate::easing::Easing> {
        if let Some(e) = self.geometry(id).projection.as_ref().and_then(|g| g.easing(property, t)) {
            return Some(e);
        }
        self.property_keyframe_easing(id, self.field_for_actor_property(id, property)?, t)
    }

    /// Check if a keyframe exists for the given property at exactly `time_ms`.
    /// The `property` parameter is a string name like `"position"`, `"opacity"`, etc.
    pub fn has_keyframe_at(&self, id: EntityId, property: &str, time_ms: u64) -> bool {
        if let Some(times) = self.geometry(id).projection.as_ref().and_then(|g| g.times(property)) {
            return times.contains(&time_ms);
        }
        let Some(field) = self.field_for_actor_property(id, property) else {
            return false;
        };
        self.property_has_keyframe_at(id, field, time_ms)
    }

    /// Check if the property has any keyframes at all (regardless of time).
    pub fn has_keyframes_for(&self, id: EntityId, property: &str) -> bool {
        if let Some(times) = self.geometry(id).projection.as_ref().and_then(|g| g.times(property)) {
            return !times.is_empty();
        }
        let Some(field) = self.field_for_actor_property(id, property) else {
            return false;
        };
        self.property_keyframe_count(id, field) > 0
    }

    /// List all keyframe times (in ms) for the given property, sorted and
    /// deduplicated.
    pub fn list_keyframes(&self, id: EntityId, property: &str) -> Vec<u64> {
        if let Some(times) = self.geometry(id).projection.as_ref().and_then(|g| g.times(property)) {
            return times;
        }
        let Some(field) = self.field_for_actor_property(id, property) else {
            return Vec::new();
        };
        let mut times: Vec<u64> = self.property_keyframe_times(id, field);
        times.sort_unstable();
        times.dedup();
        times
    }
}

#[cfg(test)]
mod tests {
    use crate::timeline::Timeline;
    use crate::timeline::property_track::PropertyTrack;

    #[test]
    fn property_name_queries_resolve_through_the_world() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");
        let mut opacity = PropertyTrack::new(0.0_f32);
        opacity.add_keyframe(100, 1.0, crate::easing::Easing::Linear);
        timeline.world_mut().style_mut(id).opacity = Some(opacity);

        assert!(timeline.world().has_keyframes_for(id, "opacity"));
        assert!(!timeline.world().has_keyframes_for(id, "rotation"));
        assert_eq!(timeline.world().list_keyframes(id, "opacity"), vec![100]);
        assert!(timeline.world().has_keyframe_at(id, "opacity", 100));
        assert!(!timeline.world().has_keyframe_at(id, "opacity", 50));
        assert!(!timeline.world().has_keyframe_at(id, "not_a_property", 0));
    }
}
