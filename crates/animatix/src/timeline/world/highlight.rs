//! Equation-highlight component accessors.

use super::{EntityId, World};
use crate::timeline::animation_track::HighlightTracks;

impl World {
    /// Highlight tier for an entity, when present.
    #[inline(always)]
    pub fn highlight(&self, id: EntityId) -> Option<&HighlightTracks> {
        self.highlight.get(id)
    }

    /// Ensure an entity has a highlight tier and borrow it.
    #[inline(always)]
    pub fn ensure_highlight(&mut self, id: EntityId) -> &mut HighlightTracks {
        self.highlight.get_or_insert_with(id, HighlightTracks::default)
    }

    /// Highlight tier for an entity, falling back to default static tracks when absent.
    #[inline(always)]
    pub fn highlight_or_default(&self, id: EntityId) -> &HighlightTracks {
        self.highlight.get(id).unwrap_or(&self.default_highlight)
    }
}

impl World {
    /// Maximum keyframe time across the entity's property stores, payload and
    /// highlight.
    ///
    /// Registry-backed slots are introspected through the property plan and
    /// the tier components; the payload contributes its plot parameter tracks
    /// and transition end times.
    #[inline]
    pub fn max_keyframe_time(&self, id: EntityId) -> Option<u64> {
        let mut max: Option<u64> = None;
        if let Some(plot) = self.plot_payload.get(id) {
            for pt in plot.plot_param_tracks.values() {
                if let Some(t) = pt.last_keyframe_time() {
                    max = Some(max.map_or(t, |m| m.max(t)));
                }
            }
            for ft in &plot.func_transitions {
                max = Some(max.map_or(ft.end_ms, |m| m.max(ft.end_ms)));
            }
            for bt in &plot.bar_data_transitions {
                max = Some(max.map_or(bt.end_ms, |m| m.max(bt.end_ms)));
            }
        }
        let highlight = self.highlight.get(id).and_then(|h| h.max_keyframe_time());
        let plan = self.property_plan(id).max_keyframe_time();
        let geometry = self.geometry.try_get(id).and_then(|g| g.max_keyframe_time());
        let style = self.style.try_get(id).and_then(|s| s.max_keyframe_time());
        let shape = self.shape.get(id).and_then(|s| s.max_keyframe_time());
        let text = self.text.get(id).and_then(|t| t.max_keyframe_time());
        [highlight, plan, geometry, style, shape, text]
            .into_iter()
            .flatten()
            .fold(max, |acc, t| Some(acc.map_or(t, |m| m.max(t))))
    }

    /// Whether any property store (payload, highlight and plan included) has
    /// animated keyframes.
    #[inline]
    pub fn has_any_keyframes(&self, id: EntityId) -> bool {
        let payload_animated = self.plot_payload.get(id).is_some_and(|plot| {
            plot.plot_param_tracks.values().any(|t| !t.is_effectively_static())
                || !plot.func_transitions.is_empty()
                || !plot.bar_data_transitions.is_empty()
        });
        payload_animated
            || self.highlight.get(id).is_some_and(|highlight| highlight.has_any_keyframes())
            || self.property_plan(id).has_any_keyframes()
            || self.geometry.try_get(id).is_some_and(|geometry| geometry.has_any_keyframes())
            || self.style.try_get(id).is_some_and(|style| style.has_any_keyframes())
            || self.shape.get(id).is_some_and(|shape| shape.has_any_keyframes())
            || self.text.get(id).is_some_and(|text| text.has_any_keyframes())
    }

    /// Whether any transform-affecting property store has animated keyframes:
    /// geometry tracks, `style.opacity`, and 3D tilt/elevation entries in
    /// `property_plan`. Style-only animations (`color`,
    /// `stroke_color`, `stroke_width`, `fill_opacity`, dashes, etc.) and
    /// shape/text content tracks do not invalidate cached node transforms.
    #[inline]
    pub fn has_transform_keyframes(&self, id: EntityId) -> bool {
        if self.geometry.try_get(id).is_some_and(|geometry| geometry.has_any_keyframes()) {
            return true;
        }
        if self
            .style
            .try_get(id)
            .and_then(|style| style.opacity.as_ref())
            .is_some_and(|opacity| !opacity.is_effectively_static())
        {
            return true;
        }
        if self.property_plan.present() > 0
            && let Some(plan) = self.property_plan.get(id)
            && !plan.is_empty()
        {
            let ids = super::plan::plan_3d_ids();
            for prop_id in [ids.rotate_x, ids.rotate_y, ids.elevation].into_iter().flatten() {
                if plan.get(prop_id).is_some_and(|slot| slot.track.has_any_keyframes()) {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use crate::timeline::Timeline;
    use crate::timeline::property_track::TrackAccessor;

    #[test]
    fn world_highlight_accessor_reads_the_component() {
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("eq", "Math");
        timeline.world_mut().ensure_highlight(id).highlight_opacity.ensure(0.5);
        assert!(timeline.world().highlight(id).unwrap().highlight_opacity.is_some());
    }

    #[test]
    fn has_transform_keyframes_ignores_style_color_but_tracks_geometry_and_opacity() {
        use crate::easing::Easing;
        let mut timeline = Timeline::new();
        let id = timeline.world_mut().spawn("box", "Rect");

        let color_track = timeline.world_mut().style_mut(id).color.ensure([1.0, 0.0, 0.0, 1.0]);
        color_track.add_keyframe(0, [1.0, 0.0, 0.0, 1.0], Easing::Linear);
        color_track.add_keyframe(1000, [0.0, 0.0, 1.0, 1.0], Easing::Linear);

        assert!(timeline.world().has_any_keyframes(id));
        assert!(
            !timeline.world().has_transform_keyframes(id),
            "animating color alone must not invalidate transform static status"
        );
        assert!(timeline.is_transform_static(id));

        let opacity_track = timeline.world_mut().style_mut(id).opacity.ensure(1.0);
        opacity_track.add_keyframe(0, 1.0, Easing::Linear);
        opacity_track.add_keyframe(1000, 0.2, Easing::Linear);
        assert!(timeline.world().has_transform_keyframes(id));
    }
}
