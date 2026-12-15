//! Reuse stable vector paints around spatial draws. Compare evaluated draws
//! so edits, animation, random seeks and new documents change the key.
use super::*;
use animatix::scene::{DrawBrush, SpatialLayer};
use composite::CompositeLayer;
use kurbo::Shape;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct RetainedPrefix {
    previous: Vec<Draw>,
    cached: Option<(usize, Affine, peniko::Color, wgpu::TextureView)>,
}

fn draw_eq(a: &Draw, b: &Draw) -> bool {
    match (a, b) {
        (
            Draw::Fill {
                path: path_a,
                rule: rule_a,
                transform: transform_a,
                brush: brush_a,
                brush_transform: brush_transform_a,
            },
            Draw::Fill {
                path: path_b,
                rule: rule_b,
                transform: transform_b,
                brush: brush_b,
                brush_transform: brush_transform_b,
            },
        ) => {
            rule_a == rule_b
                && transform_a == transform_b
                && brush_a == brush_b
                && brush_transform_a == brush_transform_b
                && (Arc::ptr_eq(path_a, path_b) || path_a == path_b)
        },
        (
            Draw::Stroke {
                path: path_a,
                style: style_a,
                transform: transform_a,
                brush: brush_a,
                brush_transform: brush_transform_a,
            },
            Draw::Stroke {
                path: path_b,
                style: style_b,
                transform: transform_b,
                brush: brush_b,
                brush_transform: brush_transform_b,
            },
        ) => {
            style_a == style_b
                && transform_a == transform_b
                && brush_a == brush_b
                && brush_transform_a == brush_transform_b
                && (Arc::ptr_eq(path_a, path_b) || path_a == path_b)
        },
        (
            Draw::Push {
                clip: clip_a,
                fill: fill_a,
                transform: transform_a,
                blend: blend_a,
                alpha: alpha_a,
            },
            Draw::Push {
                clip: clip_b,
                fill: fill_b,
                transform: transform_b,
                blend: blend_b,
                alpha: alpha_b,
            },
        ) => {
            fill_a == fill_b
                && transform_a == transform_b
                && blend_a == blend_b
                && alpha_a == alpha_b
                && (Arc::ptr_eq(clip_a, clip_b) || clip_a == clip_b)
        },
        (
            Draw::BlurredRect {
                clip: clip_a,
                transform: transform_a,
                rect: rect_a,
                color: color_a,
                corner: corner_a,
                std_dev: std_dev_a,
            },
            Draw::BlurredRect {
                clip: clip_b,
                transform: transform_b,
                rect: rect_b,
                color: color_b,
                corner: corner_b,
                std_dev: std_dev_b,
            },
        ) => {
            transform_a == transform_b
                && rect_a == rect_b
                && color_a == color_b
                && corner_a == corner_b
                && std_dev_a == std_dev_b
                && (Arc::ptr_eq(clip_a, clip_b) || clip_a == clip_b)
        },
        _ => a == b,
    }
}

fn draws_eq(a: &[Draw], b: &[Draw]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| draw_eq(x, y))
}

/// Longest leading run of vector paints whose layer stack is balanced.
///
/// A retained prefix may contain `Push`/`Pop` groups, including blend layers,
/// because the whole prefix is rasterized into one offscreen texture. It must
/// never end inside a group: the suffix is encoded separately with `SrcOver`,
/// which cannot pop a layer opened by the retained prefix.
fn prefix_candidate_len(draws: &[Draw]) -> usize {
    let mut elements = 0usize;
    let mut depth = 0usize;
    let mut last_balanced = 0usize;
    for (index, draw) in draws.iter().take(256).enumerate() {
        elements += match draw {
            Draw::Fill { path, .. } | Draw::Stroke { path, .. } => path.elements().len(),
            Draw::FillRect { .. } | Draw::StrokeRect(_) => 5,
            Draw::Glyphs(run) => run.glyphs.len(),
            Draw::Push { .. } | Draw::Pop => 1,
            _ => break,
        };
        if elements > 16_384 {
            break;
        }
        match draw {
            Draw::Push { .. } => depth += 1,
            Draw::Pop => {
                let Some(next) = depth.checked_sub(1) else {
                    break;
                };
                depth = next;
            },
            _ => {},
        }
        if depth == 0 {
            last_balanced = index + 1;
        }
    }
    last_balanced
}

/// Largest prefix length no greater than `limit` that leaves no open layer.
fn balanced_prefix_len(draws: &[Draw], limit: usize) -> usize {
    let mut depth = 0usize;
    let mut last_balanced = 0usize;
    for (index, draw) in draws.iter().take(limit).enumerate() {
        match draw {
            Draw::Push { .. } => depth += 1,
            Draw::Pop => depth = depth.saturating_sub(1),
            _ => {},
        }
        if depth == 0 {
            last_balanced = index + 1;
        }
    }
    last_balanced
}

fn is_cheap_solid_fill(draw: &Draw) -> bool {
    matches!(
        draw,
        Draw::FillRect {
            brush: DrawBrush::Solid(_),
            ..
        }
    ) || matches!(
        draw,
        Draw::Fill {
            path,
            brush: DrawBrush::Solid(_),
            ..
        } if path.elements().len() <= 16
    )
}

fn draw_work_units(draw: &Draw) -> usize {
    match draw {
        Draw::Fill { path, .. } | Draw::Stroke { path, .. } => path.elements().len(),
        Draw::FillRect { .. } | Draw::StrokeRect(_) => 5,
        Draw::Glyphs(run) => run.glyphs.len(),
        _ => 0,
    }
}

fn is_backdrop_blend(draw: &Draw) -> bool {
    matches!(
        draw,
        Draw::Push {
            blend: Some(mode),
            ..
        } if *mode != peniko::BlendMode::default()
    )
}

fn suffix_has_backdrop_blend(suffix: &[Draw]) -> bool {
    suffix.iter().any(is_backdrop_blend)
}

fn prefix_has_nontrivial_work(prefix: &[Draw]) -> bool {
    if prefix.is_empty() {
        return false;
    }
    // A balanced blend layer reads the backdrop inside the retained prefix and
    // is exactly the work worth caching (StageFloor's screen-blended glows).
    if prefix.iter().any(is_backdrop_blend) {
        return true;
    }
    // Single-draw or small solid-fill prefixes (e.g. a background rect or a
    // few flat panels) are faster to clear and draw in one pass than copying
    // an offscreen texture and reloading the target with SrcOver.
    if prefix.len() <= 8 && prefix.iter().all(is_cheap_solid_fill) {
        return false;
    }
    let units: usize = prefix.iter().map(draw_work_units).sum();
    prefix.len() > 8
        || units >= 32
        || prefix.iter().any(|draw| match draw {
            Draw::Fill {
                path,
                brush: DrawBrush::Complex(_),
                ..
            } => path.elements().len() > 16 || prefix.len() > 1,
            Draw::FillRect {
                brush: DrawBrush::Complex(_),
                ..
            } => prefix.len() > 1,
            Draw::Glyphs(run) => run.glyphs.len() >= 16,
            Draw::Stroke { path, .. } => path.elements().len() > 8,
            Draw::Fill { path, .. } => path.elements().len() > 16,
            _ => false,
        })
}

impl RetainedPrefix {
    fn common(&mut self, draws: &[Draw], length: usize) -> usize {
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
pub(super) struct RetainedForeground {
    previous: Vec<Draw>,
    cached: Option<ForegroundRaster>,
}

struct ForegroundRaster {
    raster: Affine,
    extent: (u32, u32),
    bounds: PixelRect,
    view: wgpu::TextureView,
}

const MAX_RETAINED_PIXELS: u64 = 4 * 1024 * 1024;

struct SpatialDraw<'a> {
    layer: &'a Arc<SpatialLayer>,
    placement: Affine,
}

fn spatial_run(draws: &[Draw], raster: Affine) -> Option<Vec<SpatialDraw<'_>>> {
    // Keep the run within the renderer's reusable spatial attachments.
    if !(1..=4).contains(&draws.len()) {
        return None;
    }
    draws
        .iter()
        .map(|draw| {
            let Draw::Spatial { layer, transform } = draw else {
                return None;
            };
            Some(SpatialDraw {
                layer,
                placement: raster * *transform,
            })
        })
        .collect()
}

fn solid_backdrop(draw: &Draw, raster: Affine, viewport: Rect) -> Option<wgpu::Color> {
    let (rect, path_check, transform, color) = match draw {
        Draw::FillRect {
            rect,
            transform,
            brush: DrawBrush::Solid(color),
            ..
        } => (*rect, None, *transform, color),
        Draw::Fill {
            path,
            transform,
            brush: DrawBrush::Solid(color),
            ..
        } => (path.bounding_box(), Some(path), *transform, color),
        _ => return None,
    };
    let [r, g, b, a] = color.components.map(f64::from);
    let placement = raster * transform;
    let [_, xy, yx, ..] = placement.as_coeffs();
    if a != 1.
        || ![r, g, b].iter().all(|channel| (0. ..=1.).contains(channel))
        || !placement.is_finite()
        || xy != 0.
        || yx != 0.
    {
        return None;
    }
    let bounds = placement.transform_rect_bbox(rect);
    let covers_rect =
        path_check.is_none_or(|path| path.elements().iter().copied().eq(rect.path_elements(0.)));
    (bounds.intersect(viewport) == viewport && covers_rect).then_some(wgpu::Color { r, g, b, a })
}

fn solid_spatial_run<'a>(
    draws: &'a [Draw],
    raster: Affine,
    viewport: Rect,
) -> Option<(wgpu::Color, Vec<SpatialDraw<'a>>)> {
    let prefix = draws
        .iter()
        .take_while(|draw| {
            matches!(
                draw,
                Draw::Fill { .. }
                    | Draw::FillRect { .. }
                    | Draw::Stroke { .. }
                    | Draw::StrokeRect(_)
                    | Draw::Glyphs { .. }
            )
        })
        .count();
    let (prefix, spatial) = draws.split_at(prefix);
    // The last opaque fill covers every preceding vector paint.
    let clear = solid_backdrop(prefix.last()?, raster, viewport)?;
    Some((clear, spatial_run(spatial, raster)?))
}

fn foreground_start(draws: &[Draw], extent: (u32, u32)) -> Option<usize> {
    if u64::from(extent.0) * u64::from(extent.1) > MAX_RETAINED_PIXELS {
        return None;
    }
    let mut elements = 0;
    let mut count = 0;
    for draw in draws.iter().rev() {
        elements += match draw {
            Draw::Fill { path, .. } | Draw::Stroke { path, .. } => path.elements().len(),
            Draw::FillRect { .. } | Draw::StrokeRect(_) => 5,
            Draw::Glyphs(run) => run.glyphs.len(),
            _ => break,
        };
        count += 1;
        if elements > 8192 || count > 256 {
            return None;
        }
    }
    let start = draws.len() - count;
    // A tiny foreground is cheaper to encode alongside the moving content.
    (count >= 8
        && draws[..start].iter().any(|draw| matches!(draw, Draw::Spatial { .. }))
        && !draws[..start].iter().any(|draw| matches!(draw, Draw::Texture { .. })))
    .then_some(start)
}

fn foreground_bounds(
    draws: &[Draw],
    raster: Affine,
    destination: &wgpu::TextureView,
) -> Option<PixelRect> {
    let mut bounds: Option<Rect> = None;
    for draw in draws {
        // Fill outlines have exact path bounds. Let Vello handle stroke and
        // glyph extents with its original viewport when caching those runs.
        let rect = match draw {
            Draw::Fill {
                path, transform, ..
            } => (raster * *transform).transform_rect_bbox(path.bounding_box()),
            Draw::FillRect {
                rect, transform, ..
            } => (raster * *transform).transform_rect_bbox(*rect),
            _ => return Some(PixelRect::full(destination)),
        };
        if !rect.is_finite() {
            return None;
        }
        bounds = Some(bounds.map_or(rect, |bounds| bounds.union(rect)));
    }
    PixelRect::clipped(bounds?.inflate(1., 1.), destination)
}

impl FrameGpu {
    fn retain_foreground(
        &mut self,
        draws: &[Draw],
        flags: SceneFlags,
        destination: &wgpu::TextureView,
        raster: Affine,
    ) -> Result<Option<(usize, PixelRect, wgpu::TextureView)>, String> {
        if !flags.contains(SceneFlags::HAS_SPATIAL) {
            self.foreground = Default::default();
            return Ok(None);
        }
        let extent = dimensions(destination);
        let Some(start) = foreground_start(draws, extent).filter(|_| raster.inverse().is_finite())
        else {
            self.foreground = Default::default();
            return Ok(None);
        };
        let tail = &draws[start..];
        if !draws_eq(&self.foreground.previous, tail) {
            self.foreground.previous.clear();
            self.foreground.previous.extend_from_slice(tail);
            self.foreground.cached = None;
            return Ok(None);
        }
        if let Some(cache) = &self.foreground.cached
            && cache.raster == raster
            && cache.extent == extent
        {
            return Ok(Some((start, cache.bounds, cache.view.clone())));
        }
        let Some(bounds) = foreground_bounds(tail, raster, destination) else {
            self.foreground.cached = None;
            return Ok(None);
        };
        let view = match self.foreground.cached.take() {
            Some(cache) if dimensions(&cache.view) == (bounds.width, bounds.height) => cache.view,
            _ => target(&self.device, bounds.width, bounds.height),
        };
        let offset = Affine::translate((-f64::from(bounds.x), -f64::from(bounds.y)));
        self.raster
            .render_draws_with_flags(
                tail,
                SceneFlags::EMPTY,
                &view,
                offset * raster,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: peniko::Color::TRANSPARENT,
                }),
            )
            .map_err(|error| error.to_string())?;
        self.foreground.cached = Some(ForegroundRaster {
            raster,
            extent,
            bounds,
            view: view.clone(),
        });
        Ok(Some((start, bounds, view)))
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_with_foreground(
        &mut self,
        draws: &[Draw],
        flags: SceneFlags,
        start: usize,
        foreground: Option<(usize, PixelRect, wgpu::TextureView)>,
        destination: &wgpu::TextureView,
        raster: Affine,
        init: TargetInit<'_>,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<bool, String> {
        let result = if let Some((end, bounds, view)) = foreground {
            const FOREGROUND: u64 = u64::MAX >> 1;
            let mut resolved = draws[start..end].to_vec();
            resolved.push(Draw::Texture {
                id: FOREGROUND,
                rect: bounds.rect(),
                opacity: 1.,
                transform: raster.inverse(),
            });
            let textures = ExternalTextures::from([(FOREGROUND, view)]);
            self.raster.encode_draws_with_flags(
                &resolved,
                flags.union(SceneFlags::HAS_TEXTURE),
                destination,
                raster,
                Some(&textures),
                init,
                encoder,
            )
        } else {
            self.raster.encode_draws_with_flags(
                &draws[start..],
                flags,
                destination,
                raster,
                None,
                init,
                encoder,
            )
        };
        result.map(|_| false).map_err(|error| error.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_plain(
        &mut self,
        draws: &[Draw],
        flags: SceneFlags,
        destination: &wgpu::TextureView,
        raster: Affine,
        color: peniko::Color,
        encoder: &mut wgpu::CommandEncoder,
        surface: Option<(&wgpu::TextureView, wgpu::TextureFormat)>,
    ) -> Result<bool, String> {
        let clear = TargetInit::Clear(ClearSettings::Viewport { color });
        let (w, h) = dimensions(destination);
        // Small vector foregrounds alone seldom justify a full-size texture.
        let viewport = PixelRect::full(destination).rect();
        let wide = match draws.first() {
            Some(Draw::FillRect {
                rect, transform, ..
            }) => {
                let bounds = (raster * *transform).transform_rect_bbox(*rect);
                bounds.intersect(viewport).area() >= viewport.area() * 0.25
            },
            Some(Draw::Fill {
                path, transform, ..
            }) => {
                let bounds = (raster * *transform).transform_rect_bbox(path.bounding_box());
                bounds.intersect(viewport).area() >= viewport.area() * 0.25
            },
            _ => false,
        };
        let fits_retained = u64::from(w) * u64::from(h) <= MAX_RETAINED_PIXELS;
        if !fits_retained
            && flags.contains(SceneFlags::HAS_SPATIAL)
            && let Some((surface, format)) = surface
            && let Some((clear, spatial)) = solid_spatial_run(draws, raster, viewport)
        {
            let layers = self.prepare_spatial_run(&spatial, surface, encoder)?;
            self.compositor
                .encode_layers(&self.device, encoder, &layers, surface, format, clear);
            return Ok(true);
        }
        // Balanced blend layers are safe inside the retained prefix because
        // the whole group is rasterized into the same offscreen texture,
        // starting from the same clear colour as a direct pass.
        let eligible = wide && fits_retained;
        let candidate_len = if eligible {
            prefix_candidate_len(draws)
        } else {
            0
        };
        let has_spatial = eligible && flags.contains(SceneFlags::HAS_SPATIAL);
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
        let foreground = self.retain_foreground(draws, flags, destination, raster)?;
        let prefix = self.retained.previous.len();
        let end = foreground.as_ref().map_or(draws.len(), |(start, ..)| *start);
        let spatial = if eligible && has_spatial {
            draws.get(prefix..end).and_then(|run| spatial_run(run, raster))
        } else {
            None
        };
        // A still-valid background stays cached when the foreground stops
        // moving. Growing the prefix would repaint the whole background for
        // the sake of a few additional draws.
        let reuse = self.retained.cached.as_ref().filter(|(count, transform, clear, view)| {
            *count <= common
                && *transform == raster
                && *clear == color
                && dimensions(view) == (w, h)
        });
        let count = if let Some((count, ..)) = reuse {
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
        if count == 0 {
            self.retained.cached = None;
            return self.encode_with_foreground(
                draws,
                flags,
                0,
                foreground,
                destination,
                raster,
                clear,
                encoder,
            );
        }
        let base = if let Some((_, _, _, view)) = reuse {
            view.clone()
        } else {
            let view = match self.retained.cached.take() {
                Some((_, _, _, view)) if dimensions(&view) == (w, h) => view,
                _ => target(&self.device, w, h),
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
            self.retained.cached = Some((count, raster, color, view.clone()));
            view
        };
        let suffix = &draws[count..];
        if let Some(spatial) = spatial
            && count == prefix
        {
            let (target, format) = surface.unwrap_or((destination, FORMAT));
            let layers = self.prepare_spatial_run(&spatial, target, encoder)?;
            self.encode_spatial_run(base, layers, foreground, target, format, encoder);
            return Ok(surface.is_some());
        }
        if direct && let Some((Draw::Spatial { layer, transform }, changing)) = suffix.split_last()
        {
            let (target, format) = surface.unwrap_or((destination, FORMAT));
            let draw = SpatialDraw {
                layer,
                placement: raster * *transform,
            };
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
            return Ok(surface.is_some());
        }
        encode_copy(encoder, &base, PixelRect::full(&base), destination);
        if !suffix.is_empty() {
            return self.encode_with_foreground(
                draws,
                flags,
                count,
                foreground,
                destination,
                raster,
                TargetInit::SrcOver,
                encoder,
            );
        }
        Ok(false)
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
        foreground: Option<(usize, PixelRect, wgpu::TextureView)>,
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
        if let Some((_, bounds, view)) = foreground {
            layers.push(CompositeLayer {
                view,
                rect: bounds.rect(),
                extent: [bounds.width, bounds.height],
            });
        }
        self.compositor.encode_layers(
            &self.device,
            encoder,
            &layers,
            target,
            format,
            wgpu::Color::TRANSPARENT,
        );
    }
}

#[cfg(test)]
#[path = "retained_tests.rs"]
mod tests;
