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

fn prefix_candidate_len(draws: &[Draw]) -> usize {
    let mut elements = 0;
    draws
        .iter()
        .take(64)
        .take_while(|d| {
            elements += match d {
                Draw::Fill { path, .. } | Draw::Stroke { path, .. } => path.elements().len(),
                Draw::Glyphs(run) => run.glyphs.len(),
                _ => return false,
            };
            elements <= 8192
        })
        .count()
}

fn is_cheap_solid_fill(draw: &Draw) -> bool {
    matches!(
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
        Draw::Glyphs(run) => run.glyphs.len(),
        _ => 0,
    }
}

fn prefix_has_nontrivial_work(prefix: &[Draw]) -> bool {
    if prefix.is_empty() {
        return false;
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
    let Draw::Fill {
        path,
        transform,
        brush: DrawBrush::Solid(color),
        ..
    } = draw
    else {
        return None;
    };
    let [r, g, b, a] = color.components.map(f64::from);
    let placement = raster * *transform;
    let [_, xy, yx, ..] = placement.as_coeffs();
    if a != 1.
        || ![r, g, b].iter().all(|channel| (0. ..=1.).contains(channel))
        || !placement.is_finite()
        || xy != 0.
        || yx != 0.
    {
        return None;
    }
    let rect = path.bounding_box();
    let bounds = placement.transform_rect_bbox(rect);
    (bounds.intersect(viewport) == viewport
        && path.elements().iter().copied().eq(rect.path_elements(0.)))
    .then_some(wgpu::Color { r, g, b, a })
}

fn solid_spatial_run<'a>(
    draws: &'a [Draw],
    raster: Affine,
    viewport: Rect,
) -> Option<(wgpu::Color, Vec<SpatialDraw<'a>>)> {
    let prefix = draws
        .iter()
        .take_while(|draw| {
            matches!(draw, Draw::Fill { .. } | Draw::Stroke { .. } | Draw::Glyphs { .. })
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
        let Draw::Fill {
            path, transform, ..
        } = draw
        else {
            return Some(PixelRect::full(destination));
        };
        let rect = (raster * *transform).transform_rect_bbox(path.bounding_box());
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
        destination: &wgpu::TextureView,
        raster: Affine,
    ) -> Result<Option<(usize, PixelRect, wgpu::TextureView)>, String> {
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
        let view = target(&self.device, bounds.width, bounds.height);
        let offset = Affine::translate((-f64::from(bounds.x), -f64::from(bounds.y)));
        self.raster
            .render_draws(
                tail,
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

    fn encode_with_foreground(
        &mut self,
        draws: &[Draw],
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
            self.raster
                .encode_draws(&resolved, destination, raster, Some(&textures), init, encoder)
        } else {
            self.raster
                .encode_draws(&draws[start..], destination, raster, None, init, encoder)
        };
        result.map(|_| false).map_err(|error| error.to_string())
    }

    pub(super) fn encode_plain(
        &mut self,
        draws: &[Draw],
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
        let wide = if let Some(Draw::Fill {
            path, transform, ..
        }) = draws.first()
        {
            let bounds = (raster * *transform).transform_rect_bbox(path.bounding_box());
            bounds.intersect(viewport).area() >= viewport.area() * 0.25
        } else {
            false
        };
        let fits_retained = u64::from(w) * u64::from(h) <= MAX_RETAINED_PIXELS;
        if !fits_retained
            && let Some((surface, format)) = surface
            && let Some((clear, spatial)) = solid_spatial_run(draws, raster, viewport)
        {
            let layers = self.prepare_spatial_run(&spatial, surface, encoder)?;
            self.compositor
                .encode_layers(&self.device, encoder, &layers, surface, format, clear);
            return Ok(true);
        }
        let needs_backdrop = |draw: &Draw| matches!(draw,Draw::Push{blend:Some(mode),..} if *mode!=peniko::BlendMode::default());
        let eligible = wide && fits_retained && !draws.iter().any(needs_backdrop);
        let candidate_len = if eligible {
            prefix_candidate_len(draws)
        } else {
            0
        };
        let has_spatial = eligible && draws.iter().any(|draw| matches!(draw, Draw::Spatial { .. }));
        let common =
            if eligible && (has_spatial || prefix_has_nontrivial_work(&draws[..candidate_len])) {
                self.retained.common(draws, candidate_len)
            } else {
                self.retained.previous.clear();
                0
            };
        // Choose the composition route from draw order, even on a cold frame.
        let direct = eligible
            && self.retained.previous.len() + 1 == draws.len()
            && matches!(draws.last(), Some(Draw::Spatial { .. }));
        let foreground = self.retain_foreground(draws, destination, raster)?;
        let prefix = self.retained.previous.len();
        let end = foreground.as_ref().map_or(draws.len(), |(start, ..)| *start);
        let spatial = if eligible {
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
        let count = if !direct && spatial.is_none() && !prefix_has_nontrivial_work(&draws[..count])
        {
            0
        } else {
            count
        };
        if count == 0 {
            self.retained.cached = None;
            return self.encode_with_foreground(
                draws,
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
            self.retained.cached = None;
            let view = target(&self.device, w, h);
            self.raster
                .render_draws(&draws[..count], &view, raster, None, clear)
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
                    .encode_draws(changing, &view, raster, None, TargetInit::SrcOver, encoder)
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
mod tests {
    use super::*;
    use animatix::scene::{Draw, DrawBrush, Scene, SpatialLayer, SpatialPatch, SpatialShape};
    use kurbo::{BezPath, Rect, Shape, Stroke};
    use peniko::{Color, Fill};
    use std::sync::Arc;

    fn solid_rect_draw(rect: Rect, color: Color) -> Draw {
        Draw::Fill {
            path: Arc::new(rect.to_path(0.1)),
            rule: Fill::NonZero,
            transform: Affine::IDENTITY,
            brush: DrawBrush::Solid(color),
            brush_transform: None,
        }
    }

    fn complex_path_draw(segments: usize, color: Color) -> Draw {
        let mut path = BezPath::new();
        path.move_to((8.0, 8.0));
        for i in 1..=segments {
            let x = 8.0 + (i as f64) * 4.0;
            let y = if i % 2 == 0 { 12.0 } else { 28.0 };
            path.line_to((x, y));
        }
        path.close_path();
        Draw::Fill {
            path: Arc::new(path),
            rule: Fill::NonZero,
            transform: Affine::IDENTITY,
            brush: DrawBrush::Solid(color),
            brush_transform: None,
        }
    }

    fn spatial_quad_draw() -> Draw {
        let layer = SpatialLayer {
            bounds: Rect::new(32.0, 16.0, 96.0, 80.0),
            size: [64, 64],
            quality: 1.0,
            inverse_distance: 0.0,
            patches: vec![SpatialPatch {
                corners: [
                    [32.0, 16.0, 0.0],
                    [96.0, 16.0, 0.0],
                    [32.0, 80.0, 0.0],
                    [96.0, 80.0, 0.0],
                ],
                color: [1.0, 0.0, 0.0, 1.0],
                shape: SpatialShape::Face,
                section_planes: Vec::new(),
                clip_positions: [
                    [32.0, 16.0, 0.0],
                    [96.0, 16.0, 0.0],
                    [32.0, 80.0, 0.0],
                    [96.0, 80.0, 0.0],
                ],
                artwork: None,
                translucent: None,
            }],
        };
        Draw::Spatial {
            layer: Arc::new(layer),
            transform: Affine::IDENTITY,
        }
    }

    fn readback_view(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
    ) -> Vec<u8> {
        let texture = view.texture();
        let (width, height) = (texture.width(), texture.height());
        let unpadded = width * 4;
        let padded = unpadded.next_multiple_of(256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("retained test readback"),
            size: u64::from(padded * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .expect("poll");
        rx.recv().unwrap().expect("map");
        let mapped = slice.get_mapped_range().unwrap();
        let mut out = Vec::with_capacity((unpadded * height) as usize);
        for row in 0..height as usize {
            let start = row * padded as usize;
            out.extend_from_slice(&mapped[start..start + unpadded as usize]);
        }
        drop(mapped);
        buffer.unmap();
        out
    }

    #[test]
    fn draw_eq_uses_arc_ptr_shortcut_for_fill_stroke_and_push() {
        let shared_path = Arc::new(Rect::new(0.0, 0.0, 32.0, 32.0).to_path(0.1));
        let cloned_path = Arc::new((*shared_path).clone());
        let mut prefix = RetainedPrefix::default();

        let fill_a = Draw::Fill {
            path: Arc::clone(&shared_path),
            rule: Fill::NonZero,
            transform: Affine::IDENTITY,
            brush: DrawBrush::Solid(Color::WHITE),
            brush_transform: None,
        };
        let fill_b = Draw::Fill {
            path: Arc::clone(&shared_path),
            rule: Fill::NonZero,
            transform: Affine::IDENTITY,
            brush: DrawBrush::Solid(Color::WHITE),
            brush_transform: None,
        };
        let stroke_a = Draw::Stroke {
            path: Arc::clone(&shared_path),
            style: Stroke::new(2.0).into(),
            transform: Affine::IDENTITY,
            brush: DrawBrush::Solid(Color::BLACK),
            brush_transform: None,
        };
        let stroke_b = Draw::Stroke {
            path: cloned_path,
            style: Stroke::new(2.0).into(),
            transform: Affine::IDENTITY,
            brush: DrawBrush::Solid(Color::BLACK),
            brush_transform: None,
        };
        let push_a = Draw::Push {
            clip: Arc::clone(&shared_path),
            fill: Fill::NonZero,
            transform: Affine::IDENTITY,
            blend: None,
            alpha: 1.0,
        };
        let push_b = Draw::Push {
            clip: Arc::clone(&shared_path),
            fill: Fill::NonZero,
            transform: Affine::IDENTITY,
            blend: None,
            alpha: 1.0,
        };

        assert!(draw_eq(&fill_a, &fill_b));
        assert!(draw_eq(&stroke_a, &stroke_b));
        assert!(draw_eq(&push_a, &push_b));

        let frame0 = [fill_a, stroke_a];
        let frame1 = [fill_b, stroke_b];
        assert_eq!(prefix.common(&frame0, frame0.len()), 0);
        assert_eq!(prefix.common(&frame1, frame1.len()), 2);
    }

    #[test]
    fn plain_2d_animated_scene_skips_retained_prefix_allocation() {
        let Some((device, queue)) =
            pollster::block_on(crate::test_support::create_headless_device("retained plain 2d"))
        else {
            return;
        };
        let mut frame = FrameGpu::new(&device, &queue);
        let mut reference = RasterGpu::new(&device, &queue);
        let dst = target(&device, 128, 96);
        let expected = target(&device, 128, 96);

        for step in 0..4u32 {
            let moving_x = 10.0 + f64::from(step) * 16.0;
            let mut scene = Scene::new();
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(20, 30, 45, 255),
                None,
                &Rect::new(0.0, 0.0, 128.0, 96.0),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(40, 60, 80, 255),
                None,
                &Rect::new(8.0, 8.0, 48.0, 40.0),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(240, 120, 40, 255),
                None,
                &Rect::new(moving_x, 30.0, moving_x + 24.0, 54.0),
            );
            frame.render_frame_into(&scene, &dst, Affine::IDENTITY).unwrap();
            assert!(
                frame.retained.cached.is_none(),
                "plain 2D animation must not allocate retained.cached on step {step}"
            );
            assert!(
                frame.retained.previous.is_empty(),
                "plain 2D animation must not retain prefix draws on step {step}"
            );

            reference
                .render_draws(
                    scene.draws(),
                    &expected,
                    Affine::IDENTITY,
                    None,
                    TargetInit::Clear(ClearSettings::Viewport {
                        color: Color::BLACK,
                    }),
                )
                .unwrap();
            assert_eq!(
                readback_view(&device, &queue, &dst),
                readback_view(&device, &queue, &expected),
                "step {step} pixels must match direct rasterization"
            );
        }
    }

    #[test]
    fn spatial_and_complex_prefixes_retain_while_clearing_if_only_bg_matches() {
        let Some((device, queue)) =
            pollster::block_on(crate::test_support::create_headless_device("retained complex"))
        else {
            return;
        };
        let mut frame = FrameGpu::new(&device, &queue);
        let mut reference = RasterGpu::new(&device, &queue);
        let dst = target(&device, 128, 96);
        let expected = target(&device, 128, 96);
        let bg =
            solid_rect_draw(Rect::new(0.0, 0.0, 128.0, 96.0), Color::from_rgba8(16, 24, 36, 255));

        // Spatial draw qualifies even with a single solid background rect.
        let spatial_draws = [bg.clone(), spatial_quad_draw()];
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(&spatial_draws, &dst, Affine::IDENTITY, Color::BLACK, &mut encoder, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        assert!(frame.retained.cached.is_some(), "spatial route must retain prefix");

        // Switching back to a plain 2D frame with only a solid background drops the spatial cache.
        let plain_draws = [
            bg.clone(),
            solid_rect_draw(Rect::new(10.0, 10.0, 30.0, 30.0), Color::WHITE),
        ];
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(&plain_draws, &dst, Affine::IDENTITY, Color::BLACK, &mut encoder, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        assert!(
            frame.retained.cached.is_none(),
            "plain 2D scene must release prior spatial retained cache"
        );

        // Nontrivial vector prefix qualifies once repeated, then clears when invalidated to bg only.
        let mut frame = FrameGpu::new(&device, &queue);
        let complex = complex_path_draw(24, Color::from_rgba8(60, 180, 220, 255));
        for step in 0..3u32 {
            let x = 20.0 + f64::from(step) * 20.0;
            let moving = solid_rect_draw(
                Rect::new(x, 48.0, x + 20.0, 68.0),
                Color::from_rgba8(230, 80, 60, 255),
            );
            let draws = [bg.clone(), complex.clone(), moving];
            let mut encoder = device.create_command_encoder(&Default::default());
            frame
                .encode_plain(&draws, &dst, Affine::IDENTITY, Color::BLACK, &mut encoder, None)
                .unwrap();
            queue.submit([encoder.finish()]);
            assert_eq!(frame.retained.cached.is_some(), step >= 1, "complex prefix on step {step}");

            reference
                .render_draws(
                    &draws,
                    &expected,
                    Affine::IDENTITY,
                    None,
                    TargetInit::Clear(ClearSettings::Viewport {
                        color: Color::BLACK,
                    }),
                )
                .unwrap();
            assert_eq!(
                readback_view(&device, &queue, &dst),
                readback_view(&device, &queue, &expected),
            );
        }

        // Changing the complex draw leaves only the single solid background matching -> cache drops.
        let changed = complex_path_draw(24, Color::from_rgba8(90, 200, 120, 255));
        let moving =
            solid_rect_draw(Rect::new(70.0, 48.0, 90.0, 68.0), Color::from_rgba8(230, 80, 60, 255));
        let draws = [bg, changed, moving];
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(&draws, &dst, Affine::IDENTITY, Color::BLACK, &mut encoder, None)
            .unwrap();
        queue.submit([encoder.finish()]);
        assert!(
            frame.retained.cached.is_none(),
            "single solid bg match must drop retained cache"
        );
    }
}
