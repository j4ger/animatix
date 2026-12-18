//! 2D contour flattening, polygon-with-holes earcut triangulation, and 2D polygon CSG.
//!
//! Pure Rust, zero C FFI, WASM-friendly.

use kurbo::{BezPath, PathEl, Point, Shape};
use smallvec::{SmallVec, smallvec};

use super::BooleanOp;
use super::math::Vec2;

/// A single closed 2D polygon consisting of one CCW outer ring and zero or more CW hole rings.
#[derive(Clone, Debug)]
pub struct Polygon2D {
    /// Counter-clockwise outer boundary ring (positive signed area).
    pub outer: Vec<Vec2>,
    /// Clockwise hole rings (negative signed area).
    pub holes: Vec<Vec<Vec2>>,
}

#[derive(Clone, Copy, Debug)]
struct Aabb2 {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl Aabb2 {
    const EMPTY: Self = Self {
        min_x: f64::INFINITY,
        min_y: f64::INFINITY,
        max_x: f64::NEG_INFINITY,
        max_y: f64::NEG_INFINITY,
    };

    fn from_polys(polys: &[Polygon2D]) -> Self {
        let mut b = Self::EMPTY;
        for poly in polys {
            for &p in &poly.outer {
                b.min_x = b.min_x.min(p[0]);
                b.min_y = b.min_y.min(p[1]);
                b.max_x = b.max_x.max(p[0]);
                b.max_y = b.max_y.max(p[1]);
            }
        }
        b
    }

    #[inline]
    fn overlaps(&self, other: &Self, eps: f64) -> bool {
        self.min_x <= other.max_x + eps
            && self.max_x + eps >= other.min_x
            && self.min_y <= other.max_y + eps
            && self.max_y + eps >= other.min_y
    }
}

#[inline]
fn dist_sq2(a: Vec2, b: Vec2) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

/// Signed area of a 2D ring (positive for CCW, negative for CW).
pub fn ring_signed_area(ring: &[Vec2]) -> f64 {
    if ring.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[(i + 1) % ring.len()];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum
}

/// 2D cross product `(b - a) x (c - a)`.
#[inline]
pub fn orient2d(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Even-odd ray-casting point-in-ring test.
pub fn point_in_ring(p: Vec2, ring: &[Vec2]) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let xi = ring[i][0];
        let yi = ring[i][1];
        let xj = ring[j][0];
        let yj = ring[j][1];
        let crosses = (yi > p[1]) != (yj > p[1]);
        if crosses {
            let x_int = xj + (p[1] - yj) * (xi - xj) / (yi - yj);
            if p[0] < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Even-odd point-in-multipolygon test.
pub fn point_in_polygons(p: Vec2, polys: &[Polygon2D]) -> bool {
    for poly in polys {
        if point_in_ring(p, &poly.outer) {
            let in_hole = poly.holes.iter().any(|h| point_in_ring(p, h));
            if !in_hole {
                return true;
            }
        }
    }
    false
}

/// Remove consecutive duplicate and collinear vertices from a closed ring.
pub fn clean_ring(ring: &[Vec2], eps: f64) -> Vec<Vec2> {
    let eps2 = eps * eps;
    let mut pts: Vec<Vec2> = Vec::with_capacity(ring.len());
    for &p in ring {
        if let Some(&last) = pts.last()
            && dist_sq2(p, last) <= eps2
        {
            continue;
        }
        pts.push(p);
    }
    while pts.len() >= 2 {
        let first = pts[0];
        let last = *pts.last().unwrap();
        if dist_sq2(first, last) <= eps2 {
            pts.pop();
        } else {
            break;
        }
    }
    // Remove collinear vertices using squared-distance bounds before any sqrt.
    let mut changed = true;
    while changed && pts.len() >= 3 {
        changed = false;
        let mut next = Vec::with_capacity(pts.len());
        let n = pts.len();
        for i in 0..n {
            let prev = pts[(i + n - 1) % n];
            let curr = pts[i];
            let nxt = pts[(i + 1) % n];
            let cross = orient2d(prev, curr, nxt);
            let cross_sq = cross * cross;
            let d1_sq = dist_sq2(curr, prev).max(1e-30);
            let d2_sq = dist_sq2(nxt, curr).max(1e-30);
            let sum_sq = d1_sq + d2_sq;
            let is_collinear = if cross_sq > 2.0 * eps2 * sum_sq {
                false
            } else if cross_sq <= eps2 * sum_sq {
                true
            } else {
                cross.abs() <= eps * (d1_sq.sqrt() + d2_sq.sqrt())
            };
            if is_collinear {
                changed = true;
                continue;
            }
            next.push(curr);
        }
        pts = next;
    }
    pts
}

/// Flatten a `kurbo::BezPath` into closed 2D rings using `kurbo::flatten`.
pub fn flatten_bezpath_rings(path: &BezPath, tolerance: f64) -> Vec<Vec<Vec2>> {
    let tol = tolerance.max(1e-4);
    let mut rings: Vec<Vec<Vec2>> = Vec::new();
    let mut current: Vec<Vec2> = Vec::new();

    kurbo::flatten(path.elements().iter().copied(), tol, |el| match el {
        PathEl::MoveTo(p) => {
            if current.len() >= 3 {
                let cleaned = clean_ring(&current, 1e-7);
                if cleaned.len() >= 3 && ring_signed_area(&cleaned).abs() > 1e-12 {
                    rings.push(cleaned);
                }
            }
            current.clear();
            current.push([p.x, p.y]);
        },
        PathEl::LineTo(p) => {
            current.push([p.x, p.y]);
        },
        PathEl::ClosePath => {
            if current.len() >= 3 {
                let cleaned = clean_ring(&current, 1e-7);
                if cleaned.len() >= 3 && ring_signed_area(&cleaned).abs() > 1e-12 {
                    rings.push(cleaned);
                }
            }
            current.clear();
        },
        PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
            current.push([p.x, p.y]);
        },
    });

    if current.len() >= 3 {
        let cleaned = clean_ring(&current, 1e-7);
        if cleaned.len() >= 3 && ring_signed_area(&cleaned).abs() > 1e-12 {
            rings.push(cleaned);
        }
    }
    rings
}

/// Flatten a `kurbo::BezPath` into an open polyline (used by `mesh_lathe`).
pub fn flatten_bezpath_open(path: &BezPath, tolerance: f64) -> Vec<Vec2> {
    let tol = tolerance.max(1e-4);
    let mut pts: Vec<Vec2> = Vec::new();
    let mut start: Option<Vec2> = None;

    kurbo::flatten(path.elements().iter().copied(), tol, |el| match el {
        PathEl::MoveTo(p) => {
            let v = [p.x, p.y];
            start = Some(v);
            pts.push(v);
        },
        PathEl::LineTo(p) => {
            let v = [p.x, p.y];
            if pts.last().is_none_or(|&last| dist_sq2(last, v) > 1e-18) {
                pts.push(v);
            }
        },
        PathEl::ClosePath => {
            if let Some(s) = start
                && pts.last().is_none_or(|&last| dist_sq2(last, s) > 1e-18)
            {
                pts.push(s);
            }
        },
        PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
            pts.push([p.x, p.y]);
        },
    });
    pts
}

/// Organize raw closed rings into `Polygon2D`s (CCW outer + CW holes) using containment depth.
pub fn rings_to_polygons(mut rings: Vec<Vec<Vec2>>) -> Vec<Polygon2D> {
    if rings.is_empty() {
        return Vec::new();
    }
    // Sort by descending absolute area so parents come before children.
    rings.sort_by(|a, b| {
        ring_signed_area(b)
            .abs()
            .partial_cmp(&ring_signed_area(a).abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let n = rings.len();
    let mut parent: Vec<Option<usize>> = vec![None; n];
    let mut depth: Vec<usize> = vec![0; n];

    for i in 0..n {
        let sample = rings[i][0];
        let mut best_parent = None;
        let mut best_area = f64::INFINITY;
        for (j, ring_j) in rings.iter().enumerate().take(i) {
            let area_j = ring_signed_area(ring_j).abs();
            if area_j < best_area && point_in_ring(sample, ring_j) {
                best_area = area_j;
                best_parent = Some(j);
            }
        }
        parent[i] = best_parent;
        depth[i] = match best_parent {
            Some(p) => depth[p] + 1,
            None => 0,
        };
    }

    let mut poly_index: Vec<Option<usize>> = vec![None; n];
    let mut polys: Vec<Polygon2D> = Vec::new();

    for i in 0..n {
        let mut r = rings[i].clone();
        if depth[i].is_multiple_of(2) {
            // Outer ring: ensure CCW (positive area).
            if ring_signed_area(&r) < 0.0 {
                r.reverse();
            }
            poly_index[i] = Some(polys.len());
            polys.push(Polygon2D {
                outer: r,
                holes: Vec::new(),
            });
        } else {
            // Hole ring: ensure CW (negative area).
            if ring_signed_area(&r) > 0.0 {
                r.reverse();
            }
            if let Some(p) = parent[i]
                && let Some(pi) = poly_index[p]
            {
                polys[pi].holes.push(r);
            }
        }
    }
    polys
}

/// Flatten a `kurbo::BezPath` into structured `Polygon2D` contours (outer + holes).
pub fn bezpath_to_polygons(path: &BezPath, tolerance: f64) -> Vec<Polygon2D> {
    let rings = flatten_bezpath_rings(path, tolerance);
    rings_to_polygons(rings)
}

/// Convert `Polygon2D` contours back into a `kurbo::BezPath` (preserving holes).
pub fn polygons_to_bezpath(polys: &[Polygon2D]) -> BezPath {
    let mut path = BezPath::new();
    let emit_ring = |path: &mut BezPath, ring: &[Vec2]| {
        if ring.len() < 3 {
            return;
        }
        path.move_to(Point::new(ring[0][0], ring[0][1]));
        for &p in &ring[1..] {
            path.line_to(Point::new(p[0], p[1]));
        }
        path.close_path();
    };
    for poly in polys {
        emit_ring(&mut path, &poly.outer);
        for hole in &poly.holes {
            emit_ring(&mut path, hole);
        }
    }
    path
}

// ---------------------------------------------------------------------------
// Pure-Rust Earcut Triangulation with Hole Bridging
// ---------------------------------------------------------------------------

/// Triangulate a `Polygon2D` (CCW outer ring + CW holes).
/// Returns `(vertices, triangle_indices)` where every triangle has CCW winding.
pub fn triangulate_polygon(poly: &Polygon2D) -> (Vec<Vec2>, Vec<[usize; 3]>) {
    if poly.outer.len() < 3 {
        return (Vec::new(), Vec::new());
    }

    // Collect all vertices into a single buffer, then splice holes into the outer ring.
    let mut coords: Vec<Vec2> = poly.outer.clone();
    let mut ring: Vec<usize> = (0..poly.outer.len()).collect();

    if !poly.holes.is_empty() {
        // Sort holes by rightmost X descending (Eberly's standard bridge algorithm).
        let mut hole_order: Vec<(usize, usize, f64)> = poly
            .holes
            .iter()
            .enumerate()
            .filter_map(|(hi, h)| {
                if h.len() < 3 {
                    return None;
                }
                let (best_idx, max_x) = h
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1[0].partial_cmp(&b.1[0]).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(i, p)| (i, p[0]))?;
                Some((hi, best_idx, max_x))
            })
            .collect();
        hole_order.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

        for (hi, rightmost_idx, _) in hole_order {
            let hole = &poly.holes[hi];
            let base = coords.len();
            coords.extend_from_slice(hole);

            let m = hole[rightmost_idx];
            if let Some(bridge_pos) = find_hole_bridge(&coords, &ring, m) {
                let mut spliced = Vec::with_capacity(ring.len() + hole.len() + 2);
                spliced.extend_from_slice(&ring[..=bridge_pos]);
                for k in 0..hole.len() {
                    spliced.push(base + (rightmost_idx + k) % hole.len());
                }
                spliced.push(base + rightmost_idx);
                spliced.push(ring[bridge_pos]);
                spliced.extend_from_slice(&ring[bridge_pos + 1..]);
                ring = spliced;
            }
        }
    }

    let tris = earcut_ring(&coords, &ring);
    (coords, tris)
}

/// Find the mutually visible vertex index (position in `ring`) for hole vertex `m`
/// using Eberly's horizontal +X ray intersection method.
fn find_hole_bridge(coords: &[Vec2], ring: &[usize], m: Vec2) -> Option<usize> {
    let n = ring.len();
    if n < 3 {
        return None;
    }

    // Cast +X ray from m and find the closest intersection with an edge of `ring`.
    let mut best_x = f64::INFINITY;
    let mut best_edge = None;

    for i in 0..n {
        let a = coords[ring[i]];
        let b = coords[ring[(i + 1) % n]];
        if (a[1] <= m[1] && b[1] > m[1]) || (b[1] <= m[1] && a[1] > m[1]) {
            let t = (m[1] - a[1]) / (b[1] - a[1]);
            let x_int = a[0] + t * (b[0] - a[0]);
            if x_int >= m[0] - 1e-12 && x_int < best_x {
                best_x = x_int;
                best_edge = Some(i);
            }
        } else if (a[1] - m[1]).abs() < 1e-12 && a[0] >= m[0] - 1e-12 && a[0] < best_x {
            best_x = a[0];
            best_edge = Some(i);
        }
    }

    let edge_i = best_edge?;
    let a_pos = edge_i;
    let b_pos = (edge_i + 1) % n;
    let a = coords[ring[a_pos]];
    let b = coords[ring[b_pos]];

    let mut p_pos = if a[0] >= b[0] { a_pos } else { b_pos };
    let p = coords[ring[p_pos]];
    let i_pt = [best_x, m[1]];

    // Check if any reflex vertex of `ring` lies inside triangle (m, i_pt, p).
    let mut best_angle = f64::INFINITY;
    let mut best_dist = f64::INFINITY;
    let mut found_reflex = false;

    for k in 0..n {
        if k == p_pos {
            continue;
        }
        let prev = coords[ring[(k + n - 1) % n]];
        let curr = coords[ring[k]];
        let next = coords[ring[(k + 1) % n]];
        if orient2d(prev, curr, next) >= -1e-12 {
            continue;
        }
        if point_in_triangle_2d(curr, m, i_pt, p) {
            let dx = curr[0] - m[0];
            let dy = (curr[1] - m[1]).abs();
            let angle = dy.atan2(dx.max(1e-15));
            let dist = dx * dx + dy * dy;
            if !found_reflex
                || angle < best_angle - 1e-12
                || ((angle - best_angle).abs() <= 1e-12 && dist < best_dist)
            {
                found_reflex = true;
                best_angle = angle;
                best_dist = dist;
                p_pos = k;
            }
        }
    }

    Some(p_pos)
}

#[inline]
fn point_in_triangle_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let area = orient2d(a, b, c);
    if area.abs() < 1e-15 {
        return false;
    }
    let sign = if area > 0.0 { 1.0 } else { -1.0 };
    let o1 = orient2d(a, b, p) * sign;
    let o2 = orient2d(b, c, p) * sign;
    let o3 = orient2d(c, a, p) * sign;
    o1 >= -1e-12 && o2 >= -1e-12 && o3 >= -1e-12
}

/// Ear-clipping triangulation of a simple CCW polygon ring (possibly with bridge duplicates).
fn earcut_ring(coords: &[Vec2], initial_ring: &[usize]) -> Vec<[usize; 3]> {
    const BRIDGE_COINCIDENT_SQ: f64 = 1e-20;
    let mut ring: Vec<usize> = initial_ring.to_vec();
    let mut tris: Vec<[usize; 3]> = Vec::with_capacity(ring.len().saturating_sub(2));

    let mut guard = ring.len() * ring.len() + 16;
    while ring.len() > 3 && guard > 0 {
        guard -= 1;
        let n = ring.len();
        let mut clipped = false;

        // First pass: strict ear test (positive area, no other vertex inside).
        for i in 0..n {
            let i_prev = ring[(i + n - 1) % n];
            let i_curr = ring[i];
            let i_next = ring[(i + 1) % n];
            let a = coords[i_prev];
            let b = coords[i_curr];
            let c = coords[i_next];

            if orient2d(a, b, c) <= 1e-12 {
                continue;
            }

            let mut contains_other = false;
            for &idx in ring.iter().take(n) {
                if idx == i_prev || idx == i_curr || idx == i_next {
                    continue;
                }
                let p = coords[idx];
                // Skip vertices that coincide with triangle corners (from hole bridges).
                if dist_sq2(p, a) < BRIDGE_COINCIDENT_SQ
                    || dist_sq2(p, b) < BRIDGE_COINCIDENT_SQ
                    || dist_sq2(p, c) < BRIDGE_COINCIDENT_SQ
                {
                    continue;
                }
                if point_in_triangle_2d(p, a, b, c) {
                    contains_other = true;
                    break;
                }
            }

            if !contains_other {
                tris.push([i_prev, i_curr, i_next]);
                ring.remove(i);
                clipped = true;
                break;
            }
        }

        if !clipped {
            // Fallback: clip any zero-area or smallest-area convex corner to avoid stalling.
            let mut best = None;
            let mut best_area = f64::INFINITY;
            for i in 0..n {
                let i_prev = ring[(i + n - 1) % n];
                let i_curr = ring[i];
                let i_next = ring[(i + 1) % n];
                let area = orient2d(coords[i_prev], coords[i_curr], coords[i_next]);
                if area >= -1e-10 && area < best_area {
                    best_area = area;
                    best = Some(i);
                }
            }
            if let Some(i) = best {
                let i_prev = ring[(i + n - 1) % n];
                let i_curr = ring[i];
                let i_next = ring[(i + 1) % n];
                if orient2d(coords[i_prev], coords[i_curr], coords[i_next]) > 1e-12 {
                    tris.push([i_prev, i_curr, i_next]);
                }
                ring.remove(i);
            } else {
                break;
            }
        }
    }

    if ring.len() == 3 {
        let a = coords[ring[0]];
        let b = coords[ring[1]];
        let c = coords[ring[2]];
        if orient2d(a, b, c) > 1e-12 {
            tris.push([ring[0], ring[1], ring[2]]);
        }
    }

    tris
}

// ---------------------------------------------------------------------------
// 2D Polygon Boolean Operations (Arrangement / X-Sweep Splitting + Classification)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Seg2D {
    a: Vec2,
    b: Vec2,
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
    /// `0` for subject A, `1` for clip B.
    source: u8,
}

impl Seg2D {
    #[inline]
    fn new(a: Vec2, b: Vec2, source: u8) -> Self {
        Self {
            a,
            b,
            min_x: a[0].min(b[0]),
            min_y: a[1].min(b[1]),
            max_x: a[0].max(b[0]),
            max_y: a[1].max(b[1]),
            source,
        }
    }
}

/// Perform a 2D boolean operation (`Union`, `Subtract`, `Intersect`) on two `kurbo::BezPath`s.
/// Returns a closed `kurbo::BezPath` with holes properly preserved.
pub fn boolean_2d(a: &BezPath, b: &BezPath, op: BooleanOp, flatten_tol: f64) -> BezPath {
    if a.elements().is_empty() {
        return match op {
            BooleanOp::Union => polygons_to_bezpath(&bezpath_to_polygons(b, flatten_tol)),
            BooleanOp::Subtract | BooleanOp::Intersect => BezPath::new(),
        };
    }
    if b.elements().is_empty() {
        return match op {
            BooleanOp::Union | BooleanOp::Subtract => {
                polygons_to_bezpath(&bezpath_to_polygons(a, flatten_tol))
            },
            BooleanOp::Intersect => BezPath::new(),
        };
    }
    let ra = a.bounding_box();
    let rb = b.bounding_box();
    let disjoint_bbox = ra.x1 + 1e-7 < rb.x0
        || rb.x1 + 1e-7 < ra.x0
        || ra.y1 + 1e-7 < rb.y0
        || rb.y1 + 1e-7 < ra.y0;
    if disjoint_bbox && op == BooleanOp::Intersect {
        return BezPath::new();
    }
    let polys_a = bezpath_to_polygons(a, flatten_tol);
    if disjoint_bbox && op == BooleanOp::Subtract {
        return polygons_to_bezpath(&polys_a);
    }
    let polys_b = bezpath_to_polygons(b, flatten_tol);
    let result = boolean_polygons_2d(&polys_a, &polys_b, op);
    polygons_to_bezpath(&result)
}

fn clean_disjoint_polygons(polys: &[Polygon2D], out: &mut Vec<Polygon2D>) {
    for poly in polys {
        let mut outer = clean_ring(&poly.outer, 1e-7);
        if outer.len() < 3 || ring_signed_area(&outer).abs() <= 1e-12 {
            continue;
        }
        if ring_signed_area(&outer) < 0.0 {
            outer.reverse();
        }
        let mut holes = Vec::with_capacity(poly.holes.len());
        for h in &poly.holes {
            let mut ch = clean_ring(h, 1e-7);
            if ch.len() >= 3 && ring_signed_area(&ch).abs() > 1e-12 {
                if ring_signed_area(&ch) > 0.0 {
                    ch.reverse();
                }
                holes.push(ch);
            }
        }
        out.push(Polygon2D { outer, holes });
    }
}

/// Split cross-operand segments using an X-axis sort-and-sweep over precomputed 2D AABBs.
fn split_intersections_sweep_2d(mut segs: Vec<Seg2D>) -> Vec<Seg2D> {
    const SWEEP_EPS: f64 = 1e-9;
    segs.sort_by(|u, v| u.min_x.total_cmp(&v.min_x));

    let n = segs.len();
    let mut all_ts: Vec<SmallVec<[f64; 4]>> = vec![smallvec![0.0, 1.0]; n];
    for i in 0..n {
        let si = segs[i];
        let limit_x = si.max_x + SWEEP_EPS;
        for j in (i + 1)..n {
            let sj = segs[j];
            if sj.min_x > limit_x {
                break;
            }
            if si.source == sj.source
                || sj.min_y > si.max_y + SWEEP_EPS
                || si.min_y > sj.max_y + SWEEP_EPS
            {
                continue;
            }
            segment_split_params_overlapping(si.a, si.b, sj.a, sj.b, &mut all_ts[i]);
            segment_split_params_overlapping(sj.a, sj.b, si.a, si.b, &mut all_ts[j]);
        }
    }

    let mut sub_segs: Vec<Seg2D> = Vec::with_capacity(n * 2);
    let mut dedup_t: SmallVec<[f64; 8]> = SmallVec::new();
    for (si, mut ts) in segs.into_iter().zip(all_ts) {
        ts.sort_unstable_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        dedup_t.clear();
        for t in ts {
            let clamped = t.clamp(0.0, 1.0);
            if dedup_t.last().is_none_or(|&prev| (clamped - prev) > 1e-9) {
                dedup_t.push(clamped);
            }
        }
        for w in dedup_t.windows(2) {
            let t0 = w[0];
            let t1 = w[1];
            let p0 = [
                si.a[0] + (si.b[0] - si.a[0]) * t0,
                si.a[1] + (si.b[1] - si.a[1]) * t0,
            ];
            let p1 = [
                si.a[0] + (si.b[0] - si.a[0]) * t1,
                si.a[1] + (si.b[1] - si.a[1]) * t1,
            ];
            if dist_sq2(p0, p1) > 1e-18 {
                sub_segs.push(Seg2D::new(p0, p1, si.source));
            }
        }
    }
    sub_segs
}

/// Perform a 2D boolean operation on structured `Polygon2D` sets.
pub fn boolean_polygons_2d(
    polys_a: &[Polygon2D],
    polys_b: &[Polygon2D],
    op: BooleanOp,
) -> Vec<Polygon2D> {
    if polys_a.is_empty() {
        return match op {
            BooleanOp::Union => polys_b.to_vec(),
            BooleanOp::Subtract | BooleanOp::Intersect => Vec::new(),
        };
    }
    if polys_b.is_empty() {
        return match op {
            BooleanOp::Union | BooleanOp::Subtract => polys_a.to_vec(),
            BooleanOp::Intersect => Vec::new(),
        };
    }

    // Fast 2D AABB early-outs when operand bounding boxes do not overlap.
    let aabb_a = Aabb2::from_polys(polys_a);
    let aabb_b = Aabb2::from_polys(polys_b);
    if !aabb_a.overlaps(&aabb_b, 1e-7) {
        return match op {
            BooleanOp::Intersect => Vec::new(),
            BooleanOp::Subtract => polys_a.to_vec(),
            BooleanOp::Union => {
                let mut combined = Vec::with_capacity(polys_a.len() + polys_b.len());
                clean_disjoint_polygons(polys_a, &mut combined);
                clean_disjoint_polygons(polys_b, &mut combined);
                combined
            },
        };
    }

    // Collect directed segments (CCW outer, CW holes -> interior is always on the LEFT).
    let mut segs: Vec<Seg2D> = Vec::new();
    let push_polys = |segs: &mut Vec<Seg2D>, polys: &[Polygon2D], source: u8| {
        for poly in polys {
            for ring in std::iter::once(&poly.outer).chain(poly.holes.iter()) {
                for i in 0..ring.len() {
                    let p0 = ring[i];
                    let p1 = ring[(i + 1) % ring.len()];
                    if dist_sq2(p0, p1) > 1e-20 {
                        segs.push(Seg2D::new(p0, p1, source));
                    }
                }
            }
        }
    };
    push_polys(&mut segs, polys_a, 0);
    push_polys(&mut segs, polys_b, 1);

    let sub_segs = split_intersections_sweep_2d(segs);

    // Classify each sub-segment by probing slightly to the left (interior) and right (exterior)
    // of its midpoint, keeping only boundary segments of the boolean result.
    use std::collections::HashSet;
    let mut kept_edges: Vec<(Vec2, Vec2)> = Vec::new();
    let mut seen_undirected: HashSet<((i64, i64), (i64, i64))> = HashSet::new();

    let quant =
        |p: Vec2| -> (i64, i64) { ((p[0] * 1e6).round() as i64, (p[1] * 1e6).round() as i64) };

    for seg in &sub_segs {
        let mid = [0.5 * (seg.a[0] + seg.b[0]), 0.5 * (seg.a[1] + seg.b[1])];
        let dx = seg.b[0] - seg.a[0];
        let dy = seg.b[1] - seg.a[1];
        let len_sq = dx * dx + dy * dy;
        if len_sq < 1e-20 {
            continue;
        }
        let len = len_sq.sqrt();
        // Left normal (-dy, dx) / len points into the segment's owning polygon.
        let eps = (len * 1e-4).clamp(1e-7, 1e-5);
        let scale = eps / len;
        let nx = -dy * scale;
        let ny = dx * scale;
        let left_pt = [mid[0] + nx, mid[1] + ny];
        let right_pt = [mid[0] - nx, mid[1] - ny];

        let left_in = eval_op_2d(
            point_in_polygons(left_pt, polys_a),
            point_in_polygons(left_pt, polys_b),
            op,
        );
        let right_in = eval_op_2d(
            point_in_polygons(right_pt, polys_a),
            point_in_polygons(right_pt, polys_b),
            op,
        );

        if left_in == right_in {
            continue;
        }

        let (p0, p1) = if left_in {
            (seg.a, seg.b)
        } else {
            (seg.b, seg.a)
        };

        let qa = quant(p0);
        let qb = quant(p1);
        if qa == qb {
            continue;
        }
        let ukey = if qa < qb { (qa, qb) } else { (qb, qa) };
        if seen_undirected.insert(ukey) {
            kept_edges.push((p0, p1));
        }
    }

    let rings = stitch_directed_edges_2d(&kept_edges);
    rings_to_polygons(rings)
}

#[inline]
fn eval_op_2d(in_a: bool, in_b: bool, op: BooleanOp) -> bool {
    match op {
        BooleanOp::Union => in_a || in_b,
        BooleanOp::Subtract => in_a && !in_b,
        BooleanOp::Intersect => in_a && in_b,
    }
}

/// Find split parameter(s) `t in [0, 1]` along segment `(a0, a1)` where it intersects
/// or overlaps segment `(b0, b1)` (whose 2D AABBs have already been verified to overlap).
fn segment_split_params_overlapping(
    a0: Vec2,
    a1: Vec2,
    b0: Vec2,
    b1: Vec2,
    out_ts: &mut SmallVec<[f64; 4]>,
) {
    let eps = 1e-9;
    let r = [a1[0] - a0[0], a1[1] - a0[1]];
    let s = [b1[0] - b0[0], b1[1] - b0[1]];
    let rxs = r[0] * s[1] - r[1] * s[0];
    let qmp = [b0[0] - a0[0], b0[1] - a0[1]];
    let qmpxr = qmp[0] * r[1] - qmp[1] * r[0];

    if rxs.abs() > 1e-12 {
        let t = (qmp[0] * s[1] - qmp[1] * s[0]) / rxs;
        let u = qmpxr / rxs;
        if (-eps..=1.0 + eps).contains(&t) && (-eps..=1.0 + eps).contains(&u) {
            out_ts.push(t.clamp(0.0, 1.0));
        }
    } else {
        let r2 = r[0] * r[0] + r[1] * r[1];
        if r2 > 1e-18 && qmpxr.abs() <= 1e-9 * (r2.sqrt() + 1.0) {
            // Collinear: project b0 and b1 onto (a0, a1).
            let t0 = ((b0[0] - a0[0]) * r[0] + (b0[1] - a0[1]) * r[1]) / r2;
            let t1 = ((b1[0] - a0[0]) * r[0] + (b1[1] - a0[1]) * r[1]) / r2;
            if (0.0..=1.0).contains(&t0) {
                out_ts.push(t0);
            }
            if (0.0..=1.0).contains(&t1) {
                out_ts.push(t1);
            }
        }
    }
}

/// Stitch directed 2D boundary edges into closed rings.
fn stitch_directed_edges_2d(edges: &[(Vec2, Vec2)]) -> Vec<Vec<Vec2>> {
    use std::collections::HashMap;

    if edges.is_empty() {
        return Vec::new();
    }

    let quant =
        |p: Vec2| -> (i64, i64) { ((p[0] * 1e6).round() as i64, (p[1] * 1e6).round() as i64) };
    let mut adj: HashMap<(i64, i64), Vec<usize>> = HashMap::with_capacity(edges.len());
    for (i, &(a, _)) in edges.iter().enumerate() {
        adj.entry(quant(a)).or_default().push(i);
    }

    let mut used = vec![false; edges.len()];
    let mut rings: Vec<Vec<Vec2>> = Vec::new();

    for start_i in 0..edges.len() {
        if used[start_i] {
            continue;
        }
        used[start_i] = true;
        let (start_pt, mut curr_pt) = edges[start_i];
        let start_key = quant(start_pt);
        let mut ring = vec![start_pt];

        let mut prev_dir = [curr_pt[0] - start_pt[0], curr_pt[1] - start_pt[1]];

        let mut steps = 0usize;
        while quant(curr_pt) != start_key && steps <= edges.len() {
            steps += 1;
            ring.push(curr_pt);
            let key = quant(curr_pt);
            let Some(cands) = adj.get(&key) else {
                break;
            };
            // Pick unused outgoing edge making the sharpest right turn consistently
            // (preserves minimal cycles when vertices touch).
            let mut best_idx = None;
            let mut best_angle = f64::INFINITY;
            let in_angle = (-prev_dir[1]).atan2(-prev_dir[0]);
            for &ei in cands {
                if used[ei] {
                    continue;
                }
                let (ea, eb) = edges[ei];
                let out_angle = (eb[1] - ea[1]).atan2(eb[0] - ea[0]);
                let mut turn = out_angle - in_angle;
                while turn <= 0.0 {
                    turn += std::f64::consts::TAU;
                }
                if turn < best_angle {
                    best_angle = turn;
                    best_idx = Some(ei);
                }
            }
            if let Some(next_i) = best_idx {
                used[next_i] = true;
                let (ea, eb) = edges[next_i];
                prev_dir = [eb[0] - ea[0], eb[1] - ea[1]];
                curr_pt = eb;
            } else {
                break;
            }
        }

        if quant(curr_pt) == start_key && ring.len() >= 3 {
            let cleaned = clean_ring(&ring, 1e-6);
            if cleaned.len() >= 3 && ring_signed_area(&cleaned).abs() > 1e-10 {
                rings.push(cleaned);
            }
        }
    }

    rings
}
