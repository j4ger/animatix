//! CPU picking from renderer draw commands. Built only for editor hit regions.
use std::sync::Arc;

use kurbo::{Affine, BezPath, Point, Rect, Shape};
use peniko::{Extend, Fill, ImageBrush, ImageQuality};

use crate::scene::{Brush, Draw, DrawBrush};

#[derive(Debug)]
struct Region {
    bounds: Rect,
    path: BezPath,
    rule: peniko::Fill,
}
impl Region {
    fn new(path: BezPath, rule: peniko::Fill) -> Self {
        Self {
            bounds: path.bounding_box(),
            path,
            rule,
        }
    }
    fn contains(&self, pt: Point) -> bool {
        if !self.bounds.contains(pt) {
            return false;
        }
        let winding = self.path.winding(pt);
        match self.rule {
            peniko::Fill::NonZero => winding != 0,
            peniko::Fill::EvenOdd => winding % 2 != 0,
        }
    }
}

#[derive(Debug)]
struct Ink {
    body: Region,
    clips: Vec<Arc<Region>>,
    image: Option<(Affine, peniko::ImageBrush)>,
}
impl Ink {
    fn contains(&self, pt: Point) -> bool {
        if !self.body.contains(pt) || self.clips.iter().any(|clip| !clip.contains(pt)) {
            return false;
        }
        if let Some((inverse, brush)) = &self.image {
            return image_has_alpha(brush, *inverse * pt);
        }
        true
    }
}

pub(in crate::timeline) fn uses_glyph_runs(draws: &[Draw]) -> bool {
    draws.iter().any(|draw| matches!(draw, Draw::Glyphs { .. }))
}

fn image_has_alpha(brush: &ImageBrush, p: Point) -> bool {
    let image = &brush.image;
    if image.width == 0 || image.height == 0 || !p.is_finite() {
        return false;
    }
    let index = |at: f64, len: u32, extend: Extend| {
        let n = f64::from(len);
        let i = match extend {
            Extend::Pad => at.clamp(0., n - 1.),
            Extend::Repeat => at.rem_euclid(n),
            Extend::Reflect => {
                let t = at.rem_euclid(2. * n);
                t.min(2. * n - 1. - t)
            },
        };
        i as usize
    };
    let alpha = |x, y| {
        let x = index(x, image.width, brush.sampler.x_extend);
        let y = index(y, image.height, brush.sampler.y_extend);
        image
            .data
            .data()
            .get(4 * (y * image.width as usize + x) + 3)
            .copied()
            .unwrap_or(0)
    };
    if brush.sampler.quality == ImageQuality::Low {
        return alpha(p.x.floor(), p.y.floor()) > 0;
    }
    // Images use linear filtering, with texel centres at half integers.
    let (x, y) = (p.x - 0.5, p.y - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    alpha(x0, y0) > 0
        || (x > x0 && alpha(x0 + 1., y0) > 0)
        || (y > y0 && alpha(x0, y0 + 1.) > 0)
        || (x > x0 && y > y0 && alpha(x0 + 1., y0 + 1.) > 0)
}

#[derive(Debug)]
pub(super) struct PaintCoverage {
    inks: Vec<Ink>,
    // Effects and external textures don't always expose pixels to the CPU.
    approximate: bool,
}

impl PaintCoverage {
    pub(super) fn from_draws(draws: &[Draw]) -> Self {
        let mut coverage = Self {
            inks: Vec::new(),
            approximate: false,
        };
        let mut clips = Vec::new();
        let mut hidden_depth = None;
        for draw in draws {
            match draw {
                Draw::Push {
                    clip,
                    transform,
                    fill,
                    alpha,
                    ..
                } => {
                    if *alpha <= 0. && hidden_depth.is_none() {
                        hidden_depth = Some(clips.len());
                    }
                    clips.push(Arc::new(Region::new(*transform * &**clip, *fill)));
                },
                Draw::Pop => {
                    clips.pop();
                    if hidden_depth == Some(clips.len()) {
                        hidden_depth = None;
                    }
                },
                _ if hidden_depth.is_some() => {},
                Draw::Fill {
                    path,
                    transform,
                    rule,
                    brush,
                    brush_transform,
                } => {
                    coverage.add(
                        *transform * &**path,
                        *rule,
                        brush,
                        *transform,
                        brush_transform.as_deref().copied(),
                        &clips,
                    );
                },
                Draw::FillRect {
                    rect,
                    transform,
                    rule,
                    brush,
                    brush_transform,
                } => {
                    coverage.add(
                        *transform * rect.to_path(0.1),
                        *rule,
                        brush,
                        *transform,
                        brush_transform.as_deref().copied(),
                        &clips,
                    );
                },
                Draw::Stroke {
                    path,
                    transform,
                    style,
                    brush,
                    brush_transform,
                } => {
                    if style.width > 0. && visible(brush) {
                        let outline =
                            kurbo::stroke(&**path, &style.to_kurbo(), &Default::default(), 0.1);
                        coverage.add(
                            *transform * outline,
                            Fill::NonZero,
                            brush,
                            *transform,
                            brush_transform.as_deref().copied(),
                            &clips,
                        );
                    }
                },
                Draw::StrokeRect(stroke_rect) => {
                    if stroke_rect.style.width > 0. && visible(&stroke_rect.brush) {
                        let outline = kurbo::stroke(
                            stroke_rect.rect.to_path(0.1),
                            &stroke_rect.style.to_kurbo(),
                            &Default::default(),
                            0.1,
                        );
                        coverage.add(
                            stroke_rect.transform * outline,
                            Fill::NonZero,
                            &stroke_rect.brush,
                            stroke_rect.transform,
                            stroke_rect.brush_transform.as_deref().copied(),
                            &clips,
                        );
                    }
                },
                Draw::Texture { opacity, .. } if *opacity <= 0. => {},
                Draw::Filter(filter) if filter.opacity <= 0. => {},
                Draw::BlurredRect { color, .. } if color.components[3] <= 0. => {},
                Draw::Glyphs(run) if run.color.components[3] <= 0. => {},
                _ => coverage.approximate = true,
            }
        }
        coverage
    }

    fn add(
        &mut self,
        path: BezPath,
        rule: Fill,
        brush: &DrawBrush,
        transform: Affine,
        brush_transform: Option<Affine>,
        clips: &[Arc<Region>],
    ) {
        if !visible(brush) {
            return;
        }
        let body = Region::new(path, rule);
        if body.bounds.width() <= 0. || body.bounds.height() <= 0. {
            return;
        }
        let image = brush.as_image().map(|brush| {
            (
                (transform * brush_transform.unwrap_or(Affine::IDENTITY)).inverse(),
                brush.clone(),
            )
        });
        self.inks.push(Ink {
            body,
            clips: clips.to_vec(),
            image,
        });
    }

    pub(super) fn bounds(&self) -> Option<Rect> {
        self.inks
            .iter()
            .filter_map(|ink| {
                let bounds = ink
                    .clips
                    .iter()
                    .fold(ink.body.bounds, |bounds, clip| bounds.intersect(clip.bounds));
                (bounds.width() > 0. && bounds.height() > 0.).then_some(bounds)
            })
            .reduce(|a, b| a.union(b))
    }

    pub(super) fn approximate(&self) -> bool {
        self.approximate
    }

    pub(super) fn contains(&self, pt: Point) -> bool {
        self.inks.iter().any(|ink| ink.contains(pt))
    }
}

fn visible(brush: &DrawBrush) -> bool {
    match brush {
        DrawBrush::Solid(c) => c.components[3] > 0.,
        DrawBrush::Complex(inner) => match &**inner {
            Brush::Solid(c) => c.components[3] > 0.,
            Brush::Gradient(g) => g.stops.iter().any(|s| s.color.components[3] > 0.),
            Brush::Image(i) => i.sampler.alpha > 0.,
        },
    }
}
