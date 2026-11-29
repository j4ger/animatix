//! Reuse a stable leading run of ordinary vector paints. Compare evaluated
//! draws so edits, animation, random seeks and new documents change the key.
use super::*;
use kurbo::Shape;

#[derive(Default)]
pub(super) struct RetainedPrefix {
    previous: Vec<Draw>,
    cached: Option<(usize, Affine, peniko::Color, wgpu::TextureView)>,
}

impl RetainedPrefix {
    fn common(&mut self, draws: &[Draw]) -> usize {
        let mut elements = 0;
        let length = draws
            .iter()
            .take(64)
            .take_while(|d| {
                elements += match d {
                    Draw::Fill { path, .. } | Draw::Stroke { path, .. } => path.elements().len(),
                    Draw::Glyphs { glyphs, .. } => glyphs.len(),
                    _ => return false,
                };
                elements <= 8192
            })
            .count();
        let common = self.previous.iter().zip(&draws[..length]).take_while(|(a, b)| a == b).count();
        if common != length || self.previous.len() != length {
            self.previous = draws[..length].to_vec();
        }
        common
    }
}

impl FrameGpu {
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
        let needs_backdrop = |draw: &Draw| matches!(draw,Draw::Push{blend:Some(mode),..} if *mode!=peniko::BlendMode::default());
        let eligible = wide
            && u64::from(w) * u64::from(h) <= 4 * 1024 * 1024
            && !draws.iter().any(needs_backdrop);
        let common = if eligible {
            self.retained.common(draws)
        } else {
            0
        };
        // Choose the composition route from draw order, even on a cold frame.
        let direct = eligible
            && self.retained.previous.len() + 1 == draws.len()
            && matches!(draws.last(), Some(Draw::Spatial { .. }));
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
        } else if direct && common == 0 {
            draws.len() - 1
        } else {
            common
        };
        if count == 0 {
            self.retained.cached = None;
            return self
                .raster
                .encode_draws(draws, destination, raster, None, clear, encoder)
                .map(|_| false)
                .map_err(|e| e.to_string());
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
        if direct && let Some((Draw::Spatial { layer, transform }, changing)) = suffix.split_last()
        {
            let placement = raster * *transform;
            let [a, b, c, d, _, _] = placement.as_coeffs();
            if a > 0. && d > 0. && b == 0. && c == 0. {
                let foreground =
                    self.raster.spatial_view(layer, encoder, 0).map_err(|e| e.to_string())?;
                // A changing vector foreground may follow the reusable backdrop.
                // Preserve painter order without rebuilding the static prefix.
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
                let rect = placement.transform_rect_bbox(layer.bounds);
                let [width, height] = layer.size.map(|n| n * 2);
                let settings = if dimensions(&foreground) == (width, height) {
                    [3., 1., 0., 0.]
                } else {
                    // A packed spatial pass samples only the rendered viewport.
                    [4., 1., width as f32, height as f32]
                };
                let (target, format) = surface.unwrap_or((destination, FORMAT));
                self.compositor.encode(
                    &self.device,
                    encoder,
                    &base,
                    &foreground,
                    target,
                    format,
                    Parameters {
                        clip: [
                            rect.x0 as f32,
                            rect.y0 as f32,
                            rect.x1 as f32,
                            rect.y1 as f32,
                        ],
                        source: [
                            rect.x0 as f32,
                            rect.y0 as f32,
                            rect.width() as f32,
                            rect.height() as f32,
                        ],
                        settings,
                    },
                );
                return Ok(surface.is_some());
            }
        }
        encode_copy(encoder, &base, PixelRect::full(&base), destination);
        if !suffix.is_empty() {
            self.raster
                .encode_draws(suffix, destination, raster, None, TargetInit::SrcOver, encoder)
                .map_err(|e| e.to_string())?;
        }
        Ok(false)
    }
}
