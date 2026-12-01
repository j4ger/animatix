//! The viewport of a spatial draw on the destination's sample grid.
use kurbo::{Affine, Rect, Vec2};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct SpatialGrid {
    transform: Affine,
    region: Rect,
    density: f64,
}

impl SpatialGrid {
    pub(super) fn new(
        bounds: Rect,
        placement: Affine,
        target: [u32; 2],
        density: f64,
    ) -> Option<Self> {
        let transform = Affine::scale(density) * placement;
        if !transform.is_finite() || !transform.inverse().is_finite() {
            return None;
        }
        let extent = transform.transform_rect_bbox(bounds);
        if !extent.is_finite() || extent.is_zero_area() {
            return None;
        }
        let snap = |v: f64| {
            if (v - v.round()).abs() < 1e-8 {
                v.round()
            } else {
                v
            }
        };
        let region = Rect::new(
            snap(extent.x0).floor(),
            snap(extent.y0).floor(),
            snap(extent.x1).ceil(),
            snap(extent.y1).ceil(),
        )
        .intersect(Rect::new(
            0.,
            0.,
            (f64::from(target[0]) * density).ceil(),
            (f64::from(target[1]) * density).ceil(),
        ));
        (!region.is_zero_area()).then_some(Self {
            transform,
            region,
            density,
        })
    }

    pub(super) fn size(self) -> [u32; 2] {
        [self.region.width() as u32, self.region.height() as u32]
    }

    pub(super) fn rect(self) -> Rect {
        self.region.scale_from_origin(1. / self.density)
    }

    fn tile_origin(self, origin: [u32; 2]) -> Vec2 {
        self.region.origin().to_vec2() + Vec2::new(f64::from(origin[0]), f64::from(origin[1]))
    }

    pub(super) fn clip(self, origin: [u32; 2], size: [u32; 2]) -> Affine {
        Affine::translate((-1., 1.))
            * Affine::scale_non_uniform(2. / f64::from(size[0]), -2. / f64::from(size[1]))
            * Affine::translate(-self.tile_origin(origin))
            * self.transform
    }

    pub(super) fn crop(self, bounds: Rect, origin: [u32; 2], size: [u32; 2]) -> Option<[f32; 8]> {
        let inverse = self.transform.inverse() * Affine::translate(self.tile_origin(origin));
        // The extremal subpixel centers bound all samples in this tile.
        let tile = Rect::new(0.25, 0.25, f64::from(size[0]) - 0.25, f64::from(size[1]) - 0.25);
        let logical = inverse.transform_rect_bbox(tile);
        if logical.x0 >= bounds.x0
            && logical.y0 >= bounds.y0
            && logical.x1 < bounds.x1
            && logical.y1 < bounds.y1
        {
            return None;
        }
        let [a, b, c, d, x, y] =
            (Affine::scale_non_uniform(1. / bounds.width(), 1. / bounds.height())
                * Affine::translate(-bounds.origin().to_vec2())
                * inverse
                * Affine::scale(0.5))
            .as_coeffs();
        Some([
            a as f32, c as f32, x as f32, 1., b as f32, d as f32, y as f32, 0.,
        ])
    }
}
