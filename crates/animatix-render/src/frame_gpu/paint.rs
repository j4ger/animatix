//! Scene painting, effect-chain execution, backdrop filters, and layer compositing.

use animatix::scene::{CompositePlacement, Draw, Scene, SceneFlags};
use animatix::timeline::effects::{EffectChain, EffectRegion, PendingBackdrop};
use kurbo::{Affine, Rect};
use vello_gpu::{ClearSettings, TargetInit};

use super::composite::{CompositeLayer, Parameters};
use super::geometry::{
    PixelRect, dimensions, encode_copy, raster_bounds, raster_scale, scaled_extent, transform_draw,
};
use super::{FORMAT, FrameCommands, FrameGpu, PaintTarget};
use crate::effects_gpu::EffectsExtent;
use crate::filter_region::quantize_region_size;
use crate::raster_gpu::ExternalTextures;

impl FrameGpu {
    pub(super) fn paint(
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
            draws
                .iter()
                .position(|draw| matches!(draw, Draw::Filter(_) | Draw::Backdrop(_)))
        } else {
            None
        };
        let Some(first_effect) = first_effect else {
            let encoder = commands.raster(&self.device, &self.queue);
            return self
                .encode_plain(draws, flags, destination, raster, color, encoder, None)
                .map(|_| ());
        };
        let trailing_deferred_only = draws[first_effect..].iter().all(|draw| {
            matches!(draw, Draw::Filter(filter) if filter.placement != CompositePlacement::Inline)
                || matches!(draw, Draw::Backdrop(_))
        });

        let base_checkpoint = self.used;
        if trailing_deferred_only {
            self.raster
                .encode_draws_with_flags(
                    &draws[..first_effect],
                    flags,
                    destination,
                    raster,
                    None,
                    clear,
                    commands.raster(&self.device, &self.queue),
                )
                .map_err(|error| error.to_string())?;
            self.used = base_checkpoint;
            let deferred_checkpoint = self.used;
            for draw in &draws[first_effect..] {
                self.paint_deferred_draw(draw, target, commands)?;
                self.used = deferred_checkpoint;
            }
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
        });
        let pass_raster_directly = raster_is_identity || !has_inline || raster_inv.is_finite();
        let mut base = Vec::with_capacity(draws.len());
        let mut textures = ExternalTextures::new();
        let mut deferred = Vec::new();
        for draw in draws {
            match draw {
                Draw::Filter(filter) if filter.placement == CompositePlacement::Inline => {
                    let Some((view, area)) = self.filtered_scene(
                        &filter.scene,
                        filter.region,
                        &filter.chain,
                        target,
                        commands,
                    )?
                    else {
                        continue;
                    };
                    let id = u64::try_from(base.len()).map_err(|error| error.to_string())?;
                    textures.insert(id, view);
                    base.push(Draw::Texture {
                        id,
                        rect: area,
                        opacity: filter.opacity,
                        transform: if pass_raster_directly {
                            raster_inv
                        } else {
                            Affine::IDENTITY
                        },
                    });
                },
                Draw::Filter(_) | Draw::Backdrop(_) => deferred.push(draw),
                draw => base.push(if pass_raster_directly {
                    draw.clone()
                } else {
                    transform_draw(draw.clone(), raster)
                }),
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
                    commands.raster(&self.device, &self.queue),
                )
                .map_err(|error| error.to_string())?;
        }
        self.used = base_checkpoint;
        let deferred_checkpoint = self.used;
        for draw in deferred {
            self.paint_deferred_draw(draw, target, commands)?;
            self.used = deferred_checkpoint;
        }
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
                self.backdrop(destination, &bd.backdrop, raster, commands)?;
                if !bd.children.draws().is_empty() {
                    let area = PixelRect::full(destination);
                    let layer = self.scratch(area.width, area.height);
                    self.paint(
                        &bd.children,
                        PaintTarget {
                            view: &layer,
                            ..target
                        },
                        peniko::Color::TRANSPARENT,
                        commands,
                    )?;
                    self.composite(
                        destination,
                        &layer,
                        area.rect(),
                        area.rect(),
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
        destination: &wgpu::TextureView,
        backdrop: &PendingBackdrop,
        raster: Affine,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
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
        self.composite(
            destination,
            &filtered,
            dispatch.rect(),
            clip.rect(),
            [
                3.0,
                backdrop.alpha,
                backdrop.corner_radius * raster_scale(raster),
                0.0,
            ],
            commands,
        );
        Ok(())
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
        Ok(self
            .effects
            .encode(
                seed,
                &chain,
                EffectsExtent {
                    width,
                    height,
                    origin,
                },
                raster_scale(raster),
                commands.effects(&self.device, &self.queue),
            )?
            .view)
    }

    pub(super) fn composite(
        &mut self,
        destination: &wgpu::TextureView,
        source: &wgpu::TextureView,
        source_area: Rect,
        clip: Rect,
        settings: [f32; 4],
        commands: &mut FrameCommands,
    ) {
        let checkpoint = self.used;
        let (width, height) = dimensions(destination);
        let temporary = self.scratch(width, height);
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
        let encoder = commands.encoder(&self.device);
        self.compositor.encode(
            &self.device,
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
}
