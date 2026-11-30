use animatix::timeline::DebugRenderOptions;
use animatix::timeline::{SceneDimensions, Timeline};

use super::renderer::ReadbackAlpha;
use super::{
    CanvasMapping, OffscreenRenderer, PendingFrame, RenderedFrame, render_timeline_into_frame_gpu,
};
use crate::frame_gpu::{FrameCommands, TransitionFrame};
use crate::transition::{
    TransitionCompositor, collect_flip_pairs, encode_flip_overlay, plan_shared_actors,
};

#[derive(Clone, Copy)]
enum TransitionSceneSide {
    Outgoing,
    Incoming,
}

impl OffscreenRenderer {
    /// Pipelined variant of [`Self::render_transition`] (see
    /// [`Self::begin_frame_with_debug`]).
    pub fn begin_transition(
        &mut self,
        from_timeline: &Timeline,
        from_time: f64,
        to_timeline: &Timeline,
        to_time: f64,
        progress: f32,
        transition_id: String,
        easing: animatix::easing::Easing,
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) -> Result<PendingFrame, String> {
        self.queue_transition_frame(
            from_timeline,
            from_time,
            to_timeline,
            to_time,
            progress,
            transition_id,
            easing,
            CanvasMapping::new(dimensions, dimensions),
            debug_options,
            (&[], &[]),
        )
    }

    /// Render a transition between two timelines by compositing them with the
    /// given progress and transition type. Returns a CPU-readback frame.
    pub fn render_transition(
        &mut self,
        from_timeline: &Timeline,
        from_time: f64,
        to_timeline: &Timeline,
        to_time: f64,
        progress: f32,
        transition_id: String,
        easing: animatix::easing::Easing,
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) -> Result<RenderedFrame, String> {
        let pending = self.begin_transition(
            from_timeline,
            from_time,
            to_timeline,
            to_time,
            progress,
            transition_id,
            easing,
            dimensions,
            debug_options,
        )?;
        self.wait_frame(pending)
    }

    /// Queue an authored composition transition at the requested output size.
    #[allow(clippy::too_many_arguments)]
    pub fn begin_canvas_transition(
        &mut self,
        from_timeline: &Timeline,
        from_time: f64,
        to_timeline: &Timeline,
        to_time: f64,
        progress: f32,
        transition_id: String,
        easing: animatix::easing::Easing,
        output: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) -> Result<PendingFrame, String> {
        let mapping = CanvasMapping::new(from_timeline.canvas_dimensions(), output);
        self.queue_transition_frame(
            from_timeline,
            from_time,
            to_timeline,
            to_time,
            progress,
            transition_id,
            easing,
            mapping,
            debug_options,
            (&[], &[]),
        )
    }

    /// Render an authored composition transition at the requested output size.
    #[allow(clippy::too_many_arguments)]
    pub fn render_canvas_transition(
        &mut self,
        from_timeline: &Timeline,
        from_time: f64,
        to_timeline: &Timeline,
        to_time: f64,
        progress: f32,
        transition_id: String,
        easing: animatix::easing::Easing,
        output: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) -> Result<RenderedFrame, String> {
        let pending = self.begin_canvas_transition(
            from_timeline,
            from_time,
            to_timeline,
            to_time,
            progress,
            transition_id,
            easing,
            output,
            debug_options,
        )?;
        self.wait_frame(pending)
    }

    /// Audit variant of the production transition, including its spatial mask and FLIP overlay.
    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)]
    pub fn render_canvas_transition_omitting_paint(
        &mut self,
        from_timeline: &Timeline,
        from_time: f64,
        to_timeline: &Timeline,
        to_time: f64,
        progress: f32,
        transition_id: String,
        easing: animatix::easing::Easing,
        output: SceneDimensions,
        omit: (&[&str], &[&str]),
    ) -> Result<RenderedFrame, String> {
        let mapping = CanvasMapping::new(from_timeline.canvas_dimensions(), output);
        let pending = self.queue_transition_frame(
            from_timeline,
            from_time,
            to_timeline,
            to_time,
            progress,
            transition_id,
            easing,
            mapping,
            DebugRenderOptions::default(),
            omit,
        )?;
        self.wait_frame(pending)
    }

    /// Render both sides and queue the composite and its readback together.
    #[allow(clippy::too_many_arguments)]
    fn queue_transition_frame(
        &mut self,
        from_timeline: &Timeline,
        from_time: f64,
        to_timeline: &Timeline,
        to_time: f64,
        progress: f32,
        transition_id: String,
        easing: animatix::easing::Easing,
        mapping: CanvasMapping,
        debug_options: DebugRenderOptions,
        omit: (&[&str], &[&str]),
    ) -> Result<PendingFrame, String> {
        self.prepare_canvas(mapping, true)?;
        let scale = mapping.transform.as_coeffs()[0];
        from_timeline.set_raster_scale(scale);
        to_timeline.set_raster_scale(scale);

        if self.compositor.is_none() {
            self.compositor =
                Some(TransitionCompositor::new(&self.device).map_err(|e| e.to_string())?);
        }
        // Match `shared_id` at each side's local time. Shared actors paint in the overlay instead.
        let shared = plan_shared_actors(from_timeline, from_time, to_timeline, to_time);
        let mut flip_items = collect_flip_pairs(
            &shared,
            from_timeline,
            from_time,
            to_timeline,
            to_time,
            mapping.logical,
            debug_options,
        );

        if !omit.0.is_empty() || !omit.1.is_empty() {
            flip_items.retain(|pair| !pair.is_omitted(omit.0, omit.1));
        }

        // Drop each evaluated scene before evaluating the other side.
        self.render_transition_scene(
            TransitionSceneSide::Outgoing,
            from_timeline,
            from_time,
            mapping,
            debug_options,
            &shared.suppressed_from,
            omit.0,
        )?;
        self.render_transition_scene(
            TransitionSceneSide::Incoming,
            to_timeline,
            to_time,
            mapping,
            debug_options,
            &shared.suppressed_to,
            omit.1,
        )?;

        let views = self.canvas_views(mapping)?;
        let [view_a, view_b] =
            views.sides.ok_or("Missing offscreen transition inputs")?.map(Clone::clone);
        let output_view = views.output.clone();
        let compositor =
            self.compositor.as_ref().ok_or_else(|| "Missing compositor".to_string())?;
        let overlay =
            (!flip_items.is_empty()).then(|| encode_flip_overlay(&flip_items, progress, easing));
        let mut commands = FrameCommands::default();
        let result = self.core.frame.encode_transition(
            compositor,
            TransitionFrame {
                from: &view_a,
                to: &view_b,
                output: &output_view,
                progress,
                id: &transition_id,
                easing,
                overlay: overlay.as_ref().map(|scene| (scene, mapping.transform)),
            },
            &mut commands,
        );
        self.submit_canvas_readback(mapping, ReadbackAlpha::MayBePremultiplied, commands, result)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_transition_scene(
        &mut self,
        side: TransitionSceneSide,
        timeline: &Timeline,
        time: f64,
        mapping: CanvasMapping,
        debug_options: DebugRenderOptions,
        suppressed_actors: &[String],
        omit: &[&str],
    ) -> Result<(), String> {
        let views = self.canvas_views(mapping)?;
        let [outgoing, incoming] = views.sides.ok_or("Missing offscreen transition inputs")?;
        let view = match side {
            TransitionSceneSide::Outgoing => outgoing.clone(),
            TransitionSceneSide::Incoming => incoming.clone(),
        };
        render_timeline_into_frame_gpu(
            &mut self.core.frame,
            timeline,
            time,
            mapping.logical,
            debug_options,
            &view,
            mapping.transform,
            suppressed_actors,
            omit,
            self.strict_frame_errors,
        )
    }
}
