//! Shared Vello GPU rasterizer for engine-owned scenes.
//!
//! Submit each render before reusing the renderer and its `Resources`:
//! Vello GPU recycles buffers and intermediates across calls.

mod spatial;
mod spatial_grid;
use spatial::SpatialGpu;
use spatial_grid::SpatialGrid;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use animatix::scene::{Draw, DrawBrush, FaceArtwork, Scene, SpatialLayer, SpatialShape};
use animatix_core::error::RenderError;
use glifo::Glyph as GpuGlyph;
use kurbo::{Affine, Rect};
use peniko::{Brush, Compose, ImageAlphaType, ImageFormat};
use vello_gpu::{
    ClearSettings, Image, ImageSource, RenderOptions, RenderTarget, RenderTargetConfig, Resources,
    Scene as GpuScene, TargetInit, TextureBindings, TextureId, TextureRegion,
};
use wgpu::{CommandEncoder, Device, Queue, TextureFormat, TextureView};

/// `Draw::Texture` IDs map to filterable RGBA8 non-array 2D views with
/// `TEXTURE_BINDING` usage.
pub type ExternalTextures = HashMap<u64, TextureView>;

/// Image on the destination grid. The direct compositor may resolve a 2×
/// source in its blend pass. The active extent excludes attachment padding.
#[derive(Clone)]
pub(crate) struct SpatialRaster {
    pub(crate) view: TextureView,
    pub(crate) active_extent: [u32; 2],
    pub(crate) rect: Rect,
}

#[derive(PartialEq)]
struct SpatialKey {
    grid: SpatialGrid,
    fuse_resolve: bool,
    layer: Arc<SpatialLayer>,
}

const MAX_CACHED_IMAGE_BYTES: usize = 128 * 1024 * 1024;
const MAX_CACHED_IMAGE_COUNT: usize = 256;

/// Persistent Vello GPU renderer state and uploaded raster images.
pub struct RasterGpu {
    device: Device,
    queue: Queue,
    renderer: vello_gpu::Renderer,
    resources: Resources,
    scene: Option<GpuScene>,
    bindings: TextureBindings,
    bound_ids: Vec<TextureId>,
    stack: Vec<StackItem>,
    image_views: ImageViewCache,
    spatial: Option<SpatialGpu>,
    sampled_blend: Option<crate::transition::TransitionCompositor>,
    previous_layer: Option<SpatialKey>,
    still_layer: Option<(SpatialKey, SpatialRaster)>,
    faces: VecDeque<(FaceArtwork, TextureView)>,
}

impl RasterGpu {
    /// Start with a one-pixel `Rgba8Unorm` target and grow on demand.
    /// The format is fixed; use a compositor for other surface formats.
    pub fn new(device: &Device, queue: &Queue) -> Self {
        let (renderer, resources) = vello_gpu::Renderer::new(
            device,
            queue,
            &RenderTargetConfig {
                format: TextureFormat::Rgba8Unorm,
                width: 1,
                height: 1,
            },
        );
        Self {
            device: device.clone(),
            queue: queue.clone(),
            renderer,
            resources,
            scene: None,
            bindings: TextureBindings::new(),
            bound_ids: Vec::new(),
            stack: Vec::new(),
            image_views: ImageViewCache::default(),
            spatial: None,
            sampled_blend: None,
            previous_layer: None,
            still_layer: None,
            faces: VecDeque::new(),
        }
    }

    /// Render all draws from `scene`, clearing the target to transparent.
    pub fn render_scene(
        &mut self,
        scene: &Scene,
        dst: &TextureView,
        raster: Affine,
        external: Option<&ExternalTextures>,
    ) -> Result<(), RenderError> {
        self.render_draws(
            scene.draws(),
            dst,
            raster,
            external,
            TargetInit::Clear(ClearSettings::default()),
        )
    }

    /// Encode without submitting, so composition can share the command buffer.
    pub fn encode_scene(
        &mut self,
        scene: &Scene,
        dst: &TextureView,
        raster: Affine,
        external: Option<&ExternalTextures>,
        target_init: TargetInit<'_>,
        encoder: &mut CommandEncoder,
    ) -> Result<(), RenderError> {
        self.encode_draws(scene.draws(), dst, raster, external, target_init, encoder)
    }

    /// Render a contiguous run of ordinary draws using the requested target
    /// initialization policy.
    pub fn render_draws(
        &mut self,
        draws: &[Draw],
        dst: &TextureView,
        raster: Affine,
        external: Option<&ExternalTextures>,
        target_init: TargetInit<'_>,
    ) -> Result<(), RenderError> {
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Animatix Vello GPU raster encoder"),
        });
        let result = self.encode_draws(draws, dst, raster, external, target_init, &mut encoder);
        // Vello GPU requires a submission even on error before scratch can be reused.
        self.queue.submit([encoder.finish()]);
        result
    }

    /// Encode a contiguous run of ordinary draws into `encoder`.
    ///
    /// `TargetInit::Clear(ClearSettings::default())` clears to transparent and
    /// `TargetInit::SrcOver` preserves existing target contents. The encoder
    /// must be submitted before this renderer is used again.
    pub fn encode_draws(
        &mut self,
        draws: &[Draw],
        dst: &TextureView,
        raster: Affine,
        external: Option<&ExternalTextures>,
        target_init: TargetInit<'_>,
        encoder: &mut CommandEncoder,
    ) -> Result<(), RenderError> {
        let texture = dst.texture();
        if texture.format() != TextureFormat::Rgba8Unorm
            || !texture.usage().contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return Err(RenderError::FrameRender(
                "Vello GPU target must be an Rgba8Unorm render attachment".into(),
            ));
        }
        let max_dimension = self.device.limits().max_texture_dimension_2d.min(u32::from(u16::MAX));
        if texture.width() > max_dimension || texture.height() > max_dimension {
            return Err(RenderError::FrameRender(format!(
                "Vello GPU target {}x{} exceeds device limit {max_dimension}",
                texture.width(),
                texture.height()
            )));
        }
        let width = u16::try_from(texture.width()).map_err(|_| {
            RenderError::FrameRender(format!(
                "Vello GPU target width {} exceeds its u16 limit",
                texture.width()
            ))
        })?;
        let height = u16::try_from(texture.height()).map_err(|_| {
            RenderError::FrameRender(format!(
                "Vello GPU target height {} exceeds its u16 limit",
                texture.height()
            ))
        })?;
        if width == 0 || height == 0 {
            return Err(RenderError::FrameRender(
                "Vello GPU target dimensions must be non-zero".into(),
            ));
        }

        let raster_is_identity = raster == Affine::IDENTITY;
        let mut resolved = Vec::new();
        let mut spatial_textures;
        let mut spatial_ids = Vec::new();
        let (draws, external) = if draws
            .iter()
            .any(|d| matches!(d, Draw::Spatial { .. } | Draw::Sampled { .. }))
        {
            spatial_textures = external.cloned().unwrap_or_default();
            let mut id = (1u64 << 63) - 1;
            let mut slot = 0;
            for draw in draws {
                let (view, rect, transform, in_destination_grid) = match draw {
                    Draw::Spatial { layer, transform } => {
                        let Some(spatial) = self.spatial_view(
                            layer,
                            apply_raster(raster, raster_is_identity, *transform),
                            dst,
                            encoder,
                            slot,
                            false,
                        )?
                        else {
                            continue;
                        };
                        slot += 1;
                        (spatial.view, spatial.rect, Affine::IDENTITY, true)
                    },
                    Draw::Sampled(sampled) => {
                        let view = self.render_sampled(
                            &sampled.scene,
                            sampled.alternative.as_ref(),
                            sampled.rect,
                            sampled.extent,
                            external,
                        )?;
                        (view, sampled.rect, sampled.transform, false)
                    },
                    draw => {
                        resolved.push(draw.clone());
                        continue;
                    },
                };
                while spatial_textures.contains_key(&id)
                    || draws.iter().any(|op| matches!(op, Draw::Texture{id:used,..} if used==&id))
                {
                    id -= 1;
                }
                if in_destination_grid {
                    // Spatial textures have already been rasterized in destination space.
                    spatial_ids.push(id);
                }
                spatial_textures.insert(id, view);
                resolved.push(Draw::Texture {
                    id,
                    rect,
                    opacity: 1.,
                    transform,
                });
                id -= 1;
            }
            (resolved.as_slice(), Some(&spatial_textures))
        } else {
            (draws, external)
        };
        clear_bindings(&mut self.bindings, &mut self.bound_ids);
        self.stack.clear();
        let result = (|| -> Result<(), RenderError> {
            bind_external_textures(external, &mut self.bindings, &mut self.bound_ids)?;
            validate_draws(draws)?;
            let scene = prepare_gpu_scene(&mut self.scene, width, height);
            encode_draws_to_scene(
                scene,
                &mut self.resources,
                &self.device,
                &self.queue,
                draws,
                raster,
                external,
                &spatial_ids,
                &mut self.bindings,
                &mut self.bound_ids,
                &mut self.stack,
                &mut self.image_views,
            )?;

            let mut options = RenderOptions::default();
            options.target_init = target_init;
            self.renderer
                .render(
                    scene,
                    &mut self.resources,
                    encoder,
                    RenderTarget {
                        view: dst,
                        depth_view: None,
                    },
                    &self.bindings,
                    options,
                )
                .map_err(|error| RenderError::FrameRender(format!("{error:?}")))
        })();
        clear_bindings(&mut self.bindings, &mut self.bound_ids);
        self.stack.clear();
        result
    }

    fn render_sampled(
        &mut self,
        scene: &Scene,
        alternative: Option<&(Scene, f32)>,
        rect: Rect,
        [width, height]: [u32; 2],
        external: Option<&ExternalTextures>,
    ) -> Result<TextureView, RenderError> {
        let limit = self.device.limits().max_texture_dimension_2d;
        if width == 0
            || height == 0
            || width.max(height) > limit
            || !rect.is_finite()
            || rect.is_zero_area()
        {
            return Err(RenderError::FrameRender("invalid sample grid extent".into()));
        }
        let samples = Affine::scale_non_uniform(
            f64::from(width) / rect.width(),
            f64::from(height) / rect.height(),
        ) * Affine::translate(-rect.origin().to_vec2());
        let primary = super::frame_gpu::target(&self.device, width, height);
        self.render_scene(scene, &primary, samples, external)?;
        let Some((alternative, weight)) = alternative else {
            return Ok(primary);
        };
        let secondary = super::frame_gpu::target(&self.device, width, height);
        self.render_scene(alternative, &secondary, samples, external)?;
        let mixed = super::frame_gpu::target(&self.device, width, height);
        if self.sampled_blend.is_none() {
            self.sampled_blend = Some(
                crate::transition::TransitionCompositor::new(&self.device)
                    .map_err(RenderError::FrameRender)?,
            );
        }
        let compositor = self.sampled_blend.as_ref().expect("sample compositor initialized");
        compositor
            .render(
                &self.device,
                &self.queue,
                &primary,
                &secondary,
                &mixed,
                width,
                height,
                *weight,
                "fade",
                animatix::easing::Easing::Linear,
            )
            .map_err(RenderError::FrameRender)?;
        Ok(mixed)
    }

    pub(crate) fn spatial_view(
        &mut self,
        layer: &Arc<SpatialLayer>,
        placement: Affine,
        target: &TextureView,
        encoder: &mut CommandEncoder,
        slot: usize,
        fuse_resolve: bool,
    ) -> Result<Option<SpatialRaster>, RenderError> {
        let max = self.device.limits().max_texture_dimension_2d.min(u32::from(u16::MAX));
        if layer.patches.is_empty()
            || layer.size.contains(&0)
            || !layer.bounds.is_finite()
            || layer.bounds.is_zero_area()
            || !(layer.quality > 0. && layer.quality <= 1.)
        {
            return Err(RenderError::FrameRender("invalid spatial layer extent".into()));
        }
        let texture = target.texture();
        let Some(grid) = SpatialGrid::new(
            layer.bounds,
            placement,
            [texture.width(), texture.height()],
            layer.quality,
        ) else {
            return Ok(None);
        };
        if grid.size().into_iter().any(|n| n > max) {
            return Err(RenderError::FrameRender("spatial grid exceeds device limits".into()));
        }
        let fuse_resolve = fuse_resolve && layer.quality == 1.;
        let key = SpatialKey {
            layer: layer.clone(),
            grid,
            fuse_resolve,
        };
        if let Some((prior, view)) = &self.still_layer
            && prior == &key
        {
            return Ok(Some(view.clone()));
        }
        let repeated = self.previous_layer.as_ref() == Some(&key);
        let mut views = Vec::with_capacity(layer.patches.len());
        for patch in &layer.patches {
            let view = if let SpatialShape::Mesh {
                texture: Some(texture),
                ..
            } = &patch.shape
            {
                Some(self.image_views.upload(&self.device, &self.queue, &texture.image, true)?)
            } else if let Some(art) = &patch.artwork {
                if let Some((_, view)) = self.faces.iter().find(|(key, _)| key == art) {
                    Some(view.clone())
                } else {
                    let [w, h] = art.size;
                    if w == 0 || h == 0 || w > 1024 || h > 1024 || art.bounds.is_zero_area() {
                        return Err(RenderError::FrameRender("invalid spatial face extent".into()));
                    }
                    let view = super::frame_gpu::target(&self.device, w, h);
                    let raster = Affine::scale_non_uniform(
                        f64::from(w) / art.bounds.width(),
                        f64::from(h) / art.bounds.height(),
                    ) * Affine::translate((-art.bounds.x0, -art.bounds.y0));
                    self.render_scene(&art.scene, &view, raster, None)?;
                    let texels = |view: &TextureView| {
                        u64::from(view.texture().width()) * u64::from(view.texture().height())
                    };
                    let mut total =
                        texels(&view) + self.faces.iter().map(|(_, v)| texels(v)).sum::<u64>();
                    while self.faces.len() >= 16 || total > 4 * 1024 * 1024 {
                        if let Some((_, old)) = self.faces.pop_front() {
                            total -= texels(&old);
                        } else {
                            break;
                        }
                    }
                    self.faces.push_back((art.clone(), view.clone()));
                    Some(view)
                }
            } else {
                None
            };
            views.push(view);
        }
        let spatial = self.spatial.get_or_insert_with(|| SpatialGpu::new(&self.device));
        let mut ready = repeated.then(|| self.device.create_command_encoder(&Default::default()));
        let (view, active_extent) = spatial.encode(
            &self.device,
            ready.as_mut().unwrap_or(encoder),
            layer,
            &views,
            if repeated { usize::MAX } else { slot },
            grid,
            fuse_resolve,
        );
        let result = SpatialRaster {
            view,
            active_extent,
            rect: grid.rect(),
        };
        if let Some(ready) = ready {
            // A cache entry must survive a caller dropping its unsubmitted encoder.
            self.queue.submit([ready.finish()]);
            self.still_layer = Some((key, result.clone()));
        } else {
            self.previous_layer = Some(key);
        }
        Ok(Some(result))
    }

    /// Clear cached decoded-image textures while retaining glyph and pipeline
    /// state.
    pub fn clear_images(&mut self) {
        self.image_views.clear();
        self.faces.clear();
        self.still_layer = None;
        self.previous_layer = None;
        if let Some(blend) = &self.sampled_blend {
            blend.clear_cached_textures();
        }
    }

    /// Release Vello GPU allocations and all uploaded images.
    pub fn reset_and_shrink(&mut self) {
        self.renderer.reset_and_shrink(&mut self.resources);
        if let Some(scene) = &mut self.scene {
            scene.reset_and_shrink();
        }
        self.scene = None;
        self.bindings = TextureBindings::new();
        self.bound_ids.clear();
        self.bound_ids.shrink_to_fit();
        self.stack.clear();
        self.stack.shrink_to_fit();
        self.image_views.clear();
        self.faces.clear();
        self.spatial = None;
        self.sampled_blend = None;
        self.still_layer = None;
        self.previous_layer = None;
    }
}

#[derive(Clone, Copy)]
enum StackItem {
    Clip,
    Layer,
}

#[inline]
fn apply_raster(raster: Affine, raster_is_identity: bool, transform: Affine) -> Affine {
    if raster_is_identity {
        transform
    } else {
        raster * transform
    }
}

fn clear_bindings(bindings: &mut TextureBindings, bound_ids: &mut Vec<TextureId>) {
    for id in bound_ids.drain(..) {
        bindings.remove(id);
    }
}

fn prepare_gpu_scene(scene: &mut Option<GpuScene>, width: u16, height: u16) -> &mut GpuScene {
    match scene {
        Some(existing) => {
            if existing.width() != width || existing.height() != height {
                existing.reset_and_resize(width, height);
            } else {
                existing.reset();
            }
            existing
        },
        None => scene.insert(GpuScene::new(width, height)),
    }
}

fn bind_external_textures(
    external: Option<&ExternalTextures>,
    bindings: &mut TextureBindings,
    bound_ids: &mut Vec<TextureId>,
) -> Result<(), RenderError> {
    let Some(external) = external else {
        return Ok(());
    };
    for (&id, view) in external {
        if id & (1u64 << 63) != 0 {
            return Err(RenderError::FrameRender(format!(
                "external texture id {id} uses the reserved image-cache namespace"
            )));
        }
        let texture = view.texture();
        if texture.width() > u32::from(u16::MAX) || texture.height() > u32::from(u16::MAX) {
            return Err(RenderError::FrameRender(format!(
                "external texture {id} exceeds Vello GPU's u16 texture limit"
            )));
        }
        if texture.dimension() != wgpu::TextureDimension::D2
            || texture.depth_or_array_layers() != 1
            || texture.format() != TextureFormat::Rgba8Unorm
            || !texture.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING)
        {
            return Err(RenderError::FrameRender(format!(
                "external texture {id} must be a filterable Rgba8Unorm 2D texture with TEXTURE_BINDING usage"
            )));
        }
        let texture_id = TextureId(id);
        bindings.insert(texture_id, view.clone());
        bound_ids.push(texture_id);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn encode_draws_to_scene(
    scene: &mut GpuScene,
    resources: &mut Resources,
    device: &Device,
    queue: &Queue,
    draws: &[Draw],
    raster: Affine,
    external: Option<&ExternalTextures>,
    spatial_ids: &[u64],
    bindings: &mut TextureBindings,
    bound_ids: &mut Vec<TextureId>,
    stack: &mut Vec<StackItem>,
    image_views: &mut ImageViewCache,
) -> Result<(), RenderError> {
    stack.clear();
    let raster_is_identity = raster == Affine::IDENTITY;
    let mut paint_transform_is_identity = true;
    for draw in draws {
        match draw {
            Draw::Fill {
                path,
                rule,
                transform,
                brush,
                brush_transform,
            } => {
                scene.set_transform(apply_raster(raster, raster_is_identity, *transform));
                scene.set_fill_rule(*rule);
                set_brush(
                    scene,
                    brush,
                    brush_transform.as_deref().copied(),
                    device,
                    queue,
                    bindings,
                    bound_ids,
                    image_views,
                    &mut paint_transform_is_identity,
                )?;
                scene.fill_path(path);
            },
            Draw::Stroke {
                path,
                style,
                transform,
                brush,
                brush_transform,
            } => {
                scene.set_transform(apply_raster(raster, raster_is_identity, *transform));
                scene.set_stroke(style.to_kurbo());
                set_brush(
                    scene,
                    brush,
                    brush_transform.as_deref().copied(),
                    device,
                    queue,
                    bindings,
                    bound_ids,
                    image_views,
                    &mut paint_transform_is_identity,
                )?;
                scene.stroke_path(path);
            },
            Draw::Push {
                clip,
                fill,
                transform,
                blend,
                alpha,
            } => {
                scene.set_transform(apply_raster(raster, raster_is_identity, *transform));
                scene.set_fill_rule(*fill);
                if let Some(blend) = blend {
                    scene.push_layer(Some(clip), Some(*blend), Some(*alpha), None, None);
                    stack.push(StackItem::Layer);
                } else {
                    scene.push_clip_path(clip);
                    stack.push(StackItem::Clip);
                }
            },
            Draw::Pop => match stack.pop() {
                Some(StackItem::Clip) => scene.pop_clip(),
                Some(StackItem::Layer) => scene.pop_layer(),
                None => {
                    return Err(RenderError::FrameRender(
                        "neutral scene contains an unmatched pop".into(),
                    ));
                },
            },
            Draw::BlurredRect {
                clip,
                transform,
                rect,
                color,
                corner,
                std_dev,
            } => {
                scene.set_transform(apply_raster(raster, raster_is_identity, *transform));
                scene.set_fill_rule(peniko::Fill::NonZero);
                if !paint_transform_is_identity {
                    scene.reset_paint_transform();
                    paint_transform_is_identity = true;
                }
                scene.set_paint(*color);
                scene.fill_blurred_rounded_rect_in(clip, rect, *corner, *std_dev, false);
            },
            Draw::Glyphs(glyph_run) => {
                scene.set_transform(apply_raster(raster, raster_is_identity, glyph_run.transform));
                if !paint_transform_is_identity {
                    scene.reset_paint_transform();
                    paint_transform_is_identity = true;
                }
                scene.set_paint(glyph_run.color);
                let mut run = scene
                    .glyph_run(resources, &glyph_run.font)
                    .font_size(glyph_run.size)
                    .normalized_coords(&glyph_run.coords)
                    .hint(glyph_run.hint);
                if let Some(transform) = glyph_run.glyph_transform {
                    run = run.glyph_transform(transform);
                }
                run.fill_glyphs(glyph_run.glyphs.iter().map(|glyph| GpuGlyph {
                    id: glyph.id,
                    x: glyph.x,
                    y: glyph.y,
                }))
                .map_err(|error| {
                    RenderError::FrameRender(format!("Vello GPU glyph encoding failed: {error}"))
                })?;
            },
            Draw::Texture {
                id,
                rect,
                opacity,
                transform,
            } => {
                let view = external.and_then(|textures| textures.get(id)).ok_or_else(|| {
                    RenderError::FrameRender(format!(
                        "missing external texture binding for scene texture {id}"
                    ))
                })?;
                let spatial = spatial_ids.contains(id);
                let width = f64::from(view.texture().width());
                let height = f64::from(view.texture().height());
                if width <= 0.0 || height <= 0.0 {
                    return Err(RenderError::FrameRender(format!(
                        "external texture {id} has an empty extent"
                    )));
                }
                scene.set_transform(if spatial {
                    Affine::IDENTITY
                } else {
                    apply_raster(raster, raster_is_identity, *transform)
                });
                scene.set_fill_rule(peniko::Fill::NonZero);
                let paint_transform = Affine::translate((rect.x0, rect.y0))
                    * Affine::scale_non_uniform(rect.width() / width, rect.height() / height);
                if paint_transform == Affine::IDENTITY {
                    if !paint_transform_is_identity {
                        scene.reset_paint_transform();
                        paint_transform_is_identity = true;
                    }
                } else {
                    scene.set_paint_transform(paint_transform);
                    paint_transform_is_identity = false;
                }
                let mut sampler = peniko::ImageSampler::new().with_alpha(*opacity);
                if spatial && width == rect.width() && height == rect.height() {
                    sampler = sampler.with_quality(peniko::ImageQuality::Low);
                }
                scene.set_paint(Image {
                    image: ImageSource::external_texture(TextureId(*id), TextureRegion::Full, true),
                    sampler,
                });
                scene.fill_rect(rect);
            },
            Draw::Spatial { .. }
            | Draw::Sampled { .. }
            | Draw::Filter { .. }
            | Draw::Backdrop { .. } => {
                return Err(RenderError::FrameRender(
                    "scene effects must be lowered by the frame compositor".into(),
                ));
            },
        }
    }
    if !stack.is_empty() {
        return Err(RenderError::FrameRender("neutral scene contains an unclosed layer".into()));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn set_brush(
    scene: &mut GpuScene,
    brush: &DrawBrush,
    transform: Option<Affine>,
    device: &Device,
    queue: &Queue,
    bindings: &mut TextureBindings,
    bound_ids: &mut Vec<TextureId>,
    image_views: &mut ImageViewCache,
    paint_transform_is_identity: &mut bool,
) -> Result<(), RenderError> {
    match transform {
        Some(transform) if transform != Affine::IDENTITY => {
            scene.set_paint_transform(transform);
            *paint_transform_is_identity = false;
        },
        _ => {
            if !*paint_transform_is_identity {
                scene.reset_paint_transform();
                *paint_transform_is_identity = true;
            }
        },
    }
    match brush {
        DrawBrush::Solid(color) => scene.set_paint(*color),
        DrawBrush::Complex(inner) => match &**inner {
            Brush::Solid(color) => scene.set_paint(*color),
            Brush::Gradient(gradient) => scene.set_paint(gradient.clone()),
            Brush::Image(brush) => {
                let image = bind_image(device, queue, brush, bindings, bound_ids, image_views)?;
                scene.set_paint(image);
            },
        },
    }
    Ok(())
}

fn bind_image(
    device: &Device,
    queue: &Queue,
    brush: &peniko::ImageBrush,
    bindings: &mut TextureBindings,
    bound_ids: &mut Vec<TextureId>,
    image_views: &mut ImageViewCache,
) -> Result<Image, RenderError> {
    let id = brush.image.data.id() | (1u64 << 63);
    let view = image_views.upload(device, queue, &brush.image, false)?;
    let texture_id = TextureId(id);
    bindings.insert(texture_id, view);
    if bound_ids.last() != Some(&texture_id) {
        bound_ids.push(texture_id);
    }
    Ok(Image {
        image: ImageSource::external_texture(texture_id, TextureRegion::Full, true),
        sampler: brush.sampler,
    })
}

fn upload_image(
    device: &Device,
    queue: &Queue,
    image: &peniko::ImageData,
    opaque: bool,
) -> Result<TextureView, RenderError> {
    let max_dimension = device.limits().max_texture_dimension_2d.min(u32::from(u16::MAX));
    if image.width == 0 || image.height == 0 || image.width.max(image.height) > max_dimension {
        return Err(RenderError::FrameRender(format!(
            "image dimensions {}x{} exceed Vello GPU texture limits",
            image.width, image.height
        )));
    }
    let mut bytes = std::borrow::Cow::Borrowed(image.data.data());
    if image.format != ImageFormat::Rgba8 && image.format != ImageFormat::Bgra8 {
        return Err(RenderError::FrameRender(format!(
            "Vello GPU image upload does not support {:?}",
            image.format
        )));
    }
    if Some(bytes.len()) != image.format.size_in_bytes(image.width, image.height) {
        return Err(RenderError::FrameRender(
            "image data byte count does not match its dimensions".into(),
        ));
    }
    let premultiply = !opaque && image.alpha_type == ImageAlphaType::Alpha;
    if image.format == ImageFormat::Bgra8 || premultiply {
        for pixel in bytes.to_mut().as_chunks_mut::<4>().0 {
            if image.format == ImageFormat::Bgra8 {
                pixel.swap(0, 2);
            }
            if premultiply {
                let alpha = u16::from(pixel[3]);
                for channel in &mut pixel[..3] {
                    *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
                }
            }
        }
    }

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Animatix Vello GPU image"),
        size: wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(image.width * 4),
            rows_per_image: Some(image.height),
        },
        wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        },
    );
    Ok(texture.create_view(&wgpu::TextureViewDescriptor::default()))
}

fn validate_draws(draws: &[Draw]) -> Result<(), RenderError> {
    for draw in draws {
        if let Draw::Push {
            blend: Some(blend), ..
        } = draw
            && blend.compose != Compose::SrcOver
        {
            return Err(RenderError::FrameRender(format!(
                "Vello GPU currently admits isolated SrcOver blend layers only; {:?} composition must be handled by a dedicated compositor",
                blend.compose
            )));
        }
    }
    Ok(())
}

#[derive(Default)]
struct ImageViewCache {
    entries: HashMap<(u64, bool), ImageViewEntry>,
    bytes: usize,
    clock: u64,
}

struct ImageViewEntry {
    view: TextureView,
    bytes: usize,
    last_used: u64,
}

impl ImageViewCache {
    fn upload(
        &mut self,
        device: &Device,
        queue: &Queue,
        image: &peniko::ImageData,
        opaque: bool,
    ) -> Result<TextureView, RenderError> {
        let id = (image.data.id(), opaque);
        if let Some(view) = self.get(id) {
            return Ok(view);
        }
        let view = upload_image(device, queue, image, opaque)?;
        self.insert(id, view.clone(), image.data.data().len());
        Ok(view)
    }

    fn get(&mut self, id: (u64, bool)) -> Option<TextureView> {
        self.clock = self.clock.wrapping_add(1);
        let entry = self.entries.get_mut(&id)?;
        entry.last_used = self.clock;
        Some(entry.view.clone())
    }

    fn insert(&mut self, id: (u64, bool), view: TextureView, bytes: usize) {
        if bytes > MAX_CACHED_IMAGE_BYTES {
            // The current render bindings keep this view alive through the
            // submission; don't pin an oversized image across source reloads.
            return;
        }
        if let Some(previous) = self.entries.remove(&id) {
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        while self.entries.len() >= MAX_CACHED_IMAGE_COUNT
            || self.bytes.saturating_add(bytes) > MAX_CACHED_IMAGE_BYTES
        {
            let Some((&oldest_id, _)) =
                self.entries.iter().min_by_key(|(_, entry)| entry.last_used)
            else {
                break;
            };
            if let Some(oldest) = self.entries.remove(&oldest_id) {
                self.bytes = self.bytes.saturating_sub(oldest.bytes);
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.insert(
            id,
            ImageViewEntry {
                view,
                bytes,
                last_used: self.clock,
            },
        );
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.clock = 0;
    }
}
