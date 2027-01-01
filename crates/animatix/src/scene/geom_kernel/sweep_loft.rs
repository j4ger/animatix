//! Watertight 3D procedural generators for `Sweep` (rotation-minimizing frame
//! parallel transport along a 3D spine) and `Loft` (3D-pose-aware multi-section
//! skinning with arc-length resampling and minimum-twist cyclic alignment).

use kurbo::BezPath;

use crate::scene::SpatialMesh;

use super::math::{
    Vec3, add3, build_spatial_mesh, cross3, dot3, len3, mesh_signed_volume, normalize3_or_z,
    scale3, sub3, to_f32_3,
};
use super::poly2d::{Polygon2D, bezpath_to_polygons, ring_signed_area, triangulate_polygon};

const PROFILE_FLATTEN_TOL: f64 = 0.25;
const MAX_LOFT_RING_VERTS: usize = 256;

#[inline]
fn lerp3(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
fn dist_sq3(a: Vec3, b: Vec3) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz
}

fn empty_mesh() -> SpatialMesh {
    build_spatial_mesh(Vec::new(), Vec::new(), Some(Vec::new()))
}

fn orient_mesh_outward(mesh: &mut SpatialMesh) {
    if !mesh.triangles.is_empty() && mesh_signed_volume(mesh) < 0.0 {
        for tri in &mut mesh.triangles {
            tri.swap(1, 2);
        }
        if let Some(ref mut normals) = mesh.normals {
            for n in normals {
                n[0] = -n[0];
                n[1] = -n[1];
                n[2] = -n[2];
            }
        }
    }
}

/// Remove consecutive duplicate spine points; for closed spines also strip a trailing copy of the start.
fn clean_spine(spine: &[Vec3], closed: bool) -> Vec<Vec3> {
    let mut pts: Vec<Vec3> = Vec::with_capacity(spine.len());
    for &p in spine {
        if !(p[0].is_finite() && p[1].is_finite() && p[2].is_finite()) {
            continue;
        }
        if pts.last().is_none_or(|&prev| dist_sq3(prev, p) > 1e-18) {
            pts.push(p);
        }
    }
    if closed && pts.len() >= 2 && dist_sq3(pts[0], *pts.last().unwrap()) <= 1e-12 {
        pts.pop();
    }
    pts
}

struct Frame3 {
    tangent: Vec3,
    right: Vec3,
    up: Vec3,
}

/// Compute Rotation-Minimizing Frames (double-reflection parallel transport, Wang et al. 2008)
/// along a sampled 3D spine so there are no sudden Frenet flips at inflection points.
fn compute_rmf_frames(pts: &[Vec3], closed: bool) -> Vec<Frame3> {
    let n = pts.len();
    let mut tangents = Vec::with_capacity(n);
    for i in 0..n {
        let dir = if closed {
            sub3(pts[(i + 1) % n], pts[(i + n - 1) % n])
        } else if i == 0 {
            sub3(pts[1], pts[0])
        } else if i + 1 == n {
            sub3(pts[n - 1], pts[n - 2])
        } else {
            sub3(pts[i + 1], pts[i - 1])
        };
        tangents.push(normalize3_or_z(dir));
    }

    let t0 = tangents[0];
    let ref_up = if dot3(t0, [0.0, 0.0, 1.0]).abs() > 0.99 {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let r0 = normalize3_or_z(cross3(ref_up, t0));
    let s0 = cross3(t0, r0);

    let mut frames = Vec::with_capacity(n);
    frames.push(Frame3 {
        tangent: t0,
        right: r0,
        up: s0,
    });

    for i in 0..(n - 1) {
        let prev = &frames[i];
        let v1 = sub3(pts[i + 1], pts[i]);
        let c1 = dot3(v1, v1);
        let t_next = tangents[i + 1];
        if c1 < 1e-18 {
            frames.push(Frame3 {
                tangent: t_next,
                right: prev.right,
                up: prev.up,
            });
            continue;
        }
        let d_r = dot3(v1, prev.right);
        let r_l = sub3(prev.right, scale3(v1, 2.0 * d_r / c1));
        let d_t = dot3(v1, prev.tangent);
        let t_l = sub3(prev.tangent, scale3(v1, 2.0 * d_t / c1));
        let v2 = sub3(t_next, t_l);
        let c2 = dot3(v2, v2);
        let r_next_raw = if c2 > 1e-18 {
            let d_v2 = dot3(v2, r_l);
            sub3(r_l, scale3(v2, 2.0 * d_v2 / c2))
        } else {
            r_l
        };
        let r_ortho = sub3(r_next_raw, scale3(t_next, dot3(r_next_raw, t_next)));
        let r_len = len3(r_ortho);
        let r_next = if r_len > 1e-12 {
            scale3(r_ortho, 1.0 / r_len)
        } else {
            let fallback = if dot3(t_next, [0.0, 0.0, 1.0]).abs() > 0.9 {
                [0.0, 1.0, 0.0]
            } else {
                [0.0, 0.0, 1.0]
            };
            normalize3_or_z(cross3(fallback, t_next))
        };
        let s_next = cross3(t_next, r_next);
        frames.push(Frame3 {
            tangent: t_next,
            right: r_next,
            up: s_next,
        });
    }

    // For closed loops, smoothly remove residual holonomy roll across the spine.
    if closed && n >= 3 {
        let last = &frames[n - 1];
        let v1 = sub3(pts[0], pts[n - 1]);
        let c1 = dot3(v1, v1);
        if c1 >= 1e-18 {
            let r_l = sub3(last.right, scale3(v1, 2.0 * dot3(v1, last.right) / c1));
            let t_l = sub3(last.tangent, scale3(v1, 2.0 * dot3(v1, last.tangent) / c1));
            let v2 = sub3(t0, t_l);
            let c2 = dot3(v2, v2);
            let r_end = if c2 > 1e-18 {
                sub3(r_l, scale3(v2, 2.0 * dot3(v2, r_l) / c2))
            } else {
                r_l
            };
            let r_end = normalize3_or_z(sub3(r_end, scale3(t0, dot3(r_end, t0))));
            let sin_a = dot3(cross3(r_end, r0), t0);
            let cos_a = dot3(r_end, r0).clamp(-1.0, 1.0);
            let total_roll = sin_a.atan2(cos_a);
            for (i, frame) in frames.iter_mut().enumerate() {
                let frac = i as f64 / n as f64;
                let a = total_roll * frac;
                let (sa, ca) = a.sin_cos();
                let new_r = add3(scale3(frame.right, ca), scale3(frame.up, sa));
                frame.right = normalize3_or_z(new_r);
                frame.up = cross3(frame.tangent, frame.right);
            }
        }
    }

    frames
}

fn cumulative_u(pts: &[Vec3], closed: bool) -> Vec<f64> {
    let n = pts.len();
    let mut acc = Vec::with_capacity(n);
    acc.push(0.0);
    let mut total = 0.0;
    for i in 1..n {
        total += len3(sub3(pts[i], pts[i - 1]));
        acc.push(total);
    }
    if closed && n >= 2 {
        total += len3(sub3(pts[0], pts[n - 1]));
    }
    if total > 1e-12 {
        for v in &mut acc {
            *v /= total;
        }
    } else if n > 1 {
        let denom = if closed { n as f64 } else { (n - 1) as f64 };
        for (i, v) in acc.iter_mut().enumerate() {
            *v = i as f64 / denom;
        }
    }
    acc
}

fn stitch_rings(
    rings: &[Vec<Vec3>],
    closed: bool,
    vertices: &mut Vec<Vec3>,
    normals: &mut Vec<[f32; 3]>,
    triangles: &mut Vec<[usize; 3]>,
) {
    let n_rings = rings.len();
    if n_rings < 2 {
        return;
    }
    let m = rings[0].len();
    if m < 3 {
        return;
    }

    // Compute smooth side normals per ring vertex.
    let base_idx = vertices.len();
    let mut acc_normals = vec![[0.0_f64; 3]; n_rings * m];
    let seg_count = if closed { n_rings } else { n_rings - 1 };

    for i in 0..seg_count {
        let i_next = (i + 1) % n_rings;
        for j in 0..m {
            let j_next = (j + 1) % m;
            let p00 = rings[i][j];
            let p10 = rings[i_next][j];
            let p11 = rings[i_next][j_next];
            let p01 = rings[i][j_next];

            let idx00 = i * m + j;
            let idx10 = i_next * m + j;
            let idx11 = i_next * m + j_next;
            let idx01 = i * m + j_next;

            triangles.push([base_idx + idx00, base_idx + idx01, base_idx + idx11]);
            triangles.push([base_idx + idx00, base_idx + idx11, base_idx + idx10]);

            let fn1 = cross3(sub3(p01, p00), sub3(p11, p00));
            let fn2 = cross3(sub3(p11, p00), sub3(p10, p00));
            let qn = add3(fn1, fn2);
            for idx in [idx00, idx10, idx11, idx01] {
                acc_normals[idx] = add3(acc_normals[idx], qn);
            }
        }
    }

    for ring in rings {
        vertices.extend_from_slice(ring);
    }
    for n_vec in acc_normals {
        normals.push(to_f32_3(normalize3_or_z(n_vec)));
    }
}

fn push_sweep_cap(
    poly: &Polygon2D,
    ring_pts: &[Vec3],
    normal: Vec3,
    flip: bool,
    vertices: &mut Vec<Vec3>,
    normals: &mut Vec<[f32; 3]>,
    triangles: &mut Vec<[usize; 3]>,
) {
    let (_cap_verts, cap_tris) = triangulate_polygon(poly);
    if cap_tris.is_empty() {
        return;
    }
    let m = ring_pts.len();
    let n_f32 = to_f32_3(normalize3_or_z(normal));
    let base = vertices.len();
    vertices.extend_from_slice(ring_pts);
    normals.resize(base + m, n_f32);
    for tri in cap_tris {
        if tri[0] >= m || tri[1] >= m || tri[2] >= m {
            continue;
        }
        if flip {
            triangles.push([base + tri[0], base + tri[2], base + tri[1]]);
        } else {
            triangles.push([base + tri[0], base + tri[1], base + tri[2]]);
        }
    }
}

/// Sweep a 2D closed profile along a sampled 3D spine using Rotation-Minimizing Frames.
///
/// - `twist`: progressive roll in radians from start (`u=0`) to end (`u=1`).
/// - `taper`: end scale multiplier (`1.0` keeps constant cross-section).
/// - `closed`: connect the final spine ring back to the first ring.
/// - `caps`: emit triangulated start/end caps when `!closed`.
pub fn mesh_sweep(
    profile: &BezPath,
    spine: &[Vec3],
    twist: f64,
    taper: f64,
    closed: bool,
    caps: bool,
) -> SpatialMesh {
    let pts = clean_spine(spine, closed);
    if pts.len() < 2 || (closed && pts.len() < 3) {
        return empty_mesh();
    }

    let mut polys = bezpath_to_polygons(profile, PROFILE_FLATTEN_TOL);
    if polys.is_empty() {
        return empty_mesh();
    }
    // Use the largest-area polygon's outer ring for the sweep skin and cap.
    polys.sort_by(|a, b| {
        ring_signed_area(&b.outer).abs().total_cmp(&ring_signed_area(&a.outer).abs())
    });
    let mut poly = polys.remove(0);
    poly.holes.clear();
    if ring_signed_area(&poly.outer) < 0.0 {
        poly.outer.reverse();
    }
    if poly.outer.len() < 3 {
        return empty_mesh();
    }

    let frames = compute_rmf_frames(&pts, closed);
    let u_vals = cumulative_u(&pts, closed);
    let twist = if twist.is_finite() { twist } else { 0.0 };
    let taper = if taper.is_finite() {
        taper.max(0.0)
    } else {
        1.0
    };

    let mut rings: Vec<Vec<Vec3>> = Vec::with_capacity(pts.len());
    for (i, (&origin, frame)) in pts.iter().zip(frames.iter()).enumerate() {
        let u = u_vals[i];
        let s = (1.0 - u) + u * taper;
        let (sa, ca) = (twist * u).sin_cos();
        let r_rot = add3(scale3(frame.right, ca), scale3(frame.up, sa));
        let u_rot = sub3(scale3(frame.up, ca), scale3(frame.right, sa));

        let mut ring = Vec::with_capacity(poly.outer.len());
        for &[px, py] in &poly.outer {
            let v = add3(origin, add3(scale3(r_rot, px * s), scale3(u_rot, py * s)));
            ring.push(v);
        }
        rings.push(ring);
    }

    let mut vertices = Vec::new();
    let mut normals = Vec::new();
    let mut triangles = Vec::new();

    stitch_rings(&rings, closed, &mut vertices, &mut normals, &mut triangles);

    if caps && !closed {
        let last = rings.len() - 1;
        let end_scale = taper;
        // Start cap (normal points opposite tangent at u=0).
        push_sweep_cap(
            &poly,
            &rings[0],
            scale3(frames[0].tangent, -1.0),
            true,
            &mut vertices,
            &mut normals,
            &mut triangles,
        );
        // End cap (skip if tapered to a zero-area point).
        if end_scale > 1e-6 {
            push_sweep_cap(
                &poly,
                &rings[last],
                frames[last].tangent,
                false,
                &mut vertices,
                &mut normals,
                &mut triangles,
            );
        }
    }

    let mut mesh = build_spatial_mesh(vertices, triangles, Some(normals));
    orient_mesh_outward(&mut mesh);
    mesh
}

fn ring_centroid(ring: &[Vec3]) -> Vec3 {
    let mut sum = [0.0, 0.0, 0.0];
    if ring.is_empty() {
        return sum;
    }
    for &p in ring {
        sum = add3(sum, p);
    }
    let inv = 1.0 / ring.len() as f64;
    scale3(sum, inv)
}

/// Newell's method normal for a 3D closed polygon ring.
fn ring_normal(ring: &[Vec3]) -> Vec3 {
    let n = ring.len();
    let mut acc = [0.0, 0.0, 0.0];
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        acc[0] += (a[1] - b[1]) * (a[2] + b[2]);
        acc[1] += (a[2] - b[2]) * (a[0] + b[0]);
        acc[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    normalize3_or_z(acc)
}

/// Resample a closed 3D polyline ring to `target_len` evenly spaced vertices by arc length.
fn resample_closed_ring_3d(ring: &[Vec3], target_len: usize) -> Vec<Vec3> {
    let n = ring.len();
    if n == 0 || target_len == 0 {
        return Vec::new();
    }
    if n == target_len {
        return ring.to_vec();
    }
    let mut cum = Vec::with_capacity(n + 1);
    cum.push(0.0);
    let mut total = 0.0;
    for i in 0..n {
        total += len3(sub3(ring[(i + 1) % n], ring[i]));
        cum.push(total);
    }
    if total < 1e-12 {
        return vec![ring[0]; target_len];
    }
    let mut out = Vec::with_capacity(target_len);
    let mut seg = 0;
    for k in 0..target_len {
        let target_d = total * (k as f64 / target_len as f64);
        while seg + 1 < n && cum[seg + 1] < target_d {
            seg += 1;
        }
        let seg_len = cum[seg + 1] - cum[seg];
        let local_t = if seg_len > 1e-12 {
            ((target_d - cum[seg]) / seg_len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(lerp3(ring[seg], ring[(seg + 1) % n], local_t));
    }
    out
}

/// Cyclically shift (and optionally reverse) `candidate` to minimize vertex-to-vertex squared distance
/// against `reference`, eliminating bow-ties and unintended longitudinal twists.
fn align_ring_min_twist(reference: &[Vec3], candidate: &mut [Vec3]) {
    let m = reference.len();
    if m < 3 || candidate.len() != m {
        return;
    }
    let mut best_shift = 0usize;
    let mut best_reverse = false;
    let mut best_cost = f64::INFINITY;

    for reverse in [false, true] {
        for shift in 0..m {
            let mut cost = 0.0;
            for (j, &ref_pt) in reference.iter().enumerate().take(m) {
                let c_idx = if reverse {
                    (m + shift - j) % m
                } else {
                    (shift + j) % m
                };
                cost += dist_sq3(ref_pt, candidate[c_idx]);
                if cost >= best_cost {
                    break;
                }
            }
            if cost < best_cost {
                best_cost = cost;
                best_shift = shift;
                best_reverse = reverse;
            }
        }
    }

    let orig = candidate.to_owned();
    for (j, slot) in candidate.iter_mut().enumerate() {
        let c_idx = if best_reverse {
            (m + best_shift - j) % m
        } else {
            (best_shift + j) % m
        };
        *slot = orig[c_idx];
    }
}

fn catmull_rom3(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f64) -> Vec3 {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        0.5 * ((2.0 * p1[0])
            + (-p0[0] + p2[0]) * t
            + (2.0 * p0[0] - 5.0 * p1[0] + 4.0 * p2[0] - p3[0]) * t2
            + (-p0[0] + 3.0 * p1[0] - 3.0 * p2[0] + p3[0]) * t3),
        0.5 * ((2.0 * p1[1])
            + (-p0[1] + p2[1]) * t
            + (2.0 * p0[1] - 5.0 * p1[1] + 4.0 * p2[1] - p3[1]) * t2
            + (-p0[1] + 3.0 * p1[1] - 3.0 * p2[1] + p3[1]) * t3),
        0.5 * ((2.0 * p1[2])
            + (-p0[2] + p2[2]) * t
            + (2.0 * p0[2] - 5.0 * p1[2] + 4.0 * p2[2] - p3[2]) * t2
            + (-p0[2] + 3.0 * p1[2] - 3.0 * p2[2] + p3[2]) * t3),
    ]
}

fn push_loft_cap(
    ring_pts: &[Vec3],
    outward_normal: Vec3,
    vertices: &mut Vec<Vec3>,
    normals: &mut Vec<[f32; 3]>,
    triangles: &mut Vec<[usize; 3]>,
) {
    let m = ring_pts.len();
    if m < 3 {
        return;
    }
    let centroid = ring_centroid(ring_pts);
    let n = normalize3_or_z(outward_normal);
    let ref_up = if dot3(n, [0.0, 0.0, 1.0]).abs() > 0.99 {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let u = normalize3_or_z(cross3(ref_up, n));
    let v = cross3(n, u);

    let mut outer_2d = Vec::with_capacity(m);
    for &p in ring_pts {
        let d = sub3(p, centroid);
        outer_2d.push([dot3(d, u), dot3(d, v)]);
    }
    let flip = ring_signed_area(&outer_2d) < 0.0;
    if flip {
        outer_2d.reverse();
    }
    let poly = Polygon2D {
        outer: outer_2d,
        holes: Vec::new(),
    };
    let (_cap_verts, cap_tris) = triangulate_polygon(&poly);
    let n_f32 = to_f32_3(n);
    let base = vertices.len();
    vertices.extend_from_slice(ring_pts);
    normals.resize(base + m, n_f32);
    for tri in cap_tris {
        if tri[0] >= m || tri[1] >= m || tri[2] >= m {
            continue;
        }
        let map_idx = |i: usize| if flip { m - 1 - i } else { i };
        let i0 = map_idx(tri[0]);
        let i1 = map_idx(tri[1]);
        let i2 = map_idx(tri[2]);
        triangles.push([base + i0, base + i1, base + i2]);
    }
}

/// Smoothly loft a watertight 3D solid across two or more ordered 3D-posed closed contours.
///
/// - `segments`: longitudinal subdivisions between each pair of consecutive sections.
/// - `smooth`: when `true`, use Catmull-Rom cubic interpolation; when `false`, linear.
/// - `closed`: connect the last section back to the first section.
/// - `caps`: emit earcut-triangulated start/end caps when `!closed`.
pub fn mesh_loft(
    sections: &[Vec<Vec3>],
    segments: usize,
    smooth: bool,
    closed: bool,
    caps: bool,
) -> SpatialMesh {
    let valid: Vec<&Vec<Vec3>> = sections.iter().filter(|s| s.len() >= 3).collect();
    if valid.len() < 2 {
        return empty_mesh();
    }
    let m = valid.iter().map(|s| s.len()).max().unwrap_or(0).clamp(3, MAX_LOFT_RING_VERTS);

    let mut aligned: Vec<Vec<Vec3>> = Vec::with_capacity(valid.len());
    for (i, sec) in valid.iter().enumerate() {
        let mut ring = resample_closed_ring_3d(sec, m);
        if i > 0 {
            align_ring_min_twist(&aligned[i - 1], &mut ring);
        }
        aligned.push(ring);
    }

    let k = aligned.len();
    let segs = segments.max(1);
    let span_count = if closed { k } else { k - 1 };

    let mut rings: Vec<Vec<Vec3>> = Vec::with_capacity(span_count * segs + 1);
    for s in 0..span_count {
        let i1 = s;
        let i2 = (s + 1) % k;
        let i0 = if closed {
            (s + k - 1) % k
        } else {
            s.saturating_sub(1)
        };
        let i3 = if closed {
            (s + 2) % k
        } else {
            (s + 2).min(k - 1)
        };

        let steps = if s + 1 == span_count && !closed {
            segs + 1
        } else {
            segs
        };
        for step in 0..steps {
            let t = step as f64 / segs as f64;
            let ring: Vec<Vec3> = if smooth && k >= 2 {
                aligned[i0]
                    .iter()
                    .zip(&aligned[i1])
                    .zip(&aligned[i2])
                    .zip(&aligned[i3])
                    .map(|(((a, b), c), d)| catmull_rom3(*a, *b, *c, *d, t))
                    .collect()
            } else {
                aligned[i1]
                    .iter()
                    .zip(&aligned[i2])
                    .map(|(b, c)| lerp3(*b, *c, t))
                    .collect()
            };
            rings.push(ring);
        }
    }

    let mut vertices = Vec::new();
    let mut normals = Vec::new();
    let mut triangles = Vec::new();

    stitch_rings(&rings, closed, &mut vertices, &mut normals, &mut triangles);

    if caps && !closed {
        let first_c = ring_centroid(&rings[0]);
        let next_c = ring_centroid(&rings[1]);
        let mut n_start = ring_normal(&rings[0]);
        if dot3(n_start, sub3(first_c, next_c)) < 0.0 {
            n_start = scale3(n_start, -1.0);
        }
        push_loft_cap(&rings[0], n_start, &mut vertices, &mut normals, &mut triangles);

        let last = rings.len() - 1;
        let last_c = ring_centroid(&rings[last]);
        let prev_c = ring_centroid(&rings[last - 1]);
        let mut n_end = ring_normal(&rings[last]);
        if dot3(n_end, sub3(last_c, prev_c)) < 0.0 {
            n_end = scale3(n_end, -1.0);
        }
        push_loft_cap(&rings[last], n_end, &mut vertices, &mut normals, &mut triangles);
    }

    let mut mesh = build_spatial_mesh(vertices, triangles, Some(normals));
    orient_mesh_outward(&mut mesh);
    mesh
}
