//! Build editor-picking coverage from the same command stream that painted a
//! surface. This work is skipped during playback and export.
use super::*;
use crate::scene::Draw;
use crate::timeline::{HitRegion, scene_program::SceneItem};
use std::sync::Arc;

impl Timeline {
    fn mask_clips(
        &self,
        mut node: EntityId,
        plane: EntityId,
        frame: &RenderFrame,
    ) -> Vec<Arc<BezPath>> {
        let mut clips = vec![];
        while let Some(parent) = self.world.hierarchy(node).parent {
            if parent == plane {
                break;
            }
            if self.world.actor_type(parent) == "Mask" {
                let geometry = self.world.geometry(parent);
                let child = geometry
                    .extras()
                    .and_then(|e| e.mask_clip.as_ref())
                    .and_then(|c| c.id)
                    .or_else(|| {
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
                clips.push(Arc::new(transform * path));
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
    ) -> Vec<HitRegion<EntityId>> {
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
                command.execute_for_picking(&mut coverage, &item.transform, item.opacity);
            }
            if let Some(mut hit) = HitRegion::from_draws(id, None, coverage.draws())
                && self
                    .mask_clips(id, plane, frame)
                    .iter()
                    .all(|clip| hit.clip_to(clip.bounding_box(), clip))
            {
                hits.push(hit);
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
            Draw::FillRect {
                rect, transform, ..
            } => transform.transform_rect_bbox(*rect),
            Draw::Stroke {
                path,
                style,
                transform,
                ..
            } => {
                let pad = style.width * 0.5 * style.miter_limit.max(1.);
                transform.transform_rect_bbox(path.bounding_box().inflate(pad, pad))
            },
            Draw::StrokeRect(stroke_rect) => {
                let pad = stroke_rect.style.width * 0.5 * stroke_rect.style.miter_limit.max(1.);
                stroke_rect.transform.transform_rect_bbox(stroke_rect.rect.inflate(pad, pad))
            },
            Draw::BlurredRect {
                clip, transform, ..
            } => transform.transform_rect_bbox(clip.bounding_box()),
            Draw::Glyphs(run) => {
                let [x0, y0, x1, y1] = if run.coords.is_empty() {
                    animatix_text::font_ink_extent(run.font.data.data(), run.font.index)?
                } else if let Some([bx0, by0, bx1, by1]) =
                    animatix_text::font_ink_extent(run.font.data.data(), run.font.index)
                {
                    [
                        bx0.min(-0.5) - 0.15,
                        by0.min(-1.5) - 0.15,
                        bx1.max(1.5) + 0.15,
                        by1.max(0.5) + 0.15,
                    ]
                } else {
                    [-0.5, -1.5, 1.5, 0.5]
                };
                let glyph = run.glyph_transform.unwrap_or(Affine::IDENTITY).transform_rect_bbox(
                    Affine::scale(f64::from(run.size))
                        .transform_rect_bbox(Rect::new(x0, y0, x1, y1)),
                );
                let Some(run_box) = run
                    .glyphs
                    .iter()
                    .map(|g| glyph + kurbo::Vec2::new(f64::from(g.x), f64::from(g.y)))
                    .reduce(|a, b| a.union(b))
                else {
                    continue;
                };
                run.transform.transform_rect_bbox(run_box)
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
