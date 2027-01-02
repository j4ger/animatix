//! Shared Vello GPU rendering of evaluated engine scenes.

mod backdrop_roi;
mod composite;
mod counters;
mod filter_atlas;
#[cfg(test)]
mod filter_atlas_tests;
mod mask;
mod retained;
mod transition;

pub use counters::{FrameGpuCounters, HardwareProfile};
pub use transition::TransitionFrame;

use animatix::scene::{CompositePlacement, Draw, Scene, SceneFlags};
use animatix::timeline::SceneDimensions;
use animatix::timeline::effects::{EffectChain, EffectRegion, FilterBackend, PendingBackdrop};
use animatix::timeline::image::SceneImage;
use kurbo::{Affine, Rect};
use vello_gpu::{ClearSettings, TargetInit};

use crate::effects_gpu::{EffectsExtent, EffectsGpu};
use crate::filter_region::quantize_region_size;
use crate::raster_gpu::{ExternalTextures, RasterGpu};
use composite::{CompositeLayer, Compositor, Parameters};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const MAX_SCRATCH_POOL: usize = 8;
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
    effects: Option<EffectsGpu>,
    compositor: Compositor,
    retained: retained::RetainedPrefix,
    suffix: retained::RetainedSuffix,
    filter_prefix: retained::RetainedFilterPrefix,
    output: Option<wgpu::TextureView>,
    scratch: Vec<wgpu::TextureView>,
    used: usize,
    counters: FrameGpuCounters,
}

#[derive(Clone, Copy)]
struct PaintTarget<'a> {
    view: &'a wgpu::TextureView,
    raster: Affine,
    canvas: SceneDimensions,
    allow_retained: bool,
}

#[derive(Default)]
pub(crate) struct FrameCommands {
    encoder: Option<wgpu::CommandEncoder>,
    has_raster: bool,
    submits: u32,
}

impl FrameCommands {
    pub(crate) fn encoder(&mut self, device: &wgpu::Device) -> &mut wgpu::CommandEncoder {
        self.encoder.get_or_insert_with(|| {
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Animatix Vello GPU frame"),
            })
        })
    }

    fn raster(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        effects: Option<&mut EffectsGpu>,
    ) -> &mut wgpu::CommandEncoder {
        // Vello recycles staging buffers and intermediates between renders.
        if self.has_raster {
            self.submit(queue, effects);
        }
        self.has_raster = true;
        self.encoder(device)
    }

    fn effects(&mut self, device: &wgpu::Device) -> &mut wgpu::CommandEncoder {
        // Dynamic uniform slot cursors allow multiple effect chains to share one encoder.
        self.encoder(device)
    }

    fn submit(
        &mut self,
        queue: &wgpu::Queue,
        effects: Option<&mut EffectsGpu>,
    ) -> Option<wgpu::SubmissionIndex> {
        self.has_raster = false;
        let submission = self.encoder.take().map(|encoder| {
            self.submits += 1;
            queue.submit([encoder.finish()])
        });
        if submission.is_some()
            && let Some(effects) = effects
        {
            effects.begin_submit();
        }
        submission
    }

    pub(crate) fn finish<T>(
        mut self,
        queue: &wgpu::Queue,
        effects: Option<&mut EffectsGpu>,
        result: Result<T, String>,
    ) -> Result<(T, wgpu::SubmissionIndex, u32), String> {
        // Submit recorded Vello work even if a later stage failed so its
        // staging allocations can be reclaimed on the next render.
        let submission = self.submit(queue, effects);
        let submits = self.submits;
        Ok((result?, submission.ok_or("Frame produced no GPU commands")?, submits))
    }
}

impl FrameGpu {
    /// Set up a shared renderer for the given device and queue.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            device: device.clone(),
            queue: queue.clone(),
            raster: RasterGpu::new(device, queue),
            effects: None,
            compositor: Compositor::new(device),
            retained: Default::default(),
            suffix: Default::default(),
            filter_prefix: Default::default(),
            output: None,
            scratch: Vec::new(),
            used: 0,
            counters: FrameGpuCounters::default(),
        }
    }

    /// Return the GPU work ledger recorded for the most recent completed frame.
    pub fn last_counters(&self) -> FrameGpuCounters {
        self.counters
    }

    pub(crate) fn begin_commands(&mut self) -> FrameCommands {
        self.counters = FrameGpuCounters::default();
        self.compositor.begin_frame();
        if let Some(effects) = &mut self.effects {
            effects.begin_submit();
            let _ = effects.take_counters();
        }
        let _ = self.raster.take_counters();
        FrameCommands::default()
    }

    pub(crate) fn finish_commands<T>(
        &mut self,
        commands: FrameCommands,
        result: Result<T, String>,
    ) -> Result<(T, wgpu::SubmissionIndex), String> {
        let finished = commands.finish(&self.queue, self.effects.as_mut(), result);
        let mut submits = 0;
        let out = match finished {
            Ok((val, sub, count)) => {
                submits = count;
                Ok((val, sub))
            },
            Err(err) => Err(err),
        };
        self.collect_sub_counters(submits);
        out
    }

    fn collect_sub_counters(&mut self, submits: u32) {
        self.counters.queue_submits += submits;
        self.counters.merge(self.raster.take_counters());
        if let Some(effects) = &mut self.effects {
            self.counters.merge(effects.take_counters());
        }
        self.counters.merge(self.compositor.take_counters());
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
        let mut allocated_output = false;
        let slot = self.output.get_or_insert_with(|| {
            allocated_output = true;
            target(&self.device, width, height)
        });
        if dimensions(slot) != (width, height) {
            allocated_output = true;
            *slot = target(&self.device, width, height);
        }
        let view = slot.clone();
        self.render_frame_into(scene, &view, raster)?;
        if allocated_output {
            self.counters.transient_gpu_objects += 1;
        }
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
        self.raster.begin_spatial_frame();
        let mut commands = self.begin_commands();
        let encoder = commands.raster(&self.device, &self.queue, self.effects.as_mut());
        // Bilinear scaling after composition differs from scaling each input
        // before blending. Only fuse the 1:1 draw into an equivalent format.
        let direct = (discard_intermediate
            && dimensions(surface) == dimensions(intermediate)
            && matches!(format, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm))
        .then_some((surface, format));
        let result = self.encode_plain(
            scene.draws(),
            scene.flags(),
            scene.static_prefix(),
            scene.static_suffix(),
            intermediate,
            raster,
            peniko::Color::BLACK,
            encoder,
            direct,
        );
        if let Ok(false) = &result {
            self.encode_blit(commands.encoder(&self.device), intermediate, surface, format, false);
        }
        self.finish_commands(commands, result).map(|_| ())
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
        self.raster.begin_spatial_frame();
        let mut commands = self.begin_commands();
        let result = self.encode_frame(scene, destination, raster, color, &mut commands);
        if let (Ok(()), Some((surface, format))) = (&result, presentation) {
            self.encode_blit(commands.encoder(&self.device), destination, surface, format, false);
        }
        self.finish_commands(commands, result).map(|_| ())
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
            allow_retained: true,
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
        self.raster.begin_spatial_frame();
        let mut commands = self.begin_commands();
        self.encode_blit(
            commands.encoder(&self.device),
            source,
            destination,
            format,
            straight_alpha,
        );
        commands.submit(&self.queue, self.effects.as_mut());
        self.collect_sub_counters(commands.submits);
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
        self.compositor.encode(
            &self.device,
            &self.queue,
            encoder,
            source,
            source,
            destination,
            format,
            params,
        );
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
        self.raster.begin_spatial_frame();
        let mut commands = self.begin_commands();
        self.composite(destination, source, area, area, [3.0, opacity, 0.0, 0.0], &mut commands);
        commands.submit(&self.queue, self.effects.as_mut());
        self.collect_sub_counters(commands.submits);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_plain_or_direct(
        &mut self,
        draws: &[Draw],
        flags: SceneFlags,
        prefix_hint: Option<animatix::scene::StaticSpanHint>,
        suffix_hint: Option<animatix::scene::StaticSpanHint>,
        target: PaintTarget<'_>,
        color: peniko::Color,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(), String> {
        if !target.allow_retained {
            let clear = TargetInit::Clear(ClearSettings::Viewport { color });
            return self
                .raster
                .encode_draws_with_flags(
                    draws,
                    flags,
                    target.view,
                    target.raster,
                    None,
                    clear,
                    encoder,
                )
                .map_err(|error| error.to_string());
        }
        self.encode_plain(
            draws,
            flags,
            prefix_hint,
            suffix_hint,
            target.view,
            target.raster,
            color,
            encoder,
            None,
        )
        .map(|_| ())
    }

    fn paint(
        &mut self,
        scene: &Scene,
        target: PaintTarget<'_>,
        color: peniko::Color,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        let PaintTarget {
            view: destination,
            raster,
            ..
        } = target;
        let draws = scene.draws();
        let flags = scene.flags();
        let clear = TargetInit::Clear(ClearSettings::Viewport { color });
        let first_effect = if flags.intersects(SceneFlags::HAS_EFFECTS) {
            draws.iter().position(|draw| {
                matches!(draw, Draw::Filter(_) | Draw::Backdrop(_) | Draw::Mask(_))
            })
        } else {
            None
        };
        let Some(first_effect) = first_effect else {
            let encoder = commands.raster(&self.device, &self.queue, self.effects.as_mut());
            return self.encode_plain_or_direct(
                draws,
                flags,
                scene.static_prefix(),
                scene.static_suffix(),
                target,
                color,
                encoder,
            );
        };
        let trailing_deferred_only = draws[first_effect..].iter().all(|draw| {
            matches!(draw, Draw::Filter(filter) if filter.placement != CompositePlacement::Inline)
                || matches!(draw, Draw::Backdrop(_))
        });

        let base_checkpoint = self.used;
        if first_effect == 0
            && !trailing_deferred_only
            && self.try_paint_static_filter_prefix(draws, target, color, commands)?
        {
            return Ok(());
        }
        if trailing_deferred_only {
            let encoder = commands.raster(&self.device, &self.queue, self.effects.as_mut());
            let leading = &draws[..first_effect];
            let leading_flags = if leading.is_empty() {
                SceneFlags::EMPTY
            } else {
                SceneFlags::from_draws(leading)
            };
            self.encode_plain_or_direct(
                leading,
                leading_flags,
                scene.static_prefix().filter(|hint| hint.len <= first_effect),
                None,
                PaintTarget {
                    allow_retained: target.allow_retained && !leading.is_empty(),
                    ..target
                },
                color,
                encoder,
            )?;
            self.used = base_checkpoint;
            self.paint_deferred_draws(&draws[first_effect..], target, commands)?;
            return Ok(());
        }

        let raster_is_identity = raster == Affine::IDENTITY;
        let raster_inv = if raster_is_identity {
            Affine::IDENTITY
        } else {
            raster.inverse()
        };
        let has_inline = draws.iter().any(|draw| {
            matches!(draw, Draw::Filter(filter) if filter.placement == CompositePlacement::Inline)
                || matches!(draw, Draw::Mask(_))
        });
        let pass_raster_directly = raster_is_identity || !has_inline || raster_inv.is_finite();
        let mut base = Vec::with_capacity(draws.len());
        let mut textures = ExternalTextures::new();
        let mut deferred = Vec::new();
        let mut draw_idx = 0;
        while draw_idx < draws.len() {
            match &draws[draw_idx] {
                Draw::Filter(filter) if filter.placement == CompositePlacement::Inline => {
                    let consumed = self.collect_inline_filter_run(
                        &draws[draw_idx..],
                        target,
                        pass_raster_directly,
                        raster_inv,
                        &mut base,
                        &mut textures,
                        commands,
                    )?;
                    draw_idx += consumed;
                },
                Draw::Mask(mask_draw) => {
                    if let Some((view, area)) = self.masked_scene(mask_draw, target, commands)? {
                        let id = u64::try_from(base.len()).map_err(|error| error.to_string())?;
                        textures.insert(id, view);
                        base.push(Draw::Texture {
                            id,
                            rect: area,
                            opacity: 1.0,
                            transform: if pass_raster_directly {
                                raster_inv
                            } else {
                                Affine::IDENTITY
                            },
                            static_revision: None,
                        });
                    }
                    draw_idx += 1;
                },
                Draw::Filter(_) | Draw::Backdrop(_) => {
                    deferred.push(&draws[draw_idx]);
                    draw_idx += 1;
                },
                draw => {
                    base.push(if pass_raster_directly {
                        draw.clone()
                    } else {
                        transform_draw(draw.clone(), raster)
                    });
                    draw_idx += 1;
                },
            }
        }
        let expected_texture_transform = if pass_raster_directly {
            raster_inv
        } else {
            Affine::IDENTITY
        };
        let only_identity_textures = base.iter().all(|draw| {
            matches!(
                draw,
                Draw::Texture { opacity, transform, .. }
                    if (*opacity - 1.0).abs() < 1e-6 && *transform == expected_texture_transform
            )
        });
        if only_identity_textures {
            let layers: Vec<CompositeLayer> = base
                .iter()
                .filter_map(|draw| {
                    let Draw::Texture { id, rect, .. } = draw else {
                        return None;
                    };
                    let view = textures.get(id)?.clone();
                    let (w, h) = dimensions(&view);
                    Some(CompositeLayer {
                        view,
                        rect: *rect,
                        extent: [w, h],
                    })
                })
                .collect();
            let [r, g, b, a] = color.components.map(f64::from);
            let clear_color = wgpu::Color {
                r: r * a,
                g: g * a,
                b: b * a,
                a,
            };
            self.compositor.encode_layers(
                &self.device,
                &self.queue,
                commands.encoder(&self.device),
                &layers,
                destination,
                FORMAT,
                clear_color,
            );
        } else {
            self.raster
                .encode_draws(
                    &base,
                    destination,
                    if pass_raster_directly {
                        raster
                    } else {
                        Affine::IDENTITY
                    },
                    (!textures.is_empty()).then_some(&textures),
                    clear,
                    commands.raster(&self.device, &self.queue, self.effects.as_mut()),
                )
                .map_err(|error| error.to_string())?;
        }
        self.used = base_checkpoint;
        self.paint_deferred_draw_refs(&deferred, target, commands)?;
        Ok(())
    }

    fn paint_deferred_draw(
        &mut self,
        draw: &Draw,
        target: PaintTarget<'_>,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        let PaintTarget {
            view: destination,
            raster,
            ..
        } = target;
        match draw {
            Draw::Filter(filter) => {
                if let Some((view, area)) = self.filtered_scene(
                    &filter.scene,
                    filter.region,
                    &filter.chain,
                    target,
                    commands,
                )? {
                    self.composite(
                        destination,
                        &view,
                        area,
                        area,
                        [3.0, filter.opacity, 0.0, 0.0],
                        commands,
                    );
                }
            },
            Draw::Backdrop(bd) => {
                self.backdrop(target, &bd.backdrop, commands)?;
                if !bd.children.draws().is_empty()
                    && let Some(roi) =
                        backdrop_roi::backdrop_children_roi(&bd.children, raster, destination)
                {
                    let full = PixelRect::full(destination);
                    let (bucket_w, bucket_h) = quantize_region_size(roi.size(), full.size());
                    let layer = self.scratch(bucket_w, bucket_h);
                    let shifted =
                        Affine::translate((-f64::from(roi.x), -f64::from(roi.y))) * raster;
                    self.paint(
                        &bd.children,
                        PaintTarget {
                            view: &layer,
                            raster: shifted,
                            allow_retained: false,
                            ..target
                        },
                        peniko::Color::TRANSPARENT,
                        commands,
                    )?;
                    let source_area = Rect::from_origin_size(
                        (f64::from(roi.x), f64::from(roi.y)),
                        (f64::from(bucket_w), f64::from(bucket_h)),
                    );
                    self.composite(
                        destination,
                        &layer,
                        source_area,
                        roi.rect(),
                        [3.0, 1.0, 0.0, 0.0],
                        commands,
                    );
                }
            },
            _ => unreachable!("only effect draws are deferred"),
        }
        Ok(())
    }

    fn filtered_scene(
        &mut self,
        scene: &Scene,
        region: Option<EffectRegion>,
        chain: &EffectChain,
        target: PaintTarget<'_>,
        commands: &mut FrameCommands,
    ) -> Result<Option<(wgpu::TextureView, Rect)>, String> {
        let PaintTarget {
            view: destination,
            raster,
            canvas,
            ..
        } = target;
        let region = region.unwrap_or(EffectRegion {
            origin: [0.0; 2],
            size: canvas,
        });
        let bounds = raster_bounds(region, raster);
        let width = (bounds.width().round() as u32).max(1);
        let height = (bounds.height().round() as u32).max(1);
        let area = Rect::from_origin_size(bounds.origin(), (f64::from(width), f64::from(height)));
        if area.intersect(PixelRect::full(destination).rect()).is_zero_area() {
            return Ok(None);
        }
        // Keep both sub-pixel origins; snapping edges could change the dispatch bucket.
        let result = self.scratch(width, height);
        let checkpoint = self.used;
        let shifted = Affine::translate((-area.x0, -area.y0)) * raster;
        if chain.is_empty() {
            self.paint(
                scene,
                PaintTarget {
                    view: &result,
                    raster: shifted,
                    canvas,
                    allow_retained: false,
                },
                peniko::Color::TRANSPARENT,
                commands,
            )?;
            self.used = checkpoint;
            return Ok(Some((result, area)));
        }
        let (bucket_width, bucket_height) = quantize_region_size(region.size, canvas);
        let scale = raster_scale(raster);
        let seed = self.scratch(
            scaled_extent(bucket_width, scale).max(width),
            scaled_extent(bucket_height, scale).max(height),
        );
        self.paint(
            scene,
            PaintTarget {
                view: &seed,
                raster: shifted,
                canvas,
                allow_retained: false,
            },
            peniko::Color::TRANSPARENT,
            commands,
        )?;
        let filtered =
            self.run_effects(&seed, [area.x0 as f32, area.y0 as f32], chain, raster, commands)?;
        // A later Filter may reuse scratch before the main raster pass consumes this result.
        encode_copy(commands.encoder(&self.device), &filtered, PixelRect::full(&result), &result);
        self.used = checkpoint;
        Ok(Some((result, area)))
    }

    fn backdrop(
        &mut self,
        target: PaintTarget<'_>,
        backdrop: &PendingBackdrop,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        let PaintTarget {
            view: destination,
            raster,
            ..
        } = target;
        let Some(region) = PixelRect::rasterized(backdrop.region, raster, destination) else {
            return Ok(());
        };
        let Some(clip) = PixelRect::rasterized(backdrop.clip, raster, destination) else {
            return Ok(());
        };
        // The rasterized backdrop uses target-pixel buckets. Clear reused seed padding.
        let full = PixelRect::full(destination);
        let (width, height) = quantize_region_size(region.size(), full.size());
        let dispatch = PixelRect {
            width,
            height,
            ..region
        };
        let seed = self.scratch(width, height);
        let encoder = commands.encoder(&self.device);
        if (width, height) != (region.width, region.height) {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Animatix Clear Backdrop Padding"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &seed,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        encode_copy(encoder, destination, region, &seed);
        let filtered = self.run_effects(
            &seed,
            [region.x as f32, region.y as f32],
            &backdrop.chain,
            raster,
            commands,
        )?;
        let settings = [
            3.0,
            backdrop.alpha,
            backdrop.corner_radius * raster_scale(raster),
            0.0,
        ];
        if backdrop.masks.is_empty() {
            self.composite(
                destination,
                &filtered,
                dispatch.rect(),
                clip.rect(),
                settings,
                commands,
            );
        } else if let Some(scissor) = PixelRect::clipped(clip.rect(), destination) {
            self.composite_masked_backdrop(
                target,
                &backdrop.masks,
                &filtered,
                (width, height),
                dispatch.rect(),
                clip.rect(),
                scissor,
                settings,
                commands,
            )?;
        }
        Ok(())
    }

    fn effects_mut(&mut self) -> &mut EffectsGpu {
        self.effects
            .get_or_insert_with(|| EffectsGpu::new(self.device.clone(), self.queue.clone()))
    }

    fn run_effects(
        &mut self,
        seed: &wgpu::TextureView,
        origin: [f32; 2],
        chain: &EffectChain,
        raster: Affine,
        commands: &mut FrameCommands,
    ) -> Result<wgpu::TextureView, String> {
        if chain.is_empty() {
            return Ok(seed.clone());
        }
        let (width, height) = dimensions(seed);
        let shifted = Affine::translate((-f64::from(origin[0]), -f64::from(origin[1]))) * raster;
        let chain = chain.normalized_points(shifted, [width, height]);
        let encoder = commands.effects(&self.device);
        Ok(self
            .effects_mut()
            .encode(
                seed,
                &chain,
                EffectsExtent {
                    width,
                    height,
                    origin,
                },
                raster_scale(raster),
                encoder,
            )?
            .view)
    }

    fn composite(
        &mut self,
        destination: &wgpu::TextureView,
        source: &wgpu::TextureView,
        source_area: Rect,
        clip: Rect,
        settings: [f32; 4],
        commands: &mut FrameCommands,
    ) {
        let params = Parameters {
            clip: [
                clip.x0 as f32,
                clip.y0 as f32,
                clip.x1 as f32,
                clip.y1 as f32,
            ],
            source: [
                source_area.x0 as f32,
                source_area.y0 as f32,
                source_area.width() as f32,
                source_area.height() as f32,
            ],
            settings,
        };
        if settings[0] == 3.0 && source.texture() != destination.texture() {
            let encoder = commands.encoder(&self.device);
            self.compositor.encode_over_in_place(
                &self.device,
                &self.queue,
                encoder,
                source,
                destination,
                FORMAT,
                clip,
                params,
            );
            return;
        }
        let checkpoint = self.used;
        let (width, height) = dimensions(destination);
        let temporary = self.scratch(width, height);
        let encoder = commands.encoder(&self.device);
        self.compositor.encode(
            &self.device,
            &self.queue,
            encoder,
            destination,
            source,
            &temporary,
            FORMAT,
            params,
        );
        encode_copy(encoder, &temporary, PixelRect::full(&temporary), destination);
        self.used = checkpoint;
    }

    fn scratch(&mut self, width: u32, height: u32) -> wgpu::TextureView {
        let index = self.used;
        if let Some(rel) = self.scratch[index..]
            .iter()
            .position(|view| dimensions(view) == (width, height))
        {
            self.scratch.swap(index, index + rel);
            self.used += 1;
            return self.scratch[index].clone();
        }
        let view = target(&self.device, width, height);
        self.counters.transient_gpu_objects += 1;
        if self.scratch.len() >= MAX_SCRATCH_POOL && index < self.scratch.len() {
            self.scratch.pop();
        }
        self.scratch.push(view.clone());
        let last = self.scratch.len() - 1;
        self.scratch.swap(index, last);
        self.used += 1;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PixelRect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl PixelRect {
    fn full(view: &wgpu::TextureView) -> Self {
        let (width, height) = dimensions(view);
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    fn rasterized(region: EffectRegion, raster: Affine, view: &wgpu::TextureView) -> Option<Self> {
        Self::clipped(raster_bounds(region, raster), view)
    }

    fn clipped(rect: Rect, view: &wgpu::TextureView) -> Option<Self> {
        let (width, height) = dimensions(view);
        Self::clipped_extent(rect, width, height)
    }

    fn clipped_extent(rect: Rect, width: u32, height: u32) -> Option<Self> {
        let x = rect.x0.floor().clamp(0.0, f64::from(width)) as u32;
        let y = rect.y0.floor().clamp(0.0, f64::from(height)) as u32;
        let right = rect.x1.ceil().clamp(0.0, f64::from(width)) as u32;
        let bottom = rect.y1.ceil().clamp(0.0, f64::from(height)) as u32;
        (right > x && bottom > y).then(|| Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }

    fn rect(self) -> Rect {
        Rect::new(
            self.x.into(),
            self.y.into(),
            (self.x + self.width).into(),
            (self.y + self.height).into(),
        )
    }

    fn size(self) -> SceneDimensions {
        SceneDimensions {
            width: self.width,
            height: self.height,
        }
    }
}

fn dimensions(view: &wgpu::TextureView) -> (u32, u32) {
    (view.texture().width(), view.texture().height())
}

fn raster_bounds(region: EffectRegion, raster: Affine) -> Rect {
    let [x, y] = region.origin.map(f64::from);
    raster.transform_rect_bbox(Rect::from_origin_size(
        (x, y),
        (f64::from(region.size.width), f64::from(region.size.height)),
    ))
}

fn raster_scale(raster: Affine) -> f32 {
    let [a, b, c, d, ..] = raster.as_coeffs();
    a.hypot(b).max(c.hypot(d)) as f32
}

fn scaled_extent(extent: u32, scale: f32) -> u32 {
    ((extent as f32 * scale).round() as u32).max(1)
}

pub(crate) fn target(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("Animatix Vello GPU frame target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: TARGET_USAGES,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn encode_copy(
    encoder: &mut wgpu::CommandEncoder,
    source: &wgpu::TextureView,
    rect: PixelRect,
    destination: &wgpu::TextureView,
) {
    encoder.copy_texture_to_texture(
        wgpu::TexelCopyTextureInfo {
            origin: wgpu::Origin3d {
                x: rect.x,
                y: rect.y,
                z: 0,
            },
            ..source.texture().as_image_copy()
        },
        destination.texture().as_image_copy(),
        wgpu::Extent3d {
            width: rect.width,
            height: rect.height,
            depth_or_array_layers: 1,
        },
    );
}

fn transform_draw(mut draw: Draw, raster: Affine) -> Draw {
    match &mut draw {
        Draw::Fill { transform, .. }
        | Draw::FillRect { transform, .. }
        | Draw::Stroke { transform, .. }
        | Draw::Push { transform, .. }
        | Draw::BlurredRect { transform, .. }
        | Draw::Spatial { transform, .. }
        | Draw::Texture { transform, .. } => *transform = raster * *transform,
        Draw::StrokeRect(stroke_rect) => stroke_rect.transform = raster * stroke_rect.transform,
        Draw::Glyphs(run) => {
            let run = std::sync::Arc::make_mut(run);
            run.transform = raster * run.transform;
        },
        Draw::Sampled(sampled) => sampled.transform = raster * sampled.transform,
        Draw::Filter(_) | Draw::Backdrop(_) | Draw::Mask(_) | Draw::Pop => {},
    }
    draw
}
