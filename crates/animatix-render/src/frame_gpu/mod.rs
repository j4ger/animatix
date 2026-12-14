//! Shared Vello GPU rendering of evaluated engine scenes.

mod composite;
mod geometry;
mod paint;
mod retained;
mod transition;

pub use transition::TransitionFrame;

use animatix::scene::{Draw, Scene, SceneFlags};
use animatix::timeline::SceneDimensions;
use animatix::timeline::effects::{EffectChain, EffectRegion, FilterBackend};
use animatix::timeline::image::SceneImage;
use kurbo::{Affine, Rect};
use vello_gpu::{ClearSettings, TargetInit};

use crate::effects_gpu::EffectsGpu;
use crate::raster_gpu::{ExternalTextures, RasterGpu};
use composite::{Compositor, Parameters};
pub(crate) use geometry::target;
use geometry::{PixelRect, dimensions, encode_copy, raster_scale, scaled_extent};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const TARGET_USAGES: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::COPY_DST);

/// Requests effect commands on the frame scene without doing GPU work during evaluation.
pub struct SceneRecorder;

impl FilterBackend for SceneRecorder {
    fn records_scene_effects(&self) -> bool {
        true
    }

    fn render_scene_to_image_gpu_filtered(
        &mut self,
        _: &Scene,
        _: SceneDimensions,
        _: Option<EffectRegion>,
        _: &EffectChain,
    ) -> Result<SceneImage, String> {
        Err("effect commands must be recorded before rasterization".into())
    }
}

/// Rasterizer, effects and texture scratch owned by a single device and queue.
pub struct FrameGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    raster: RasterGpu,
    effects: EffectsGpu,
    compositor: Compositor,
    retained: retained::RetainedPrefix,
    foreground: retained::RetainedForeground,
    output: Option<wgpu::TextureView>,
    scratch: Vec<wgpu::TextureView>,
    used: usize,
}

#[derive(Clone, Copy)]
struct PaintTarget<'a> {
    view: &'a wgpu::TextureView,
    raster: Affine,
    canvas: SceneDimensions,
}

#[derive(Default)]
pub(crate) struct FrameCommands {
    encoder: Option<wgpu::CommandEncoder>,
    has_raster: bool,
    has_effects: bool,
}

impl FrameCommands {
    pub(crate) fn encoder(&mut self, device: &wgpu::Device) -> &mut wgpu::CommandEncoder {
        self.encoder.get_or_insert_with(|| {
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Animatix Vello GPU frame"),
            })
        })
    }

    fn raster(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> &mut wgpu::CommandEncoder {
        // Vello recycles staging buffers and intermediates between renders.
        if self.has_raster {
            self.submit(queue);
        }
        self.has_raster = true;
        self.encoder(device)
    }

    fn effects(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> &mut wgpu::CommandEncoder {
        // Each chain populates the same uniform offsets with queue writes.
        if self.has_effects {
            self.submit(queue);
        }
        self.has_effects = true;
        self.encoder(device)
    }

    fn submit(&mut self, queue: &wgpu::Queue) -> Option<wgpu::SubmissionIndex> {
        self.has_raster = false;
        self.has_effects = false;
        self.encoder.take().map(|encoder| queue.submit([encoder.finish()]))
    }

    pub(crate) fn finish<T>(
        mut self,
        queue: &wgpu::Queue,
        result: Result<T, String>,
    ) -> Result<(T, wgpu::SubmissionIndex), String> {
        // Submit recorded Vello work even if a later stage failed so its
        // staging allocations can be reclaimed on the next render.
        let submission = self.submit(queue);
        Ok((result?, submission.ok_or("Frame produced no GPU commands")?))
    }
}

impl FrameGpu {
    /// Set up a shared renderer for the given device and queue.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            device: device.clone(),
            queue: queue.clone(),
            raster: RasterGpu::new(device, queue),
            effects: EffectsGpu::new(device.clone(), queue.clone()),
            compositor: Compositor::new(device),
            retained: Default::default(),
            foreground: Default::default(),
            output: None,
            scratch: Vec::new(),
            used: 0,
        }
    }

    /// Rasterize into a reusable premultiplied RGBA8 texture.
    ///
    /// Consume the texture before calling this method again on the same renderer.
    pub fn render(
        &mut self,
        scene: &Scene,
        width: u32,
        height: u32,
        raster: Affine,
    ) -> Result<wgpu::TextureView, String> {
        self.validate_dimensions(width, height)?;
        let slot = self.output.get_or_insert_with(|| target(&self.device, width, height));
        if dimensions(slot) != (width, height) {
            *slot = target(&self.device, width, height);
        }
        let view = slot.clone();
        self.render_frame_into(scene, &view, raster)?;
        Ok(view)
    }

    /// Rasterize into an independent RGBA8 render target on this device.
    ///
    /// The target must support render attachment, sampling and copies in both directions.
    pub fn render_into(
        &mut self,
        scene: &Scene,
        destination: &wgpu::TextureView,
        raster: Affine,
    ) -> Result<(), String> {
        self.render_with_clear(scene, destination, raster, peniko::Color::TRANSPARENT)
    }

    /// Rasterize a complete frame, including the existing opaque black backing.
    pub fn render_frame_into(
        &mut self,
        scene: &Scene,
        destination: &wgpu::TextureView,
        raster: Affine,
    ) -> Result<(), String> {
        self.render_with_clear(scene, destination, raster, peniko::Color::BLACK)
    }

    /// Rasterize a complete scene and encode the surface blit with its final pass.
    pub fn render_and_present(
        &mut self,
        scene: &Scene,
        intermediate: &wgpu::TextureView,
        surface: &wgpu::TextureView,
        raster: Affine,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        self.render_for_surface(scene, intermediate, surface, raster, format, false)
    }

    /// Present a scene whose intermediate pixels may be discarded. This
    /// allows an eligible final composite to write directly into the surface.
    pub fn present_frame(
        &mut self,
        scene: &Scene,
        intermediate: &wgpu::TextureView,
        surface: &wgpu::TextureView,
        raster: Affine,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        self.render_for_surface(scene, intermediate, surface, raster, format, true)
    }

    fn render_for_surface(
        &mut self,
        scene: &Scene,
        intermediate: &wgpu::TextureView,
        surface: &wgpu::TextureView,
        raster: Affine,
        format: wgpu::TextureFormat,
        discard_intermediate: bool,
    ) -> Result<(), String> {
        if scene.flags().intersects(SceneFlags::HAS_EFFECTS) {
            return self.render_frame(
                scene,
                intermediate,
                raster,
                peniko::Color::BLACK,
                Some((surface, format)),
            );
        }
        self.validate_target(intermediate)?;
        self.used = 0;
        let mut commands = FrameCommands::default();
        let encoder = commands.raster(&self.device, &self.queue);
        // Bilinear scaling after composition differs from scaling each input
        // before blending. Only fuse the 1:1 draw into an equivalent format.
        let direct = (discard_intermediate
            && dimensions(surface) == dimensions(intermediate)
            && matches!(format, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm))
        .then_some((surface, format));
        let result = self.encode_plain(
            scene.draws(),
            scene.flags(),
            intermediate,
            raster,
            peniko::Color::BLACK,
            encoder,
            direct,
        );
        if let Ok(false) = &result {
            self.encode_blit(commands.encoder(&self.device), intermediate, surface, format, false);
        }
        commands.finish(&self.queue, result).map(|_| ())
    }

    pub(crate) fn render_with_clear(
        &mut self,
        scene: &Scene,
        destination: &wgpu::TextureView,
        raster: Affine,
        color: peniko::Color,
    ) -> Result<(), String> {
        self.render_frame(scene, destination, raster, color, None)
    }

    fn render_frame(
        &mut self,
        scene: &Scene,
        destination: &wgpu::TextureView,
        raster: Affine,
        color: peniko::Color,
        presentation: Option<(&wgpu::TextureView, wgpu::TextureFormat)>,
    ) -> Result<(), String> {
        let mut commands = FrameCommands::default();
        let result = self.encode_frame(scene, destination, raster, color, &mut commands);
        if let (Ok(()), Some((surface, format))) = (&result, presentation) {
            self.encode_blit(commands.encoder(&self.device), destination, surface, format, false);
        }
        commands.finish(&self.queue, result).map(|_| ())
    }

    pub(crate) fn encode_frame(
        &mut self,
        scene: &Scene,
        destination: &wgpu::TextureView,
        raster: Affine,
        color: peniko::Color,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        self.validate_target(destination)?;
        self.used = 0;
        let (width, height) = dimensions(destination);
        let scale = raster_scale(raster);
        let canvas = SceneDimensions {
            width: scaled_extent(width, scale.recip()),
            height: scaled_extent(height, scale.recip()),
        };
        let target = PaintTarget {
            view: destination,
            raster,
            canvas,
        };
        self.paint(scene, target, color, commands)
    }

    /// Copy a premultiplied frame into a surface or an export target.
    ///
    /// Set `straight_alpha` when the destination requires unassociated color.
    pub fn blit(
        &mut self,
        source: &wgpu::TextureView,
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        straight_alpha: bool,
    ) {
        let mut commands = FrameCommands::default();
        self.encode_blit(
            commands.encoder(&self.device),
            source,
            destination,
            format,
            straight_alpha,
        );
        commands.submit(&self.queue);
    }

    pub(crate) fn encode_blit(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        straight_alpha: bool,
    ) {
        let mut params = Parameters::default();
        params.settings[0] = if straight_alpha { 1.0 } else { 0.0 };
        self.compositor
            .encode(&self.device, encoder, source, source, destination, format, params);
    }

    /// Composite a premultiplied layer onto an independent target of the same dimensions.
    pub fn over(
        &mut self,
        destination: &wgpu::TextureView,
        source: &wgpu::TextureView,
        opacity: f32,
    ) -> Result<(), String> {
        if dimensions(destination) != dimensions(source)
            || source.texture() == destination.texture()
        {
            return Err(
                "Vello GPU overlay requires two independent targets of the same size".into()
            );
        }
        let area = PixelRect::full(destination).rect();
        let mut commands = FrameCommands::default();
        self.composite(destination, source, area, area, [3.0, opacity, 0.0, 0.0], &mut commands);
        commands.submit(&self.queue);
        Ok(())
    }

    fn scratch(&mut self, width: u32, height: u32) -> wgpu::TextureView {
        let index = self.used;
        self.used += 1;
        if let Some(view) = self.scratch.get_mut(index) {
            if dimensions(view) != (width, height) {
                *view = target(&self.device, width, height);
            }
            return view.clone();
        }
        let view = target(&self.device, width, height);
        self.scratch.push(view.clone());
        view
    }

    fn validate_dimensions(&self, width: u32, height: u32) -> Result<(), String> {
        let cap = self.device.limits().max_texture_dimension_2d.min(u32::from(u16::MAX));
        if width == 0 || height == 0 || width.max(height) > cap {
            return Err(format!(
                "Vello GPU target {width}×{height} exceeds device limits (1–{cap})"
            ));
        }
        Ok(())
    }

    fn validate_target(&self, view: &wgpu::TextureView) -> Result<(), String> {
        let (width, height) = dimensions(view);
        self.validate_dimensions(width, height)?;
        if view.texture().format() != FORMAT || !view.texture().usage().contains(TARGET_USAGES) {
            return Err(
                "Vello GPU frame target must be a sampleable and copyable RGBA8 attachment".into(),
            );
        }
        Ok(())
    }
}
