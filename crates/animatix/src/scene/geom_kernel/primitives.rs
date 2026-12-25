//! Closed-manifold 3D procedural `SpatialMesh` generators.
//!
//! Every generator produces a watertight, outward-winding (positive signed volume)
//! Z-up triangle mesh with finite `[f64; 3]` vertices, unit `[f32; 3]` normals,
//! accurate `bounds`, and `buffer_origin`.

use std::f64::consts::{PI, TAU};

use kurbo::BezPath;

use crate::scene::SpatialMesh;

use super::math::{Vec2, Vec3, build_spatial_mesh, cross3, normalize3_or_z, sub3, to_f32_3};
use super::poly2d::{
    bezpath_to_polygons, flatten_bezpath_open, orient2d, ring_signed_area, triangulate_polygon,
};

/// Generate a centered axis-aligned box with dimensions `size = [sx, sy, sz]`
/// and crisp per-face sharp normals.
pub fn mesh_box(size: [f64; 3]) -> SpatialMesh {
    let hx = 0.5 * size[0].abs().max(1e-9);
    let hy = 0.5 * size[1].abs().max(1e-9);
    let hz = 0.5 * size[2].abs().max(1e-9);

    let faces: [([Vec3; 4], [f32; 3]); 6] = [
        // +Z top
        ([[-hx, -hy, hz], [hx, -hy, hz], [hx, hy, hz], [-hx, hy, hz]], [0.0, 0.0, 1.0]),
        // -Z bottom
        (
            [
                [-hx, hy, -hz],
                [hx, hy, -hz],
                [hx, -hy, -hz],
                [-hx, -hy, -hz],
            ],
            [0.0, 0.0, -1.0],
        ),
        // +X right
        ([[hx, -hy, -hz], [hx, hy, -hz], [hx, hy, hz], [hx, -hy, hz]], [1.0, 0.0, 0.0]),
        // -X left
        (
            [
                [-hx, hy, -hz],
                [-hx, -hy, -hz],
                [-hx, -hy, hz],
                [-hx, hy, hz],
            ],
            [-1.0, 0.0, 0.0],
        ),
        // +Y front
        ([[hx, hy, -hz], [-hx, hy, -hz], [-hx, hy, hz], [hx, hy, hz]], [0.0, 1.0, 0.0]),
        // -Y back
        (
            [
                [-hx, -hy, -hz],
                [hx, -hy, -hz],
                [hx, -hy, hz],
                [-hx, -hy, hz],
            ],
            [0.0, -1.0, 0.0],
        ),
    ];

    let mut vertices = Vec::with_capacity(24);
    let mut normals = Vec::with_capacity(24);
    let mut triangles = Vec::with_capacity(12);

    for (corners, n) in faces {
        let base = vertices.len();
        vertices.extend_from_slice(&corners);
        normals.extend_from_slice(&[n; 4]);
        triangles.push([base, base + 1, base + 2]);
        triangles.push([base, base + 2, base + 3]);
    }

    build_spatial_mesh(vertices, triangles, Some(normals))
}

/// Generate a centered chamfered (1-segment beveled) axis-aligned box with
/// dimensions `size = [sx, sy, sz]` and chamfer radius `bevel`.
///
/// `bevel` is clamped to `[0.0, 0.45 * min(sx, sy, sz)]`. When the clamped
/// bevel is `<= 1e-6`, delegates directly to [`mesh_box`].
/// Produces 44 triangles and 96 vertices with outward CCW winding.
pub fn mesh_beveled_box(size: [f64; 3], bevel: f64) -> SpatialMesh {
    let sx = size[0].abs().max(1e-9);
    let sy = size[1].abs().max(1e-9);
    let sz = size[2].abs().max(1e-9);
    let min_dim = sx.min(sy).min(sz);
    let b = bevel.clamp(0.0, 0.45 * min_dim);
    if !b.is_finite() || b <= 1e-6 {
        return mesh_box(size);
    }

    let hx = 0.5 * sx;
    let hy = 0.5 * sy;
    let hz = 0.5 * sz;
    let ix = hx - b;
    let iy = hy - b;
    let iz = hz - b;

    let mut vertices = Vec::with_capacity(96);
    let mut normals = Vec::with_capacity(96);
    let mut triangles = Vec::with_capacity(44);

    let mut push_quad = |c: [Vec3; 4], n_f64: Vec3| {
        let e1 = sub3(c[1], c[0]);
        let e2 = sub3(c[2], c[0]);
        let cr = cross3(e1, e2);
        let flip = cr[0] * n_f64[0] + cr[1] * n_f64[1] + cr[2] * n_f64[2] < 0.0;
        let ordered = if flip { [c[0], c[3], c[2], c[1]] } else { c };
        let n = to_f32_3(n_f64);
        let base = vertices.len();
        vertices.extend_from_slice(&ordered);
        normals.extend_from_slice(&[n; 4]);
        triangles.push([base, base + 1, base + 2]);
        triangles.push([base, base + 2, base + 3]);
    };

    // 6 main flat face quads (24 verts, 12 tris).
    push_quad([[-ix, -iy, hz], [ix, -iy, hz], [ix, iy, hz], [-ix, iy, hz]], [0.0, 0.0, 1.0]);
    push_quad(
        [
            [-ix, iy, -hz],
            [ix, iy, -hz],
            [ix, -iy, -hz],
            [-ix, -iy, -hz],
        ],
        [0.0, 0.0, -1.0],
    );
    push_quad([[hx, -iy, -iz], [hx, iy, -iz], [hx, iy, iz], [hx, -iy, iz]], [1.0, 0.0, 0.0]);
    push_quad(
        [
            [-hx, iy, -iz],
            [-hx, -iy, -iz],
            [-hx, -iy, iz],
            [-hx, iy, iz],
        ],
        [-1.0, 0.0, 0.0],
    );
    push_quad([[ix, hy, -iz], [-ix, hy, -iz], [-ix, hy, iz], [ix, hy, iz]], [0.0, 1.0, 0.0]);
    push_quad(
        [
            [-ix, -hy, -iz],
            [ix, -hy, -iz],
            [ix, -hy, iz],
            [-ix, -hy, iz],
        ],
        [0.0, -1.0, 0.0],
    );

    // 12 edge bevel quads (48 verts, 24 tris).
    let inv_s2 = std::f64::consts::FRAC_1_SQRT_2;
    for &(sa, sb) in &[(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        // X-Y edge bevel along Z.
        push_quad(
            [
                [sa * hx, sb * iy, -iz],
                [sa * hx, sb * iy, iz],
                [sa * ix, sb * hy, iz],
                [sa * ix, sb * hy, -iz],
            ],
            [sa * inv_s2, sb * inv_s2, 0.0],
        );
        // X-Z edge bevel along Y.
        push_quad(
            [
                [sa * hx, -iy, sb * iz],
                [sa * hx, iy, sb * iz],
                [sa * ix, iy, sb * hz],
                [sa * ix, -iy, sb * hz],
            ],
            [sa * inv_s2, 0.0, sb * inv_s2],
        );
        // Y-Z edge bevel along X.
        push_quad(
            [
                [-ix, sa * hy, sb * iz],
                [ix, sa * hy, sb * iz],
                [ix, sa * iy, sb * hz],
                [-ix, sa * iy, sb * hz],
            ],
            [0.0, sa * inv_s2, sb * inv_s2],
        );
    }

    // 8 corner bevel triangles (24 verts, 8 tris).
    let mut push_tri = |a: Vec3, b_pt: Vec3, c: Vec3, n_f64: Vec3| {
        let cr = cross3(sub3(b_pt, a), sub3(c, a));
        let flip = cr[0] * n_f64[0] + cr[1] * n_f64[1] + cr[2] * n_f64[2] < 0.0;
        let ordered = if flip { [a, c, b_pt] } else { [a, b_pt, c] };
        let n = to_f32_3(n_f64);
        let base = vertices.len();
        vertices.extend_from_slice(&ordered);
        normals.extend_from_slice(&[n; 3]);
        triangles.push([base, base + 1, base + 2]);
    };
    let inv_s3 = 1.0 / 3.0_f64.sqrt();
    for &sx_s in &[-1.0, 1.0] {
        for &sy_s in &[-1.0, 1.0] {
            for &sz_s in &[-1.0, 1.0] {
                push_tri(
                    [sx_s * hx, sy_s * iy, sz_s * iz],
                    [sx_s * ix, sy_s * hy, sz_s * iz],
                    [sx_s * ix, sy_s * iy, sz_s * hz],
                    [sx_s * inv_s3, sy_s * inv_s3, sz_s * inv_s3],
                );
            }
        }
    }

    build_spatial_mesh(vertices, triangles, Some(normals))
}

/// Generate a UV sphere centered at the origin with smooth outward normals
/// and watertight pole fans (no duplicate pole vertices or degenerate triangles).
pub fn mesh_sphere(radius: f64, lon_segs: usize, lat_segs: usize) -> SpatialMesh {
    let r = radius.abs().max(1e-9);
    let lon = lon_segs.max(3);
    let lat = lat_segs.max(2);

    let ring_count = lat - 1;
    let mut vertices = Vec::with_capacity(2 + ring_count * lon);
    let mut normals = Vec::with_capacity(2 + ring_count * lon);
    let mut triangles = Vec::with_capacity(2 * lon + 2 * (ring_count.saturating_sub(1)) * lon);

    // North pole (+Z) = 0, South pole (-Z) = 1.
    vertices.push([0.0, 0.0, r]);
    normals.push([0.0, 0.0, 1.0]);
    vertices.push([0.0, 0.0, -r]);
    normals.push([0.0, 0.0, -1.0]);

    for iy in 1..lat {
        let phi = PI * (iy as f64) / (lat as f64);
        let sin_p = phi.sin();
        let cos_p = phi.cos();
        for ix in 0..lon {
            let theta = TAU * (ix as f64) / (lon as f64);
            let nx = sin_p * theta.cos();
            let ny = sin_p * theta.sin();
            let nz = cos_p;
            vertices.push([r * nx, r * ny, r * nz]);
            normals.push([nx as f32, ny as f32, nz as f32]);
        }
    }

    let ring_vert = |iy: usize, ix: usize| -> usize { 2 + iy * lon + (ix % lon) };

    // Top cap fan around north pole (0).
    for ix in 0..lon {
        let v0 = ring_vert(0, ix);
        let v1 = ring_vert(0, ix + 1);
        triangles.push([0, v0, v1]);
    }

    // Middle latitude quads.
    for iy in 0..ring_count.saturating_sub(1) {
        for ix in 0..lon {
            let a = ring_vert(iy, ix);
            let b = ring_vert(iy + 1, ix);
            let c = ring_vert(iy + 1, ix + 1);
            let d = ring_vert(iy, ix + 1);
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        }
    }

    // Bottom cap fan around south pole (1).
    let last_ring = ring_count - 1;
    for ix in 0..lon {
        let v0 = ring_vert(last_ring, ix);
        let v1 = ring_vert(last_ring, ix + 1);
        triangles.push([1, v1, v0]);
    }

    build_spatial_mesh(vertices, triangles, Some(normals))
}

/// Generate a Z-aligned cylinder, frustum, or cone centered at `z = 0` (`z in [-h/2, +h/2]`).
///
/// Handles:
/// - `top_radius == 0.0` (cone): clean single apex fan, no degenerate top cap triangles.
/// - `bottom_radius == 0.0` (inverted cone): clean single bottom apex fan.
/// - `0 < top_radius < bottom_radius` (frustum) and `top_radius == bottom_radius` (cylinder):
///   smooth side normals with sharp cap crease separation.
pub fn mesh_cylinder(bottom_radius: f64, top_radius: f64, height: f64, segs: usize) -> SpatialMesh {
    if !(bottom_radius.is_finite() && top_radius.is_finite() && height.is_finite()) {
        return build_spatial_mesh(Vec::new(), Vec::new(), Some(Vec::new()));
    }
    let rb = bottom_radius.max(0.0);
    let rt = top_radius.max(0.0);
    let h = height.abs().max(1e-9);
    let n = segs.max(3);
    let z_bot = -0.5 * h;
    let z_top = 0.5 * h;

    if rb < 1e-12 && rt < 1e-12 {
        return build_spatial_mesh(Vec::new(), Vec::new(), Some(Vec::new()));
    }

    let mut vertices = Vec::new();
    let mut normals = Vec::new();
    let mut triangles = Vec::new();

    // Outward slope normal component along Z for tapered sides.
    let dr = rb - rt;
    let slope_len = (h * h + dr * dr).sqrt();
    let nr_scale = h / slope_len;
    let nz_slope = dr / slope_len;

    let cos_sin: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let a = TAU * (i as f64) / (n as f64);
            (a.cos(), a.sin())
        })
        .collect();

    if rt < 1e-12 {
        // Cone with apex at z_top.
        let bot_start = vertices.len();
        for &(c, s) in &cos_sin {
            vertices.push([rb * c, rb * s, z_bot]);
            normals.push([
                (c * nr_scale) as f32,
                (s * nr_scale) as f32,
                nz_slope as f32,
            ]);
        }
        // Per-segment apex vertices so each lateral triangle gets an accurate side normal,
        // while keeping apex position exact for manifoldness.
        for i in 0..n {
            let i_next = (i + 1) % n;
            let mid_angle = TAU * (i as f64 + 0.5) / (n as f64);
            let apex_idx = vertices.len();
            vertices.push([0.0, 0.0, z_top]);
            normals.push([
                (mid_angle.cos() * nr_scale) as f32,
                (mid_angle.sin() * nr_scale) as f32,
                nz_slope as f32,
            ]);
            triangles.push([bot_start + i, bot_start + i_next, apex_idx]);
        }
    } else if rb < 1e-12 {
        // Inverted cone with apex at z_bot.
        let top_start = vertices.len();
        for &(c, s) in &cos_sin {
            vertices.push([rt * c, rt * s, z_top]);
            normals.push([
                (c * nr_scale) as f32,
                (s * nr_scale) as f32,
                nz_slope as f32,
            ]);
        }
        for i in 0..n {
            let i_next = (i + 1) % n;
            let mid_angle = TAU * (i as f64 + 0.5) / (n as f64);
            let apex_idx = vertices.len();
            vertices.push([0.0, 0.0, z_bot]);
            normals.push([
                (mid_angle.cos() * nr_scale) as f32,
                (mid_angle.sin() * nr_scale) as f32,
                nz_slope as f32,
            ]);
            triangles.push([apex_idx, top_start + i_next, top_start + i]);
        }
    } else {
        // Cylinder or Frustum lateral wall.
        let bot_start = vertices.len();
        for &(c, s) in &cos_sin {
            vertices.push([rb * c, rb * s, z_bot]);
            normals.push([
                (c * nr_scale) as f32,
                (s * nr_scale) as f32,
                nz_slope as f32,
            ]);
        }
        let top_start = vertices.len();
        for &(c, s) in &cos_sin {
            vertices.push([rt * c, rt * s, z_top]);
            normals.push([
                (c * nr_scale) as f32,
                (s * nr_scale) as f32,
                nz_slope as f32,
            ]);
        }
        for i in 0..n {
            let i_next = (i + 1) % n;
            let b0 = bot_start + i;
            let b1 = bot_start + i_next;
            let t0 = top_start + i;
            let t1 = top_start + i_next;
            triangles.push([b0, b1, t1]);
            triangles.push([b0, t1, t0]);
        }
    }

    // Bottom cap (-Z normal, CW when viewed from +Z -> outward -Z).
    if rb >= 1e-12 {
        let center_idx = vertices.len();
        vertices.push([0.0, 0.0, z_bot]);
        normals.push([0.0, 0.0, -1.0]);
        let cap_start = vertices.len();
        for &(c, s) in &cos_sin {
            vertices.push([rb * c, rb * s, z_bot]);
            normals.push([0.0, 0.0, -1.0]);
        }
        for i in 0..n {
            let i_next = (i + 1) % n;
            triangles.push([center_idx, cap_start + i_next, cap_start + i]);
        }
    }

    // Top cap (+Z normal, CCW when viewed from +Z -> outward +Z).
    if rt >= 1e-12 {
        let center_idx = vertices.len();
        vertices.push([0.0, 0.0, z_top]);
        normals.push([0.0, 0.0, 1.0]);
        let cap_start = vertices.len();
        for &(c, s) in &cos_sin {
            vertices.push([rt * c, rt * s, z_top]);
            normals.push([0.0, 0.0, 1.0]);
        }
        for i in 0..n {
            let i_next = (i + 1) % n;
            triangles.push([center_idx, cap_start + i, cap_start + i_next]);
        }
    }

    build_spatial_mesh(vertices, triangles, Some(normals))
}

/// Generate a closed torus lying in the XY plane (axis along Z) with smooth outward normals.
pub fn mesh_torus(
    major_radius: f64,
    minor_radius: f64,
    major_segs: usize,
    minor_segs: usize,
) -> SpatialMesh {
    let r_maj = major_radius.abs().max(1e-6);
    let r_min = minor_radius.abs().min(r_maj * 0.999).max(1e-9);
    let u_segs = major_segs.max(3);
    let v_segs = minor_segs.max(3);

    let mut vertices = Vec::with_capacity(u_segs * v_segs);
    let mut normals = Vec::with_capacity(u_segs * v_segs);
    let mut triangles = Vec::with_capacity(2 * u_segs * v_segs);

    for iu in 0..u_segs {
        let u = TAU * (iu as f64) / (u_segs as f64);
        let (su, cu) = u.sin_cos();
        for iv in 0..v_segs {
            let v = TAU * (iv as f64) / (v_segs as f64);
            let (sv, cv) = v.sin_cos();
            let ring_r = r_maj + r_min * cv;
            let p = [ring_r * cu, ring_r * su, r_min * sv];
            let n = [cv * cu, cv * su, sv];
            vertices.push(p);
            normals.push(to_f32_3(n));
        }
    }

    let idx = |iu: usize, iv: usize| -> usize { (iu % u_segs) * v_segs + (iv % v_segs) };

    for iu in 0..u_segs {
        for iv in 0..v_segs {
            let a = idx(iu, iv);
            let b = idx(iu + 1, iv);
            let c = idx(iu + 1, iv + 1);
            let d = idx(iu, iv + 1);
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        }
    }

    build_spatial_mesh(vertices, triangles, Some(normals))
}

/// Extrude a 2D `kurbo::BezPath` profile (supporting holes and multiple contours)
/// along Z centered at `z = 0` (`z in [-depth/2, +depth/2]`) with optional chamfer bevel.
pub fn mesh_extrude(profile: &BezPath, depth: f64, bevel: f64, flatten_tol: f64) -> SpatialMesh {
    let polys = bezpath_to_polygons(profile, flatten_tol);
    let d = depth.abs().max(1e-9);
    let b = bevel.clamp(0.0, d * 0.45);
    let z0 = -0.5 * d;
    let z1 = 0.5 * d;

    if polys.is_empty() {
        return build_spatial_mesh(Vec::new(), Vec::new(), Some(Vec::new()));
    }

    let mut vertices: Vec<Vec3> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut triangles: Vec<[usize; 3]> = Vec::new();

    for poly in &polys {
        if b > 1e-7 {
            // Inset outer ring and outset holes by `b` for chamfered front/back caps.
            let cap_outer = offset_ring(&poly.outer, -b);
            let cap_holes: Vec<Vec<Vec2>> = poly.holes.iter().map(|h| offset_ring(h, -b)).collect();
            let cap_poly = super::poly2d::Polygon2D {
                outer: cap_outer.clone(),
                holes: cap_holes.clone(),
            };

            let cap_valid = cap_outer.len() == poly.outer.len()
                && ring_signed_area(&cap_outer) > 1e-10
                && cap_holes
                    .iter()
                    .zip(poly.holes.iter())
                    .all(|(ch, h)| ch.len() == h.len() && ring_signed_area(ch) < -1e-10);

            if cap_valid {
                let z_b0 = z0 + b;
                let z_b1 = z1 - b;
                // Caps at z0 and z1 use inset cap_poly.
                emit_extrude_caps(&cap_poly, z0, z1, &mut vertices, &mut normals, &mut triangles);

                // Side rings: bottom bevel (z0 -> z_b0), vertical wall (z_b0 -> z_b1), top bevel (z_b1 -> z1).
                for (orig, inset) in std::iter::once((&poly.outer, &cap_outer))
                    .chain(poly.holes.iter().zip(cap_holes.iter()))
                {
                    emit_ring_strip(
                        inset,
                        z0,
                        orig,
                        z_b0,
                        &mut vertices,
                        &mut normals,
                        &mut triangles,
                    );
                    if z_b1 - z_b0 > 1e-9 {
                        emit_ring_strip(
                            orig,
                            z_b0,
                            orig,
                            z_b1,
                            &mut vertices,
                            &mut normals,
                            &mut triangles,
                        );
                    }
                    emit_ring_strip(
                        orig,
                        z_b1,
                        inset,
                        z1,
                        &mut vertices,
                        &mut normals,
                        &mut triangles,
                    );
                }
                continue;
            }
        }

        // Standard (unbeveled) extrusion.
        emit_extrude_caps(poly, z0, z1, &mut vertices, &mut normals, &mut triangles);
        for ring in std::iter::once(&poly.outer).chain(poly.holes.iter()) {
            emit_ring_strip(ring, z0, ring, z1, &mut vertices, &mut normals, &mut triangles);
        }
    }

    build_spatial_mesh(vertices, triangles, Some(normals))
}

fn emit_extrude_caps(
    poly: &super::poly2d::Polygon2D,
    z0: f64,
    z1: f64,
    vertices: &mut Vec<Vec3>,
    normals: &mut Vec<[f32; 3]>,
    triangles: &mut Vec<[usize; 3]>,
) {
    let (coords, tris) = triangulate_polygon(poly);
    if tris.is_empty() {
        return;
    }
    // Top cap (+Z, CCW).
    let top_base = vertices.len();
    for &p in &coords {
        vertices.push([p[0], p[1], z1]);
        normals.push([0.0, 0.0, 1.0]);
    }
    for &[i0, i1, i2] in &tris {
        triangles.push([top_base + i0, top_base + i1, top_base + i2]);
    }
    // Bottom cap (-Z, reversed winding).
    let bot_base = vertices.len();
    for &p in &coords {
        vertices.push([p[0], p[1], z0]);
        normals.push([0.0, 0.0, -1.0]);
    }
    for &[i0, i1, i2] in &tris {
        triangles.push([bot_base + i0, bot_base + i2, bot_base + i1]);
    }
}

/// Emit a flat-shaded quad strip between two synchronized 2D rings at `z_lo` and `z_hi`.
/// Assumes CCW outer rings and CW hole rings so outward winding is always `[a0, a1, b1]`, `[a0, b1, b0]`.
fn emit_ring_strip(
    ring_lo: &[Vec2],
    z_lo: f64,
    ring_hi: &[Vec2],
    z_hi: f64,
    vertices: &mut Vec<Vec3>,
    normals: &mut Vec<[f32; 3]>,
    triangles: &mut Vec<[usize; 3]>,
) {
    let n = ring_lo.len().min(ring_hi.len());
    for i in 0..n {
        let j = (i + 1) % n;
        let a0 = [ring_lo[i][0], ring_lo[i][1], z_lo];
        let a1 = [ring_lo[j][0], ring_lo[j][1], z_lo];
        let b1 = [ring_hi[j][0], ring_hi[j][1], z_hi];
        let b0 = [ring_hi[i][0], ring_hi[i][1], z_hi];
        let fnrm = normalize3_or_z(cross3(sub3(a1, a0), sub3(b1, a0)));
        let nf = to_f32_3(fnrm);
        let base = vertices.len();
        vertices.extend_from_slice(&[a0, a1, b1, b0]);
        normals.extend_from_slice(&[nf; 4]);
        triangles.push([base, base + 1, base + 2]);
        triangles.push([base, base + 2, base + 3]);
    }
}

/// Miter-offset a closed ring inward (negative `delta`) or outward (positive `delta`)
/// along the right-hand normal of each directed edge (so CCW outer rings inset for `delta < 0`,
/// and CW hole rings outset for `delta < 0`).
fn offset_ring(ring: &[Vec2], delta: f64) -> Vec<Vec2> {
    let n = ring.len();
    if n < 3 {
        return ring.to_vec();
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let prev = ring[(i + n - 1) % n];
        let curr = ring[i];
        let next = ring[(i + 1) % n];

        let e0 = [curr[0] - prev[0], curr[1] - prev[1]];
        let e1 = [next[0] - curr[0], next[1] - curr[1]];
        let l0 = e0[0].hypot(e0[1]).max(1e-12);
        let l1 = e1[0].hypot(e1[1]).max(1e-12);
        // Right-hand outward normal for CCW ring: (ey, -ex) / len.
        let n0 = [e0[1] / l0, -e0[0] / l0];
        let n1 = [e1[1] / l1, -e1[0] / l1];

        let bx = n0[0] + n1[0];
        let by = n0[1] + n1[1];
        let blen = bx.hypot(by);
        if blen < 1e-9 {
            out.push([curr[0] + n0[0] * delta, curr[1] + n0[1] * delta]);
        } else {
            let bn = [bx / blen, by / blen];
            let cos_half = (bn[0] * n0[0] + bn[1] * n0[1]).max(0.35);
            let scale = delta / cos_half;
            out.push([curr[0] + bn[0] * scale, curr[1] + bn[1] * scale]);
        }
    }
    out
}

/// Revolve a 2D `(r, z)` profile around the Z axis by `sweep_deg` degrees (clamped to `(0, 360]`).
///
/// - Points with `r < 0` are clamped to `r = 0`.
/// - If the profile is open and its endpoints do not lie on the Z axis (`r > 0`), it is
///   automatically closed to the Z axis so the resulting solid is watertight.
/// - When `sweep_deg < 360.0`, watertight planar start (`theta = 0`) and end (`theta = sweep`)
///   caps are generated by triangulating the `(r, z)` profile polygon!
pub fn mesh_lathe(profile: &BezPath, sweep_deg: f64, segs: usize, flatten_tol: f64) -> SpatialMesh {
    let Some(pts) = build_lathe_section(profile, flatten_tol) else {
        return build_spatial_mesh(Vec::new(), Vec::new(), Some(Vec::new()));
    };

    let sweep_clamped = sweep_deg.clamp(1.0, 360.0);
    let full_turn = (360.0 - sweep_clamped).abs() < 1e-6;
    let sweep_rad = if full_turn {
        TAU
    } else {
        sweep_clamped.to_radians()
    };
    let steps = segs.max(3);
    let m = pts.len();

    let mut vertices: Vec<Vec3> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut triangles: Vec<[usize; 3]> = Vec::new();

    // Revolve each segment of `pts` around Z.
    // Skip axis segments where both endpoints have r ≈ 0 (they have zero area).
    for k in 0..m {
        let p0 = pts[k];
        let p1 = pts[(k + 1) % m];
        if p0[0] < 1e-10 && p1[0] < 1e-10 {
            continue;
        }
        // Outward 2D normal in (r, z) plane for CCW edge p0 -> p1 is (dz, -dr).
        let dr = p1[0] - p0[0];
        let dz = p1[1] - p0[1];
        let elen = dr.hypot(dz);
        if elen < 1e-12 {
            continue;
        }
        let nr = dz / elen;
        let nz = -dr / elen;

        let ring_count = if full_turn { steps } else { steps + 1 };

        if p0[0] < 1e-10 {
            // Triangle fan from pole at p0 to ring at p1.
            let pole_idx = vertices.len();
            vertices.push([0.0, 0.0, p0[1]]);
            normals.push([0.0, 0.0, if nz >= 0.0 { 1.0 } else { -1.0 }]);

            let ring_base = vertices.len();
            for i in 0..ring_count {
                let th = sweep_rad * (i as f64) / (steps as f64);
                let (st, ct) = th.sin_cos();
                vertices.push([p1[0] * ct, p1[0] * st, p1[1]]);
                normals.push([(nr * ct) as f32, (nr * st) as f32, nz as f32]);
            }
            for i in 0..steps {
                let i_next = if full_turn { (i + 1) % steps } else { i + 1 };
                triangles.push([pole_idx, ring_base + i_next, ring_base + i]);
            }
        } else if p1[0] < 1e-10 {
            // Triangle fan from ring at p0 to pole at p1.
            let pole_idx = vertices.len();
            vertices.push([0.0, 0.0, p1[1]]);
            normals.push([0.0, 0.0, if nz >= 0.0 { 1.0 } else { -1.0 }]);

            let ring_base = vertices.len();
            for i in 0..ring_count {
                let th = sweep_rad * (i as f64) / (steps as f64);
                let (st, ct) = th.sin_cos();
                vertices.push([p0[0] * ct, p0[0] * st, p0[1]]);
                normals.push([(nr * ct) as f32, (nr * st) as f32, nz as f32]);
            }
            for i in 0..steps {
                let i_next = if full_turn { (i + 1) % steps } else { i + 1 };
                triangles.push([ring_base + i, ring_base + i_next, pole_idx]);
            }
        } else {
            // Quad strip between p0 and p1.
            let r0_base = vertices.len();
            for i in 0..ring_count {
                let th = sweep_rad * (i as f64) / (steps as f64);
                let (st, ct) = th.sin_cos();
                vertices.push([p0[0] * ct, p0[0] * st, p0[1]]);
                normals.push([(nr * ct) as f32, (nr * st) as f32, nz as f32]);
            }
            let r1_base = vertices.len();
            for i in 0..ring_count {
                let th = sweep_rad * (i as f64) / (steps as f64);
                let (st, ct) = th.sin_cos();
                vertices.push([p1[0] * ct, p1[0] * st, p1[1]]);
                normals.push([(nr * ct) as f32, (nr * st) as f32, nz as f32]);
            }
            for i in 0..steps {
                let i_next = if full_turn { (i + 1) % steps } else { i + 1 };
                let a0 = r0_base + i;
                let b0 = r0_base + i_next;
                let a1 = r1_base + i;
                let b1 = r1_base + i_next;
                triangles.push([a0, b0, b1]);
                triangles.push([a0, b1, a1]);
            }
        }
    }

    // If partial sweep (< 360°), cap both start (theta = 0) and end (theta = sweep_rad) planes.
    if !full_turn {
        emit_lathe_partial_caps(pts, sweep_rad, &mut vertices, &mut normals, &mut triangles);
    }

    build_spatial_mesh(vertices, triangles, Some(normals))
}

fn build_lathe_section(profile: &BezPath, flatten_tol: f64) -> Option<Vec<Vec2>> {
    let mut raw = flatten_bezpath_open(profile, flatten_tol);
    if raw.len() < 2 {
        return None;
    }

    // Clamp radius >= 0.
    for p in &mut raw {
        if p[0] < 0.0 {
            p[0] = 0.0;
        }
    }

    // Check if the profile is already a closed loop (first ≈ last).
    let is_closed_loop = raw.len() >= 3
        && (raw[0][0] - raw.last().unwrap()[0]).hypot(raw[0][1] - raw.last().unwrap()[1]) < 1e-7;
    if is_closed_loop {
        raw.pop();
    }

    // Build a closed 2D cross-section polygon in the (r, z) half-plane (r >= 0).
    let mut section: Vec<Vec2> = raw;
    if !is_closed_loop {
        let last = *section.last().unwrap();
        let first = section[0];
        if last[0] > 1e-9 {
            section.push([0.0, last[1]]);
        }
        if first[0] > 1e-9 {
            section.push([0.0, first[1]]);
        }
    }

    // Remove consecutive duplicate points.
    let mut pts: Vec<Vec2> = Vec::with_capacity(section.len());
    for p in section {
        if pts.last().is_none_or(|&q| (p[0] - q[0]).hypot(p[1] - q[1]) > 1e-9) {
            pts.push(p);
        }
    }
    if pts.len() >= 2 {
        let f = pts[0];
        let l = *pts.last().unwrap();
        if (f[0] - l[0]).hypot(f[1] - l[1]) <= 1e-9 {
            pts.pop();
        }
    }
    if pts.len() < 3 {
        return None;
    }

    // Ensure CCW orientation in (r, z) plane so revolving around +Z produces outward normals.
    if ring_signed_area(&pts) < 0.0 {
        pts.reverse();
    }
    Some(pts)
}

fn emit_lathe_partial_caps(
    pts: Vec<Vec2>,
    sweep_rad: f64,
    vertices: &mut Vec<Vec3>,
    normals: &mut Vec<[f32; 3]>,
    triangles: &mut Vec<[usize; 3]>,
) {
    let poly = super::poly2d::Polygon2D {
        outer: pts,
        holes: Vec::new(),
    };
    let (coords, cap_tris) = triangulate_polygon(&poly);
    if cap_tris.is_empty() {
        return;
    }

    // Start cap at theta = 0: outward normal is (0, -1, 0).
    // Mapping (r, z) -> (r, 0, z): cross((1,0,0), (0,0,1)) = (0, -1, 0),
    // so CCW in (r, z) ALREADY gives outward normal (0, -1, 0).
    let start_base = vertices.len();
    for &p in &coords {
        vertices.push([p[0], 0.0, p[1]]);
        normals.push([0.0, -1.0, 0.0]);
    }
    for &[i0, i1, i2] in &cap_tris {
        if orient2d(coords[i0], coords[i1], coords[i2]) > 1e-12 {
            triangles.push([start_base + i0, start_base + i1, start_base + i2]);
        }
    }

    // End cap at theta = sweep_rad: outward normal is (-sin, cos, 0).
    // Reversing winding flips normal from (+sin, -cos, 0) to (-sin, +cos, 0).
    let (st, ct) = sweep_rad.sin_cos();
    let end_n = [-st as f32, ct as f32, 0.0];
    let end_base = vertices.len();
    for &p in &coords {
        vertices.push([p[0] * ct, p[0] * st, p[1]]);
        normals.push(end_n);
    }
    for &[i0, i1, i2] in &cap_tris {
        if orient2d(coords[i0], coords[i1], coords[i2]) > 1e-12 {
            triangles.push([end_base + i0, end_base + i2, end_base + i1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::geom_kernel::math::mesh_signed_volume;

    #[test]
    fn test_mesh_beveled_box_topology_bounds_and_winding() {
        let size = [4.0, 2.0, 3.0];
        let bevel = 0.25;
        let mesh = mesh_beveled_box(size, bevel);
        assert_eq!(mesh.triangles.len(), 44, "expected 44 triangles");
        assert_eq!(mesh.vertices.len(), 96, "expected 96 vertices");

        let normals = mesh.normals.as_ref().expect("normals must be present");
        assert_eq!(normals.len(), mesh.vertices.len());

        // Check bounding box matches [-hx..hx, -hy..hy, -hz..hz].
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for v in &mesh.vertices {
            for k in 0..3 {
                min[k] = min[k].min(v[k]);
                max[k] = max[k].max(v[k]);
            }
        }
        for k in 0..3 {
            let h = 0.5 * size[k];
            assert!((min[k] + h).abs() < 1e-9, "min[{k}] = {}, expected -{h}", min[k]);
            assert!((max[k] - h).abs() < 1e-9, "max[{k}] = {}, expected +{h}", max[k]);
        }

        // Every triangle must have consistent outward CCW winding matching its vertex normals.
        for (ti, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
            let v0 = mesh.vertices[i0];
            let v1 = mesh.vertices[i1];
            let v2 = mesh.vertices[i2];
            let cr = cross3(sub3(v1, v0), sub3(v2, v0));
            for &vi in &[i0, i1, i2] {
                let n = normals[vi];
                let d = cr[0] * n[0] as f64 + cr[1] * n[1] as f64 + cr[2] * n[2] as f64;
                assert!(
                    d > 0.0,
                    "triangle {ti} vertex {vi} winding disagrees with normal: dot={d}"
                );
                let nl = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                assert!((nl - 1.0).abs() < 1e-4, "non-unit normal at {vi}: len={nl}");
            }
        }

        // Volume must be strictly positive and smaller than un-beveled box (24.0).
        let vol = mesh_signed_volume(&mesh);
        assert!(vol > 0.0 && vol < 24.0, "unexpected beveled box volume: {vol}");
    }

    #[test]
    fn test_mesh_beveled_box_clamp_and_fallback() {
        let size = [2.0, 4.0, 6.0];
        let zero = mesh_beveled_box(size, 0.0);
        let neg = mesh_beveled_box(size, -0.5);
        let plain = mesh_box(size);
        assert_eq!(zero.triangles.len(), plain.triangles.len());
        assert_eq!(zero.vertices.len(), plain.vertices.len());
        assert_eq!(neg.triangles.len(), plain.triangles.len());
        assert_eq!(neg.vertices.len(), plain.vertices.len());

        // Oversized bevel clamps to 0.45 * min_dim = 0.9.
        let huge = mesh_beveled_box(size, 100.0);
        let clamped = mesh_beveled_box(size, 0.45 * 2.0);
        assert_eq!(huge.triangles.len(), 44);
        assert_eq!(huge.vertices.len(), 96);
        assert!((mesh_signed_volume(&huge) - mesh_signed_volume(&clamped)).abs() < 1e-9);
    }
}
