//! 3D Manifold Mesh CSG (`Union`, `Subtract`, `Intersect`) with BVH acceleration,
//! AABB early-outs, coplanar handling, N-ary disjoint tool merging, crease-aware normals,
//! and per-operand material provenance batching.
//!
//! Pure Rust, zero C FFI, WASM-friendly.

use smallvec::SmallVec;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::scene::SpatialMesh;

use super::BooleanOp;
use super::bvh::{TriangleBvh, ray_triangle_intersect};
use super::math::{
    Aabb3, Affine3, Vec2, Vec3, add3, build_crease_aware_mesh, cross3, dist_sq3, dot3, from_f32_3,
    len3, lerp3, normalize3, scale3, sub3, tri_double_area, tri_normal,
};

/// Default crease threshold (in degrees) for sharp-edge normal preservation across CSG seams.
pub const DEFAULT_CREASE_ANGLE_DEG: f64 = 35.0;

const PLANE_EPS: f64 = 1e-7;
const AREA_EPS: f64 = 1e-13;
const AABB_EPS: f64 = 1e-6;

/// A single transformed 3D operand participating in a CSG boolean operation.
#[derive(Clone, Debug)]
pub struct CsgOperand {
    /// Source watertight triangle mesh in its own local space.
    pub mesh: Arc<SpatialMesh>,
    /// Affine transform from operand local space into the Boolean node's local space.
    pub transform: Affine3,
    /// Material / color provenance bucket identifier.
    pub operand_id: usize,
}

/// Output of a 3D CSG boolean evaluation.
#[derive(Clone, Debug)]
pub struct CsgOutput {
    /// Per-operand material batches `(operand_id, mesh)` so the renderer can reuse
    /// `spatial_mesh.wgsl` with per-operand materials/colors.
    pub batches: Vec<(usize, Arc<SpatialMesh>)>,
    /// Combined single mesh containing all output triangles across all operand buckets.
    pub combined: Arc<SpatialMesh>,
}

/// Internal tagged triangle with interpolated smooth vertex normals and provenance.
#[derive(Clone, Debug)]
struct TaggedTri {
    v: [Vec3; 3],
    n: [Vec3; 3],
    face_n: Vec3,
    operand_id: usize,
}

impl TaggedTri {
    fn from_pts(v: [Vec3; 3], n: [Vec3; 3], operand_id: usize) -> Option<Self> {
        let face_n = tri_normal(v[0], v[1], v[2])?;
        if tri_double_area(v[0], v[1], v[2]) < AREA_EPS {
            return None;
        }
        Some(Self {
            v,
            n,
            face_n,
            operand_id,
        })
    }

    #[inline]
    fn aabb(&self) -> Aabb3 {
        Aabb3::from_tri(self.v[0], self.v[1], self.v[2])
    }

    #[inline]
    fn centroid(&self) -> Vec3 {
        [
            (self.v[0][0] + self.v[1][0] + self.v[2][0]) / 3.0,
            (self.v[0][1] + self.v[1][1] + self.v[2][1]) / 3.0,
            (self.v[0][2] + self.v[1][2] + self.v[2][2]) / 3.0,
        ]
    }

    fn flipped(&self) -> Self {
        Self {
            v: [self.v[0], self.v[2], self.v[1]],
            n: [
                scale3(self.n[0], -1.0),
                scale3(self.n[2], -1.0),
                scale3(self.n[1], -1.0),
            ],
            face_n: scale3(self.face_n, -1.0),
            operand_id: self.operand_id,
        }
    }
}

/// Reusable scratch buffers for per-triangle cutter splitting.
#[derive(Default)]
struct SplitScratch {
    pieces: Vec<TaggedTri>,
    next_pieces: Vec<TaggedTri>,
}

/// Internal solid representation with cached triangle AABBs and BVH.
#[derive(Clone, Debug)]
struct Solid {
    tris: Vec<TaggedTri>,
    aabbs: Vec<Aabb3>,
    bvh: TriangleBvh,
}

impl Solid {
    fn from_tris(tris: Vec<TaggedTri>) -> Self {
        let aabbs: Vec<Aabb3> = tris.iter().map(TaggedTri::aabb).collect();
        let bvh = TriangleBvh::build(&aabbs);
        Self { tris, aabbs, bvh }
    }

    fn empty() -> Self {
        Self::from_tris(Vec::new())
    }

    fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    fn root_aabb(&self) -> Aabb3 {
        self.bvh.root_aabb()
    }

    fn from_operand(op: &CsgOperand) -> Self {
        let mesh = &op.mesh;
        let det = op.transform.determinant();
        let flip_winding = det < 0.0;
        let nmat = op.transform.normal_matrix();

        let mut tris = Vec::with_capacity(mesh.triangles.len());
        for &[i0, i1, i2] in &mesh.triangles {
            let mut p = [
                op.transform.transform_point(mesh.vertices[i0]),
                op.transform.transform_point(mesh.vertices[i1]),
                op.transform.transform_point(mesh.vertices[i2]),
            ];
            let mut ns = if let Some(ref norms) = mesh.normals {
                let xform_n = |ni: usize| -> Vec3 {
                    let v = from_f32_3(norms[ni]);
                    let tv = [dot3(nmat[0], v), dot3(nmat[1], v), dot3(nmat[2], v)];
                    normalize3(tv).unwrap_or([0.0, 0.0, 1.0])
                };
                [xform_n(i0), xform_n(i1), xform_n(i2)]
            } else {
                let Some(fnrm) = tri_normal(p[0], p[1], p[2]) else {
                    continue;
                };
                [fnrm, fnrm, fnrm]
            };

            if flip_winding {
                p.swap(1, 2);
                ns.swap(1, 2);
            }

            if let Some(tri) = TaggedTri::from_pts(p, ns, op.operand_id) {
                tris.push(tri);
            }
        }
        Self::from_tris(tris)
    }

    /// Concatenate another solid's triangles directly (valid when solids are disjoint).
    fn concat_disjoint(mut self, other: Solid) -> Self {
        self.tris.extend(other.tris);
        Self::from_tris(self.tris)
    }

    /// Classify a 3D point against this closed solid using multi-ray BVH parity voting.
    /// Returns `true` if strictly inside, `false` if strictly outside.
    fn contains_point(&self, p: Vec3) -> bool {
        if self.tris.is_empty() || !self.root_aabb().contains_point(p, AABB_EPS) {
            return false;
        }
        // Three irrational, non-axis-aligned ray directions to avoid edge/vertex grazing.
        const DIRS: [Vec3; 3] = [
            [
                0.813_733_471_206_735,
                0.488_240_082_724_041,
                0.315_325_565_554_296,
            ],
            [
                -0.371_390_676_354_103,
                0.866_578_244_826_242,
                -0.332_820_117_735_137,
            ],
            [
                0.242_535_625_036_333,
                -0.415_775_357_205_142,
                0.876_522_259_452_047,
            ],
        ];

        let mut inside_votes = 0u32;
        let mut outside_votes = 0u32;
        let mut hits: SmallVec<[f64; 16]> = SmallVec::new();

        for &dir in &DIRS {
            hits.clear();
            let mut ambiguous = false;
            self.bvh.query_ray(p, dir, |ti| {
                let tri = &self.tris[ti];
                if let Some((t, u, v)) =
                    ray_triangle_intersect(p, dir, tri.v[0], tri.v[1], tri.v[2], 1e-10)
                {
                    if u < 1e-6 || v < 1e-6 || (u + v) > 1.0 - 1e-6 {
                        ambiguous = true;
                    }
                    hits.push(t);
                }
            });

            if ambiguous && (inside_votes + outside_votes) > 0 {
                continue;
            }

            // Deduplicate hits at nearly identical t (shared edge crossings).
            hits.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let mut unique_count = 0usize;
            let mut last_t = -1.0_f64;
            for &t in &hits {
                if (t - last_t).abs() > 1e-6 {
                    unique_count += 1;
                    last_t = t;
                }
            }

            if unique_count % 2 == 1 {
                inside_votes += 1;
            } else {
                outside_votes += 1;
            }

            // Early exit when first two clean rays agree.
            if !ambiguous && (inside_votes >= 2 || outside_votes >= 2) {
                break;
            }
        }

        inside_votes > outside_votes
    }

    /// Classify a triangle (already split so it doesn't cross `self`'s boundary)
    /// as Inside, Outside, CoplanarSame, or CoplanarOpposite relative to `self`.
    fn classify_triangle(&self, tri: &TaggedTri) -> TriClass {
        let c = tri.centroid();
        if !self.root_aabb().contains_point(c, 1e-5) {
            return TriClass::Outside;
        }

        // First check if `c` lies on a coplanar triangle of `self`.
        let mut coplanar_hit: Option<bool> = None;
        let probe_aabb = Aabb3 {
            min: [c[0] - 1e-5, c[1] - 1e-5, c[2] - 1e-5],
            max: [c[0] + 1e-5, c[1] + 1e-5, c[2] + 1e-5],
        };

        self.visit_aabb_overlapping(&probe_aabb, |ti| {
            if coplanar_hit.is_some() {
                return;
            }
            let other = &self.tris[ti];
            let ndot = dot3(tri.face_n, other.face_n);
            if ndot.abs() > 1.0 - 1e-5 {
                let dist = dot3(sub3(c, other.v[0]), other.face_n).abs();
                if dist < 1e-5
                    && point_in_triangle_3d(c, other.v[0], other.v[1], other.v[2], other.face_n)
                {
                    coplanar_hit = Some(ndot > 0.0);
                }
            }
        });

        if let Some(same_dir) = coplanar_hit {
            return if same_dir {
                TriClass::CoplanarSame
            } else {
                TriClass::CoplanarOpposite
            };
        }

        if self.contains_point(c) {
            TriClass::Inside
        } else {
            TriClass::Outside
        }
    }

    #[inline]
    fn visit_aabb_overlapping<F: FnMut(usize)>(&self, query: &Aabb3, mut f: F) {
        if self.tris.is_empty() || !self.root_aabb().overlaps(query, 1e-6) {
            return;
        }
        self.bvh.query_aabb(query, 1e-6, |ti| {
            if self.aabbs[ti].overlaps(query, 1e-6) {
                f(ti);
            }
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TriClass {
    Inside,
    Outside,
    CoplanarSame,
    CoplanarOpposite,
}

fn eval_boolean_solid(operands: &[CsgOperand], op: BooleanOp) -> Solid {
    if operands.is_empty() {
        return Solid::empty();
    }
    if operands.len() == 1 {
        return Solid::from_operand(&operands[0]);
    }

    let solids: Vec<Solid> = operands.iter().map(Solid::from_operand).collect();
    match op {
        BooleanOp::Union => {
            let mut iter = solids.into_iter();
            let mut acc = iter.next().unwrap();
            for s in iter {
                acc = csg_binary(&acc, &s, BooleanOp::Union);
            }
            acc
        },
        BooleanOp::Intersect => {
            let mut iter = solids.into_iter();
            let mut acc = iter.next().unwrap();
            for s in iter {
                if acc.is_empty() {
                    break;
                }
                acc = csg_binary(&acc, &s, BooleanOp::Intersect);
            }
            acc
        },
        BooleanOp::Subtract => {
            let mut iter = solids.into_iter();
            let mut acc = iter.next().unwrap();
            let base_aabb = acc.root_aabb();
            // Filter out tools completely disjoint from base upfront (AABB early-out).
            let relevant_tools: Vec<Solid> = iter
                .filter(|t| !t.is_empty() && base_aabb.overlaps(&t.root_aabb(), AABB_EPS))
                .collect();

            // Group mutually disjoint tools into compound batches so `base` is only split once per group.
            let mut groups: Vec<(Vec<Aabb3>, Solid)> = Vec::new();
            for tool in relevant_tools {
                let t_aabb = tool.root_aabb();
                let mut placed = false;
                for (aabbs, compound) in &mut groups {
                    if aabbs.iter().all(|a| !a.overlaps(&t_aabb, AABB_EPS)) {
                        aabbs.push(t_aabb);
                        let merged = std::mem::replace(compound, Solid::empty())
                            .concat_disjoint(tool.clone());
                        *compound = merged;
                        placed = true;
                        break;
                    }
                }
                if !placed {
                    groups.push((vec![t_aabb], tool));
                }
            }

            for (_, tool_group) in groups {
                if acc.is_empty() {
                    break;
                }
                acc = csg_binary(&acc, &tool_group, BooleanOp::Subtract);
            }
            acc
        },
    }
}

/// Evaluate only per-operand material batches `(operand_id, Arc<SpatialMesh>)`,
/// skipping any combined-mesh rebuild (used by [`super::cache::BooleanMeshCache`]).
pub(super) fn boolean_3d_batches(
    operands: &[CsgOperand],
    op: BooleanOp,
    crease_angle_deg: f64,
) -> Vec<(usize, Arc<SpatialMesh>)> {
    if operands.is_empty() {
        return Vec::new();
    }
    let solid = eval_boolean_solid(operands, op);
    solid_to_batches(&solid, crease_angle_deg)
}

/// Evaluate an N-ary 3D CSG boolean operation on a slice of operands.
///
/// - Applies AABB early-outs when operands are disjoint.
/// - For `Subtract(base, [tool1, tool2, ...])`, merges mutually disjoint tools into a single
///   compound tool before intersecting with `base` to avoid redundant BVH builds and splits.
/// - Preserves smooth normals on unsplit curved surfaces while splitting normals across creases
///   sharper than `crease_angle_deg` (default 35°).
/// - Returns both per-operand material batches (`Vec<(usize, Arc<SpatialMesh>)>`) and a combined
///   `Arc<SpatialMesh>`.
pub fn boolean_3d(operands: &[CsgOperand], op: BooleanOp) -> CsgOutput {
    boolean_3d_with_crease(operands, op, DEFAULT_CREASE_ANGLE_DEG)
}

/// Same as [`boolean_3d`] with a configurable crease angle threshold in degrees.
pub fn boolean_3d_with_crease(
    operands: &[CsgOperand],
    op: BooleanOp,
    crease_angle_deg: f64,
) -> CsgOutput {
    if operands.is_empty() {
        let empty = Arc::new(build_crease_aware_mesh(&[], crease_angle_deg));
        return CsgOutput {
            batches: Vec::new(),
            combined: empty,
        };
    }
    let solid = eval_boolean_solid(operands, op);
    solid_to_output(&solid, crease_angle_deg)
}

/// Binary 3D CSG between two closed solids with AABB early-out and BVH-accelerated splitting.
fn csg_binary(a: &Solid, b: &Solid, op: BooleanOp) -> Solid {
    if a.is_empty() {
        return match op {
            BooleanOp::Union => b.clone(),
            BooleanOp::Subtract | BooleanOp::Intersect => Solid::empty(),
        };
    }
    if b.is_empty() {
        return match op {
            BooleanOp::Union | BooleanOp::Subtract => a.clone(),
            BooleanOp::Intersect => Solid::empty(),
        };
    }

    // AABB early-out for disjoint solids.
    if !a.root_aabb().overlaps(&b.root_aabb(), AABB_EPS) {
        return match op {
            BooleanOp::Union => a.clone().concat_disjoint(b.clone()),
            BooleanOp::Subtract => a.clone(),
            BooleanOp::Intersect => Solid::empty(),
        };
    }

    // 1. Find overlapping triangle pairs via dual-tree BVH traversal.
    let mut a_cutters: Vec<SmallVec<[usize; 8]>> = vec![SmallVec::new(); a.tris.len()];
    let mut b_cutters: Vec<SmallVec<[usize; 8]>> = vec![SmallVec::new(); b.tris.len()];

    a.bvh.query_overlap_pairs(&b.bvh, AABB_EPS, |ia, ib| {
        if a.aabbs[ia].overlaps(&b.aabbs[ib], AABB_EPS) {
            a_cutters[ia].push(ib);
            b_cutters[ib].push(ia);
        }
    });

    // 2. Split overlapping triangles of A against B's overlapping triangles, and vice versa.
    let mut scratch = SplitScratch::default();
    let mut split_a: Vec<TaggedTri> = Vec::with_capacity(a.tris.len() + a.tris.len() / 4);
    for (ia, tri) in a.tris.iter().enumerate() {
        if a_cutters[ia].is_empty() {
            split_a.push(tri.clone());
        } else {
            split_triangle_by_cutters(
                tri,
                &a_cutters[ia],
                &b.tris,
                &b.aabbs,
                &mut scratch,
                &mut split_a,
            );
        }
    }

    let mut split_b: Vec<TaggedTri> = Vec::with_capacity(b.tris.len() + b.tris.len() / 4);
    for (ib, tri) in b.tris.iter().enumerate() {
        if b_cutters[ib].is_empty() {
            split_b.push(tri.clone());
        } else {
            split_triangle_by_cutters(
                tri,
                &b_cutters[ib],
                &a.tris,
                &a.aabbs,
                &mut scratch,
                &mut split_b,
            );
        }
    }

    // 3. Classify each sub-triangle against the opposite solid and keep/flip according to `op`.
    // Coplanar tie-breaking rules (preventing double faces and cracks):
    // - Union:     keep A's Outside & CoplanarSame; keep B's Outside only.
    // - Subtract:  keep A's Outside & CoplanarOpposite; keep B's Inside (flipped) only.
    // - Intersect: keep A's Inside & CoplanarSame; keep B's Inside only.
    let mut out_tris: Vec<TaggedTri> = Vec::with_capacity(split_a.len() + split_b.len());

    for tri in &split_a {
        let cls = b.classify_triangle(tri);
        let keep = match op {
            BooleanOp::Union => matches!(cls, TriClass::Outside | TriClass::CoplanarSame),
            BooleanOp::Subtract => matches!(cls, TriClass::Outside | TriClass::CoplanarOpposite),
            BooleanOp::Intersect => matches!(cls, TriClass::Inside | TriClass::CoplanarSame),
        };
        if keep {
            out_tris.push(tri.clone());
        }
    }

    for tri in &split_b {
        let cls = a.classify_triangle(tri);
        match op {
            BooleanOp::Union => {
                if cls == TriClass::Outside {
                    out_tris.push(tri.clone());
                }
            },
            BooleanOp::Subtract => {
                if cls == TriClass::Inside {
                    out_tris.push(tri.flipped());
                }
            },
            BooleanOp::Intersect => {
                if cls == TriClass::Inside {
                    out_tris.push(tri.clone());
                }
            },
        }
    }

    Solid::from_tris(out_tris)
}

/// Split a single `TaggedTri` against all candidate overlapping cutter triangles from the
/// opposite mesh, handling both transverse (segment) intersections and coplanar overlaps.
fn split_triangle_by_cutters(
    tri: &TaggedTri,
    cutter_indices: &[usize],
    cutter_mesh: &[TaggedTri],
    cutter_aabbs: &[Aabb3],
    scratch: &mut SplitScratch,
    out: &mut Vec<TaggedTri>,
) {
    scratch.pieces.clear();
    scratch.pieces.push(tri.clone());

    for &ci in cutter_indices {
        let cutter = &cutter_mesh[ci];
        let cutter_aabb = cutter_aabbs[ci];

        // Check if cutter is coplanar with `tri`.
        let ndot = dot3(tri.face_n, cutter.face_n).abs();
        let is_coplanar =
            ndot > 1.0 - 1e-5 && dot3(sub3(tri.v[0], cutter.v[0]), cutter.face_n).abs() < 1e-5;

        if is_coplanar {
            // Split pieces along the three edge planes of the coplanar cutter triangle.
            let c_edges = [
                (cutter.v[0], cutter.v[1]),
                (cutter.v[1], cutter.v[2]),
                (cutter.v[2], cutter.v[0]),
            ];
            for (ea, eb) in c_edges {
                let edge_dir = sub3(eb, ea);
                let Some(plane_n) = normalize3(cross3(cutter.face_n, edge_dir)) else {
                    continue;
                };
                let plane_d = dot3(plane_n, ea);

                scratch.next_pieces.clear();
                for piece in scratch.pieces.drain(..) {
                    if !piece.aabb().overlaps(&cutter_aabb, 1e-6) {
                        scratch.next_pieces.push(piece);
                        continue;
                    }
                    split_tri_by_plane(&piece, plane_n, plane_d, &mut scratch.next_pieces);
                }
                std::mem::swap(&mut scratch.pieces, &mut scratch.next_pieces);
            }
            continue;
        }

        // Transverse case: check if cutter plane actually intersects `tri`.
        let plane_n = cutter.face_n;
        let plane_d = dot3(plane_n, cutter.v[0]);

        scratch.next_pieces.clear();
        for piece in scratch.pieces.drain(..) {
            if !piece.aabb().overlaps(&cutter_aabb, 1e-6) {
                scratch.next_pieces.push(piece);
                continue;
            }
            if tri_tri_intersects_transverse(&piece, cutter) {
                split_tri_by_plane(&piece, plane_n, plane_d, &mut scratch.next_pieces);
            } else {
                scratch.next_pieces.push(piece);
            }
        }
        std::mem::swap(&mut scratch.pieces, &mut scratch.next_pieces);
    }

    out.append(&mut scratch.pieces);
}

/// Test whether two non-coplanar triangles actually intersect (their plane intersection
/// intervals overlap in 3D).
fn tri_tri_intersects_transverse(a: &TaggedTri, b: &TaggedTri) -> bool {
    // Distance of A's vertices to B's plane.
    let db = [
        dot3(sub3(a.v[0], b.v[0]), b.face_n),
        dot3(sub3(a.v[1], b.v[0]), b.face_n),
        dot3(sub3(a.v[2], b.v[0]), b.face_n),
    ];
    if (db[0] > PLANE_EPS && db[1] > PLANE_EPS && db[2] > PLANE_EPS)
        || (db[0] < -PLANE_EPS && db[1] < -PLANE_EPS && db[2] < -PLANE_EPS)
    {
        return false;
    }

    // Distance of B's vertices to A's plane.
    let da = [
        dot3(sub3(b.v[0], a.v[0]), a.face_n),
        dot3(sub3(b.v[1], a.v[0]), a.face_n),
        dot3(sub3(b.v[2], a.v[0]), a.face_n),
    ];
    if (da[0] > PLANE_EPS && da[1] > PLANE_EPS && da[2] > PLANE_EPS)
        || (da[0] < -PLANE_EPS && da[1] < -PLANE_EPS && da[2] < -PLANE_EPS)
    {
        return false;
    }

    // Line of intersection direction L = n_a x n_b.
    let line_dir = cross3(a.face_n, b.face_n);
    if len3(line_dir) < 1e-12 {
        return false;
    }

    // Compute interval of A's intersection with B's plane projected onto `line_dir`.
    let Some((a_lo, a_hi)) = tri_plane_interval(&a.v, &db, line_dir) else {
        return false;
    };
    let Some((b_lo, b_hi)) = tri_plane_interval(&b.v, &da, line_dir) else {
        return false;
    };

    a_lo <= b_hi + 1e-6 && b_lo <= a_hi + 1e-6
}

/// Compute the 1D interval `[min_proj, max_proj]` along `axis` where triangle `v`
/// intersects the plane defined by signed vertex distances `d`.
fn tri_plane_interval(v: &[Vec3; 3], d: &[f64; 3], axis: Vec3) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut count = 0usize;

    for i in 0..3 {
        let j = (i + 1) % 3;
        let di = d[i];
        let dj = d[j];
        if di.abs() <= PLANE_EPS {
            let p = dot3(v[i], axis);
            lo = lo.min(p);
            hi = hi.max(p);
            count += 1;
        }
        if (di > PLANE_EPS && dj < -PLANE_EPS) || (di < -PLANE_EPS && dj > PLANE_EPS) {
            let t = di / (di - dj);
            let pt = lerp3(v[i], v[j], t);
            let p = dot3(pt, axis);
            lo = lo.min(p);
            hi = hi.max(p);
            count += 1;
        }
    }

    if count > 0 { Some((lo, hi)) } else { None }
}

/// Split a `TaggedTri` by a plane `dot(plane_n, p) = plane_d`, appending 1, 2, or 3
/// resulting triangles (preserving winding and interpolating vertex normals) to `out`.
fn split_tri_by_plane(tri: &TaggedTri, plane_n: Vec3, plane_d: f64, out: &mut Vec<TaggedTri>) {
    let d = [
        dot3(plane_n, tri.v[0]) - plane_d,
        dot3(plane_n, tri.v[1]) - plane_d,
        dot3(plane_n, tri.v[2]) - plane_d,
    ];

    let side = |x: f64| -> i8 {
        if x > PLANE_EPS {
            1
        } else if x < -PLANE_EPS {
            -1
        } else {
            0
        }
    };

    let s = [side(d[0]), side(d[1]), side(d[2])];
    let has_pos = s.contains(&1);
    let has_neg = s.contains(&-1);

    if !has_pos || !has_neg {
        // Entire triangle lies on one side (or on the plane).
        out.push(tri.clone());
        return;
    }

    // Clip into front (d >= 0) and back (d <= 0) convex polygons (3 or 4 vertices each),
    // then fan-triangulate each side on the stack with zero heap allocations.
    let mut front_v: SmallVec<[Vec3; 4]> = SmallVec::new();
    let mut front_n: SmallVec<[Vec3; 4]> = SmallVec::new();
    let mut back_v: SmallVec<[Vec3; 4]> = SmallVec::new();
    let mut back_n: SmallVec<[Vec3; 4]> = SmallVec::new();

    for i in 0..3 {
        let j = (i + 1) % 3;
        let vi = tri.v[i];
        let vj = tri.v[j];
        let ni = tri.n[i];
        let nj = tri.n[j];
        let si = s[i];
        let sj = s[j];

        if si >= 0 {
            front_v.push(vi);
            front_n.push(ni);
        }
        if si <= 0 {
            back_v.push(vi);
            back_n.push(ni);
        }

        if (si == 1 && sj == -1) || (si == -1 && sj == 1) {
            let t = (d[i] / (d[i] - d[j])).clamp(0.0, 1.0);
            let vm = lerp3(vi, vj, t);
            let nm = normalize3(lerp3(ni, nj, t)).unwrap_or(tri.face_n);
            front_v.push(vm);
            front_n.push(nm);
            back_v.push(vm);
            back_n.push(nm);
        }
    }

    emit_fan(&front_v, &front_n, tri.operand_id, out);
    emit_fan(&back_v, &back_n, tri.operand_id, out);
}

fn emit_fan(verts: &[Vec3], norms: &[Vec3], operand_id: usize, out: &mut Vec<TaggedTri>) {
    if verts.len() < 3 {
        return;
    }
    for k in 1..verts.len() - 1 {
        if dist_sq3(verts[0], verts[k]) < 1e-18
            || dist_sq3(verts[k], verts[k + 1]) < 1e-18
            || dist_sq3(verts[k + 1], verts[0]) < 1e-18
        {
            continue;
        }
        if let Some(t) = TaggedTri::from_pts(
            [verts[0], verts[k], verts[k + 1]],
            [norms[0], norms[k], norms[k + 1]],
            operand_id,
        ) {
            out.push(t);
        }
    }
}

/// Test whether 3D point `p` (already near the plane of `(a, b, c)`) lies inside triangle `(a, b, c)`.
fn point_in_triangle_3d(p: Vec3, a: Vec3, b: Vec3, c: Vec3, n: Vec3) -> bool {
    // Project onto the dominant 2D axis plane based on `n`.
    let ax = n[0].abs();
    let ay = n[1].abs();
    let az = n[2].abs();
    let proj = |q: Vec3| -> Vec2 {
        if az >= ax && az >= ay {
            [q[0], q[1]]
        } else if ax >= ay {
            [q[1], q[2]]
        } else {
            [q[0], q[2]]
        }
    };
    let pa = proj(a);
    let pb = proj(b);
    let pc = proj(c);
    let pp = proj(p);

    let o =
        |u: Vec2, v: Vec2, w: Vec2| (v[0] - u[0]) * (w[1] - u[1]) - (v[1] - u[1]) * (w[0] - u[0]);
    let area = o(pa, pb, pc);
    if area.abs() < 1e-14 {
        return false;
    }
    let sign = if area > 0.0 { 1.0 } else { -1.0 };
    let e0 = o(pa, pb, pp) * sign;
    let e1 = o(pb, pc, pp) * sign;
    let e2 = o(pc, pa, pp) * sign;
    let tol = -1e-9 * area.abs().sqrt();
    e0 >= tol && e1 >= tol && e2 >= tol
}

type RawCreaseTri = (Vec3, Vec3, Vec3, Option<[Vec3; 3]>);

fn solid_to_batches(solid: &Solid, crease_angle_deg: f64) -> Vec<(usize, Arc<SpatialMesh>)> {
    let mut grouped: BTreeMap<usize, Vec<RawCreaseTri>> = BTreeMap::new();
    for t in &solid.tris {
        grouped
            .entry(t.operand_id)
            .or_default()
            .push((t.v[0], t.v[1], t.v[2], Some(t.n)));
    }
    let mut batches: Vec<(usize, Arc<SpatialMesh>)> = Vec::with_capacity(grouped.len());
    for (op_id, tris) in grouped {
        let mesh = build_crease_aware_mesh(&tris, crease_angle_deg);
        if !mesh.triangles.is_empty() {
            batches.push((op_id, Arc::new(mesh)));
        }
    }
    batches
}

fn solid_to_output(solid: &Solid, crease_angle_deg: f64) -> CsgOutput {
    let batches = solid_to_batches(solid, crease_angle_deg);
    let combined = match batches.as_slice() {
        [] => Arc::new(build_crease_aware_mesh(&[], crease_angle_deg)),
        [(_, single)] => Arc::clone(single),
        _ => {
            let all_raw: Vec<RawCreaseTri> =
                solid.tris.iter().map(|t| (t.v[0], t.v[1], t.v[2], Some(t.n))).collect();
            Arc::new(build_crease_aware_mesh(&all_raw, crease_angle_deg))
        },
    };
    CsgOutput { batches, combined }
}

/// Utility: compute the total signed volume of a `CsgOutput` (from its combined mesh).
pub fn csg_output_signed_volume(out: &CsgOutput) -> f64 {
    super::math::mesh_signed_volume(&out.combined)
}

/// Helper to merge multiple disjoint `SpatialMesh`es into a single `SpatialMesh` without CSG.
pub fn merge_spatial_meshes(meshes: &[&SpatialMesh]) -> SpatialMesh {
    let mut vertices = Vec::new();
    let mut normals = Vec::new();
    let mut triangles = Vec::new();
    let mut has_normals = true;

    for m in meshes {
        if m.normals.is_none() {
            has_normals = false;
        }
        let base = vertices.len();
        vertices.extend_from_slice(&m.vertices);
        if let Some(ref ns) = m.normals {
            normals.extend_from_slice(ns);
        }
        for &[a, b, c] in &m.triangles {
            triangles.push([base + a, base + b, base + c]);
        }
    }

    let _ = add3([0.0; 3], [0.0; 3]);
    super::math::build_spatial_mesh(
        vertices,
        triangles,
        if has_normals { Some(normals) } else { None },
    )
}
