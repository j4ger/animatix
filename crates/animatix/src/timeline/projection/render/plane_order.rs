//! Order translucent draws only when the entire overlap admits that order.
use super::Camera;
use crate::scene::{SpatialPatch, SpatialShape};
use kurbo::{Point, Rect};

/// Maximum number of translucent/independent planes handled by the exact
/// topological GPU ordering path (backed by `u64` predecessor bitmasks).
pub(super) const MAX_EXACT_PLANES: usize = 64;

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

enum ExactOrder {
    Ordered(Vec<SpatialPatch>),
    /// Two translucent `Plane` patches cross each other in depth with no
    /// translucent non-plane solid present; keep per-pixel reference order.
    IntersectingPlanes,
    /// A vertex crossed the perspective near plane (`w < Camera::NEAR_W`).
    NearClip,
    /// Exceeded exact layer limit (> 16), equal-depth sandwich (`before && after`),
    /// topological cycle, or non-plane intersection — use GPU painter's order.
    NeedsPainters,
}

fn ordered_orthographic_planes<'a>(patches: impl Iterator<Item = &'a SpatialPatch>) -> ExactOrder {
    let (planes, solids): (Vec<_>, Vec<_>) = patches
        .enumerate()
        .partition(|(_, p)| matches!(p.shape, SpatialShape::Plane { .. }));
    let mut result: Vec<_> = solids.iter().map(|(_, p)| (*p).clone()).collect();
    if planes.len() > MAX_EXACT_PLANES {
        return ExactOrder::NeedsPainters;
    }
    let extents: Vec<Rect> = planes.iter().map(|(_, p)| extent(p)).collect();
    let mut predecessors = vec![0u64; planes.len()];
    for (i, (_, a)) in planes.iter().enumerate() {
        let ea = extents[i];
        for (j, (_, b)) in planes.iter().enumerate().skip(i + 1) {
            let r = ea.intersect(extents[j]);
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
                predecessors[j] |= 1u64 << i;
            } else if ds.iter().all(|d| *d >= -1e-7) {
                predecessors[i] |= 1u64 << j;
            } else {
                return ExactOrder::IntersectingPlanes;
            }
        }
    }
    let mut done = 0u64;
    for _ in &planes {
        let Some(i) =
            (0..planes.len()).find(|&i| done & (1u64 << i) == 0 && predecessors[i] & !done == 0)
        else {
            return ExactOrder::NeedsPainters;
        };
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
            return ExactOrder::NeedsPainters;
        }
        let mut p = plane.clone();
        p.shape = SpatialShape::Plane {
            include_equal: before,
        };
        result.push(p);
        done |= 1u64 << i;
    }
    ExactOrder::Ordered(result)
}

fn painters_ordered<'a>(
    patches: impl Iterator<Item = &'a SpatialPatch>,
    camera: Camera,
) -> Option<Vec<SpatialPatch>> {
    let is_translucent = |p: &SpatialPatch| {
        p.translucent.is_some() || p.color[3] < 1. || matches!(p.shape, SpatialShape::Plane { .. })
    };
    let mut opaque = Vec::new();
    let mut translucent = Vec::new();
    for (idx, p) in patches.enumerate() {
        if is_translucent(p) {
            let mut depth_sum = 0.0;
            for &[_, _, z] in &p.corners {
                let w = camera.weight(z);
                if w < Camera::NEAR_W {
                    return None;
                }
                depth_sum += z / w;
            }
            translucent.push((depth_sum * 0.25, idx, p));
        } else {
            opaque.push(p.clone());
        }
    }
    translucent.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    opaque.reserve(translucent.len());
    for (_, _, p) in translucent {
        let mut patch = p.clone();
        if matches!(patch.shape, SpatialShape::Plane { .. }) {
            patch.shape = SpatialShape::Plane {
                include_equal: true,
            };
        } else {
            patch.translucent = Some(true);
        }
        opaque.push(patch);
    }
    Some(opaque)
}

pub(super) fn ordered<'a>(
    patches: impl Iterator<Item = &'a SpatialPatch> + Clone,
    camera: Camera,
) -> Option<Vec<SpatialPatch>> {
    let exact = if !camera.is_perspective() && patches.clone().all(|p| p.translucent.is_none()) {
        ordered_orthographic_planes(patches.clone())
    } else {
        ordered_exact(patches.clone(), camera)
    };
    match exact {
        ExactOrder::Ordered(result) => Some(result),
        ExactOrder::NearClip | ExactOrder::IntersectingPlanes => None,
        ExactOrder::NeedsPainters => painters_ordered(patches, camera),
    }
}

fn ordered_exact<'a>(
    patches: impl Iterator<Item = &'a SpatialPatch> + Clone,
    camera: Camera,
) -> ExactOrder {
    let is_translucent =
        |p: &SpatialPatch| p.translucent.is_some() || matches!(p.shape, SpatialShape::Plane { .. });
    let (mut translucent, opaque): (Vec<_>, Vec<_>) =
        patches.enumerate().partition(|(_, p)| is_translucent(p));
    if translucent.len() > MAX_EXACT_PLANES {
        return ExactOrder::NeedsPainters;
    }
    let mut result: Vec<_> = opaque.iter().map(|(_, p)| (*p).clone()).collect();
    let material_alpha = translucent.iter().any(|(_, p)| p.translucent.is_some());
    let has_translucent_non_plane = translucent
        .iter()
        .any(|(_, p)| p.translucent.is_some() && !matches!(p.shape, SpatialShape::Plane { .. }));
    if translucent.is_empty() {
        return ExactOrder::Ordered(result);
    }
    let projected = |patch: &SpatialPatch| {
        let mut p = patch.clone();
        for [x, y, z] in &mut p.corners {
            let w = camera.weight(*z);
            if w < Camera::NEAR_W {
                return None;
            }
            *x /= w;
            *y /= w;
            // z/w is affine over each projected polygon and monotone in z.
            *z /= w;
        }
        Some(p)
    };
    let Some(mut planes) =
        translucent.iter().map(|(_, p)| projected(p)).collect::<Option<Vec<_>>>()
    else {
        return ExactOrder::NearClip;
    };
    // An edge-on face has no area. Keep the order of all other draws.
    let mut i = 0;
    while i < planes.len() {
        if quad_area(&planes[i]).abs() <= 1e-10 {
            planes.remove(i);
            translucent.remove(i);
        } else {
            i += 1;
        }
    }
    let extents: Vec<Rect> = planes.iter().map(extent).collect();
    let mut predecessors = vec![0u64; planes.len()];
    for (i, a) in planes.iter().enumerate() {
        let ea = extents[i];
        for (j, b) in planes.iter().enumerate().skip(i + 1) {
            if ea.intersect(extents[j]).is_zero_area() {
                continue;
            }
            let overlap = intersection(a, b);
            if overlap.len() < 3 || polygon_area(&overlap).abs() <= 1e-10 {
                continue;
            }
            let diffs = overlap.iter().map(|p| depth(a, p.x, p.y) - depth(b, p.x, p.y));
            if material_alpha
                && diffs.clone().all(|d| d.abs() <= 1e-7)
                && matches!(a.shape, SpatialShape::Plane { .. })
                && b.translucent.is_some()
            {
                // Coplanar artwork is painted over a material surface.
                predecessors[i] |= 1u64 << j;
            } else if diffs.clone().all(|d| d <= 1e-7) {
                predecessors[j] |= 1u64 << i;
            } else if diffs.clone().all(|d| d >= -1e-7) {
                predecessors[i] |= 1u64 << j;
            } else {
                // There is no one valid order across the two surfaces.
                if !has_translucent_non_plane
                    && matches!(a.shape, SpatialShape::Plane { .. })
                    && matches!(b.shape, SpatialShape::Plane { .. })
                {
                    return ExactOrder::IntersectingPlanes;
                }
                return ExactOrder::NeedsPainters;
            }
        }
    }
    // With material alpha, the reference also paints the opaque model first
    // at equal depth. The depth buffer handles every opaque intersection.
    let solids = if material_alpha {
        Vec::new()
    } else {
        opaque.iter().map(|(_, p)| projected(p)).collect()
    };
    let mut done = 0u64;
    for _ in &planes {
        let Some(i) =
            (0..planes.len()).find(|&i| done & (1u64 << i) == 0 && predecessors[i] & !done == 0)
        else {
            return ExactOrder::NeedsPainters;
        };
        let (index, patch) = translucent[i];
        let mut before = material_alpha;
        let mut after = false;
        for ((j, _), solid) in opaque.iter().zip(&solids) {
            if solid.as_ref().is_none_or(|s| overlaps_depth(&planes[i], s)) {
                before |= *j < index;
                after |= *j > index;
            }
        }
        if before && after {
            return ExactOrder::NeedsPainters;
        }
        let mut patch = patch.clone();
        if matches!(patch.shape, SpatialShape::Plane { .. }) {
            patch.shape = SpatialShape::Plane {
                include_equal: before,
            };
        } else {
            patch.translucent = Some(before);
        }
        result.push(patch);
        done |= 1u64 << i;
    }
    ExactOrder::Ordered(result)
}

fn quad_area(p: &SpatialPatch) -> f64 {
    polygon_area(&points(p))
}

fn points(p: &SpatialPatch) -> [Point; 4] {
    [0, 1, 3, 2].map(|i| Point::new(p.corners[i][0], p.corners[i][1]))
}

fn polygon_area(p: &[Point]) -> f64 {
    p.windows(2).map(|edge| edge[0].to_vec2().cross(edge[1].to_vec2())).sum::<f64>()
        + p.last().unwrap().to_vec2().cross(p[0].to_vec2())
}

fn intersection(a: &SpatialPatch, b: &SpatialPatch) -> Vec<Point> {
    if extent(a).intersect(extent(b)).is_zero_area() {
        return Vec::new();
    }
    let clip = points(b);
    let sign = polygon_area(&clip).signum();
    let mut vertices = points(a).to_vec();
    for (from, to) in clip.into_iter().zip(clip.into_iter().cycle().skip(1)) {
        let Some(mut previous) = vertices.last().copied() else {
            break;
        };
        let side = |p| sign * (to - from).cross(p - from);
        let mut prior = side(previous);
        let mut clipped = Vec::new();
        for point in vertices {
            let next = side(point);
            if (prior >= 0.) != (next >= 0.) {
                clipped.push(previous + (point - previous) * (prior / (prior - next)));
            }
            if next >= 0. {
                clipped.push(point);
            }
            (previous, prior) = (point, next);
        }
        vertices = clipped;
    }
    vertices
}
