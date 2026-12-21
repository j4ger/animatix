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
            for prop_id in [
                ids.rotate_x,
                ids.rotate_y,
                ids.elevation,
                ids.scale_x,
                ids.scale_y,
            ]
            .into_iter()
            .flatten()
            {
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

    #[test]
    fn has_transform_keyframes_tracks_scale_x_and_scale_y() {
        let src = r#"
#0s
box: Rect, size: (100, 100), scale_x: 1.0, scale_y: 1.0, opacity: 1

#1s
box.scale_x = 2.0 [1s]
"#;
        let ast = crate::test_support::parse(src);
        let timeline = Timeline::build(&ast);
        let id = timeline.world().entity("box").expect("box exists");
        assert!(
            timeline.world().has_transform_keyframes(id.id()),
            "animating scale_x must invalidate static transform cache"
        );
    }

    #[test]
    fn surface_gaps_e2e_amx_scenes_build_and_evaluate_cleanly() {
        let src = r#"
#0s
r: Rect, size: (120, 60), color: #38bdf8, stroke: #ffffff, stroke_width: 2, scale_x: 1.2, scale_y: 0.8, stroke_start: 0.1, stroke_end: 0.9, opacity: 1
ring: Ellipse, radius_x: 60, radius_y: 60, start_angle: 0.0, end_angle: 4.5, inner_radius: 30, color: #a78bfa, opacity: 1
b: Brace((100, 200), (320, 200)), direction: down, sharpness: 0.7, standoff: 18, label: "span", stroke: #ffffff, stroke_width: 2, stroke_start: 0.05, stroke_end: 0.95, opacity: 1

g: Graph, size: (400, 260), x_domain: (-3, 3), y_domain: (-2, 2), opacity: 1 {
    wave: PlotCurve, func: (x) => sin(x), fill_to: axis, fill_opacity: 0.25, color: #38bdf8, opacity: 1
    pts: ScatterPlot, data: {( -2, -1, 0.1 ), ( 0, 0.5, 0.5 ), ( 2, 1.5, 0.9 )}, palette: viridis, color_domain: (0, 1), point_radius: 6, point_shape: diamond, opacity: 1
}

s3d: Space3D, view: iso, size: (300, 300), opacity: 1 {
    c1: Cone(1.0, 2.5), xyz: (-1.5, 0, 0), color: #f59e0b, opacity: 1
    c2: Cone(1.0, 2.0), top_radius: 0.4, xyz: (1.5, 0, 0), color: #10b981, opacity: 1
}

fx: Filter, opacity: 1 {
    Outline, width: 3, softness: 1, color: #ffffff, opacity: 0.9
    Wave, amplitude: 6, wavelength: 40, phase: 0.5, angle_deg: 15, radial: false
    ChromaKey, amount: 0.5, key_color: #00ff00, tolerance: 0.2, softness: 0.1, spill: 0.3
    target_box: Rect, size: (80, 80), color: #ef4444, opacity: 1
}

#1s
r.scale_x = -1.2 [1s]
b.stroke_end = 0.6 [1s]
ring.end_angle = 5.8 [1s]
"#;
        let ast = crate::test_support::parse(src);
        let report = Timeline::build_with_diagnostics(&ast, &Default::default());
        let timeline = report.output;
        assert!(
            report.diagnostics.is_empty(),
            "unexpected build diagnostics: {:?}",
            report.diagnostics
        );

        let dims = crate::timeline::SceneDimensions {
            width: 1280,
            height: 720,
        };
        let s0 = timeline.evaluate(0.0, dims);
        let s1 = timeline.evaluate(1.0, dims);
        assert!(!s0.draws().is_empty());
        assert!(!s1.draws().is_empty());
    }
}
