//! Reuse stable vector paints around spatial and animated draws. Compare
//! evaluated draws so edits, animation, random seeks and new documents change
//! the key.
mod classify;
mod filter_prefix;
mod plan;

use super::*;
use animatix::scene::StaticSpanHint;
use classify::*;
use composite::CompositeLayer;

pub(super) use filter_prefix::RetainedFilterPrefix;

const MAX_RETAINED_DRAWS: usize = 1024;
const MAX_RETAINED_ELEMENTS: usize = 32_768;
#[cfg(not(target_arch = "wasm32"))]
pub(super) const MAX_RETAINED_PIXELS: u64 = 9 * 1024 * 1024;
#[cfg(target_arch = "wasm32")]
pub(super) const MAX_RETAINED_PIXELS: u64 = 4 * 1024 * 1024;
struct PrefixRaster {
    pub(super) len: usize,
    pub(super) hint: Option<StaticSpanHint>,
    pub(super) raster: Affine,
    pub(super) color: peniko::Color,
    pub(super) view: wgpu::TextureView,
}

#[derive(Default)]
pub(super) struct RetainedPrefix {
    pub(super) previous: Vec<Draw>,
    cached: Option<PrefixRaster>,
}

struct HintedPrefix {
    pub(super) count: usize,
    pub(super) reuse: Option<wgpu::TextureView>,
    pub(super) hint: StaticSpanHint,
    pub(super) direct: bool,
}

struct ResolvedPlain<'a> {
    pub(super) count: usize,
    pub(super) prefix: usize,
    pub(super) reuse: Option<wgpu::TextureView>,
    pub(super) store_hint: Option<StaticSpanHint>,
    pub(super) direct: bool,
    pub(super) suffix: Option<(usize, PixelRect, wgpu::TextureView)>,
    pub(super) spatial: Option<Vec<SpatialDraw<'a>>>,
}

impl RetainedPrefix {
    pub(super) fn common(&mut self, draws: &[Draw], length: usize) -> usize {
        let common = self
            .previous
            .iter()
            .zip(&draws[..length])
            .take_while(|(a, b)| draw_eq(a, b))
            .count();
        if common != length || self.previous.len() != length {
            self.previous.truncate(common);
            self.previous.extend_from_slice(&draws[common..length]);
        }
        common
    }
}

#[derive(Default)]
pub(super) struct RetainedSuffix {
    pub(super) previous: Vec<Draw>,
    cached: Option<SuffixRaster>,
}

struct SuffixRaster {
    pub(super) len: usize,
    pub(super) hint: Option<StaticSpanHint>,
    pub(super) raster: Affine,
    pub(super) extent: (u32, u32),
    pub(super) bounds: PixelRect,
    pub(super) view: wgpu::TextureView,
}

impl RetainedSuffix {
    pub(super) fn common(&mut self, candidate: &[Draw]) -> usize {
        let common = self
            .previous
            .iter()
            .rev()
            .zip(candidate.iter().rev())
            .take_while(|(a, b)| draw_eq(a, b))
            .count();
        if common != candidate.len() || self.previous.len() != candidate.len() {
            self.previous.clear();
            self.previous.extend_from_slice(candidate);
        }
        common
    }

    pub(super) fn clear(&mut self) {
        self.previous.clear();
        self.cached = None;
    }
}

impl FrameGpu {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_plain(
        &mut self,
        draws: &[Draw],
        flags: SceneFlags,
        prefix_hint: Option<StaticSpanHint>,
        suffix_hint: Option<StaticSpanHint>,
        destination: &wgpu::TextureView,
        raster: Affine,
        color: peniko::Color,
        encoder: &mut wgpu::CommandEncoder,
        surface: Option<(&wgpu::TextureView, wgpu::TextureFormat)>,
    ) -> Result<bool, String> {
        let clear = TargetInit::Clear(ClearSettings::Viewport { color });
        let (w, h) = dimensions(destination);
        let viewport = PixelRect::full(destination).rect();
        let wide = first_draw_is_wide(draws, raster, viewport);
        let fits_retained = u64::from(w) * u64::from(h) <= MAX_RETAINED_PIXELS;
        if !fits_retained
            && flags.contains(SceneFlags::HAS_SPATIAL)
            && let Some((surface, format)) = surface
            && let Some((clear, spatial)) = solid_spatial_run(draws, raster, viewport)
        {
            let layers = self.prepare_spatial_run(&spatial, surface, encoder)?;
            self.compositor.encode_layers(
                &self.device,
                &self.queue,
                encoder,
                &layers,
                surface,
                format,
                clear,
            );
            return Ok(true);
        }
        // Balanced blend layers are safe inside the retained prefix because
        // the whole group is rasterized into the same offscreen texture,
        // starting from the same clear colour as a direct pass.
        let eligible = wide && fits_retained;
        let has_spatial_scene = flags.contains(SceneFlags::HAS_SPATIAL);
        let has_spatial = eligible && has_spatial_scene;
        let hinted = if eligible {
            self.try_hinted_prefix(draws, flags, prefix_hint, has_spatial, raster, color, (w, h))
        } else {
            None
        };
        let ResolvedPlain {
            count,
            prefix,
            reuse,
            store_hint,
            direct,
            suffix,
            spatial,
        } = if let Some(plan) = hinted {
            self.finish_hinted_plan(
                plan,
                draws,
                has_spatial_scene,
                has_spatial,
                suffix_hint,
                destination,
                raster,
            )?
        } else {
            self.resolve_fallback_plan(
                draws,
                eligible,
                has_spatial_scene,
                has_spatial,
                suffix_hint,
                destination,
                raster,
                color,
                (w, h),
            )?
        };
        if count == 0 {
            self.retained.cached = None;
            return self.encode_with_suffix(
                draws,
                flags,
                0,
                suffix,
                destination,
                raster,
                clear,
                encoder,
            );
        }
        let base = if let Some(view) = reuse {
            self.counters.retained_prefix_hit = true;
            view
        } else {
            let view = match self.retained.cached.take() {
                Some(cache) if dimensions(&cache.view) == (w, h) => cache.view,
                _ => {
                    self.counters.transient_gpu_objects += 1;
                    target(&self.device, w, h)
                },
            };
            self.raster
                .render_draws_with_flags(
                    &draws[..count],
                    SceneFlags::from_draws(&draws[..count]),
                    &view,
                    raster,
                    None,
                    clear,
                )
                .map_err(|e| e.to_string())?;
            self.retained.cached = Some(PrefixRaster {
                len: count,
                hint: store_hint,
                raster,
                color,
                view: view.clone(),
            });
            view
        };
        let rest = &draws[count..];
        if let Some(spatial) = spatial
            && count == prefix
        {
            let (target, format) = surface.unwrap_or((destination, FORMAT));
            let layers = self.prepare_spatial_run(&spatial, target, encoder)?;
            self.encode_spatial_run(base, layers, suffix, target, format, encoder);
            return Ok(surface.is_some());
        }
        if direct && let Some((Draw::Spatial { layer, transform }, changing)) = rest.split_last() {
            return self.encode_direct_spatial_tail(
                base,
                changing,
                flags,
                SpatialDraw {
                    layer,
                    placement: raster * *transform,
                },
                destination,
                raster,
                encoder,
                surface,
            );
        }
        encode_copy(encoder, &base, PixelRect::full(&base), destination);
        if !rest.is_empty() {
            return self.encode_with_suffix(
                draws,
                flags,
                count,
                suffix,
                destination,
                raster,
                TargetInit::SrcOver,
                encoder,
            );
        }
        Ok(false)
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_direct_spatial_tail(
        &mut self,
        base: wgpu::TextureView,
        changing: &[Draw],
        flags: SceneFlags,
        draw: SpatialDraw<'_>,
        destination: &wgpu::TextureView,
        raster: Affine,
        encoder: &mut wgpu::CommandEncoder,
        surface: Option<(&wgpu::TextureView, wgpu::TextureFormat)>,
    ) -> Result<bool, String> {
        let (w, h) = dimensions(destination);
        let (target, format) = surface.unwrap_or((destination, FORMAT));
        // Mounted face artwork can submit Vello work. Resolve it before
        // encoding the changing vector paints that use the same renderer.
        let layers = self.prepare_spatial_run(&[draw], target, encoder)?;
        let base = if changing.is_empty() {
            base
        } else {
            let view = self.scratch(w, h);
            encode_copy(encoder, &base, PixelRect::full(&base), &view);
            self.raster
                .encode_draws_with_flags(
                    changing,
                    flags,
                    &view,
                    raster,
                    None,
                    TargetInit::SrcOver,
                    encoder,
                )
                .map_err(|e| e.to_string())?;
            view
        };
        self.encode_spatial_run(base, layers, None, target, format, encoder);
        Ok(surface.is_some())
    }

    fn prepare_spatial_run(
        &mut self,
        spatial: &[SpatialDraw<'_>],
        target: &wgpu::TextureView,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<Vec<CompositeLayer>, String> {
        let mut layers = Vec::with_capacity(spatial.len() + 2);
        for (slot, draw) in spatial.iter().enumerate() {
            let Some(spatial) = self
                .raster
                .spatial_view(draw.layer, draw.placement, target, encoder, slot, true)
                .map_err(|error| error.to_string())?
            else {
                continue;
            };
            layers.push(CompositeLayer {
                view: spatial.view,
                rect: spatial.rect,
                extent: spatial.active_extent,
            });
        }
        Ok(layers)
    }

    fn encode_spatial_run(
        &mut self,
        base: wgpu::TextureView,
        mut layers: Vec<CompositeLayer>,
        suffix: Option<(usize, PixelRect, wgpu::TextureView)>,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let (w, h) = dimensions(&base);
        layers.insert(
            0,
            CompositeLayer {
                rect: PixelRect::full(&base).rect(),
                view: base,
                extent: [w, h],
            },
        );
        if let Some((_, bounds, view)) = suffix {
            layers.push(CompositeLayer {
                view,
                rect: bounds.rect(),
                extent: [bounds.width, bounds.height],
            });
        }
        self.compositor.encode_layers(
            &self.device,
            &self.queue,
            encoder,
            &layers,
            target,
            format,
            wgpu::Color::TRANSPARENT,
        );
    }
}

#[cfg(test)]
#[path = "../retained_tests/mod.rs"]
mod tests;

#[cfg(test)]
mod budget_1024_tests {
    use super::*;

    #[test]
    fn retained_prefix_and_suffix_admit_401_draws_up_to_1024_budget() {
        assert_eq!(MAX_RETAINED_DRAWS, 1024);
        assert_eq!(MAX_RETAINED_ELEMENTS, 32_768);
        let fill = Draw::FillRect {
            rect: Rect::new(0.0, 0.0, 12.0, 12.0),
            rule: peniko::Fill::NonZero,
            transform: Affine::IDENTITY,
            brush: animatix::scene::DrawBrush::Solid(peniko::Color::WHITE),
            brush_transform: None,
        };
        let draws_401 = vec![fill.clone(); 401];
        assert_eq!(prefix_candidate_len(&draws_401), 401);
        assert_eq!(suffix_candidate_len(&draws_401, 1), 400);

        let over_draw_cap = vec![fill; MAX_RETAINED_DRAWS + 32];
        assert_eq!(prefix_candidate_len(&over_draw_cap), MAX_RETAINED_DRAWS);
        assert_eq!(suffix_candidate_len(&over_draw_cap, 1), MAX_RETAINED_DRAWS);
    }
}
