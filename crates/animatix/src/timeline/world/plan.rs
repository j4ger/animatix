//! Registry-driven `PropertyPlan` component accessors.

use super::{EntityId, World};

impl World {
    /// Property plan for an entity.
    #[inline(always)]
    pub fn property_plan(&self, id: EntityId) -> &crate::timeline::plan::PropertyPlan {
        self.property_plan.get(id).unwrap_or(&self.default_property_plan)
    }

    /// Mutable property plan for an entity, allocating a sparse slot on first use.
    #[inline(always)]
    pub fn property_plan_mut(&mut self, id: EntityId) -> &mut crate::timeline::plan::PropertyPlan {
        self.property_plan
            .get_or_insert_with(id, crate::timeline::plan::PropertyPlan::default)
    }

    /// Rebuild an entity's plan from its identity.
    ///
    /// The plan is lazy: slots are created on the first write, so there is
    /// nothing to project or merge here. This is a no-op; previously written
    /// slots persist unchanged.
    pub fn rebuild_property_plan(&mut self, _id: EntityId) {}
}

#[cfg(test)]
mod tests {
    use crate::timeline::Timeline;

    #[test]
    fn world_property_plan_rebuilds() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");
        assert!(
            timeline.world().property_plan(id).is_empty(),
            "a freshly spawned actor's plan starts empty"
        );

        timeline.world_mut().rebuild_property_plan(id);

        // A write creates exactly the slot for the written property.
        let opacity = crate::timeline::property_registry::property_id("opacity").expect("opacity");
        timeline
            .world_mut()
            .property_plan_mut(id)
            .ensure_slot(opacity, crate::timeline::PropertyKind::F32)
            .track
            .add_keyframe(0, crate::timeline::PropertyValue::F32(0.5));
        assert!(
            timeline.world().property_plan(id).get(opacity).is_some(),
            "a write creates the slot"
        );
    }
}
