use super::*;
use animatix::scene::StaticSpanHint;

impl FrameGpu {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_hinted_prefix(
        &mut self,
        draws: &[Draw],
        flags: SceneFlags,
        prefix_hint: Option<StaticSpanHint>,
        has_spatial: bool,
        raster: Affine,
        color: peniko::Color,
        extent: (u32, u32),
    ) -> Option<HintedPrefix> {
        let hint = prefix_hint.filter(|h| h.len > 0 && h.len <= draws.len())?;
        let rest_has_backdrop_blend = |split: usize| {
            flags.intersects(SceneFlags::HAS_BACKDROP_BLEND)
                && suffix_has_backdrop_blend(&draws[split..])
        };
        let is_direct = |count: usize| {
            has_spatial
                && count < draws.len()
                && matches!(draws.last(), Some(Draw::Spatial { .. }))
                && draws[count..draws.len() - 1]
                    .iter()
                    .all(|draw| !matches!(draw, Draw::Spatial { .. }))
        };
        if let Some(cache) = &self.retained.cached
            && cache.hint == Some(hint)
            && cache.len <= draws.len()
            && cache.raster == raster
            && cache.color == color
            && dimensions(&cache.view) == extent
            && !rest_has_backdrop_blend(cache.len)
        {
            return Some(HintedPrefix {
                count: cache.len,
                reuse: Some(cache.view.clone()),
                hint,
                direct: is_direct(cache.len),
            });
        }
        let valid_len = prefix_candidate_len(&draws[..hint.len]);
        if valid_len > 0
            && (has_spatial || prefix_has_nontrivial_work(&draws[..valid_len]))
            && !rest_has_backdrop_blend(valid_len)
        {
            self.retained.previous.clear();
            return Some(HintedPrefix {
                count: valid_len,
                reuse: None,
                hint,
                direct: is_direct(valid_len),
            });
        }
        None
    }

    pub(super) fn rasterize_suffix(
        &mut self,
        tail: &[Draw],
        bounds: PixelRect,
        raster: Affine,
        extent: (u32, u32),
        len: usize,
        hint: Option<StaticSpanHint>,
    ) -> Result<wgpu::TextureView, String> {
        let view = match self.suffix.cached.take() {
            Some(cache) if dimensions(&cache.view) == (bounds.width, bounds.height) => cache.view,
            _ => {
                self.counters.transient_gpu_objects += 1;
                target(&self.device, bounds.width, bounds.height)
            },
        };
        let offset = Affine::translate((-f64::from(bounds.x), -f64::from(bounds.y)));
        self.raster
            .render_draws_with_flags(
                tail,
                SceneFlags::from_draws(tail),
                &view,
                offset * raster,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: peniko::Color::TRANSPARENT,
                }),
            )
            .map_err(|error| error.to_string())?;
        self.suffix.cached = Some(SuffixRaster {
            len,
            hint,
            raster,
            extent,
            bounds,
            view: view.clone(),
        });
        Ok(view)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn retain_suffix(
        &mut self,
        draws: &[Draw],
        min_start: usize,
        balanced_prefix_end: usize,
        suffix_hint: Option<StaticSpanHint>,
        destination: &wgpu::TextureView,
        raster: Affine,
    ) -> Result<Option<(usize, PixelRect, wgpu::TextureView)>, String> {
        let extent = dimensions(destination);
        if u64::from(extent.0) * u64::from(extent.1) > MAX_RETAINED_PIXELS {
            self.suffix.clear();
            return Ok(None);
        }
        let min_start = min_start.max(1);
        if let Some(hint) = suffix_hint {
            if let Some(cache) = &self.suffix.cached
                && cache.hint == Some(hint)
                && cache.raster == raster
                && cache.extent == extent
                && cache.len <= draws.len().saturating_sub(min_start)
            {
                let start = draws.len() - cache.len;
                if has_balanced_layer_stack(&draws[balanced_prefix_end..start]) {
                    self.counters.retained_suffix_hit = true;
                    return Ok(Some((start, cache.bounds, cache.view.clone())));
                }
            }
            if hint.len > 0 && hint.len <= draws.len().saturating_sub(min_start) {
                let hint_start = draws.len() - hint.len;
                let valid_len = suffix_candidate_len(&draws[hint_start..], 0);
                if valid_len > 0 {
                    let start = draws.len() - valid_len;
                    let tail = &draws[start..];
                    if start >= min_start
                        && suffix_has_nontrivial_work(tail)
                        && has_balanced_layer_stack(&draws[balanced_prefix_end..start])
                        && let Some(bounds) = suffix_bounds(tail, raster, destination)
                    {
                        self.suffix.previous.clear();
                        let view = self.rasterize_suffix(
                            tail,
                            bounds,
                            raster,
                            extent,
                            valid_len,
                            Some(hint),
                        )?;
                        return Ok(Some((start, bounds, view)));
                    }
                }
            }
        }
        let candidate_len = suffix_candidate_len(draws, min_start);
        if candidate_len == 0 {
            self.suffix.clear();
            return Ok(None);
        }
        let candidate_start = draws.len() - candidate_len;
        let candidate = &draws[candidate_start..];
        if !suffix_has_nontrivial_work(candidate) {
            self.suffix.clear();
            return Ok(None);
        }
        let common = balanced_suffix_len(candidate, self.suffix.common(candidate));
        if let Some(cache) = &self.suffix.cached
            && cache.len <= common
            && cache.raster == raster
            && cache.extent == extent
        {
            let start = draws.len() - cache.len;
            if start >= min_start && has_balanced_layer_stack(&draws[balanced_prefix_end..start]) {
                self.counters.retained_suffix_hit = true;
                return Ok(Some((start, cache.bounds, cache.view.clone())));
            }
        }
        if common == 0 {
            self.suffix.cached = None;
            return Ok(None);
        }
        let start = draws.len() - common;
        let tail = &draws[start..];
        if !suffix_has_nontrivial_work(tail)
            || !has_balanced_layer_stack(&draws[balanced_prefix_end..start])
        {
            self.suffix.cached = None;
            return Ok(None);
        }
        let Some(bounds) = suffix_bounds(tail, raster, destination) else {
            self.suffix.cached = None;
            return Ok(None);
        };
        let view = self.rasterize_suffix(tail, bounds, raster, extent, common, None)?;
        Ok(Some((start, bounds, view)))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_with_suffix(
        &mut self,
        draws: &[Draw],
        flags: SceneFlags,
        start: usize,
        suffix: Option<(usize, PixelRect, wgpu::TextureView)>,
        destination: &wgpu::TextureView,
        raster: Affine,
        init: TargetInit<'_>,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<bool, String> {
        let end = suffix.as_ref().map_or(draws.len(), |(end, ..)| *end);
        if start < end || matches!(init, TargetInit::Clear(_)) {
            let slice = &draws[start..end];
            let slice_flags = if start == 0 && end == draws.len() {
                flags
            } else {
                SceneFlags::from_draws(slice)
            };
            self.raster
                .encode_draws_with_flags(
                    slice,
                    slice_flags,
                    destination,
                    raster,
                    None,
                    init,
                    encoder,
                )
                .map_err(|error| error.to_string())?;
        }
        if let Some((_, bounds, view)) = suffix {
            let layer = CompositeLayer {
                view,
                rect: bounds.rect(),
                extent: [bounds.width, bounds.height],
            };
            self.compositor.encode_layers_over(
                &self.device,
                &self.queue,
                encoder,
                &[layer],
                destination,
                FORMAT,
            );
        }
        Ok(false)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_hinted_plan<'a>(
        &mut self,
        plan: HintedPrefix,
        draws: &'a [Draw],
        has_spatial_scene: bool,
        has_spatial: bool,
        suffix_hint: Option<StaticSpanHint>,
        destination: &wgpu::TextureView,
        raster: Affine,
    ) -> Result<ResolvedPlain<'a>, String> {
        let mut suffix = if has_spatial_scene {
            self.retain_suffix(
                draws,
                plan.count.max(1),
                plan.count,
                suffix_hint,
                destination,
                raster,
            )?
        } else {
            None
        };
        let end = suffix.as_ref().map_or(draws.len(), |(start, ..)| *start);
        let spatial = if has_spatial {
            draws.get(plan.count..end).and_then(|run| spatial_run(run, raster))
        } else {
            None
        };
        if !has_spatial_scene {
            if plan.count >= draws.len() {
                self.suffix.clear();
            } else {
                suffix = self.retain_suffix(
                    draws,
                    plan.count.max(1),
                    plan.count,
                    suffix_hint,
                    destination,
                    raster,
                )?;
            }
        }
        Ok(ResolvedPlain {
            count: plan.count,
            prefix: plan.count,
            reuse: plan.reuse,
            store_hint: Some(plan.hint),
            direct: plan.direct,
            suffix,
            spatial,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_fallback_plan<'a>(
        &mut self,
        draws: &'a [Draw],
        eligible: bool,
        has_spatial_scene: bool,
        has_spatial: bool,
        suffix_hint: Option<StaticSpanHint>,
        destination: &wgpu::TextureView,
        raster: Affine,
        color: peniko::Color,
        extent: (u32, u32),
    ) -> Result<ResolvedPlain<'a>, String> {
        let candidate_len = if eligible {
            prefix_candidate_len(draws)
        } else {
            0
        };
        let common =
            if eligible && (has_spatial || prefix_has_nontrivial_work(&draws[..candidate_len])) {
                let common = self.retained.common(draws, candidate_len);
                balanced_prefix_len(draws, common)
            } else {
                self.retained.previous.clear();
                0
            };
        // Choose the composition route from draw order, even on a cold frame.
        let direct = eligible
            && has_spatial
            && self.retained.previous.len() + 1 == draws.len()
            && matches!(draws.last(), Some(Draw::Spatial { .. }));
        let prefix = self.retained.previous.len();
        // When spatial draws separate prefix and suffix, resolve the suffix
        // before checking whether the middle is a direct spatial run.
        let mut suffix = if has_spatial_scene {
            self.retain_suffix(draws, prefix.max(1), 0, suffix_hint, destination, raster)?
        } else {
            None
        };
        let end = suffix.as_ref().map_or(draws.len(), |(start, ..)| *start);
        let spatial = if eligible && has_spatial {
            draws.get(prefix..end).and_then(|run| spatial_run(run, raster))
        } else {
            None
        };
        // A still-valid background stays cached when the foreground stops
        // moving. Growing the prefix would repaint the whole background for
        // the sake of a few additional draws.
        let reuse = self
            .retained
            .cached
            .as_ref()
            .filter(|cache| {
                cache.len <= common
                    && cache.raster == raster
                    && cache.color == color
                    && dimensions(&cache.view) == extent
            })
            .map(|cache| (cache.len, cache.view.clone()));
        let count = if let Some((count, _)) = &reuse {
            *count
        } else if common == 0 && (direct || spatial.is_some()) {
            prefix
        } else {
            common
        };
        let count = balanced_prefix_len(draws, count);
        let count = if !direct && spatial.is_none() && !prefix_has_nontrivial_work(&draws[..count])
        {
            0
        } else {
            count
        };
        // A suffix blend reads base pixels outside its own isolated layer. The
        // retained path copies the prefix into the destination and finishes
        // with a SrcOver pass, so keep that whole frame in one direct pass.
        let count = if suffix_has_backdrop_blend(&draws[count..]) {
            0
        } else {
            count
        };
        if !has_spatial_scene {
            if count >= draws.len() {
                self.suffix.clear();
            } else {
                suffix = self.retain_suffix(
                    draws,
                    count.max(1),
                    count,
                    suffix_hint,
                    destination,
                    raster,
                )?;
            }
        }
        Ok(ResolvedPlain {
            count,
            prefix,
            reuse: reuse.map(|(_, view)| view),
            store_hint: None,
            direct,
            suffix,
            spatial,
        })
    }
}
