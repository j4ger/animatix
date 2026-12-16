use animatix::scene::{Color, Scene};
use animatix_core::error::RenderError;

use super::fullscreen_blit::FullscreenBlitPipeline;
use crate::frame_gpu::FrameGpu;

/// Vello GPU frame rendering and shared line and blit pipelines.
pub struct RendererCore {
    pub(crate) frame: FrameGpu,
    /// Fullscreen blit pipeline for zero-readback texture compositing, typed
    /// for `Rgba8Unorm` — the format of every internal target (offscreen
    /// frames, filter scratch, GUI preview).
    pub blit: Option<FullscreenBlitPipeline>,
    /// Hardware line strip pipeline for fast vector paths / curves without CPU triangulation.
    pub line_pipeline: Option<crate::instanced_line::InstancedLinePipeline>,
    /// Blit pipelines typed for other target formats, compiled on demand.
    /// The pipeline's color target must match the attachment's format.
    blit_variants:
        std::cell::RefCell<std::collections::HashMap<wgpu::TextureFormat, FullscreenBlitPipeline>>,
}

impl RendererCore {
    /// Create a new core renderer backed by the given WGPU device.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self, RenderError> {
        let blit = FullscreenBlitPipeline::new(device, wgpu::TextureFormat::Rgba8Unorm);
        let line_pipeline = crate::instanced_line::InstancedLinePipeline::new(
            device,
            wgpu::TextureFormat::Rgba8Unorm,
        );

        Ok(Self {
            frame: FrameGpu::new(device, queue),
            blit: Some(blit),
            line_pipeline: Some(line_pipeline),
            blit_variants: std::cell::RefCell::new(std::collections::HashMap::new()),
        })
    }

    /// Create a driver-free core renderer backed by `wgpu::Backends::NOOP`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new_noop() -> Result<(wgpu::Device, wgpu::Queue, Self), RenderError> {
        let (device, queue) = crate::noop_bench::create_noop_device("Animatix Noop Core")
            .map_err(RenderError::FrameRender)?;
        let core = Self::new(&device, &queue)?;
        Ok((device, queue, core))
    }

    /// Return the GPU work ledger recorded for the most recent completed frame.
    pub fn last_counters(&self) -> crate::frame_gpu::FrameGpuCounters {
        self.frame.last_counters()
    }

    /// Blit a `src_view` directly into `dst_view` without CPU readback.
    ///
    /// Both views must be RGBA8Unorm.
    pub fn blit_texture(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        src_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        alpha: f32,
    ) {
        if let Some(ref blit) = self.blit {
            blit.blit(device, queue, src_view, dst_view, width, height, alpha);
        }
    }

    /// Blit a rect with an optional rounded clip and an optional sub-rectangle
    /// of the source texture to sample. A backdrop composite needs both:
    /// its texture covers a padded region while only the panel rect is painted.
    pub fn blit_texture_rect_masked(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        src_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        dst_origin: [f32; 2],
        dst_size: [u32; 2],
        alpha: f32,
        corner_radius: Option<f32>,
        src_rect: Option<[f32; 4]>,
    ) {
        let mask = match (corner_radius, src_rect) {
            (None, None) => None,
            _ => Some(crate::fullscreen_blit::BlitMask {
                src_rect: src_rect.unwrap_or([0.0, 0.0, 0.0, 0.0]),
                corner_radius: corner_radius.unwrap_or(0.0),
            }),
        };
        if let Some(ref blit) = self.blit {
            blit.blit_rect_masked(
                device,
                queue,
                src_view,
                dst_view,
                dst_origin,
                dst_size,
                alpha,
                mask.as_ref(),
            );
        }
    }

    /// Batched variant of [`Self::blit_texture_rect_masked`]. All items are
    /// executed in a single render pass with dynamic uniform offsets, minimizing
    /// draw call overhead and GPU queue submissions.
    pub fn blit_texture_rect_masked_batch(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        dst_view: &wgpu::TextureView,
        items: &[crate::fullscreen_blit::BatchedBlitItem<'_>],
    ) {
        if let Some(ref blit) = self.blit {
            blit.blit_batch(device, queue, dst_view, items);
        }
    }

    /// Render hardware-accelerated anti-aliased line segments into `target_view`.
    pub fn render_line_segments(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_view: &wgpu::TextureView,
        viewport_size: [f32; 2],
        instances: &[crate::instanced_line::LineSegmentInstance],
    ) {
        if let Some(ref lines) = self.line_pipeline {
            lines.render_lines(device, queue, target_view, viewport_size, instances);
        }
    }

    /// Render hardware-accelerated anti-aliased polyline strip into `target_view`.
    pub fn render_line_strip(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_view: &wgpu::TextureView,
        viewport_size: [f32; 2],
        points: &[[f32; 2]],
        width: f32,
        feather: f32,
        color: [f32; 4],
    ) {
        if let Some(ref lines) = self.line_pipeline {
            let instances = crate::instanced_line::InstancedLinePipeline::segments_from_strip(
                points, width, feather, color,
            );
            lines.render_lines(device, queue, target_view, viewport_size, &instances);
        }
    }

    /// Render a hardware-accelerated parametric curve `f(t)` into `target_view`.
    pub fn render_parametric_curve<F: FnMut(f32) -> [f32; 2]>(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_view: &wgpu::TextureView,
        viewport_size: [f32; 2],
        f: F,
        t_range: [f32; 2],
        steps: usize,
        width: f32,
        feather: f32,
        color: [f32; 4],
    ) {
        if let Some(ref lines) = self.line_pipeline {
            let instances = crate::instanced_line::InstancedLinePipeline::segments_from_fn(
                f, t_range, steps, width, feather, color,
            );
            lines.render_lines(device, queue, target_view, viewport_size, &instances);
        }
    }

    /// Blit into a target whose format is not the internal `Rgba8Unorm` —
    /// a browser canvas surface. The pipeline matching `target_format` is
    /// compiled on first use and reused afterwards.
    pub fn blit_texture_to_format(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        src_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        alpha: f32,
        target_format: wgpu::TextureFormat,
    ) {
        if target_format == wgpu::TextureFormat::Rgba8Unorm {
            return self.blit_texture(device, queue, src_view, dst_view, width, height, alpha);
        }
        let mut variants = self.blit_variants.borrow_mut();
        let blit = variants
            .entry(target_format)
            .or_insert_with(|| FullscreenBlitPipeline::new(device, target_format));
        blit.blit(device, queue, src_view, dst_view, width, height, alpha);
    }

    /// Render an evaluated scene into an RGBA8 attachment.
    pub fn render_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        scene: &Scene,
    ) -> Result<(), RenderError> {
        self.render_scene_with_background(device, queue, view, width, height, scene, Color::BLACK)
    }

    /// Render an evaluated scene over a custom clear color.
    pub fn render_scene_with_background(
        &mut self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        scene: &Scene,
        color: Color,
    ) -> Result<(), RenderError> {
        if view.texture().width() != width || view.texture().height() != height {
            return Err(RenderError::FrameRender(
                "Scene dimensions do not match the target".into(),
            ));
        }
        self.frame
            .render_with_clear(scene, view, kurbo::Affine::IDENTITY, color)
            .map_err(RenderError::FrameRender)
    }

    /// Render and encode presentation with the last submission of the frame.
    pub fn render_scene_and_present(
        &mut self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        raster_size: [u32; 2],
        scene: &Scene,
        surface: &wgpu::TextureView,
        surface_size: [u32; 2],
        format: wgpu::TextureFormat,
    ) -> Result<(), RenderError> {
        if raster_size != [view.texture().width(), view.texture().height()]
            || surface_size != [surface.texture().width(), surface.texture().height()]
        {
            return Err(RenderError::FrameRender(
                "Presentation dimensions do not match the target".into(),
            ));
        }
        self.frame
            .render_and_present(scene, view, surface, kurbo::Affine::IDENTITY, format)
            .map_err(RenderError::FrameRender)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::test_support::create_headless_device;

    #[test]
    fn renderer_core_can_be_initialized() {
        let maybe_device = pollster::block_on(create_headless_device("Animatix Test Device"));
        if let Some((device, queue)) = maybe_device {
            let result = RendererCore::new(&device, &queue);
            assert!(result.is_ok(), "RendererCore::new should succeed with a valid device");
        }
        // If no GPU/software adapter is available, skip the test gracefully
    }
}
