//! Static vector ink shared across instances of an authored component.

use kurbo::{Affine, Rect, Shape};

use super::{BlendMode, Draw, Fill, SHAPE_PATH_TOLERANCE, Scene};

/// Static vector ink shared by all instances of an authored component.
#[derive(Clone)]
pub struct VectorArtwork {
    scene: Scene,
    /// Local ink extent, including strokes.
    pub bounds: Rect,
}

impl std::fmt::Debug for VectorArtwork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VectorArtwork")
            .field("draws", &self.scene.draws.len())
            .field("bounds", &self.bounds)
            .finish()
    }
}

impl VectorArtwork {
    pub(crate) fn from_draws(draws: impl Iterator<Item = Draw>) -> Result<Option<Self>, String> {
        let mut scene = Scene::new();
        let mut bounds: Option<Rect> = None;
        for draw in draws {
            let extent = match &draw {
                Draw::Fill {
                    path, transform, ..
                } => Some(transform.transform_rect_bbox(path.bounding_box())),
                Draw::FillRect {
                    rect, transform, ..
                } => Some(transform.transform_rect_bbox(*rect)),
                Draw::Stroke {
                    path,
                    style,
                    transform,
                    ..
                } => {
                    let outline =
                        kurbo::stroke(&**path, &style.to_kurbo(), &Default::default(), 0.1);
                    Some(transform.transform_rect_bbox(outline.bounding_box()))
                },
                Draw::StrokeRect(stroke_rect) => {
                    let outline = kurbo::stroke(
                        stroke_rect.rect.path_elements(SHAPE_PATH_TOLERANCE),
                        &stroke_rect.style.to_kurbo(),
                        &Default::default(),
                        0.1,
                    );
                    Some(stroke_rect.transform.transform_rect_bbox(outline.bounding_box()))
                },
                Draw::BlurredRect {
                    clip, transform, ..
                } => Some(transform.transform_rect_bbox(clip.bounding_box())),
                Draw::Push { .. } | Draw::Pop => None,
                _ => {
                    return Err(
                        "vector artwork supports path paints, blurred rectangles and clipping"
                            .into(),
                    );
                },
            };
            if let Some(ink) = extent {
                bounds = Some(bounds.map_or(ink, |b| b.union(ink)));
            }
            scene.push_draw(draw);
        }
        Ok(bounds.map(|bounds| Self { scene, bounds }))
    }

    pub(crate) fn paint(&self, scene: &mut Scene, transform: Affine, opacity: f32) {
        if opacity <= 0.0 {
            return;
        }
        if opacity < 1.0 {
            scene.push_layer(
                Fill::NonZero,
                BlendMode::default(),
                opacity,
                transform,
                &self.bounds.inflate(1., 1.),
            );
        }
        scene.append(&self.scene, Some(transform));
        if opacity < 1.0 {
            scene.pop_layer();
        }
    }
}
