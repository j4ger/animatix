//! Registry-driven `PropertyPlan` component accessors and O(1) 3D plan sampling.

use super::{EntityId, World};
use crate::timeline::plan::PropertyPlan;
use crate::timeline::property_engine::PropertyValue;

pub(crate) struct Plan3dIds {
    pub(crate) rotate_x: Option<animatix_syntax::schema::PropertyId>,
    pub(crate) rotate_y: Option<animatix_syntax::schema::PropertyId>,
    pub(crate) elevation: Option<animatix_syntax::schema::PropertyId>,
    pub(crate) scale_x: Option<animatix_syntax::schema::PropertyId>,
    pub(crate) scale_y: Option<animatix_syntax::schema::PropertyId>,
}

#[inline]
pub(crate) fn plan_3d_ids() -> &'static Plan3dIds {
    static IDS: std::sync::OnceLock<Plan3dIds> = std::sync::OnceLock::new();
    IDS.get_or_init(|| Plan3dIds {
        rotate_x: crate::timeline::property_registry::plan_slot_id_for_tagged("rotate_x"),
        rotate_y: crate::timeline::property_registry::plan_slot_id_for_tagged("rotate_y"),
        elevation: crate::timeline::property_registry::plan_slot_id_for_tagged("elevation"),
        scale_x: crate::timeline::property_registry::plan_slot_id_for_tagged("scale_x"),
        scale_y: crate::timeline::property_registry::plan_slot_id_for_tagged("scale_y"),
    })
}

impl World {
    /// Property plan for an entity.
    #[inline(always)]
    pub fn property_plan(&self, id: EntityId) -> &PropertyPlan {
        self.property_plan.get(id).unwrap_or(&self.default_property_plan)
    }

    /// Returns `true` when `id` has a populated custom `PropertyPlan` slot.
    ///
    /// Short-circuits in O(1) via `self.property_plan.present() != 0` without
    /// touching the sparse index array when no entity in the world uses a plan.
    #[inline(always)]
    pub(crate) fn has_custom_property_plan(&self, id: EntityId) -> bool {
        self.property_plan.present() != 0 && self.property_plan.get(id).is_some()
    }

    /// Mutable property plan for an entity, allocating a sparse slot on first use.
    #[inline(always)]
    pub fn property_plan_mut(&mut self, id: EntityId) -> &mut PropertyPlan {
        self.property_plan.get_or_insert_with(id, PropertyPlan::default)
    }

    /// Rebuild an entity's plan from its identity.
    ///
    /// The plan is lazy: slots are created on the first write, so there is
    /// nothing to project or merge here. This is a no-op; previously written
    /// slots persist unchanged.
    pub fn rebuild_property_plan(&mut self, _id: EntityId) {}

    /// Fast SoA sampler for `(rotate_x, rotate_y, elevation)` from `id`'s
    /// `PropertyPlan`. Returns `(0.0, 0.0, None)` in O(1) without touching the
    /// sparse table when no entity in the world has a custom `PropertyPlan`.
    #[inline(always)]
    pub(crate) fn sample_plan_3d(&self, id: EntityId, time_ms: u64) -> (f64, f64, Option<f32>) {
        if self.property_plan.present() == 0 {
            return (0.0, 0.0, None);
        }
        let Some(plan) = self.property_plan.get(id) else {
            return (0.0, 0.0, None);
        };
        Self::sample_plan_3d_present(plan, time_ms)
    }

    /// Fast sampler for `(scale_x, scale_y)` from `id`'s `PropertyPlan`.
    /// Returns `(1.0, 1.0)` when absent.
    #[inline(always)]
    pub(crate) fn sample_plan_scale_xy(&self, id: EntityId, time_ms: u64) -> (f64, f64) {
        if self.property_plan.present() == 0 {
            return (1.0, 1.0);
        }
        let Some(plan) = self.property_plan.get(id) else {
            return (1.0, 1.0);
        };
        let ids = plan_3d_ids();
        let sample_f32 = |slot_id: Option<animatix_syntax::schema::PropertyId>| -> Option<f32> {
            let id = slot_id?;
            match plan.get(id)?.track.sample(time_ms)? {
                PropertyValue::F32(v) => Some(v),
                _ => None,
            }
        };
        let sx = sample_f32(ids.scale_x).map_or(1.0, f64::from);
        let sy = sample_f32(ids.scale_y).map_or(1.0, f64::from);
        (sx, sy)
    }

    fn sample_plan_3d_present(plan: &PropertyPlan, time_ms: u64) -> (f64, f64, Option<f32>) {
        let ids = plan_3d_ids();
        let sample_f32 = |slot_id: Option<animatix_syntax::schema::PropertyId>| -> Option<f32> {
            let id = slot_id?;
            match plan.get(id)?.track.sample(time_ms)? {
                PropertyValue::F32(v) => Some(v),
                _ => None,
            }
        };
        let rotate_x = sample_f32(ids.rotate_x).map_or(0.0, f64::from);
        let rotate_y = sample_f32(ids.rotate_y).map_or(0.0, f64::from);
        let elevation = sample_f32(ids.elevation);
        (rotate_x, rotate_y, elevation)
    }
}

#[cfg(test)]
mod tests {
    use crate::timeline::Timeline;

    #[test]
    fn world_property_plan_rebuilds() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");
        assert!(!timeline.world().has_custom_property_plan(id));
        assert!(
            timeline.world().property_plan(id).is_empty(),
            "a freshly spawned actor's plan starts empty"
        );
        assert_eq!(timeline.world().sample_plan_3d(id, 0), (0.0, 0.0, None));

        timeline.world_mut().rebuild_property_plan(id);

        // A write creates exactly the slot for the written property.
        let opacity = crate::timeline::property_registry::property_id("opacity").expect("opacity");
        timeline
            .world_mut()
            .property_plan_mut(id)
            .ensure_slot(opacity, crate::timeline::PropertyKind::F32)
            .track
            .add_keyframe(0, crate::timeline::PropertyValue::F32(0.5));
        assert!(timeline.world().has_custom_property_plan(id));
        assert!(
            timeline.world().property_plan(id).get(opacity).is_some(),
            "a write creates the slot"
        );
    }
}
