//! Reject an offscreen Cartesian plot only from the sampler's bounded argument axis.
use super::*;
use crate::primitives::{RenderFrame, commands::PATH_MITER_LIMIT};
use crate::timeline::plot::{PlotCurveKind, PlotScreenTransform};

impl Timeline {
    pub(super) fn cartesian_ink_outside_viewport(
        &self,
        id: EntityId,
        transform: kurbo::Affine,
        frame: &RenderFrame<'_>,
    ) -> bool {
        let Some(plot) = self.world.procedural_plot(id) else {
            return false;
        };
        // A parametric or polar curve's argument bounds neither output coordinate.
        // A rotated or sheared local y axis can move arbitrarily far across screen x.
        let [xx, _, xy, _, tx, _] = transform.as_coeffs();
        if plot.kind != PlotCurveKind::Cartesian
            || xy != 0.
            || !transform.is_finite()
            || frame.debug_options != DebugRenderOptions::default()
            || !plot.is_dynamic(&self.frame_written_vars)
            || !self.can_cull_plot_ink()
        {
            return false;
        }
        let coords = PlotScreenTransform::new(
            &plot.p_x_domain,
            &plot.p_y_domain,
            &plot.p_size,
            &plot.padding,
        );
        let ends = plot.p_x_domain.map(|x| coords.map(x, 0.).0 * xx + tx);
        let stroke_width = self
            .frame_curve_stroke(id, plot, frame.time_ms, frame.overrides.get_by_id(&self.world, id))
            .map_or(plot.stroke_width, |s| s.width);
        // The longest allowed miter bounds caps, joins, and all trimmed/dashed paths.
        let pad = f64::from(stroke_width).abs() * 0.5 * PATH_MITER_LIMIT * xx.abs() + 1.;
        ends.iter().all(|v| v.is_finite())
            && pad.is_finite()
            && (ends[0].max(ends[1]) + pad < 0.
                || ends[0].min(ends[1]) - pad > f64::from(frame.scene_dimensions.width))
    }

    fn can_cull_plot_ink(&self) -> bool {
        if let Some(safe) = self.eval_caches.can_cull_plot_ink.get() {
            return safe;
        }
        // These consumers may need offscreen ink or exact evaluated bounds elsewhere.
        // Recompute on mutation, so an added annotation or filter invalidates the decision.
        let safe = self.extensions.as_ref().is_none_or(|ext| ext.callable_descriptors().is_empty())
            && self.primitive_registry.extension_entries().next().is_none()
            && !self.world.tracks.iter().any(|(_, id)| {
                let caps = self.world.caps(id);
                caps.callout
                    || caps.connector
                    || caps.is_effect_scope()
                    || self.world.geometry(id).projection.is_some()
                    || self.world.style(id).extras().is_some_and(|e| e.blend.is_some())
            });
        self.eval_caches.can_cull_plot_ink.set(Some(safe));
        safe
    }
}
