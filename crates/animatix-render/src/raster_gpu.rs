//! Shared Vello GPU rasterizer for engine-owned scenes.
//!
//! Submit each render before reusing the renderer and its `Resources`:
//! Vello GPU recycles buffers and intermediates across calls.

mod image_cache;
mod spatial;
mod spatial_grid;
use image_cache::{ImageViewCache, bind_image};
use spatial::SpatialGpu;
use spatial_grid::SpatialGrid;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use animatix::scene::{
    Draw, DrawBrush, FaceArtwork, Scene, SceneFlags, SpatialLayer, SpatialShape,
};
use animatix_core::error::RenderError;
use glifo::Glyph as GpuGlyph;
use kurbo::{Affine, Rect};
use peniko::{Brush, Compose};
use vello_gpu::{
    ClearSettings, Image, ImageSource, RenderOptions, RenderTarget, RenderTargetConfig, Resources,
    Scene as GpuScene, TargetInit, TextureBindings, TextureId, TextureRegion,
};
use wgpu::{CommandEncoder, Device, Queue, TextureFormat, TextureView};

use crate::frame_gpu::FrameGpuCounters;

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

/// Maximum number of resident 3D face artwork textures in the LRU cache.
/// Aligned with `plane_order::MAX_EXACT_PLANES` so multi-card 3D layouts
/// (e.g. a 3x5 contact sheet of small planes) do not thrash on count alone;
/// actual VRAM residency is governed primarily by [`MAX_CACHED_FACE_TEXELS`].
const MAX_CACHED_FACES: usize = 64;

/// Total RGBA8 texel budget for resident 3D face artwork textures.
/// Web/WASM stays at 32 MiB (8M texels); native CLI/GUI allows 64 MiB (16M texels).
#[cfg(target_arch = "wasm32")]
const MAX_CACHED_FACE_TEXELS: u64 = 8 * 1024 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const MAX_CACHED_FACE_TEXELS: u64 = 16 * 1024 * 1024;

/// Idle recycled face texture pool caps (always <= active cache budget).
const MAX_POOLED_FACES: usize = 16;
#[cfg(target_arch = "wasm32")]
const MAX_POOLED_FACE_TEXELS: u64 = 4 * 1024 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const MAX_POOLED_FACE_TEXELS: u64 = 8 * 1024 * 1024;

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
    previous_layers: VecDeque<SpatialKey>,
    still_layers: VecDeque<(SpatialKey, SpatialRaster)>,
    faces: VecDeque<(FaceArtwork, TextureView)>,
    face_pool: Vec<TextureView>,
    retired_faces: Vec<TextureView>,
    counters: FrameGpuCounters,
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
            previous_layers: VecDeque::new(),
            still_layers: VecDeque::new(),
            faces: VecDeque::new(),
            face_pool: Vec::new(),
            retired_faces: Vec::new(),
            counters: FrameGpuCounters::default(),
        }
    }

    pub(crate) fn take_counters(&mut self) -> FrameGpuCounters {
        std::mem::take(&mut self.counters)
    }

    /// Render all draws from `scene`, clearing the target to transparent.
    pub fn render_scene(
        &mut self,
        scene: &Scene,
        dst: &TextureView,
        raster: Affine,
        external: Option<&ExternalTextures>,
    ) -> Result<(), RenderError> {
        self.render_draws_with_flags(
            scene.draws(),
            scene.flags(),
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
        self.encode_draws_with_flags(
            scene.draws(),
            scene.flags(),
            dst,
            raster,
            external,
            target_init,
            encoder,
        )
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
        self.render_draws_with_flags(draws, SceneFlags::ALL, dst, raster, external, target_init)
    }

    pub(crate) fn render_draws_with_flags(
        &mut self,
        draws: &[Draw],
        flags: SceneFlags,
        dst: &TextureView,
        raster: Affine,
        external: Option<&ExternalTextures>,
        target_init: TargetInit<'_>,
    ) -> Result<(), RenderError> {
        self.begin_spatial_frame();
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Animatix Vello GPU raster encoder"),
        });
        let result = self.encode_draws_with_flags(
            draws,
            flags,
            dst,
            raster,
            external,
            target_init,
            &mut encoder,
        );
        // Vello GPU requires a submission even on error before scratch can be reused.
        self.queue.submit([encoder.finish()]);
        self.counters.queue_submits += 1;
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
        self.encode_draws_with_flags(
            draws,
            SceneFlags::ALL,
            dst,
            raster,
            external,
            target_init,
            encoder,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_draws_with_flags(
        &mut self,
        draws: &[Draw],
        flags: SceneFlags,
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
        let (draws, external) = if flags
            .intersects(SceneFlags::HAS_SPATIAL.union(SceneFlags::HAS_SAMPLED))
            && draws.iter().any(|d| matches!(d, Draw::Spatial { .. } | Draw::Sampled { .. }))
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
                    static_revision: None,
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
            if flags.contains(SceneFlags::HAS_BACKDROP_BLEND) {
                validate_draws(draws)?;
            }
            let scene = prepare_gpu_scene(&mut self.scene, width, height);
            let mut bctx = BrushContext {
                device: &self.device,
                queue: &self.queue,
                bindings: &mut self.bindings,
                bound_ids: &mut self.bound_ids,
                image_views: &mut self.image_views,
                paint_transform_is_identity: true,
            };
            encode_draws_to_scene(
                scene,
                &mut self.resources,
                draws,
                raster,
                external,
                &spatial_ids,
                &mut self.stack,
                &mut bctx,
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
                .map_err(|error| RenderError::FrameRender(format!("{error:?}")))?;
            self.counters.vello_passes += 1;
            self.counters.vello_pixels += u64::from(width) * u64::from(height);
            Ok(())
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
        let key = SpatialKey {
            layer: layer.clone(),
            grid,
            fuse_resolve,
        };
        if let Some(pos) = self.still_layers.iter().position(|(prior, _)| prior == &key) {
            let entry = self.still_layers.remove(pos).expect("valid still layer index");
            let view = entry.1.clone();
            self.still_layers.push_back(entry);
            return Ok(Some(view));
        }
        let repeated = self.previous_layers.iter().any(|prior| prior == &key);
        let mut views = Vec::with_capacity(layer.patches.len());
        for patch in &layer.patches {
            let view = if let SpatialShape::Mesh {
                texture: Some(texture),
                ..
            } = &patch.shape
            {
                Some(self.image_views.upload(&self.device, &self.queue, &texture.image, true)?)
            } else if let Some(art) = &patch.artwork {
                if let Some(pos) = self.faces.iter().position(|(key, _)| key == art) {
                    self.counters.face_cache_hits += 1;
                    let entry = self.faces.remove(pos).expect("valid face cache index");
                    let view = entry.1.clone();
                    self.faces.push_back(entry);
                    Some(view)
                } else {
                    self.counters.face_cache_misses += 1;
                    let [w, h] = art.size;
                    if w == 0 || h == 0 || w > 2048 || h > 2048 || art.bounds.is_zero_area() {
                        return Err(RenderError::FrameRender("invalid spatial face extent".into()));
                    }
                    let view = if let Some(pos) = self.face_pool.iter().position(|v| {
                        let tex = v.texture();
                        tex.width() == w && tex.height() == h
                    }) {
                        self.face_pool.swap_remove(pos)
                    } else {
                        self.counters.transient_gpu_objects += 1;
                        super::frame_gpu::target(&self.device, w, h)
                    };
                    let raster = Affine::scale_non_uniform(
                        f64::from(w) / art.bounds.width(),
                        f64::from(h) / art.bounds.height(),
                    ) * Affine::translate((-art.bounds.x0, -art.bounds.y0));
                    let mut face_encoder =
                        self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("Animatix spatial face encoder"),
                        });
                    let face_result = self.encode_draws_with_flags(
                        art.scene.draws(),
                        art.scene.flags(),
                        &view,
                        raster,
                        None,
                        TargetInit::Clear(ClearSettings::default()),
                        &mut face_encoder,
                    );
                    self.queue.submit([face_encoder.finish()]);
                    self.counters.queue_submits += 1;
                    face_result?;
                    let texels = |view: &TextureView| {
                        u64::from(view.texture().width()) * u64::from(view.texture().height())
                    };
                    let mut total =
                        texels(&view) + self.faces.iter().map(|(_, v)| texels(v)).sum::<u64>();
                    while self.faces.len() >= MAX_CACHED_FACES || total > MAX_CACHED_FACE_TEXELS {
                        if let Some((_, old)) = self.faces.pop_front() {
                            total -= texels(&old);
                            // Defer reuse until the next frame so unsubmitted encoders
                            // in the current frame cannot alias a recycled texture.
                            self.retired_faces.push(old);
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
        let spatial = self.spatial.get_or_insert_with(|| {
            self.counters.transient_gpu_objects += 1;
            SpatialGpu::new(&self.device)
        });
        let mut ready = repeated.then(|| self.device.create_command_encoder(&Default::default()));
        let (view, active_extent) = spatial.encode(
            &self.device,
            &self.queue,
            ready.as_mut().unwrap_or(encoder),
            layer,
            &views,
            if repeated { usize::MAX } else { slot },
            grid,
            fuse_resolve,
        );
        self.counters.spatial_passes += 1;
        self.counters.spatial_pixels += u64::from(active_extent[0]) * u64::from(active_extent[1]);
        let result = SpatialRaster {
            view,
            active_extent,
            rect: grid.rect(),
        };
        if let Some(ready) = ready {
            // A cache entry must survive a caller dropping its unsubmitted encoder.
            self.queue.submit([ready.finish()]);
            self.counters.queue_submits += 1;
            if self.still_layers.len() >= 4 {
                self.still_layers.pop_front();
            }
            self.still_layers.push_back((key, result.clone()));
        } else {
            if let Some(pos) = self.previous_layers.iter().position(|k| k == &key) {
                self.previous_layers.remove(pos);
            }
            if self.previous_layers.len() >= 4 {
                self.previous_layers.pop_front();
            }
            self.previous_layers.push_back(key);
        }
        Ok(Some(result))
    }

    /// Clear cached decoded-image textures while retaining glyph and pipeline
    /// state.
    pub(crate) fn begin_spatial_frame(&mut self) {
        if let Some(spatial) = &mut self.spatial {
            spatial.begin_frame();
        }
        if !self.retired_faces.is_empty() {
            let texels = |view: &TextureView| {
                u64::from(view.texture().width()) * u64::from(view.texture().height())
            };
            let mut pool_texels: u64 = self.face_pool.iter().map(&texels).sum();
            for old in self.retired_faces.drain(..) {
                let old_t = texels(&old);
                if self.face_pool.len() < MAX_POOLED_FACES
                    && pool_texels + old_t <= MAX_POOLED_FACE_TEXELS
                {
                    pool_texels += old_t;
                    self.face_pool.push(old);
                }
            }
        }
    }

    pub fn clear_images(&mut self) {
        self.image_views.clear();
        self.faces.clear();
        self.face_pool.clear();
        self.retired_faces.clear();
        self.still_layers.clear();
        self.previous_layers.clear();
        if let Some(blend) = &self.sampled_blend {
            blend.clear_cached_textures();
        }
        if let Some(spatial) = &mut self.spatial {
            spatial.clear_attachments();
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
        self.face_pool.clear();
        self.retired_faces.clear();
        self.spatial = None;
        self.sampled_blend = None;
        self.still_layers.clear();
        self.previous_layers.clear();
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

struct BrushContext<'a> {
    device: &'a Device,
    queue: &'a Queue,
    bindings: &'a mut TextureBindings,
    bound_ids: &'a mut Vec<TextureId>,
    image_views: &'a mut ImageViewCache,
    paint_transform_is_identity: bool,
}

#[allow(clippy::too_many_arguments)]
fn encode_draws_to_scene(
    scene: &mut GpuScene,
    resources: &mut Resources,
    draws: &[Draw],
    raster: Affine,
    external: Option<&ExternalTextures>,
    spatial_ids: &[u64],
    stack: &mut Vec<StackItem>,
    bctx: &mut BrushContext<'_>,
) -> Result<(), RenderError> {
    stack.clear();
    let raster_is_identity = raster == Affine::IDENTITY;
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
                set_brush(scene, brush, brush_transform.as_deref().copied(), bctx)?;
                scene.fill_path(path);
            },
            Draw::FillRect {
                rect,
                rule,
                transform,
                brush,
                brush_transform,
            } => {
                scene.set_transform(apply_raster(raster, raster_is_identity, *transform));
                scene.set_fill_rule(*rule);
                set_brush(scene, brush, brush_transform.as_deref().copied(), bctx)?;
                scene.fill_rect(rect);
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
                set_brush(scene, brush, brush_transform.as_deref().copied(), bctx)?;
                scene.stroke_path(path);
            },
            Draw::StrokeRect(stroke_rect) => {
                scene.set_transform(apply_raster(
                    raster,
                    raster_is_identity,
                    stroke_rect.transform,
                ));
                scene.set_stroke(stroke_rect.style.to_kurbo());
                set_brush(
                    scene,
                    &stroke_rect.brush,
                    stroke_rect.brush_transform.as_deref().copied(),
                    bctx,
                )?;
                scene.stroke_rect(&stroke_rect.rect);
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
                if !bctx.paint_transform_is_identity {
                    scene.reset_paint_transform();
                    bctx.paint_transform_is_identity = true;
                }
                scene.set_paint(*color);
                scene.fill_blurred_rounded_rect_in(clip, rect, *corner, *std_dev, false);
            },
            Draw::Glyphs(glyph_run) => {
                scene.set_transform(apply_raster(raster, raster_is_identity, glyph_run.transform));
                if !bctx.paint_transform_is_identity {
                    scene.reset_paint_transform();
                    bctx.paint_transform_is_identity = true;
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
                static_revision: _,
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
                    if !bctx.paint_transform_is_identity {
                        scene.reset_paint_transform();
                        bctx.paint_transform_is_identity = true;
                    }
                } else {
                    scene.set_paint_transform(paint_transform);
                    bctx.paint_transform_is_identity = false;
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
            | Draw::Backdrop { .. }
            | Draw::Mask(_) => {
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

fn set_brush(
    scene: &mut GpuScene,
    brush: &DrawBrush,
    transform: Option<Affine>,
    ctx: &mut BrushContext<'_>,
) -> Result<(), RenderError> {
    match transform {
        Some(transform) if transform != Affine::IDENTITY => {
            scene.set_paint_transform(transform);
            ctx.paint_transform_is_identity = false;
        },
        _ => {
            if !ctx.paint_transform_is_identity {
                scene.reset_paint_transform();
                ctx.paint_transform_is_identity = true;
            }
        },
    }
    match brush {
        DrawBrush::Solid(color) => scene.set_paint(*color),
        DrawBrush::Complex(inner) => match &**inner {
            Brush::Solid(color) => scene.set_paint(*color),
            Brush::Gradient(gradient) => scene.set_paint(gradient.clone()),
            Brush::Image(brush) => {
                let image = bind_image(
                    ctx.device,
                    ctx.queue,
                    brush,
                    ctx.bindings,
                    ctx.bound_ids,
                    ctx.image_views,
                )?;
                scene.set_paint(image);
            },
        },
    }
    Ok(())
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
