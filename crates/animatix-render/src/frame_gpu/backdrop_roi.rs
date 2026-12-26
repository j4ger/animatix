//! Zero-allocation conservative raster ROI bounding for `PendingBackdrop` children.

use animatix::scene::{Draw, Scene, StrokeStyle};
use kurbo::{Affine, Join, Rect, Shape};

use super::{PixelRect, dimensions, raster_bounds};

/// Fixed stack capacity for nested `Push`/`Pop` clip tracking (zero heap allocation).
const MAX_CLIP_STACK: usize = 32;

/// Compute a conservative, 4×4-tile-aligned raster-space region of interest for
/// `children` drawn onto a target of `destination` dimensions.
///
/// Returns `None` if `children` has no draws overlapping the destination viewport.
/// Falls back to the full destination rectangle if any draw has non-finite bounds,
/// unbalanced clips, deep clip nesting (> 32), or nested backdrop/unbounded filter scopes.
pub(super) fn backdrop_children_roi(
    children: &Scene,
    raster: Affine,
    destination: &wgpu::TextureView,
) -> Option<PixelRect> {
    let (width, height) = dimensions(destination);
    backdrop_children_roi_for_extent(children.draws(), raster, width, height)
}

pub(super) fn backdrop_children_roi_for_extent(
    draws: &[Draw],
    raster: Affine,
    dest_width: u32,
    dest_height: u32,
) -> Option<PixelRect> {
    if draws.is_empty() || dest_width == 0 || dest_height == 0 {
        return None;
    }
    let full = PixelRect {
        x: 0,
        y: 0,
        width: dest_width,
        height: dest_height,
    };
    let viewport = full.rect();
    let mut clip_stack = [Rect::ZERO; MAX_CLIP_STACK];
    let mut clip_depth = 0usize;
    let mut bounds: Option<Rect> = None;

    for draw in draws {
        match draw {
            Draw::Push {
                clip, transform, ..
            } => {
                if clip_depth >= MAX_CLIP_STACK {
                    return Some(full);
                }
                let clip_rect = (raster * *transform).transform_rect_bbox(clip.bounding_box());
                if !clip_rect.is_finite() {
                    return Some(full);
                }
                let padded_clip = clip_rect.inflate(1.0, 1.0);
                let effective = if clip_depth > 0 {
                    clip_stack[clip_depth - 1].intersect(padded_clip)
                } else {
                    padded_clip
                };
                clip_stack[clip_depth] = effective;
                clip_depth += 1;
                continue;
            },
            Draw::Pop => {
                let Some(next) = clip_depth.checked_sub(1) else {
                    return Some(full);
                };
                clip_depth = next;
                continue;
            },
            _ => {},
        }

        let Some(draw_rect) = draw_conservative_bounds(draw, raster) else {
            return Some(full);
        };
        if draw_rect.is_zero_area() {
            continue;
        }
        let clipped = if clip_depth > 0 {
            draw_rect.intersect(clip_stack[clip_depth - 1])
        } else {
            draw_rect
        };
        if clipped.is_zero_area() {
            continue;
        }
        let visible = clipped.intersect(viewport);
        if visible.is_zero_area() {
            continue;
        }
        bounds = Some(bounds.map_or(visible, |acc| acc.union(visible)));
    }

    let rect = bounds?;
    align_roi_to_4x4(rect, dest_width, dest_height)
}

/// Returns `None` when a draw cannot be conservatively bounded (caller falls back to full target),
/// or `Some(Rect::ZERO)` when the draw has empty geometry.
fn draw_conservative_bounds(draw: &Draw, raster: Affine) -> Option<Rect> {
    let rect = match draw {
        Draw::Fill {
            path, transform, ..
        } => {
            let bb = path.bounding_box();
            if bb.is_zero_area() {
                return Some(Rect::ZERO);
            }
            (raster * *transform).transform_rect_bbox(bb).inflate(1.0, 1.0)
        },
        Draw::FillRect {
            rect, transform, ..
        } => {
            if rect.is_zero_area() {
                return Some(Rect::ZERO);
            }
            (raster * *transform).transform_rect_bbox(*rect).inflate(1.0, 1.0)
        },
        Draw::Stroke {
            path,
            style,
            transform,
            ..
        } => {
            let bb = path.bounding_box();
            if !bb.is_finite() {
                return None;
            }
            let pad = stroke_local_padding(style);
            (raster * *transform)
                .transform_rect_bbox(bb.inflate(pad, pad))
                .inflate(1.0, 1.0)
        },
        Draw::StrokeRect(sr) => {
            if !sr.rect.is_finite() {
                return None;
            }
            let pad = stroke_local_padding(&sr.style);
            (raster * sr.transform)
                .transform_rect_bbox(sr.rect.inflate(pad, pad))
                .inflate(1.0, 1.0)
        },
        Draw::BlurredRect {
            clip,
            transform,
            rect,
            std_dev,
            ..
        } => {
            let blur_pad = (f64::from(std_dev.abs()) * 3.5).max(1.0);
            let local = clip.bounding_box().union(rect.inflate(blur_pad, blur_pad));
            (raster * *transform).transform_rect_bbox(local).inflate(1.0, 1.0)
        },
        Draw::Glyphs(run) => {
            if run.glyphs.is_empty() {
                return Some(Rect::ZERO);
            }
            let mut min_x = f64::INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            for g in &run.glyphs {
                let gx = f64::from(g.x);
                let gy = f64::from(g.y);
                min_x = min_x.min(gx);
                min_y = min_y.min(gy);
                max_x = max_x.max(gx);
                max_y = max_y.max(gy);
            }
            let mut pad = f64::from(run.size.abs()).max(1.0) * 2.0;
            if let Some(gt) = run.glyph_transform {
                let [a, b, c, d, tx, ty] = gt.as_coeffs();
                let scale = (a * a + b * b + c * c + d * d).sqrt().max(1.0);
                pad = pad * scale + tx.hypot(ty);
            }
            let local = Rect::new(min_x, min_y, max_x, max_y).inflate(pad, pad);
            (raster * run.transform).transform_rect_bbox(local).inflate(2.0, 2.0)
        },
        Draw::Texture {
            rect, transform, ..
        } => {
            if rect.is_zero_area() {
                return Some(Rect::ZERO);
            }
            (raster * *transform).transform_rect_bbox(*rect).inflate(1.0, 1.0)
        },
        Draw::Spatial { layer, transform } => {
            (raster * *transform).transform_rect_bbox(layer.bounds).inflate(2.0, 2.0)
        },
        Draw::Sampled(sampled) => {
            (raster * sampled.transform).transform_rect_bbox(sampled.rect).inflate(1.0, 1.0)
        },
        Draw::Filter(filter) => {
            let region = filter.region?;
            raster_bounds(region, raster).inflate(1.0, 1.0)
        },
        Draw::Mask(mask_draw) => {
            if let Some(bounds) = mask_draw.mask.bounds {
                raster.transform_rect_bbox(bounds).inflate(2.0, 2.0)
            } else {
                return None;
            }
        },
        Draw::Backdrop(_) => return None,
        Draw::Push { .. } | Draw::Pop => unreachable!("handled in caller"),
    };
    rect.is_finite().then_some(rect)
}

fn stroke_local_padding(style: &StrokeStyle) -> f64 {
    let half_w = style.width.abs() * 0.5;
    let miter = if style.join == Join::Miter {
        style.miter_limit.abs().max(1.0)
    } else {
        1.0
    };
    half_w * miter.max(std::f64::consts::SQRT_2)
}

fn align_roi_to_4x4(rect: Rect, dest_width: u32, dest_height: u32) -> Option<PixelRect> {
    let x = (rect.x0.floor().clamp(0.0, f64::from(dest_width)) as u32) & !3;
    let y = (rect.y0.floor().clamp(0.0, f64::from(dest_height)) as u32) & !3;
    let right = (rect.x1.ceil().clamp(0.0, f64::from(dest_width)) as u32)
        .next_multiple_of(4)
        .min(dest_width);
    let bottom = (rect.y1.ceil().clamp(0.0, f64::from(dest_height)) as u32)
        .next_multiple_of(4)
        .min(dest_height);
    (right > x && bottom > y).then(|| PixelRect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix::scene::{DrawBrush, StrokeRectDraw};
    use kurbo::{BezPath, Cap, Stroke};
    use peniko::{Color, Fill};
    use std::sync::Arc;

    #[test]
    fn roi_aligns_to_4x4_and_bounds_small_panel_child() {
        let draws = [Draw::FillRect {
            rect: Rect::new(103.0, 205.0, 250.0, 290.0),
            rule: Fill::NonZero,
            transform: Affine::IDENTITY,
            brush: DrawBrush::Solid(Color::WHITE),
            brush_transform: None,
        }];
        let roi = backdrop_children_roi_for_extent(&draws, Affine::IDENTITY, 1920, 1080)
            .expect("visible child produces ROI");
        assert_eq!(roi.x % 4, 0);
        assert_eq!(roi.y % 4, 0);
        assert_eq!(roi.width % 4, 0);
        assert_eq!(roi.height % 4, 0);
        assert!(roi.x <= 102);
        assert!(roi.y <= 204);
        assert!(roi.x + roi.width >= 251);
        assert!(roi.y + roi.height >= 291);
        assert!(roi.width * roi.height < 1920 * 1080 / 20);
    }

    #[test]
    fn roi_intersects_push_pop_clip() {
        let mut clip_path = BezPath::new();
        clip_path.move_to((100.0, 100.0));
        clip_path.line_to((220.0, 100.0));
        clip_path.line_to((220.0, 180.0));
        clip_path.line_to((100.0, 180.0));
        clip_path.close_path();

        let draws = [
            Draw::Push {
                clip: Arc::new(clip_path),
                fill: Fill::NonZero,
                transform: Affine::IDENTITY,
                blend: None,
                alpha: 1.0,
            },
            Draw::FillRect {
                rect: Rect::new(0.0, 0.0, 1920.0, 1080.0),
                rule: Fill::NonZero,
                transform: Affine::IDENTITY,
                brush: DrawBrush::Solid(Color::WHITE),
                brush_transform: None,
            },
            Draw::Pop,
        ];
        let roi = backdrop_children_roi_for_extent(&draws, Affine::IDENTITY, 1920, 1080)
            .expect("clipped fill produces bounded ROI");
        assert!(roi.x >= 96 && roi.x <= 100);
        assert!(roi.x + roi.width <= 228);
        assert!(roi.y >= 96 && roi.y <= 100);
        assert!(roi.y + roi.height <= 188);
    }

    #[test]
    fn roi_pads_stroke_miter_and_blur() {
        let style = StrokeStyle::from(
            &Stroke::new(10.0)
                .with_join(Join::Miter)
                .with_miter_limit(4.0)
                .with_caps(Cap::Butt),
        );
        let draws = [Draw::StrokeRect(Box::new(StrokeRectDraw {
            rect: Rect::new(200.0, 200.0, 260.0, 240.0),
            style,
            transform: Affine::IDENTITY,
            brush: DrawBrush::Solid(Color::WHITE),
            brush_transform: None,
        }))];
        let roi = backdrop_children_roi_for_extent(&draws, Affine::IDENTITY, 1280, 720)
            .expect("stroked rect produces padded ROI");
        // half_w (5) * miter_limit (4) = 20px padding + 1px AA
        assert!(roi.x <= 176);
        assert!(roi.x + roi.width >= 284);
    }

    #[test]
    fn roi_returns_none_when_offscreen() {
        let draws = [Draw::FillRect {
            rect: Rect::new(-200.0, -200.0, -50.0, -50.0),
            rule: Fill::NonZero,
            transform: Affine::IDENTITY,
            brush: DrawBrush::Solid(Color::WHITE),
            brush_transform: None,
        }];
        assert!(backdrop_children_roi_for_extent(&draws, Affine::IDENTITY, 640, 480).is_none());
    }
}
