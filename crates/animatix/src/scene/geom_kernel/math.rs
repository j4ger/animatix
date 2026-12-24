//! Core 2D/3D linear algebra, transforms, bounding boxes, and geometry helpers.

use crate::scene::SpatialMesh;

/// 3D double-precision point or vector.
pub type Vec3 = [f64; 3];

/// 2D double-precision point or vector.
pub type Vec2 = [f64; 2];

/// 3x4 row-major affine transform matrix in 3D space:
/// `p' = [r0 · p + tx, r1 · p + ty, r2 · p + tz]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine3 {
    /// 3x3 linear part stored as three rows.
    pub rows: [Vec3; 3],
    /// Translation vector.
    pub translation: Vec3,
}

impl Default for Affine3 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine3 {
    /// Identity 3D affine transform.
    pub const IDENTITY: Self = Self {
        rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0, 0.0, 0.0],
    };

    /// Pure translation transform.
    pub const fn from_translation(t: Vec3) -> Self {
        Self {
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: t,
        }
    }

    /// Non-uniform scale transform.
    pub const fn from_scale(s: Vec3) -> Self {
        Self {
            rows: [[s[0], 0.0, 0.0], [0.0, s[1], 0.0], [0.0, 0.0, s[2]]],
            translation: [0.0, 0.0, 0.0],
        }
    }

    /// Rotation around the X axis by `angle_rad` radians.
    pub fn from_rotation_x(angle_rad: f64) -> Self {
        let (s, c) = angle_rad.sin_cos();
        Self {
            rows: [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
            translation: [0.0, 0.0, 0.0],
        }
    }

    /// Rotation around the Y axis by `angle_rad` radians.
    pub fn from_rotation_y(angle_rad: f64) -> Self {
        let (s, c) = angle_rad.sin_cos();
        Self {
            rows: [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
            translation: [0.0, 0.0, 0.0],
        }
    }

    /// Rotation around the Z axis by `angle_rad` radians.
    pub fn from_rotation_z(angle_rad: f64) -> Self {
        let (s, c) = angle_rad.sin_cos();
        Self {
            rows: [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
            translation: [0.0, 0.0, 0.0],
        }
    }

    /// Construct from a row-major 4x4 matrix (ignoring the bottom row).
    pub const fn from_mat4_rows(m: [[f64; 4]; 4]) -> Self {
        Self {
            rows: [
                [m[0][0], m[0][1], m[0][2]],
                [m[1][0], m[1][1], m[1][2]],
                [m[2][0], m[2][1], m[2][2]],
            ],
            translation: [m[0][3], m[1][3], m[2][3]],
        }
    }

    /// Construct from a column-major 4x4 matrix (OpenGL / WGSL / glam convention).
    pub const fn from_mat4_cols(c: [[f64; 4]; 4]) -> Self {
        Self {
            rows: [
                [c[0][0], c[1][0], c[2][0]],
                [c[0][1], c[1][1], c[2][1]],
                [c[0][2], c[1][2], c[2][2]],
            ],
            translation: [c[3][0], c[3][1], c[3][2]],
        }
    }

    /// Compose `self * rhs` (apply `rhs` first, then `self`).
    pub fn then_after(&self, rhs: &Self) -> Self {
        let mut rows = [[0.0; 3]; 3];
        for (r, row) in rows.iter_mut().enumerate() {
            for (c, cell) in row.iter_mut().enumerate() {
                *cell = self.rows[r][0] * rhs.rows[0][c]
                    + self.rows[r][1] * rhs.rows[1][c]
                    + self.rows[r][2] * rhs.rows[2][c];
            }
        }
        let translation = self.transform_point(rhs.translation);
        Self { rows, translation }
    }

    /// Transform a 3D point.
    #[inline]
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        [
            dot3(self.rows[0], p) + self.translation[0],
            dot3(self.rows[1], p) + self.translation[1],
            dot3(self.rows[2], p) + self.translation[2],
        ]
    }

    /// Transform a 3D direction vector (linear part only).
    #[inline]
    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        [
            dot3(self.rows[0], v),
            dot3(self.rows[1], v),
            dot3(self.rows[2], v),
        ]
    }

    /// Determinant of the 3x3 linear part.
    pub fn determinant(&self) -> f64 {
        let r = self.rows;
        r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
            - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0])
    }

    /// Inverse-transpose 3x3 matrix for transforming surface normals.
    /// Falls back to the linear part if singular.
    pub fn normal_matrix(&self) -> [Vec3; 3] {
        let det = self.determinant();
        if det.abs() < 1e-18 {
            return self.rows;
        }
        let inv_det = 1.0 / det;
        let r = self.rows;
        // Cofactor matrix divided by det is (M^-1)^T directly.
        [
            [
                (r[1][1] * r[2][2] - r[1][2] * r[2][1]) * inv_det,
                -(r[1][0] * r[2][2] - r[1][2] * r[2][0]) * inv_det,
                (r[1][0] * r[2][1] - r[1][1] * r[2][0]) * inv_det,
            ],
            [
                -(r[0][1] * r[2][2] - r[0][2] * r[2][1]) * inv_det,
                (r[0][0] * r[2][2] - r[0][2] * r[2][0]) * inv_det,
                -(r[0][0] * r[2][1] - r[0][1] * r[2][0]) * inv_det,
            ],
            [
                (r[0][1] * r[1][2] - r[0][2] * r[1][1]) * inv_det,
                -(r[0][0] * r[1][2] - r[0][2] * r[1][0]) * inv_det,
                (r[0][0] * r[1][1] - r[0][1] * r[1][0]) * inv_det,
            ],
        ]
    }

    /// Quantize all 12 transform entries to deterministic bit keys for caching.
    pub fn quantized_bits(&self) -> [u64; 12] {
        let q = |v: f64| -> u64 {
            let v = if v.abs() < 1e-12 {
                0.0
            } else {
                (v * 1e9).round() * 1e-9
            };
            v.to_bits()
        };
        [
            q(self.rows[0][0]),
            q(self.rows[0][1]),
            q(self.rows[0][2]),
            q(self.translation[0]),
            q(self.rows[1][0]),
            q(self.rows[1][1]),
            q(self.rows[1][2]),
            q(self.translation[1]),
            q(self.rows[2][0]),
            q(self.rows[2][1]),
            q(self.rows[2][2]),
            q(self.translation[2]),
        ]
    }
}

/// Axis-aligned 3D bounding box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb3 {
    /// Minimum corner `[min_x, min_y, min_z]`.
    pub min: Vec3,
    /// Maximum corner `[max_x, max_y, max_z]`.
    pub max: Vec3,
}

impl Aabb3 {
    /// Empty inverted bounding box ready for point expansion.
    pub const EMPTY: Self = Self {
        min: [f64::INFINITY; 3],
        max: [f64::NEG_INFINITY; 3],
    };

    /// Build from a single point.
    #[inline]
    pub const fn from_point(p: Vec3) -> Self {
        Self { min: p, max: p }
    }

    /// Build from a triangle's three vertices.
    #[inline]
    pub fn from_tri(a: Vec3, b: Vec3, c: Vec3) -> Self {
        Self {
            min: [
                a[0].min(b[0]).min(c[0]),
                a[1].min(b[1]).min(c[1]),
                a[2].min(b[2]).min(c[2]),
            ],
            max: [
                a[0].max(b[0]).max(c[0]),
                a[1].max(b[1]).max(c[1]),
                a[2].max(b[2]).max(c[2]),
            ],
        }
    }

    /// Expand this box to include `p`.
    #[inline]
    pub fn expand_point(&mut self, p: Vec3) {
        for (i, &val) in p.iter().enumerate() {
            if val < self.min[i] {
                self.min[i] = val;
            }
            if val > self.max[i] {
                self.max[i] = val;
            }
        }
    }

    /// Expand this box to include `other`.
    #[inline]
    pub fn expand_aabb(&mut self, other: &Self) {
        for i in 0..3 {
            if other.min[i] < self.min[i] {
                self.min[i] = other.min[i];
            }
            if other.max[i] > self.max[i] {
                self.max[i] = other.max[i];
            }
        }
    }

    /// Return true if empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.min[0] > self.max[0] || self.min[1] > self.max[1] || self.min[2] > self.max[2]
    }

    /// Center of the bounding box.
    #[inline]
    pub fn center(&self) -> Vec3 {
        [
            0.5 * (self.min[0] + self.max[0]),
            0.5 * (self.min[1] + self.max[1]),
            0.5 * (self.min[2] + self.max[2]),
        ]
    }

    /// Diagonal extent of the bounding box.
    #[inline]
    pub fn extent(&self) -> Vec3 {
        [
            (self.max[0] - self.min[0]).max(0.0),
            (self.max[1] - self.min[1]).max(0.0),
            (self.max[2] - self.min[2]).max(0.0),
        ]
    }

    /// Check overlap with another AABB using an inflation tolerance `eps`.
    #[inline]
    pub fn overlaps(&self, other: &Self, eps: f64) -> bool {
        self.min[0] <= other.max[0] + eps
            && self.max[0] + eps >= other.min[0]
            && self.min[1] <= other.max[1] + eps
            && self.max[1] + eps >= other.min[1]
            && self.min[2] <= other.max[2] + eps
            && self.max[2] + eps >= other.min[2]
    }

    /// Check if point `p` lies inside (within `eps`).
    #[inline]
    pub fn contains_point(&self, p: Vec3, eps: f64) -> bool {
        p[0] >= self.min[0] - eps
            && p[0] <= self.max[0] + eps
            && p[1] >= self.min[1] - eps
            && p[1] <= self.max[1] + eps
            && p[2] >= self.min[2] - eps
            && p[2] <= self.max[2] + eps
    }

    /// Convert to `SpatialMesh::bounds` format.
    #[inline]
    pub fn to_bounds(&self) -> [[f64; 3]; 2] {
        if self.is_empty() {
            [[0.0; 3]; 2]
        } else {
            [self.min, self.max]
        }
    }
}

/// Vector addition in 3D.
#[inline]
pub fn add3(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// Vector subtraction `a - b` in 3D.
#[inline]
pub fn sub3(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Scalar multiplication in 3D.
#[inline]
pub fn scale3(v: Vec3, s: f64) -> Vec3 {
    [v[0] * s, v[1] * s, v[2] * s]
}

/// Linear interpolation `a + t * (b - a)` in 3D.
#[inline]
pub fn lerp3(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Dot product in 3D.
#[inline]
pub fn dot3(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Cross product in 3D.
#[inline]
pub fn cross3(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Squared Euclidean length in 3D.
#[inline]
pub fn len_sq3(v: Vec3) -> f64 {
    dot3(v, v)
}

/// Euclidean length in 3D.
#[inline]
pub fn len3(v: Vec3) -> f64 {
    len_sq3(v).sqrt()
}

/// Squared Euclidean distance between two 3D points.
#[inline]
pub fn dist_sq3(a: Vec3, b: Vec3) -> f64 {
    len_sq3(sub3(a, b))
}

/// Normalize a 3D vector, returning `None` if its length is below `1e-15`.
#[inline]
pub fn normalize3(v: Vec3) -> Option<Vec3> {
    let l2 = len_sq3(v);
    if l2 < 1e-30 {
        None
    } else {
        let inv = 1.0 / l2.sqrt();
        Some([v[0] * inv, v[1] * inv, v[2] * inv])
    }
}

/// Normalize a 3D vector or return `[0.0, 0.0, 1.0]` if degenerate.
#[inline]
pub fn normalize3_or_z(v: Vec3) -> Vec3 {
    normalize3(v).unwrap_or([0.0, 0.0, 1.0])
}

/// Compute the unit normal of triangle `(a, b, c)`, or `None` if degenerate.
#[inline]
pub fn tri_normal(a: Vec3, b: Vec3, c: Vec3) -> Option<Vec3> {
    normalize3(cross3(sub3(b, a), sub3(c, a)))
}

/// Compute twice the area of triangle `(a, b, c)`.
#[inline]
pub fn tri_double_area(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    len3(cross3(sub3(b, a), sub3(c, a)))
}

/// Convert `Vec3` (`[f64; 3]`) to `[f32; 3]`.
#[inline]
pub fn to_f32_3(v: Vec3) -> [f32; 3] {
    [v[0] as f32, v[1] as f32, v[2] as f32]
}

/// Convert `[f32; 3]` to `Vec3` (`[f64; 3]`).
#[inline]
pub fn from_f32_3(v: [f32; 3]) -> Vec3 {
    [v[0] as f64, v[1] as f64, v[2] as f64]
}

/// Compute bounding box and buffer origin for a list of vertices.
pub fn compute_bounds_and_origin(vertices: &[Vec3]) -> ([[f64; 3]; 2], Vec3) {
    let mut aabb = Aabb3::EMPTY;
    for &v in vertices {
        aabb.expand_point(v);
    }
    if aabb.is_empty() {
        ([[0.0; 3]; 2], [0.0; 3])
    } else {
        (aabb.to_bounds(), aabb.center())
    }
}

/// Construct a closed, outward-winding `SpatialMesh` from vertices, triangles, and normals.
pub fn build_spatial_mesh(
    vertices: Vec<Vec3>,
    triangles: Vec<[usize; 3]>,
    normals: Option<Vec<[f32; 3]>>,
) -> SpatialMesh {
    let (bounds, buffer_origin) = compute_bounds_and_origin(&vertices);
    SpatialMesh {
        id: crate::scene::next_spatial_mesh_id(),
        vertices,
        triangles,
        bounds,
        buffer_origin,
        prefix: None,
        uv: None,
        normals,
        two_sided: false,
    }
}

/// Compute signed volume of a closed triangle mesh (positive for outward CCW winding).
pub fn mesh_signed_volume(mesh: &SpatialMesh) -> f64 {
    let mut sum = 0.0;
    for &[i0, i1, i2] in &mesh.triangles {
        let a = mesh.vertices[i0];
        let b = mesh.vertices[i1];
        let c = mesh.vertices[i2];
        sum += dot3(a, cross3(b, c));
    }
    sum / 6.0
}

/// Build crease-aware per-vertex normals by splitting vertices across dihedral angles
/// exceeding `crease_angle_deg`. Input vertices may already be split or shared; spatial
/// welding is performed on quantized positions so smooth surfaces stay smooth while
/// sharp edges remain crisp.
pub fn build_crease_aware_mesh(
    raw_tris: &[(Vec3, Vec3, Vec3, Option<[Vec3; 3]>)],
    crease_angle_deg: f64,
) -> SpatialMesh {
    use std::collections::HashMap;

    if raw_tris.is_empty() {
        return build_spatial_mesh(Vec::new(), Vec::new(), Some(Vec::new()));
    }

    let cos_crease = crease_angle_deg.to_radians().cos();
    let quant = 1e6_f64;
    let quantize = |p: Vec3| -> (i64, i64, i64) {
        (
            (p[0] * quant).round() as i64,
            (p[1] * quant).round() as i64,
            (p[2] * quant).round() as i64,
        )
    };

    type PosKey = (i64, i64, i64);
    type NormKey = (i32, i32, i32);
    type CornerEntry = (usize, usize, Vec3, f64, Vec3);

    // Group triangle corners by quantized position.
    // Each entry: (tri_idx, corner_idx, face_normal, area_weight, preferred_normal).
    let mut pos_groups: HashMap<PosKey, Vec<CornerEntry>> = HashMap::with_capacity(raw_tris.len());

    let mut valid_tris: Vec<(Vec3, Vec3, Vec3, Vec3, [Vec3; 3])> =
        Vec::with_capacity(raw_tris.len());
    for &(a, b, c, ref opt_n) in raw_tris {
        let cr = cross3(sub3(b, a), sub3(c, a));
        let area2 = len3(cr);
        if area2 < 1e-16 {
            continue;
        }
        let fnrm = scale3(cr, 1.0 / area2);
        let corner_n = match opt_n {
            Some(ns) => [
                normalize3(ns[0]).unwrap_or(fnrm),
                normalize3(ns[1]).unwrap_or(fnrm),
                normalize3(ns[2]).unwrap_or(fnrm),
            ],
            None => [fnrm, fnrm, fnrm],
        };
        let ti = valid_tris.len();
        valid_tris.push((a, b, c, fnrm, corner_n));
        let pts = [a, b, c];
        for ci in 0..3 {
            pos_groups.entry(quantize(pts[ci])).or_default().push((
                ti,
                ci,
                fnrm,
                area2,
                corner_n[ci],
            ));
        }
    }

    if valid_tris.is_empty() {
        return build_spatial_mesh(Vec::new(), Vec::new(), Some(Vec::new()));
    }

    // For each triangle corner, average normals of incident corners at the same position
    // whose face normals are within `crease_angle_deg` of this corner's face normal.
    let mut vertices: Vec<Vec3> = Vec::with_capacity(valid_tris.len() * 3);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(valid_tris.len() * 3);
    let mut triangles: Vec<[usize; 3]> = Vec::with_capacity(valid_tris.len());

    // Deduplicate identical (quantized_pos, quantized_normal) pairs to keep vertex count compact.
    let mut vert_cache: HashMap<(PosKey, NormKey), usize> =
        HashMap::with_capacity(valid_tris.len() * 2);

    for (a, b, c, fnrm, corner_n) in &valid_tris {
        let pts = [*a, *b, *c];
        let mut idx = [0usize; 3];
        for ci in 0..3 {
            let p = pts[ci];
            let qpos = quantize(p);
            let mut accum = [0.0; 3];
            if let Some(group) = pos_groups.get(&qpos) {
                for &(_, _, other_fnrm, weight, other_cn) in group {
                    if dot3(*fnrm, other_fnrm) >= cos_crease {
                        accum = add3(accum, scale3(other_cn, weight));
                    }
                }
            }
            let n = normalize3(accum).unwrap_or(corner_n[ci]);
            let qn = (
                (n[0] * 1e4).round() as i32,
                (n[1] * 1e4).round() as i32,
                (n[2] * 1e4).round() as i32,
            );
            let vid = *vert_cache.entry((qpos, qn)).or_insert_with(|| {
                let id = vertices.len();
                vertices.push(p);
                normals.push(to_f32_3(n));
                id
            });
            idx[ci] = vid;
        }
        if idx[0] != idx[1] && idx[1] != idx[2] && idx[2] != idx[0] {
            triangles.push(idx);
        }
    }

    build_spatial_mesh(vertices, triangles, Some(normals))
}

/// Fast 64-bit FNV-1a content hash for a `SpatialMesh` (geometry + triangle topology).
pub fn hash_spatial_mesh(mesh: &SpatialMesh) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x0100_0000_01b3);
    };
    mix(&mut h, mesh.vertices.len() as u64);
    mix(&mut h, mesh.triangles.len() as u64);
    for v in &mesh.vertices {
        for &c in v {
            let clean = if c == 0.0 { 0.0_f64 } else { c };
            mix(&mut h, clean.to_bits());
        }
    }
    for t in &mesh.triangles {
        mix(&mut h, t[0] as u64);
        mix(&mut h, t[1] as u64);
        mix(&mut h, t[2] as u64);
    }
    h
}
