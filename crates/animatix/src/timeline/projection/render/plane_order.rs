//! Order translucent draws only when the entire overlap admits that order.
use super::Camera;
use super::near_clip::{ClippedPatch, ClippedPolygon, clip_patch, has_visible_near_portion};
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

fn overlaps_depth_clipped(plane: &ClippedPolygon, solid: &ClippedPatch, radius: f64) -> bool {
    let overlap = plane.extent.intersect(solid.extent());
    if overlap.is_zero_area() {
        return false;
    }
    match solid {
        ClippedPatch::Bounds { z_min, z_max, .. } => {
            let depths = [
                plane.depth(overlap.x0, overlap.y0),
                plane.depth(overlap.x1, overlap.y0),
                plane.depth(overlap.x0, overlap.y1),
                plane.depth(overlap.x1, overlap.y1),
            ];
            let d_min = depths.into_iter().fold(f64::INFINITY, f64::min);
            let d_max = depths.into_iter().fold(f64::NEG_INFINITY, f64::max);
            *z_max >= d_min - 1e-7 && *z_min <= d_max + 1e-7
        },
        ClippedPatch::Planar(poly) => {
            let mut has_le = false;
            let mut has_ge = false;
            for &[x, y, z] in &poly.vertices {
                let d = z - plane.depth(x, y);
                has_le |= d <= 1e-7;
                has_ge |= d + radius >= -1e-7;
            }
            has_le && has_ge
        },
    }
}

enum ExactOrder {
    Ordered(Vec<SpatialPatch>),
    /// Two translucent `Plane` patches cross each other in depth with no
    /// translucent non-plane solid present; keep per-pixel reference order.
    IntersectingPlanes,
    /// Exceeded exact layer limit (> 64), equal-depth sandwich (`before && after`),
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
    viewport: Rect,
) -> Vec<SpatialPatch> {
    let is_translucent = |p: &SpatialPatch| {
        p.translucent.is_some() || p.color[3] < 1. || matches!(p.shape, SpatialShape::Plane { .. })
    };
    let mut opaque = Vec::new();
    let mut translucent = Vec::new();
    for (idx, p) in patches.enumerate() {
        if is_translucent(p) {
            if let Some(clipped) = clip_patch(p, camera, viewport) {
                translucent.push((clipped.mean_depth(), idx, p));
            }
        } else if has_visible_near_portion(p, camera) {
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
    opaque
}

pub(super) fn ordered<'a>(
    patches: impl Iterator<Item = &'a SpatialPatch> + Clone,
    camera: Camera,
    viewport: Rect,
) -> Option<Vec<SpatialPatch>> {
    let exact = if !camera.is_perspective() && patches.clone().all(|p| p.translucent.is_none()) {
        ordered_orthographic_planes(patches.clone())
    } else {
        ordered_exact(patches.clone(), camera, viewport)
    };
    match exact {
        ExactOrder::Ordered(result) => Some(result),
        ExactOrder::IntersectingPlanes => None,
        ExactOrder::NeedsPainters => Some(painters_ordered(patches, camera, viewport)),
    }
}

fn depth_range_over_overlap(clipped: &ClippedPatch, overlap: &[Point]) -> (f64, f64) {
    match clipped {
        ClippedPatch::Planar(poly) => {
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for p in overlap {
                let d = poly.depth(p.x, p.y);
                min = min.min(d);
                max = max.max(d);
            }
            (min, max)
        },
        ClippedPatch::Bounds { z_min, z_max, .. } => (*z_min, *z_max),
    }
}

fn ordered_exact<'a>(
    patches: impl Iterator<Item = &'a SpatialPatch> + Clone,
    camera: Camera,
    viewport: Rect,
) -> ExactOrder {
    let is_translucent =
        |p: &SpatialPatch| p.translucent.is_some() || matches!(p.shape, SpatialShape::Plane { .. });
    let (raw_translucent, raw_opaque): (Vec<_>, Vec<_>) =
        patches.enumerate().partition(|(_, p)| is_translucent(p));
    let opaque: Vec<_> = raw_opaque
        .into_iter()
        .filter(|(_, p)| has_visible_near_portion(p, camera))
        .collect();
    let mut result: Vec<_> = opaque.iter().map(|(_, p)| (*p).clone()).collect();
    if raw_translucent.len() > MAX_EXACT_PLANES {
        return ExactOrder::NeedsPainters;
    }
    let translucent: Vec<_> = raw_translucent
        .into_iter()
        .filter_map(|(idx, p)| clip_patch(p, camera, viewport).map(|clipped| (idx, p, clipped)))
        .collect();
    let material_alpha = translucent.iter().any(|(_, p, _)| p.translucent.is_some());
    let has_translucent_non_plane = translucent
        .iter()
        .any(|(_, p, _)| p.translucent.is_some() && !matches!(p.shape, SpatialShape::Plane { .. }));
    if translucent.is_empty() {
        return ExactOrder::Ordered(result);
    }

    let points_cache: Vec<Vec<Point>> = translucent.iter().map(|(_, _, c)| c.points()).collect();
    let mut predecessors = vec![0u64; translucent.len()];
    for (i, (_, pa, ca)) in translucent.iter().enumerate() {
        let ea = ca.extent();
        for (j, (_, pb, cb)) in translucent.iter().enumerate().skip(i + 1) {
            if ea.intersect(cb.extent()).is_zero_area() {
                continue;
            }
            let overlap = intersection(&points_cache[i], &points_cache[j]);
            if overlap.len() < 3 || polygon_area(&overlap).abs() <= 1e-10 {
                continue;
            }
            match (ca, cb) {
                (ClippedPatch::Planar(a), ClippedPatch::Planar(b)) => {
                    let diffs = overlap.iter().map(|p| a.depth(p.x, p.y) - b.depth(p.x, p.y));
                    if material_alpha
                        && diffs.clone().all(|d| d.abs() <= 1e-7)
                        && matches!(pa.shape, SpatialShape::Plane { .. })
                        && pb.translucent.is_some()
                    {
                        // Coplanar artwork is painted over a material surface.
                        predecessors[i] |= 1u64 << j;
                    } else if diffs.clone().all(|d| d <= 1e-7) {
                        predecessors[j] |= 1u64 << i;
                    } else if diffs.clone().all(|d| d >= -1e-7) {
                        predecessors[i] |= 1u64 << j;
                    } else {
                        if !has_translucent_non_plane
                            && matches!(pa.shape, SpatialShape::Plane { .. })
                            && matches!(pb.shape, SpatialShape::Plane { .. })
                        {
                            return ExactOrder::IntersectingPlanes;
                        }
                        return ExactOrder::NeedsPainters;
                    }
                },
                _ => {
                    let (a_min, a_max) = depth_range_over_overlap(ca, &overlap);
                    let (b_min, b_max) = depth_range_over_overlap(cb, &overlap);
                    if a_max <= b_min + 1e-7 {
                        predecessors[j] |= 1u64 << i;
                    } else if a_min >= b_max - 1e-7 {
                        predecessors[i] |= 1u64 << j;
                    } else {
                        return ExactOrder::NeedsPainters;
                    }
                },
            }
        }
    }
    // With material alpha, the reference also paints the opaque model first
    // at equal depth. The depth buffer handles every opaque intersection.
    let solids: Vec<(usize, Option<ClippedPatch>, f64)> = if material_alpha {
        Vec::new()
    } else {
        opaque
            .iter()
            .map(|&(j, p)| {
                let radius = match p.shape {
                    SpatialShape::Sphere { radius, .. } => f64::from(radius),
                    _ => 0.,
                };
                (j, clip_patch(p, camera, viewport), radius)
            })
            .collect()
    };
    let mut done = 0u64;
    for _ in &translucent {
        let Some(i) = (0..translucent.len())
            .find(|&i| done & (1u64 << i) == 0 && predecessors[i] & !done == 0)
        else {
            return ExactOrder::NeedsPainters;
        };
        let (index, patch, clipped) = &translucent[i];
        let mut before = material_alpha;
        let mut after = false;
        for (j, solid, radius) in &solids {
            let Some(solid) = solid else {
                continue;
            };
            let overlaps = match clipped {
                ClippedPatch::Planar(poly) => overlaps_depth_clipped(poly, solid, *radius),
                ClippedPatch::Bounds {
                    extent,
                    z_min,
                    z_max,
                } => {
                    !extent.intersect(solid.extent()).is_zero_area() && {
                        let (s_min, s_max) = solid.z_range();
                        *z_max >= s_min - 1e-7 && *z_min <= s_max + *radius + 1e-7
                    }
                },
            };
            if overlaps {
                before |= *j < *index;
                after |= *j > *index;
            }
        }
        if before && after {
            return ExactOrder::NeedsPainters;
        }
        let mut patch = (*patch).clone();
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

fn polygon_area(p: &[Point]) -> f64 {
    p.windows(2).map(|edge| edge[0].to_vec2().cross(edge[1].to_vec2())).sum::<f64>()
        + p.last().unwrap().to_vec2().cross(p[0].to_vec2())
}

fn intersection(a: &[Point], b: &[Point]) -> Vec<Point> {
    if a.len() < 3 || b.len() < 3 {
        return Vec::new();
    }
    let sign = polygon_area(b).signum();
    let mut vertices = a.to_vec();
    for (from, to) in b.iter().copied().zip(b.iter().copied().cycle().skip(1)) {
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
