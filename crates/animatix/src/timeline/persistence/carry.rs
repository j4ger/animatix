//! Carry-bag construction: `Timeline::compute_carry_bag` and the recursive
//! per-actor snapshot walk.

use std::collections::BTreeMap;

use super::snapshot::snapshot_effects;
use super::{
    CarriedCamera, CarriedChildOrder, CarriedMeta, CarryBag, CarryEntry, snapshot_geometry_at,
    snapshot_highlight_at, snapshot_local_bounds, snapshot_payload_at, snapshot_property_plan_at,
    snapshot_shape_at, snapshot_style_at, snapshot_text_at,
};
use crate::timeline::{EntityId, Timeline};

impl Default for CarriedMeta {
    fn default() -> Self {
        Self {
            visible: true,
            camera_follow: true,
            parallax: 1.0,
            hidden_by_default: false,
        }
    }
}

/// Recursively collect persistent actors and their children into a CarryBag.
fn collect_persistent_entries(
    timeline: &Timeline,
    label: &str,
    time_ms: u64,
    ancestors_are_persistent: bool,
    entries: &mut BTreeMap<String, CarryEntry>,
) {
    let Some(id) = timeline.world.get_id(label) else {
        tracing::warn!("Skipping persistent entry for missing actor '{}'", label);
        return;
    };

    // A mounted plan owns its local actors. Ownership is an explicit boundary:
    // caller persistence does not propagate through it. Any caller-owned actor
    // below this point that explicitly persists is visited independently from
    // `persistence_flags_iter` and becomes a carry root of its own.
    if timeline.world.plan_ownership(id).is_some() {
        return;
    }

    let is_persistent = timeline.persistence_flag(label) || ancestors_are_persistent;

    if !is_persistent {
        return;
    }

    // A clip is scheduled and mixed on its declaring scene's clock.
    // Persistent parent layout can carry its other children independently.
    if timeline.world.video_clips.get(id).is_some() {
        tracing::warn!("Video actor '{label}' ends at its scene boundary");
        return;
    }

    if timeline.world.snapshots.contains(id) {
        return; // The capture source and shutter clock are scene-local.
    }
    if timeline.world.emitters.contains(id) {
        tracing::warn!("Emitter '{label}' ends at its scene boundary");
        return;
    }

    // Build child entries first so their references can be moved in.
    let mut child_entries = BTreeMap::new();
    let animated_captions =
        timeline.world.plot_payload(id).and_then(|plot| plot.bar_captions.as_deref());
    for child_label in timeline.child_labels(label) {
        if let Some(captions) = animated_captions
            && let Some(child_id) = timeline.world.get_id(child_label)
            && captions.entities.contains(&child_id)
        {
            // The successor rebuilds these generated children from the sampled dataset.
            continue;
        }
        collect_persistent_entries(
            timeline,
            child_label,
            time_ms,
            true, // parent is persistent, so children carry too
            &mut child_entries,
        );
    }

    let carried_child_labels: std::collections::HashSet<String> =
        child_entries.keys().cloned().collect();
    let effects = timeline.world.effects(id).map(|chain| snapshot_effects(chain, time_ms));
    let highlight = snapshot_highlight_at(timeline.world.highlight_or_default(id), time_ms);
    let property_plan = snapshot_property_plan_at(timeline.world.property_plan(id), time_ms);
    let mut shape = snapshot_shape_at(timeline.world.shape_or_default(id), time_ms);
    let text = snapshot_text_at(timeline.world.text_or_default(id), time_ms);
    let geometry = snapshot_geometry_at(timeline.world.geometry(id), time_ms);
    let style = snapshot_style_at(timeline.world.style(id), time_ms);
    let payload = timeline
        .world
        .payload(id)
        .map_or_else(crate::primitives::PrimitivePayload::default, |payload| {
            snapshot_payload_at(&payload, time_ms)
        });
    if !timeline.world.bar_data_transitions(id).is_empty()
        && let Some(plot) = payload.as_plot()
        && let Some(layout) = &plot.bar_layout
    {
        shape.vector_paths =
            Some(Box::new(super::PropertyTrack::new(layout.vector_paths(&plot.bar_data))));
        *shape.vector_paths_memo.get_mut() = None;
    }
    let actor_type = timeline.world.actor_type(id).to_string();
    let caps = timeline.world.caps_overrides.get(id).copied();
    // `meta` is a required store with scene defaults now, so only carry it when
    // it differs from the defaults the destination spawn already installs.
    let meta = {
        let meta = timeline.world.meta(id);
        let carried = CarriedMeta {
            visible: meta.visible,
            camera_follow: meta.camera_follow,
            parallax: meta.parallax,
            hidden_by_default: meta.hidden_by_default,
        };
        (carried != CarriedMeta::default()).then_some(carried)
    };
    let child_order = timeline.world.child_order.get(id).map(|component| {
        let order_labels = |ids: &[EntityId]| -> Vec<String> {
            ids.iter()
                .filter_map(|child_id| timeline.world.label(*child_id))
                .filter(|child_label| carried_child_labels.contains(*child_label))
                .map(str::to_string)
                .collect()
        };
        CarriedChildOrder {
            default_order: order_labels(&component.track.default_value),
            keyframes: component
                .track
                .keyframes
                .iter()
                .map(|(time, (ids, easing))| (*time, order_labels(ids), *easing))
                .collect(),
        }
    });

    let local_bounds = snapshot_local_bounds(&timeline.world, id);
    let relative_position_target =
        match geometry.position_binding.as_ref().map(|track| track.evaluate_copy(0)) {
            Some(crate::timeline::PositionBinding::RelativeTo { target, .. }) => {
                timeline.world.label(target).map(str::to_string)
            },
            _ => None,
        };

    entries.insert(
        label.to_string(),
        CarryEntry {
            actor_type,
            children: child_entries,
            persistent: timeline.persistence_flag(label),
            auto_color_slot: timeline.auto_color_slot(label),
            container_layout: timeline.container_layout(label).map(|layout| {
                let mut layout = layout.clone();
                layout.child_order.retain(|child_id| {
                    timeline
                        .world
                        .label(*child_id)
                        .is_some_and(|child_label| carried_child_labels.contains(child_label))
                });
                layout
            }),
            transcript: timeline.transcript(label).cloned(),
            coordinate_frame: timeline.coordinate_frame_for(label).cloned(),
            effects,
            payload,
            highlight,
            shape,
            text,
            geometry,
            style,
            property_plan,
            caps,
            meta,
            child_order,
            local_bounds,
            relative_position_target,
        },
    );
}

impl Timeline {
    /// Snapshot the timeline at a given time, returning a `CarryBag`.
    ///
    /// Iterates the entities' [`crate::timeline::PersistenceComponent`]s,
    /// collapses each property tier to a single keyframe, and recursively
    /// snapshots children. `has_successor == false` warns
    /// `PersistTargetNotCarried` since there is no next scene.
    pub fn compute_carry_bag(&self, time_ms: u64, _has_successor: bool) -> CarryBag {
        let mut entries = BTreeMap::new();

        // `persist camera` has no track; sample its axes where the scene ends.
        let camera = self.camera_persistent.then(|| {
            let (pan, zoom, spin) = self.camera.values_at(time_ms);
            CarriedCamera { pan, zoom, spin }
        });

        let persistent_labels: Vec<&str> = self
            .persistence_flags_iter()
            .filter(|(_, persistent)| *persistent)
            .map(|(label, _)| label)
            .collect();

        for label in persistent_labels {
            if label == crate::timeline::camera::CAMERA_TARGET {
                // Not an actor: handled above, and collecting it would only warn.
                continue;
            }
            collect_persistent_entries(self, label, time_ms, false, &mut entries);
        }

        CarryBag { entries, camera }
    }
}
