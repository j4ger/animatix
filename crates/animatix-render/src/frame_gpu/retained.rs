//! Reuse stable vector paints around spatial and animated draws. Compare
//! evaluated draws so edits, animation, random seeks and new documents change
//! the key.
use super::*;
use animatix::scene::{DrawBrush, SpatialLayer, StaticSpanHint};
use composite::CompositeLayer;
use kurbo::Shape;
use std::sync::Arc;

const MAX_RETAINED_DRAWS: usize = 1024;
const MAX_RETAINED_ELEMENTS: usize = 32_768;
const MAX_RETAINED_PIXELS: u64 = 4 * 1024 * 1024;

struct PrefixRaster {
    len: usize,
    hint: Option<StaticSpanHint>,
    raster: Affine,
    color: peniko::Color,
    view: wgpu::TextureView,
}

#[derive(Default)]
pub(super) struct RetainedPrefix {
    previous: Vec<Draw>,
    cached: Option<PrefixRaster>,
}

struct HintedPrefix {
    count: usize,
    reuse: Option<wgpu::TextureView>,
    hint: StaticSpanHint,
    direct: bool,
}

struct ResolvedPlain<'a> {
    count: usize,
    prefix: usize,
    reuse: Option<wgpu::TextureView>,
    store_hint: Option<StaticSpanHint>,
    direct: bool,
    suffix: Option<(usize, PixelRect, wgpu::TextureView)>,
    spatial: Option<Vec<SpatialDraw<'a>>>,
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
        (Draw::Glyphs(run_a), Draw::Glyphs(run_b)) => Arc::ptr_eq(run_a, run_b) || run_a == run_b,
        _ => a == b,
    }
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
    for (index, draw) in draws.iter().take(MAX_RETAINED_DRAWS).enumerate() {
        elements += match draw {
            Draw::Fill { path, .. } | Draw::Stroke { path, .. } => path.elements().len(),
            Draw::FillRect { .. } | Draw::StrokeRect(_) => 5,
            Draw::BlurredRect { clip, .. } => clip.elements().len().max(16),
            Draw::Glyphs(run) => run.glyphs.len(),
            Draw::Texture {
                static_revision: Some(_),
                ..
            } => 16,
            Draw::Push { .. } | Draw::Pop => 1,
            Draw::Texture {
                static_revision: None,
                ..
            }
            | Draw::Spatial { .. }
            | Draw::Sampled(_)
            | Draw::Filter(_)
            | Draw::Backdrop(_) => break,
        };
        if elements > MAX_RETAINED_ELEMENTS {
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
            Draw::Fill { .. }
            | Draw::FillRect { .. }
            | Draw::Stroke { .. }
            | Draw::StrokeRect(_)
            | Draw::BlurredRect { .. }
            | Draw::Glyphs(_)
            | Draw::Spatial { .. }
            | Draw::Sampled(_)
            | Draw::Texture { .. }
            | Draw::Filter(_)
            | Draw::Backdrop(_) => {},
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

/// Longest trailing run of vector paints starting at or after `min_start` whose
/// layer stack is balanced and free of backdrop-dependent blend modes.
///
/// A retained suffix is rasterized onto a transparent target and composited
/// over the frame with `SrcOver`, so it may contain balanced `Push`/`Pop`
/// clip or opacity groups using the default `SrcOver` blend mode, but never
/// non-default blend modes that read the underlying backdrop.
fn suffix_candidate_len(draws: &[Draw], min_start: usize) -> usize {
    let limit = draws.len().saturating_sub(min_start).min(MAX_RETAINED_DRAWS);
    let mut elements = 0usize;
    let mut depth = 0usize;
    let mut last_balanced = 0usize;
    for (offset, draw) in draws.iter().rev().take(limit).enumerate() {
        elements += match draw {
            Draw::Fill { path, .. } | Draw::Stroke { path, .. } => path.elements().len(),
            Draw::FillRect { .. } | Draw::StrokeRect(_) => 5,
            Draw::BlurredRect { clip, .. } => clip.elements().len().max(16),
            Draw::Glyphs(run) => run.glyphs.len(),
            Draw::Texture {
                static_revision: Some(_),
                ..
            } => 16,
            Draw::Push { .. } if is_backdrop_blend(draw) => break,
            Draw::Push { .. } | Draw::Pop => 1,
            Draw::Texture {
                static_revision: None,
                ..
            }
            | Draw::Spatial { .. }
            | Draw::Sampled(_)
            | Draw::Filter(_)
            | Draw::Backdrop(_) => break,
        };
        if elements > MAX_RETAINED_ELEMENTS {
            break;
        }
        match draw {
            Draw::Pop => depth += 1,
            Draw::Push { .. } => {
                let Some(next) = depth.checked_sub(1) else {
                    break;
                };
                depth = next;
            },
            Draw::Fill { .. }
            | Draw::FillRect { .. }
            | Draw::Stroke { .. }
            | Draw::StrokeRect(_)
            | Draw::BlurredRect { .. }
            | Draw::Glyphs(_)
            | Draw::Spatial { .. }
            | Draw::Sampled(_)
            | Draw::Texture { .. }
            | Draw::Filter(_)
            | Draw::Backdrop(_) => {},
        }
        if depth == 0 {
            last_balanced = offset + 1;
        }
    }
    last_balanced
}

/// Largest suffix length no greater than `limit` that leaves no open layer.
fn balanced_suffix_len(draws: &[Draw], limit: usize) -> usize {
    let mut depth = 0usize;
    let mut last_balanced = 0usize;
    for (offset, draw) in draws.iter().rev().take(limit).enumerate() {
        match draw {
            Draw::Pop => depth += 1,
            Draw::Push { .. } => {
                let Some(next) = depth.checked_sub(1) else {
                    break;
                };
                depth = next;
            },
            _ => {},
        }
        if depth == 0 {
            last_balanced = offset + 1;
        }
    }
    last_balanced
}

/// Returns `true` when `draws` has balanced `Push`/`Pop` nesting and ends at
/// depth 0, ensuring a following suffix is not enclosed by an open layer.
fn has_balanced_layer_stack(draws: &[Draw]) -> bool {
    let mut depth = 0usize;
    for draw in draws {
        match draw {
            Draw::Push { .. } => depth += 1,
            Draw::Pop => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
            },
            _ => {},
        }
    }
    depth == 0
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
        Draw::BlurredRect { clip, .. } => clip.elements().len().max(16),
        Draw::Glyphs(run) => run.glyphs.len(),
        Draw::Texture {
            static_revision: Some(_),
            ..
        } => 16,
        Draw::Push { .. }
        | Draw::Pop
        | Draw::Texture {
            static_revision: None,
            ..
        }
        | Draw::Spatial { .. }
        | Draw::Sampled(_)
        | Draw::Filter(_)
        | Draw::Backdrop(_) => 0,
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
            Draw::BlurredRect { .. } => true,
            Draw::Glyphs(run) => run.glyphs.len() >= 16,
            Draw::Texture {
                static_revision: Some(_),
                ..
            } => prefix.len() > 1,
            Draw::Stroke { path, .. } => path.elements().len() > 8,
            Draw::Fill { path, .. } => path.elements().len() > 16,
            Draw::FillRect {
                brush: DrawBrush::Solid(_),
                ..
            }
            | Draw::StrokeRect(_)
            | Draw::Push { .. }
            | Draw::Pop
            | Draw::Texture {
                static_revision: None,
                ..
            }
            | Draw::Spatial { .. }
            | Draw::Sampled(_)
            | Draw::Filter(_)
            | Draw::Backdrop(_) => false,
        })
}

fn suffix_has_nontrivial_work(suffix: &[Draw]) -> bool {
    if suffix.is_empty() {
        return false;
    }
    // A tiny foreground of a few flat panels (optionally wrapped in a clip
    // group) is cheaper to encode alongside the moving middle than allocating
    // and compositing an extra retained texture.
    if suffix.len() < 8
        && suffix
            .iter()
            .all(|draw| is_cheap_solid_fill(draw) || matches!(draw, Draw::Push { .. } | Draw::Pop))
    {
        return false;
    }
    let units: usize = suffix.iter().map(draw_work_units).sum();
    suffix.len() >= 8
        || units >= 32
        || suffix.iter().any(|draw| match draw {
            Draw::Fill {
                path,
                brush: DrawBrush::Complex(_),
                ..
            } => path.elements().len() > 16 || suffix.len() > 1,
            Draw::FillRect {
                brush: DrawBrush::Complex(_),
                ..
            } => suffix.len() > 1,
            Draw::BlurredRect { .. } => true,
            Draw::Glyphs(run) => run.glyphs.len() >= 16,
            Draw::Texture {
                static_revision: Some(_),
                ..
            } => suffix.len() > 1,
            Draw::Stroke { path, .. } => path.elements().len() > 8,
            Draw::Fill { path, .. } => path.elements().len() > 16,
            Draw::FillRect {
                brush: DrawBrush::Solid(_),
                ..
            }
            | Draw::StrokeRect(_)
            | Draw::Push { .. }
            | Draw::Pop
            | Draw::Texture {
                static_revision: None,
                ..
            }
            | Draw::Spatial { .. }
            | Draw::Sampled(_)
            | Draw::Filter(_)
            | Draw::Backdrop(_) => false,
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
pub(super) struct RetainedSuffix {
    previous: Vec<Draw>,
    cached: Option<SuffixRaster>,
}

struct SuffixRaster {
    len: usize,
    hint: Option<StaticSpanHint>,
    raster: Affine,
    extent: (u32, u32),
    bounds: PixelRect,
    view: wgpu::TextureView,
}

impl RetainedSuffix {
    fn common(&mut self, candidate: &[Draw]) -> usize {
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

    fn clear(&mut self) {
        self.previous.clear();
        self.cached = None;
    }
}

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
        .take_while(|draw| match draw {
            Draw::Fill { .. }
            | Draw::FillRect { .. }
            | Draw::Stroke { .. }
            | Draw::StrokeRect(_)
            | Draw::BlurredRect { .. }
            | Draw::Glyphs(_)
            | Draw::Texture {
                static_revision: Some(_),
                ..
            } => true,
            Draw::Push { .. }
            | Draw::Pop
            | Draw::Texture {
                static_revision: None,
                ..
            }
            | Draw::Spatial { .. }
            | Draw::Sampled(_)
            | Draw::Filter(_)
            | Draw::Backdrop(_) => false,
        })
        .count();
    let (prefix, spatial) = draws.split_at(prefix);
    // The last opaque fill covers every preceding vector paint.
    let clear = solid_backdrop(prefix.last()?, raster, viewport)?;
    Some((clear, spatial_run(spatial, raster)?))
}

fn suffix_bounds(
    draws: &[Draw],
    raster: Affine,
    destination: &wgpu::TextureView,
) -> Option<PixelRect> {
    let mut bounds: Option<Rect> = None;
    for draw in draws {
        // Fill outlines, blurred-rect clips, and static textures have exact
        // bounds. Let Vello handle stroke, glyph, and clipped-group extents
        // with its original viewport.
        let rect = match draw {
            Draw::Fill {
                path, transform, ..
            } => (raster * *transform).transform_rect_bbox(path.bounding_box()),
            Draw::FillRect {
                rect, transform, ..
            } => (raster * *transform).transform_rect_bbox(*rect),
            Draw::BlurredRect {
                clip, transform, ..
            } => (raster * *transform).transform_rect_bbox(clip.bounding_box()),
            Draw::Texture {
                rect,
                transform,
                static_revision: Some(_),
                ..
            } => (raster * *transform).transform_rect_bbox(*rect),
            Draw::Stroke { .. }
            | Draw::StrokeRect(_)
            | Draw::Push { .. }
            | Draw::Pop
            | Draw::Glyphs(_)
            | Draw::Texture {
                static_revision: None,
                ..
            }
            | Draw::Spatial { .. }
            | Draw::Sampled(_)
            | Draw::Filter(_)
            | Draw::Backdrop(_) => return Some(PixelRect::full(destination)),
        };
        if !rect.is_finite() {
            return None;
        }
        bounds = Some(bounds.map_or(rect, |bounds| bounds.union(rect)));
    }
    PixelRect::clipped(bounds?.inflate(1., 1.), destination)
}

fn first_draw_is_wide(draws: &[Draw], raster: Affine, viewport: Rect) -> bool {
    match draws.first() {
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
    }
}

impl FrameGpu {
    #[allow(clippy::too_many_arguments)]
    fn try_hinted_prefix(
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

    fn rasterize_suffix(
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
    fn retain_suffix(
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
    fn encode_with_suffix(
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
    fn finish_hinted_plan<'a>(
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
    fn resolve_fallback_plan<'a>(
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
#[path = "retained_tests/mod.rs"]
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
            brush: DrawBrush::Solid(peniko::Color::WHITE),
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
