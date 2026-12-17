//! Order translucent draws only when the entire overlap admits that order.
use super::Camera;
use super::near_clip::{ClippedPatch, ClippedPolygon, clip_patch, has_visible_near_portion};
use crate::scene::{SpatialPatch, SpatialShape};
use kurbo::{Point, Rect};

/// Maximum number of translucent/independent planes handled by the exact
/// topological GPU ordering path (backed by `u64` predecessor bitmasks).
pub(super) const MAX_EXACT_PLANES: usize = 64;

const MAX_BSP_SPLITS: usize = 48;
const BSP_PLANE_EPS: f64 = 1e-4;
const BSP_MIN_POLY_AREA: f64 = 1e-4;
const EDGE_ON_POLY_AREA: f64 = 1e-6;

fn extent(p: &SpatialPatch) -> Rect {
    p.corners
        .iter()
        .map(|&[x, y, _]| Rect::new(x, y, x, y))
        .reduce(|a, b| a.union(b))
        .unwrap()
}

fn depth(p: &SpatialPatch, x: f64, y: f64) -> Option<f64> {
    let [a, b, c, _] = p.corners;
    let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
    if !det.is_finite() || det.abs() <= 1e-12 {
        return None;
    }
    let u = ((x - a[0]) * (c[1] - a[1]) - (y - a[1]) * (c[0] - a[0])) / det;
    let v = ((b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])) / det;
    Some(a[2] + u * (b[2] - a[2]) + v * (c[2] - a[2]))
}

fn overlaps_depth(plane: &SpatialPatch, solid: &SpatialPatch) -> bool {
    if extent(plane).intersect(extent(solid)).is_zero_area() {
        return false;
    }
    let radius = match solid.shape {
        SpatialShape::Sphere { radius, .. } => f64::from(radius),
        _ => 0.,
    };
    // Mesh corners encode independent extrema, not a bounding polyhedron.
    if matches!(solid.shape, SpatialShape::Mesh { .. } | SpatialShape::Stroke { .. }) {
        let mut d_min = f64::INFINITY;
        let mut d_max = f64::NEG_INFINITY;
        for p in solid.corners {
            let Some(d) = depth(plane, p[0], p[1]) else {
                return false;
            };
            d_min = d_min.min(d);
            d_max = d_max.max(d);
        }
        return solid.corners.iter().any(|p| p[2] >= d_min - 1e-7)
            && solid.corners.iter().any(|p| p[2] <= d_max + 1e-7);
    }
    let mut has_le = false;
    let mut has_ge = false;
    for [x, y, z] in solid.corners {
        let Some(plane_z) = depth(plane, x, y) else {
            return false;
        };
        let d = z - plane_z;
        has_le |= d <= 1e-7;
        has_ge |= d + radius >= -1e-7;
    }
    has_le && has_ge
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
    /// Two translucent `Plane` patches cross each other in depth; partition
    /// planes with a 3D BSP tree (merging any translucent non-plane patches).
    IntersectingPlanes,
    /// Exceeded exact layer limit (> 64), equal-depth sandwich (`before && after`),
    /// topological cycle, or non-plane intersection — use GPU painter's order.
    NeedsPainters,
}

#[inline]
fn is_translucent_patch(p: &SpatialPatch) -> bool {
    p.translucent.is_some() || p.color[3] < 1. || matches!(p.shape, SpatialShape::Plane { .. })
}

fn painters_ordered<'a>(
    patches: impl Iterator<Item = &'a SpatialPatch>,
    camera: Camera,
    viewport: Rect,
) -> Vec<SpatialPatch> {
    let mut opaque = Vec::new();
    let mut translucent = Vec::new();
    for (idx, p) in patches.enumerate() {
        if is_translucent_patch(p) {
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
                uv_map: None,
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
    match ordered_exact(patches.clone(), camera, viewport) {
        ExactOrder::Ordered(result) => Some(result),
        ExactOrder::IntersectingPlanes => ordered_bsp_planes(patches.clone(), camera, viewport)
            .or_else(|| Some(painters_ordered(patches, camera, viewport))),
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
    let (raw_translucent, raw_opaque): (Vec<_>, Vec<_>) =
        patches.enumerate().partition(|(_, p)| is_translucent_patch(p));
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
    if translucent.is_empty() {
        return ExactOrder::Ordered(result);
    }
    let material_alpha =
        translucent.iter().any(|(_, p, _)| p.translucent.is_some() || p.color[3] < 1.);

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
                        && (pb.translucent.is_some() || pb.color[3] < 1.)
                    {
                        // Coplanar artwork is painted over a material surface.
                        predecessors[i] |= 1u64 << j;
                    } else if diffs.clone().all(|d| d <= 1e-7) {
                        predecessors[j] |= 1u64 << i;
                    } else if diffs.clone().all(|d| d >= -1e-7) {
                        predecessors[i] |= 1u64 << j;
                    } else if matches!(pa.shape, SpatialShape::Plane { .. })
                        && matches!(pb.shape, SpatialShape::Plane { .. })
                    {
                        return ExactOrder::IntersectingPlanes;
                    } else {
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
            let plane_count = translucent
                .iter()
                .filter(|(_, p, _)| matches!(p.shape, SpatialShape::Plane { .. }))
                .count();
            if plane_count >= 2 {
                return ExactOrder::IntersectingPlanes;
            }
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
                uv_map: None,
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

fn project_patch(patch: &SpatialPatch, camera: Camera) -> Option<SpatialPatch> {
    let mut p = patch.clone();
    for [x, y, z] in &mut p.corners {
        let w = camera.weight(*z);
        if w < Camera::NEAR_W {
            return None;
        }
        *x /= w;
        *y /= w;
        *z /= w;
    }
    Some(p)
}

fn node_mean_depth(node: &TranslucentNode, camera: Camera) -> f64 {
    if node.poly3d.is_empty() {
        return 0.0;
    }
    let sum: f64 = node
        .poly3d
        .iter()
        .map(|v| {
            let w = camera.weight(v.corner[2]).max(Camera::NEAR_W);
            v.corner[2] / w
        })
        .sum();
    sum / node.poly3d.len() as f64
}

fn ordered_bsp_planes<'a>(
    patches: impl Iterator<Item = &'a SpatialPatch>,
    camera: Camera,
    viewport: Rect,
) -> Option<Vec<SpatialPatch>> {
    let mut opaque = Vec::new();
    let mut plane_patches = Vec::new();
    let mut non_plane_translucent = Vec::new();
    for (idx, p) in patches.enumerate() {
        if matches!(p.shape, SpatialShape::Plane { .. }) {
            plane_patches.push((idx, p));
        } else if is_translucent_patch(p) {
            if let Some(clipped) = clip_patch(p, camera, viewport) {
                non_plane_translucent.push((clipped.mean_depth(), idx, p));
            }
        } else if has_visible_near_portion(p, camera) {
            opaque.push((idx, p));
        }
    }
    if plane_patches.is_empty() {
        return None;
    }

    let mut nodes = Vec::with_capacity(plane_patches.len());
    for (index, patch) in plane_patches {
        if !has_visible_near_portion(patch, camera) {
            continue;
        }
        // If a plane straddles w = Camera::NEAR_W, fall back to painters_ordered
        // which clips patches against NEAR_W.
        let proj = project_patch(patch, camera)?;
        let poly = [0, 1, 3, 2].map(|i| Point::new(proj.corners[i][0], proj.corners[i][1]));
        if polygon_area(&poly).abs() <= EDGE_ON_POLY_AREA
            || plane_equation_toward_eye(patch, camera).is_none()
        {
            continue;
        }
        nodes.push(TranslucentNode {
            index,
            poly3d: initial_poly3d(patch),
            patch: patch.clone(),
            projected: proj,
            was_split: false,
        });
    }

    let mut splits = 0;
    let ordered_nodes = bsp_order_planes(nodes, camera, &mut splits)?;
    non_plane_translucent.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut result: Vec<_> = opaque.iter().map(|(_, p)| (*p).clone()).collect();
    let solids: Vec<Option<SpatialPatch>> =
        opaque.iter().map(|(_, p)| project_patch(p, camera)).collect();

    let mut non_plane_idx = 0usize;
    let has_non_plane_translucent = !non_plane_translucent.is_empty();
    for node in ordered_nodes {
        if has_non_plane_translucent {
            let plane_depth = node_mean_depth(&node, camera);
            while non_plane_idx < non_plane_translucent.len() {
                let (d, idx, p) = non_plane_translucent[non_plane_idx];
                if d.total_cmp(&plane_depth).then_with(|| idx.cmp(&node.index)).is_lt() {
                    let mut patch = p.clone();
                    patch.translucent = Some(true);
                    result.push(patch);
                    if result.len() > super::patches::MAX_PATCHES {
                        return None;
                    }
                    non_plane_idx += 1;
                } else {
                    break;
                }
            }
        }

        let mut before = false;
        let mut after = false;
        for ((j, _), solid) in opaque.iter().zip(&solids) {
            if solid.as_ref().is_none_or(|s| overlaps_depth(&node.projected, s)) {
                before |= *j < node.index;
                after |= *j > node.index;
            }
        }
        if before && after {
            return None;
        }
        let include_equal = before || has_non_plane_translucent;
        if node.was_split {
            emit_split_plane(&node, include_equal, &mut result);
        } else {
            let mut patch = node.patch;
            patch.shape = SpatialShape::Plane {
                include_equal,
                uv_map: None,
            };
            result.push(patch);
        }
        if result.len() > super::patches::MAX_PATCHES {
            return None;
        }
    }

    for &(_, _, p) in &non_plane_translucent[non_plane_idx..] {
        let mut patch = p.clone();
        patch.translucent = Some(true);
        result.push(patch);
        if result.len() > super::patches::MAX_PATCHES {
            return None;
        }
    }
    Some(result)
}

#[derive(Clone, Copy)]
struct PlaneVertex {
    corner: [f64; 3],
    clip_pos: [f64; 3],
    uv: [f64; 2],
}

struct TranslucentNode {
    index: usize,
    patch: SpatialPatch,
    projected: SpatialPatch,
    poly3d: Vec<PlaneVertex>,
    was_split: bool,
}

enum SplitOutcome {
    Split(Box<TranslucentNode>, Box<TranslucentNode>),
    DominantSide,
    ClippedAway,
    NearClipAbort,
}

fn initial_poly3d(patch: &SpatialPatch) -> Vec<PlaneVertex> {
    const ORDER: [usize; 4] = [0, 1, 3, 2];
    const UVS: [[f64; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    ORDER
        .into_iter()
        .zip(UVS)
        .map(|(k, uv)| PlaneVertex {
            corner: patch.corners[k],
            clip_pos: patch.clip_positions[k],
            uv,
        })
        .collect()
}

fn plane_equation_toward_eye(patch: &SpatialPatch, camera: Camera) -> Option<([f64; 3], [f64; 3])> {
    let [b0, b1, b2, _] = patch.corners;
    let u = [b1[0] - b0[0], b1[1] - b0[1], b1[2] - b0[2]];
    let v = [b2[0] - b0[0], b2[1] - b0[1], b2[2] - b0[2]];
    let mut n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if !len.is_finite() || len <= 1e-12 {
        return None;
    }
    n = [n[0] / len, n[1] / len, n[2] / len];
    let eye_side = n[2] - camera.inverse_distance * (n[0] * b0[0] + n[1] * b0[1] + n[2] * b0[2]);
    if !eye_side.is_finite() || eye_side.abs() <= 1e-12 {
        return None;
    }
    if eye_side < 0.0 {
        n = [-n[0], -n[1], -n[2]];
    }
    Some((b0, n))
}

fn lerp_plane_vertex(a: PlaneVertex, b: PlaneVertex, t: f64) -> PlaneVertex {
    let lerp = |u: f64, v: f64| u + (v - u) * t;
    PlaneVertex {
        corner: [
            lerp(a.corner[0], b.corner[0]),
            lerp(a.corner[1], b.corner[1]),
            lerp(a.corner[2], b.corner[2]),
        ],
        clip_pos: [
            lerp(a.clip_pos[0], b.clip_pos[0]),
            lerp(a.clip_pos[1], b.clip_pos[1]),
            lerp(a.clip_pos[2], b.clip_pos[2]),
        ],
        uv: [lerp(a.uv[0], b.uv[0]), lerp(a.uv[1], b.uv[1])],
    }
}

fn same_vertex(a: PlaneVertex, b: PlaneVertex) -> bool {
    (a.corner[0] - b.corner[0]).abs() <= 1e-12
        && (a.corner[1] - b.corner[1]).abs() <= 1e-12
        && (a.corner[2] - b.corner[2]).abs() <= 1e-12
}

fn push_unique_vertex(out: &mut Vec<PlaneVertex>, v: PlaneVertex) {
    if out.last().is_none_or(|prev| !same_vertex(*prev, v)) {
        out.push(v);
    }
}

fn finalize_polygon(out: &mut Vec<PlaneVertex>) {
    if out.len() >= 2 && same_vertex(out[0], *out.last().unwrap()) {
        out.pop();
    }
}

fn clip_poly3d_half_space(
    poly: &[PlaneVertex],
    signed: impl Fn(&PlaneVertex) -> f64,
) -> Vec<PlaneVertex> {
    let Some(mut prev) = poly.last().copied() else {
        return Vec::new();
    };
    let mut prev_d = signed(&prev);
    let mut out = Vec::with_capacity(poly.len() + 1);
    for &curr in poly {
        let curr_d = signed(&curr);
        if (prev_d >= 0.0) != (curr_d >= 0.0) {
            let denom = prev_d - curr_d;
            if denom.abs() > 1e-15 {
                let t = (prev_d / denom).clamp(0.0, 1.0);
                push_unique_vertex(&mut out, lerp_plane_vertex(prev, curr, t));
            }
        }
        if curr_d >= 0.0 {
            push_unique_vertex(&mut out, curr);
        }
        prev = curr;
        prev_d = curr_d;
    }
    finalize_polygon(&mut out);
    out
}

fn split_poly3d(
    poly: &[PlaneVertex],
    signed: impl Fn(&PlaneVertex) -> f64,
) -> (Vec<PlaneVertex>, Vec<PlaneVertex>) {
    let Some(mut prev) = poly.last().copied() else {
        return (Vec::new(), Vec::new());
    };
    let mut prev_d = signed(&prev);
    let mut behind = Vec::with_capacity(poly.len() + 1);
    let mut front = Vec::with_capacity(poly.len() + 1);
    for &curr in poly {
        let curr_d = signed(&curr);
        if (prev_d >= 0.0) != (curr_d >= 0.0) {
            let denom = prev_d - curr_d;
            if denom.abs() > 1e-15 {
                let t = (prev_d / denom).clamp(0.0, 1.0);
                let mid = lerp_plane_vertex(prev, curr, t);
                push_unique_vertex(&mut behind, mid);
                push_unique_vertex(&mut front, mid);
            }
        }
        if curr_d <= 0.0 {
            push_unique_vertex(&mut behind, curr);
        }
        if curr_d >= 0.0 {
            push_unique_vertex(&mut front, curr);
        }
        prev = curr;
        prev_d = curr_d;
    }
    finalize_polygon(&mut behind);
    finalize_polygon(&mut front);
    (behind, front)
}

fn project_poly3d(poly: &[PlaneVertex], camera: Camera) -> Option<Vec<Point>> {
    let mut pts = Vec::with_capacity(poly.len());
    for v in poly {
        let w = camera.weight(v.corner[2]);
        if w < Camera::NEAR_W {
            return None;
        }
        pts.push(Point::new(v.corner[0] / w, v.corner[1] / w));
    }
    Some(pts)
}

fn split_plane_by_equation(
    target: &TranslucentNode,
    b0: [f64; 3],
    n: [f64; 3],
    camera: Camera,
) -> SplitOutcome {
    let mut base_poly = target.poly3d.clone();
    for &[a, b, c, d] in &target.patch.section_planes {
        base_poly = clip_poly3d_half_space(&base_poly, |v| {
            a * v.clip_pos[0] + b * v.clip_pos[1] + c * v.clip_pos[2] + d
        });
        if base_poly.len() < 3 {
            return SplitOutcome::ClippedAway;
        }
    }
    let (behind_poly3d, front_poly3d) = split_poly3d(&base_poly, |v| {
        n[0] * (v.corner[0] - b0[0]) + n[1] * (v.corner[1] - b0[1]) + n[2] * (v.corner[2] - b0[2])
    });
    if behind_poly3d.len() < 3 || front_poly3d.len() < 3 {
        return SplitOutcome::DominantSide;
    }
    let Some(poly_behind) = project_poly3d(&behind_poly3d, camera) else {
        return SplitOutcome::NearClipAbort;
    };
    let Some(poly_front) = project_poly3d(&front_poly3d, camera) else {
        return SplitOutcome::NearClipAbort;
    };
    if polygon_area(&poly_behind).abs() <= BSP_MIN_POLY_AREA
        || polygon_area(&poly_front).abs() <= BSP_MIN_POLY_AREA
    {
        return SplitOutcome::DominantSide;
    }

    let mut behind_patch = target.patch.clone();
    behind_patch.section_planes.clear();
    let mut front_patch = target.patch.clone();
    front_patch.section_planes.clear();

    let behind_node = TranslucentNode {
        index: target.index,
        patch: behind_patch,
        projected: target.projected.clone(),
        poly3d: behind_poly3d,
        was_split: true,
    };
    let front_node = TranslucentNode {
        index: target.index,
        patch: front_patch,
        projected: target.projected.clone(),
        poly3d: front_poly3d,
        was_split: true,
    };
    SplitOutcome::Split(Box::new(behind_node), Box::new(front_node))
}

/// Recursively partition intersecting `Plane` nodes with a 3D BSP tree,
/// producing a guaranteed acyclic exact back-to-front draw order.
fn bsp_order_planes(
    mut nodes: Vec<TranslucentNode>,
    camera: Camera,
    splits: &mut usize,
) -> Option<Vec<TranslucentNode>> {
    while !nodes.is_empty() {
        if nodes.len() == 1 {
            return if plane_equation_toward_eye(&nodes[0].patch, camera).is_some() {
                Some(nodes)
            } else {
                Some(Vec::new())
            };
        }
        let pivot = nodes.remove(0);
        let Some((b0, n)) = plane_equation_toward_eye(&pivot.patch, camera) else {
            // Skip invisible edge-on pivot instead of aborting the whole layer.
            continue;
        };
        let mut behind = Vec::new();
        let mut front = Vec::new();
        for node in nodes {
            let mut min_s = f64::INFINITY;
            let mut max_s = f64::NEG_INFINITY;
            for v in &node.poly3d {
                let s = n[0] * (v.corner[0] - b0[0])
                    + n[1] * (v.corner[1] - b0[1])
                    + n[2] * (v.corner[2] - b0[2]);
                min_s = min_s.min(s);
                max_s = max_s.max(s);
            }
            if max_s <= BSP_PLANE_EPS && min_s >= -BSP_PLANE_EPS {
                if node.index < pivot.index {
                    behind.push(node);
                } else {
                    front.push(node);
                }
            } else if max_s <= BSP_PLANE_EPS {
                behind.push(node);
            } else if min_s >= -BSP_PLANE_EPS {
                front.push(node);
            } else {
                if *splits >= MAX_BSP_SPLITS {
                    return None;
                }
                match split_plane_by_equation(&node, b0, n, camera) {
                    SplitOutcome::Split(b_node, f_node) => {
                        *splits += 1;
                        behind.push(*b_node);
                        front.push(*f_node);
                    },
                    SplitOutcome::DominantSide => {
                        if max_s.abs() >= min_s.abs() {
                            front.push(node);
                        } else {
                            behind.push(node);
                        }
                    },
                    SplitOutcome::ClippedAway => {},
                    SplitOutcome::NearClipAbort => return None,
                }
            }
        }
        let mut out = bsp_order_planes(behind, camera, splits)?;
        out.push(pivot);
        out.extend(bsp_order_planes(front, camera, splits)?);
        return Some(out);
    }
    Some(Vec::new())
}

fn emit_split_plane(node: &TranslucentNode, include_equal: bool, out: &mut Vec<SpatialPatch>) {
    let v0 = node.poly3d[0];
    for edge in node.poly3d[1..].windows(2) {
        let v1 = edge[0];
        let v2 = edge[1];
        let mut tri = node.patch.clone();
        tri.corners = [v0.corner, v1.corner, v2.corner, v2.corner];
        tri.clip_positions = [
            [v0.uv[0], v0.uv[1], 0.0],
            [v1.uv[0], v1.uv[1], 0.0],
            [v2.uv[0], v2.uv[1], 0.0],
            [v2.uv[0], v2.uv[1], 0.0],
        ];
        tri.section_planes.clear();
        tri.shape = SpatialShape::Plane {
            include_equal,
            uv_map: Some([1.0, 1.0, 0.0, 0.0]),
        };
        out.push(tri);
    }
}
