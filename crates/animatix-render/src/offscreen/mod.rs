//! GPU-backed offscreen frame rendering.

use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};

use super::core::RendererCore;
use super::transition::TransitionCompositor;

mod canvas;
mod renderer;
#[cfg(test)]
mod tests;
mod timeline_render;
mod transitions;

use canvas::{CanvasMapping, FittedTargets};
use timeline_render::render_timeline_into_frame_gpu;

/// One CPU-accessible RGBA frame. The renderer recycles the shared pixel
/// allocation on the next readback if the consumer has released it.

#[derive(Debug, Clone)]
pub struct RenderedFrame {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Raw RGBA8 pixel data, row-major order.
    pub rgba: std::sync::Arc<Vec<u8>>,
}

/// GPU-backed offscreen renderer that evaluates a [`Timeline`] and produces
/// [`RenderedFrame`] buffers or intermediate GPU textures.
pub struct OffscreenRenderer {
    strict_frame_errors: bool,
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub(super) core: RendererCore,
    pub(super) output_texture: Option<wgpu::Texture>,
    pub(super) output_view: Option<wgpu::TextureView>,
    /// Straight-alpha copy of the premultiplied Vello GPU target for CPU export.
    pub(super) readback_texture_gpu: Option<wgpu::Texture>,
    pub(super) readback_view_gpu: Option<wgpu::TextureView>,
    /// Alternate MAP_READ buffers to overlap frame N's CPU read with N+1's GPU copy.
    pub(super) readback_buffers: [Option<wgpu::Buffer>; 2],
    pub(super) texture_a: Option<wgpu::Texture>,
    pub(super) view_a: Option<wgpu::TextureView>,
    pub(super) texture_b: Option<wgpu::Texture>,
    pub(super) view_b: Option<wgpu::TextureView>,
    fitted_targets: Option<FittedTargets>,
    pub(super) compositor: Option<TransitionCompositor>,
    pub(super) dimensions: SceneDimensions,
    pub(super) bytes_per_row: u32,
    /// CPU readback allocation, reused after the consumer releases its reference.
    pub(super) readback_buffer: Option<std::sync::Arc<Vec<u8>>>,
    /// Next `readback_buffers` slot for `queue_readback`.
    pub(super) readback_slot: usize,
}

/// A queued readback. The handle leaves the renderer free to submit the next frame.
#[derive(Debug)]
pub struct PendingFrame {
    buffer: wgpu::Buffer,
    submission: wgpu::SubmissionIndex,
    dims: SceneDimensions,
    bytes_per_row: u32,
}

// Offscreen output always goes to FrameGpu. Explicit requests stay local to
// this evaluation, so a shared timeline can also serve the CPU reference.
fn native_depth_options(
    mut options: animatix::timeline::DebugRenderOptions,
) -> animatix::timeline::DebugRenderOptions {
    use animatix::timeline::SpatialDepthMode;
    if options.spatial_depth == SpatialDepthMode::Auto {
        options.spatial_depth = SpatialDepthMode::Gpu;
    }
    options
}
