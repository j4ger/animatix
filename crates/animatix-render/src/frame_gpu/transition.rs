use animatix::easing::Easing;
use animatix::scene::Scene;
use kurbo::Affine;

use super::{FrameCommands, FrameGpu, PixelRect, dimensions};
use crate::transition::TransitionCompositor;

/// Rasterized transition sides and the output to blend into.
pub struct TransitionFrame<'a> {
    /// When a FLIP overlay is present, its raster reuses this view after the blend.
    pub from: &'a wgpu::TextureView,
    pub to: &'a wgpu::TextureView,
    pub output: &'a wgpu::TextureView,
    pub progress: f32,
    pub id: &'a str,
    pub easing: Easing,
    /// Optional shared-actor scene and its logical-to-raster transform.
    pub overlay: Option<(&'a Scene, Affine)>,
}

impl FrameGpu {
    /// Blend the sides and paint the shared-actor overlay. The optional surface
    /// blit shares the final submission.
    pub fn render_transition(
        &mut self,
        compositor: &TransitionCompositor,
        transition: TransitionFrame<'_>,
        presentation: Option<(&wgpu::TextureView, wgpu::TextureFormat)>,
    ) -> Result<(), String> {
        let output = transition.output;
        let mut commands = FrameCommands::default();
        let result = self.encode_transition(compositor, transition, &mut commands);
        if let (Ok(()), Some((surface, format))) = (&result, presentation) {
            self.encode_blit(commands.encoder(&self.device), output, surface, format, false);
        }
        commands.finish(&self.queue, result).map(|_| ())
    }

    pub(crate) fn encode_transition(
        &mut self,
        compositor: &TransitionCompositor,
        transition: TransitionFrame<'_>,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        let TransitionFrame {
            from,
            to,
            output,
            progress,
            id,
            easing,
            overlay,
        } = transition;
        let (width, height) = dimensions(output);
        if overlay.is_some()
            && (dimensions(from) != (width, height) || from.texture() == output.texture())
        {
            return Err(
                "Vello GPU overlay requires two independent targets of the same size".into()
            );
        }
        compositor.encode(
            &self.device,
            &self.queue,
            commands.encoder(&self.device),
            from,
            to,
            output,
            [width, height],
            progress,
            id,
            easing,
        );
        if let Some((scene, raster)) = overlay {
            self.encode_frame(scene, from, raster, peniko::Color::TRANSPARENT, commands)?;
            let area = PixelRect::full(output).rect();
            self.composite(output, from, area, area, [3.0, 1.0, 0.0, 0.0], commands);
        }
        Ok(())
    }
}
