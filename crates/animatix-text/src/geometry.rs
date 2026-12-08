use kurbo::{BezPath, Point, Vec2};

use crate::TextPath;

pub(crate) struct PathBuilder(pub BezPath);

impl ttf_parser::OutlineBuilder for PathBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(Point::new(x as f64, y as f64));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(Point::new(x as f64, y as f64));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(Point::new(x1 as f64, y1 as f64), Point::new(x as f64, y as f64));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.curve_to(
            Point::new(x1 as f64, y1 as f64),
            Point::new(x2 as f64, y2 as f64),
            Point::new(x as f64, y as f64),
        );
    }

    fn close(&mut self) {
        self.0.close_path();
    }
}

/// Center visible ink around the origin and return the translated baseline offset.
pub fn center_text_paths(paths: &mut [TextPath]) -> f32 {
    center_text_paths_with_hardware_center(paths).0
}

pub(crate) fn center_text_paths_with_hardware_center(paths: &mut [TextPath]) -> (f32, Vec2) {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for path in paths.iter() {
        if path.opacity == 0.0 {
            continue;
        }
        let bounds = path.bounds;
        min_x = min_x.min(bounds.x0);
        max_x = max_x.max(bounds.x1);
        min_y = min_y.min(bounds.y0);
        max_y = max_y.max(bounds.y1);
    }

    // Hardware glyphs can center along either valid axis independently.
    let valid_x = min_x.is_finite() && max_x.is_finite();
    let valid_y = min_y.is_finite() && max_y.is_finite();
    let center = Vec2::new(
        if valid_x { (min_x + max_x) / 2.0 } else { 0.0 },
        if valid_y { (min_y + max_y) / 2.0 } else { 0.0 },
    );
    if !(valid_x && valid_y) {
        return (0.0, center);
    }

    for path in paths {
        path.translate(-center);
        let b = path.bounds;
        if b.width().is_finite() && b.height().is_finite() {
            path.glyph_center = [((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32];
        }
    }
    (-(center.y as f32), center)
}

/// Measure the bounding box of text paths and return half-width and half-height.
pub fn measure_text_paths(paths: &[TextPath]) -> [f32; 2] {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for text_path in paths {
        if text_path.opacity == 0.0 {
            continue;
        }
        let bounds = text_path.bounds;
        min_x = min_x.min(bounds.x0);
        max_x = max_x.max(bounds.x1);
        min_y = min_y.min(bounds.y0);
        max_y = max_y.max(bounds.y1);
    }

    if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite() {
        [
            ((max_x - min_x) as f32) / 2.0,
            ((max_y - min_y) as f32) / 2.0,
        ]
    } else {
        [0.0, 0.0]
    }
}

/// Compute resting baseline clip rectangles for Split-Text baseline reveal masking.
///
/// Precomputed once at build time to avoid scanning glyph boundaries per frame.
pub fn compute_split_mask_clip(paths: &[TextPath]) -> Option<BezPath> {
    if paths.is_empty() {
        return None;
    }
    let mut line_bounds: Vec<(f64, f64, f64, f64)> = Vec::new();
    for g in paths.iter() {
        let idx = g.line_idx as usize;
        if idx >= line_bounds.len() {
            line_bounds.resize(
                idx + 1,
                (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
            );
        }
        let b = g.bounds;
        let e = &mut line_bounds[idx];
        e.0 = e.0.min(b.x0);
        e.1 = e.1.min(b.y0);
        e.2 = e.2.max(b.x1);
        e.3 = e.3.max(b.y1);
    }
    let mut bez = BezPath::new();
    for (x0, y0, x1, y1) in line_bounds {
        if x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite() {
            let rx0 = x0 - 10.0;
            let ry0 = y0 - 1000.0;
            let rx1 = x1 + 10.0;
            let ry1 = y1 + 4.0;
            bez.move_to((rx0, ry0));
            bez.line_to((rx1, ry0));
            bez.line_to((rx1, ry1));
            bez.line_to((rx0, ry1));
            bez.close_path();
        }
    }
    Some(bez)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Rect, Shape};

    #[test]
    fn hardware_center_uses_visible_ink_and_falls_back_per_axis() {
        let glyph = |bounds: Rect, opacity| TextPath::new(bounds.to_path(0.1), [255; 4], opacity);
        let visible = Rect::new(2.0, 4.0, 10.0, 12.0);
        let hidden = Rect::new(22.0, 24.0, 30.0, 32.0);
        let mut paths = [glyph(visible, 1.0), glyph(hidden, 0.0)];

        assert_eq!(center_text_paths_with_hardware_center(&mut paths), (-8.0, Vec2::new(6.0, 8.0)));
        assert_eq!(paths[0].bounds, Rect::new(-4.0, -4.0, 4.0, 4.0));
        assert_eq!(paths[1].bounds, Rect::new(16.0, 16.0, 24.0, 24.0));

        for (bounds, center) in [
            (Rect::new(2.0, 4.0, f64::INFINITY, 12.0), Vec2::new(0.0, 8.0)),
            (Rect::new(2.0, 4.0, 10.0, f64::INFINITY), Vec2::new(6.0, 0.0)),
        ] {
            let mut path = glyph(visible, 1.0);
            path.bounds = bounds;
            assert_eq!(
                center_text_paths_with_hardware_center(std::slice::from_mut(&mut path)),
                (0.0, center)
            );
            assert_eq!(path.bounds, bounds);
        }
    }
}
