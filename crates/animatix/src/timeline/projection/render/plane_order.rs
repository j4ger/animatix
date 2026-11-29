//! Order translucent planes only when the entire overlap admits that order.
use crate::scene::{SpatialPatch, SpatialShape};
use kurbo::{Point, Rect};

fn extent(p: &SpatialPatch) -> Rect {
    p.corners
        .iter()
        .map(|&[x, y, _]| Rect::new(x, y, x, y))
        .reduce(|a, b| a.union(b))
        .unwrap()
}

fn depth(p: &SpatialPatch, x: f64, y: f64) -> f64 {
    let [a, b, c, _] = p.corners;
    let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
    let u = ((x - a[0]) * (c[1] - a[1]) - (y - a[1]) * (c[0] - a[0])) / det;
    let v = ((b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])) / det;
    a[2] + u * (b[2] - a[2]) + v * (c[2] - a[2])
}

fn overlaps_depth(plane: &SpatialPatch, solid: &SpatialPatch) -> bool {
    if extent(plane).intersect(extent(solid)).is_zero_area() {
        return false;
    }
    let diffs = solid.corners.map(|[x, y, z]| z - depth(plane, x, y));
    let radius = match solid.shape {
        SpatialShape::Sphere { radius, .. } => f64::from(radius),
        _ => 0.,
    };
    // Mesh corners encode independent extrema, not a bounding polyhedron.
    if matches!(solid.shape, SpatialShape::Mesh { .. } | SpatialShape::Stroke { .. }) {
        let depths = solid.corners.map(|p| depth(plane, p[0], p[1]));
        return solid
            .corners
            .iter()
            .any(|p| p[2] >= depths.into_iter().fold(f64::INFINITY, f64::min) - 1e-7)
            && solid
                .corners
                .iter()
                .any(|p| p[2] <= depths.into_iter().fold(f64::NEG_INFINITY, f64::max) + 1e-7);
    }
    diffs.iter().any(|v| *v <= 1e-7) && diffs.iter().any(|v| *v + radius >= -1e-7)
}

pub(super) fn ordered<'a>(
    patches: impl Iterator<Item = &'a SpatialPatch>,
) -> Option<Vec<SpatialPatch>> {
    let (planes, solids): (Vec<_>, Vec<_>) = patches
        .enumerate()
        .partition(|(_, p)| matches!(p.shape, SpatialShape::Plane { .. }));
    let mut result: Vec<_> = solids.iter().map(|(_, p)| (*p).clone()).collect();
    // Dense or intersecting translucent layers keep the scanline reference.
    if planes.len() > 16 {
        return None;
    }
    let mut predecessors = vec![0u32; planes.len()];
    for (i, (_, a)) in planes.iter().enumerate() {
        for (j, (_, b)) in planes.iter().enumerate().skip(i + 1) {
            let r = extent(a).intersect(extent(b));
            if r.is_zero_area() {
                continue;
            }
            let ds = [
                Point::new(r.x0, r.y0),
                Point::new(r.x1, r.y0),
                Point::new(r.x0, r.y1),
                Point::new(r.x1, r.y1),
            ]
            .map(|p| depth(a, p.x, p.y) - depth(b, p.x, p.y));
            if ds.iter().all(|d| *d <= 1e-7) {
                predecessors[j] |= 1 << i;
            } else if ds.iter().all(|d| *d >= -1e-7) {
                predecessors[i] |= 1 << j;
            } else {
                return None;
            }
        }
    }
    let mut done = 0;
    for _ in &planes {
        let i =
            (0..planes.len()).find(|&i| done & (1 << i) == 0 && predecessors[i] & !done == 0)?;
        let (index, plane) = planes[i];
        let mut before = false;
        let mut after = false;
        for &(j, s) in &solids {
            if overlaps_depth(plane, s) {
                if j < index {
                    before = true;
                } else {
                    after = true;
                }
            }
        }
        if before && after {
            return None;
        }
        let mut p = plane.clone();
        p.shape = SpatialShape::Plane {
            include_equal: before,
        };
        result.push(p);
        done |= 1 << i;
    }
    Some(result)
}
