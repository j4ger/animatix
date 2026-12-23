//! GPU-backed offscreen frame rendering.

use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};

use super::core::RendererCore;
use super::transition::TransitionCompositor;

mod canvas;
mod frame_dedup;
mod readback_ring;
#[cfg(test)]
mod readback_ring_tests;
mod renderer;
#[cfg(test)]
mod tests;
mod timeline_render;
mod transitions;

use canvas::{CanvasMapping, FittedTargets};
use frame_dedup::FrameDedupCache;
use readback_ring::{PendingGpuReadback, ReadbackRing};
use timeline_render::render_timeline_into_frame_gpu;

pub use readback_ring::{
    DEFAULT_READBACK_RING_SLOTS, MAX_READBACK_RING_SLOTS, MIN_READBACK_RING_SLOTS,
};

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

/// GPU-backed offscreen renderer that evaluates a [`Timeline`] and returns
/// CPU-readable [`RenderedFrame`] buffers.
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
    /// Multi-slot FIFO staging ring overlapping GPU readback with CPU work.
    readback_ring: ReadbackRing,
    /// Conservative static-frame deduplication state.
    frame_dedup: FrameDedupCache,
    pub(super) texture_a: Option<wgpu::Texture>,
    pub(super) view_a: Option<wgpu::TextureView>,
    pub(super) texture_b: Option<wgpu::Texture>,
    pub(super) view_b: Option<wgpu::TextureView>,
    fitted_targets: Option<FittedTargets>,
    pub(super) compositor: Option<TransitionCompositor>,
    pub(super) dimensions: SceneDimensions,
    pub(super) bytes_per_row: u32,
    /// Bounded CPU readback allocation pool, reused once consumers release their `Arc`.
    pub(super) readback_pool: Vec<std::sync::Arc<Vec<u8>>>,
}

/// A queued readback or static-frame reuse handle. Leaves the renderer free to
/// submit subsequent frames up to [`OffscreenRenderer::readback_ring_slots`].
#[derive(Debug)]
pub struct PendingFrame {
    kind: PendingFrameKind,
}

#[derive(Debug)]
enum PendingFrameKind {
    Gpu {
        readback: PendingGpuReadback,
        render_id: Option<u64>,
    },
    Reused {
        render_id: u64,
        #[allow(dead_code)]
        dims: SceneDimensions,
    },
}

impl PendingFrame {
    fn gpu(readback: PendingGpuReadback, render_id: Option<u64>) -> Self {
        Self {
            kind: PendingFrameKind::Gpu {
                readback,
                render_id,
            },
        }
    }

    fn reused(render_id: u64, dims: SceneDimensions) -> Self {
        Self {
            kind: PendingFrameKind::Reused { render_id, dims },
        }
    }

    #[cfg(test)]
    pub(super) fn is_reused(&self) -> bool {
        matches!(self.kind, PendingFrameKind::Reused { .. })
    }

    #[cfg(test)]
    pub(super) fn gpu_slot_index(&self) -> Option<usize> {
        match &self.kind {
            PendingFrameKind::Gpu { readback, .. } => Some(readback.slot_index()),
            PendingFrameKind::Reused { .. } => None,
        }
    }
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
