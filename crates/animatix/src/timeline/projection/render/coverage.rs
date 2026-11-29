//! Build editor-picking coverage from the same command stream that painted a
//! surface. This work is skipped during playback and export.
use super::*;
use crate::{
    primitives::RenderCommand,
    scene::{Brush, Draw},
    timeline::scene_program::SceneItem,
};
use std::sync::Arc;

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
            let p = *inverse * pt;
            let x = p.x.floor().clamp(0., brush.image.width.saturating_sub(1) as f64) as usize;
            let y = p.y.floor().clamp(0., brush.image.height.saturating_sub(1) as f64) as usize;
            return brush
                .image
                .data
                .data()
                .get(4 * (y * brush.image.width as usize + x) + 3)
                .is_some_and(|a| *a > 0 && brush.sampler.alpha > 0.);
        }
        true
    }
}
pub(super) struct SurfaceHit {
    pub id: EntityId,
    bounds: Rect,
    inks: Vec<Ink>,
}
impl SurfaceHit {
    pub(super) fn contains(&self, p: Point) -> bool {
        self.bounds.contains(p) && self.inks.iter().any(|ink| ink.contains(p))
    }
}
fn visible(brush: &Brush) -> bool {
    match brush {
        Brush::Solid(c) => c.components[3] > 0.,
        Brush::Gradient(g) => g.stops.iter().any(|s| s.color.components[3] > 0.),
        Brush::Image(i) => i.sampler.alpha > 0.,
    }
}
impl Timeline {
    fn mask_clips(
        &self,
        mut node: EntityId,
        plane: EntityId,
        frame: &RenderFrame,
    ) -> Vec<Arc<Region>> {
        let mut clips = vec![];
        while let Some(parent) = self.world.hierarchy(node).parent {
            if parent == plane {
                break;
            }
            if self.world.actor_type(parent) == "Mask" {
                let geometry = self.world.geometry(parent);
                let child = geometry.mask_clip.as_ref().and_then(|c| c.id).or_else(|| {
                    self.world
                        .hierarchy(parent)
                        .children
                        .iter()
                        .copied()
                        .find(|&c| self.world.label(c) == Some("clip_shape"))
                });
                let path = child
                    .and_then(|c| {
                        self.clip_path_for_child(
                            c,
                            frame.time_ms,
                            frame.scene_dimensions,
                            frame.overrides,
                        )
                    })
                    .unwrap_or_else(|| {
                        let [w, h] = geometry
                            .size
                            .get(frame.time_ms, crate::timeline::DEFAULT_LAYOUT_HALF_SIZE)
                            .map(f64::from);
                        Rect::new(-w, -h, w, h).to_path(0.1)
                    });
                let transform = self.actor_point_transform(parent, frame, true).0;
                clips.push(Arc::new(Region::new(transform * path, peniko::Fill::NonZero)));
            }
            node = parent;
        }
        clips
    }
    pub(super) fn surface_hits(
        &self,
        plane: EntityId,
        items: &[SceneItem],
        frame: &RenderFrame,
    ) -> Vec<SurfaceHit> {
        let mut hits = vec![];
        for item in items {
            if item.opacity <= 0. || item.commands.is_empty() {
                continue;
            }
            let Some(id) = self.world.get_id(&item.label) else {
                continue;
            };
            let mut coverage = Scene::new();
            for command in &item.commands {
                // Hardware runs omit the individual paths in Draw::Glyphs.
                // The Text command retains the paths (including counter holes).
                if let RenderCommand::Text { .. } = command {
                    let mut vector = command.clone();
                    if let RenderCommand::Text {
                        hardware_layout, ..
                    } = &mut vector
                    {
                        *hardware_layout = None;
                    }
                    vector.execute(&mut coverage, &item.transform, item.opacity);
                } else {
                    command.execute(&mut coverage, &item.transform, item.opacity);
                }
            }
            let mut clips = self.mask_clips(id, plane, frame);
            let mut inks = vec![];
            for draw in coverage.draws() {
                let (path, rule, image) = match draw {
                    Draw::Fill {
                        path,
                        transform,
                        rule,
                        brush,
                        brush_transform,
                    } if visible(brush) => {
                        let image = if let Brush::Image(b) = brush {
                            Some((
                                (*transform * brush_transform.unwrap_or(Affine::IDENTITY))
                                    .inverse(),
                                b.clone(),
                            ))
                        } else {
                            None
                        };
                        (*transform * path, *rule, image)
                    },
                    Draw::Stroke {
                        path,
                        transform,
                        style,
                        brush,
                        ..
                    } if visible(brush) => (
                        *transform * kurbo::stroke(path, style, &Default::default(), 0.1),
                        peniko::Fill::NonZero,
                        None,
                    ),
                    Draw::Push {
                        clip,
                        transform,
                        fill,
                        ..
                    } => {
                        clips.push(Arc::new(Region::new(*transform * clip, *fill)));
                        continue;
                    },
                    Draw::Pop => {
                        clips.pop();
                        continue;
                    },
                    _ => continue,
                };
                inks.push(Ink {
                    body: Region::new(path, rule),
                    clips: clips.clone(),
                    image,
                });
            }
            if let Some(bounds) = inks.iter().map(|i| i.body.bounds).reduce(|a, b| a.union(b)) {
                hits.push(SurfaceHit { id, bounds, inks });
            }
        }
        hits
    }
}

// Bounds are used only for culling. Unknown extents keep the surface at
// canvas size, so a filter or a custom font cannot have its output cropped.
pub(super) fn ink_bounds(scene: &Scene, canvas: Rect) -> Rect {
    known_ink_bounds(scene).map_or(canvas, |extent| extent.intersect(canvas))
}

pub(super) fn known_ink_bounds(scene: &Scene) -> Option<Rect> {
    let mut bounds: Option<Rect> = None;
    for draw in scene.draws() {
        let extent = match draw {
            Draw::Fill {
                path, transform, ..
            } => transform.transform_rect_bbox(path.bounding_box()),
            Draw::Stroke {
                path,
                style,
                transform,
                ..
            } => {
                let pad = style.width * 0.5 * style.miter_limit.max(1.);
                transform.transform_rect_bbox(path.bounding_box().inflate(pad, pad))
            },
            Draw::BlurredRect {
                clip, transform, ..
            } => transform.transform_rect_bbox(clip.bounding_box()),
            Draw::Glyphs {
                font,
                size,
                transform,
                glyph_transform,
                coords,
                glyphs,
                ..
            } if coords.is_empty() => {
                let Some([x0, y0, x1, y1]) =
                    animatix_text::font_ink_extent(font.data.data(), font.index)
                else {
                    return None;
                };
                let glyph = glyph_transform.unwrap_or(Affine::IDENTITY).transform_rect_bbox(
                    Affine::scale(f64::from(*size)).transform_rect_bbox(Rect::new(x0, y0, x1, y1)),
                );
                let Some(run) = glyphs
                    .iter()
                    .map(|g| glyph + kurbo::Vec2::new(f64::from(g.x), f64::from(g.y)))
                    .reduce(|a, b| a.union(b))
                else {
                    continue;
                };
                transform.transform_rect_bbox(run)
            },
            Draw::Texture {
                rect, transform, ..
            } => transform.transform_rect_bbox(*rect),
            Draw::Push { .. } | Draw::Pop => continue,
            _ => return None,
        };
        bounds = Some(bounds.map_or(extent, |b| b.union(extent)));
    }
    Some(bounds.unwrap_or(Rect::ZERO).inflate(1., 1.))
}
