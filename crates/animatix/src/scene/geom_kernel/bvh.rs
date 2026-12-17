//! Compact, zero-allocation BVH over 3D triangle bounding boxes.
//!
//! Used by the 3D CSG kernel for:
//! 1. Dual-tree overlap queries (finding only intersecting triangle pairs between two meshes).
//! 2. Single-AABB overlap queries (probing coplanar faces around a centroid).
//! 3. Accelerated ray-casting for inside/outside point-in-solid classification.

use super::math::{Aabb3, Vec3, cross3, dot3, sub3};

const MAX_LEAF_SIZE: usize = 8;

/// A single node in a flat binary BVH.
#[derive(Clone, Debug)]
struct BvhNode {
    aabb: Aabb3,
    /// If `count > 0`, leaf spanning `prim_indices[first..first + count]`.
    /// Otherwise, internal node with children `first` (left) and `first + 1` (right).
    first: u32,
    count: u32,
}

/// Flat binary bounding volume hierarchy over an indexed set of triangles.
#[derive(Clone, Debug)]
pub struct TriangleBvh {
    nodes: Vec<BvhNode>,
    prim_indices: Vec<usize>,
}

impl TriangleBvh {
    /// Build a BVH from per-triangle AABBs.
    pub fn build(tri_aabbs: &[Aabb3]) -> Self {
        let n = tri_aabbs.len();
        if n == 0 {
            return Self {
                nodes: Vec::new(),
                prim_indices: Vec::new(),
            };
        }
        let mut prim_indices: Vec<usize> = (0..n).collect();
        let centroids: Vec<Vec3> = tri_aabbs.iter().map(Aabb3::center).collect();
        let mut nodes = Vec::with_capacity(2 * n);
        nodes.push(BvhNode {
            aabb: Aabb3::EMPTY,
            first: 0,
            count: n as u32,
        });
        Self::build_node(&mut nodes, 0, &mut prim_indices, tri_aabbs, &centroids, 0, n);
        Self {
            nodes,
            prim_indices,
        }
    }

    fn build_node(
        nodes: &mut Vec<BvhNode>,
        node_idx: usize,
        prim_indices: &mut [usize],
        tri_aabbs: &[Aabb3],
        centroids: &[Vec3],
        start: usize,
        end: usize,
    ) {
        let mut bounds = Aabb3::EMPTY;
        let mut centroid_bounds = Aabb3::EMPTY;
        for &pi in &prim_indices[start..end] {
            bounds.expand_aabb(&tri_aabbs[pi]);
            centroid_bounds.expand_point(centroids[pi]);
        }
        nodes[node_idx].aabb = bounds;

        let count = end - start;
        if count <= MAX_LEAF_SIZE {
            nodes[node_idx].first = start as u32;
            nodes[node_idx].count = count as u32;
            return;
        }

        let ext = centroid_bounds.extent();
        let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] {
            0
        } else if ext[1] >= ext[2] {
            1
        } else {
            2
        };

        if ext[axis] < 1e-12 {
            // All centroids coincident: keep as leaf to avoid degenerate splits.
            nodes[node_idx].first = start as u32;
            nodes[node_idx].count = count as u32;
            return;
        }

        let mid = start + count / 2;
        prim_indices[start..end].select_nth_unstable_by(mid - start, |&a, &b| {
            centroids[a][axis]
                .partial_cmp(&centroids[b][axis])
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let left_idx = nodes.len();
        nodes.push(BvhNode {
            aabb: Aabb3::EMPTY,
            first: 0,
            count: 0,
        });
        nodes.push(BvhNode {
            aabb: Aabb3::EMPTY,
            first: 0,
            count: 0,
        });
        nodes[node_idx].first = left_idx as u32;
        nodes[node_idx].count = 0;

        Self::build_node(nodes, left_idx, prim_indices, tri_aabbs, centroids, start, mid);
        Self::build_node(nodes, left_idx + 1, prim_indices, tri_aabbs, centroids, mid, end);
    }

    /// Root AABB of the entire tree, or `Aabb3::EMPTY` if empty.
    pub fn root_aabb(&self) -> Aabb3 {
        self.nodes.first().map_or(Aabb3::EMPTY, |n| n.aabb)
    }

    /// Return true if the BVH contains no triangles.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Invoke `callback(tri_idx)` for every triangle inside leaves whose AABB overlaps
    /// `query` within tolerance `eps`, with zero heap allocations.
    pub fn query_aabb<F>(&self, query: &Aabb3, eps: f64, mut callback: F)
    where
        F: FnMut(usize),
    {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = [0u32; 64];
        let mut sp = 1usize;

        while sp > 0 {
            sp -= 1;
            let idx = stack[sp] as usize;
            let node = &self.nodes[idx];
            if !node.aabb.overlaps(query, eps) {
                continue;
            }
            if node.count > 0 {
                let start = node.first as usize;
                let end = start + node.count as usize;
                for &pi in &self.prim_indices[start..end] {
                    callback(pi);
                }
            } else if sp + 2 <= stack.len() {
                let left = node.first;
                stack[sp] = left;
                stack[sp + 1] = left + 1;
                sp += 2;
            }
        }
    }

    /// Invoke `callback(tri_a, tri_b)` for every pair of triangles whose AABBs overlap
    /// within tolerance `eps` across `self` and `other`, with zero heap allocations.
    pub fn query_overlap_pairs<F>(&self, other: &Self, eps: f64, mut callback: F)
    where
        F: FnMut(usize, usize),
    {
        if self.nodes.is_empty() || other.nodes.is_empty() {
            return;
        }
        if !self.nodes[0].aabb.overlaps(&other.nodes[0].aabb, eps) {
            return;
        }
        let mut stack = [(0u32, 0u32); 128];
        let mut sp = 1usize;

        while sp > 0 {
            sp -= 1;
            let (ia_u32, ib_u32) = stack[sp];
            let ia = ia_u32 as usize;
            let ib = ib_u32 as usize;
            let na = &self.nodes[ia];
            let nb = &other.nodes[ib];
            if !na.aabb.overlaps(&nb.aabb, eps) {
                continue;
            }
            let a_leaf = na.count > 0;
            let b_leaf = nb.count > 0;

            if a_leaf && b_leaf {
                let a_start = na.first as usize;
                let a_end = a_start + na.count as usize;
                let b_start = nb.first as usize;
                let b_end = b_start + nb.count as usize;
                for &pa in &self.prim_indices[a_start..a_end] {
                    for &pb in &other.prim_indices[b_start..b_end] {
                        callback(pa, pb);
                    }
                }
            } else if sp + 2 <= stack.len() {
                if a_leaf {
                    let left_b = nb.first;
                    stack[sp] = (ia_u32, left_b);
                    stack[sp + 1] = (ia_u32, left_b + 1);
                    sp += 2;
                } else if b_leaf {
                    let left_a = na.first;
                    stack[sp] = (left_a, ib_u32);
                    stack[sp + 1] = (left_a + 1, ib_u32);
                    sp += 2;
                } else {
                    // Split the node with the larger extent.
                    let ext_a = na.aabb.extent();
                    let ext_b = nb.aabb.extent();
                    let size_a = ext_a[0] + ext_a[1] + ext_a[2];
                    let size_b = ext_b[0] + ext_b[1] + ext_b[2];
                    if size_a >= size_b {
                        let left_a = na.first;
                        stack[sp] = (left_a, ib_u32);
                        stack[sp + 1] = (left_a + 1, ib_u32);
                        sp += 2;
                    } else {
                        let left_b = nb.first;
                        stack[sp] = (ia_u32, left_b);
                        stack[sp + 1] = (ia_u32, left_b + 1);
                        sp += 2;
                    }
                }
            }
        }
    }

    /// Cast a ray `(origin, dir)` through the BVH and call `hit_fn(tri_idx)` on every
    /// triangle inside leaves whose AABB the ray intersects (for `t >= 0`),
    /// with zero heap allocations.
    pub fn query_ray<F>(&self, origin: Vec3, dir: Vec3, mut hit_fn: F)
    where
        F: FnMut(usize),
    {
        if self.nodes.is_empty() {
            return;
        }
        let inv_dir = [
            if dir[0].abs() > 1e-18 {
                1.0 / dir[0]
            } else {
                f64::INFINITY
            },
            if dir[1].abs() > 1e-18 {
                1.0 / dir[1]
            } else {
                f64::INFINITY
            },
            if dir[2].abs() > 1e-18 {
                1.0 / dir[2]
            } else {
                f64::INFINITY
            },
        ];

        let mut stack = [0u32; 64];
        let mut sp = 1usize;

        while sp > 0 {
            sp -= 1;
            let idx = stack[sp] as usize;
            let node = &self.nodes[idx];
            if !ray_intersects_aabb(origin, inv_dir, &node.aabb) {
                continue;
            }
            if node.count > 0 {
                let start = node.first as usize;
                let end = start + node.count as usize;
                for &pi in &self.prim_indices[start..end] {
                    hit_fn(pi);
                }
            } else if sp + 2 <= stack.len() {
                let left = node.first;
                stack[sp] = left;
                stack[sp + 1] = left + 1;
                sp += 2;
            }
        }
    }
}

/// Slab test for ray `(origin, inv_dir)` against an AABB (with small padding).
#[inline]
fn ray_intersects_aabb(origin: Vec3, inv_dir: Vec3, aabb: &Aabb3) -> bool {
    let pad = 1e-9;
    let mut tmin = 0.0_f64;
    let mut tmax = f64::INFINITY;
    for i in 0..3 {
        let min_i = aabb.min[i] - pad;
        let max_i = aabb.max[i] + pad;
        if inv_dir[i].is_infinite() {
            if origin[i] < min_i || origin[i] > max_i {
                return false;
            }
        } else {
            let t1 = (min_i - origin[i]) * inv_dir[i];
            let t2 = (max_i - origin[i]) * inv_dir[i];
            let (lo, hi) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
            tmin = tmin.max(lo);
            tmax = tmax.min(hi);
            if tmax < tmin {
                return false;
            }
        }
    }
    tmax >= 0.0
}

/// Möller–Trumbore ray-triangle intersection returning `Some((t, u, v))` for `t > 0`.
#[inline]
pub fn ray_triangle_intersect(
    origin: Vec3,
    dir: Vec3,
    v0: Vec3,
    v1: Vec3,
    v2: Vec3,
    eps: f64,
) -> Option<(f64, f64, f64)> {
    let e1 = sub3(v1, v0);
    let e2 = sub3(v2, v0);
    let h = cross3(dir, e2);
    let det = dot3(e1, h);
    if det.abs() < eps {
        return None;
    }
    let inv_det = 1.0 / det;
    let s = sub3(origin, v0);
    let u = inv_det * dot3(s, h);
    if !(-eps..=1.0 + eps).contains(&u) {
        return None;
    }
    let q = cross3(s, e1);
    let v = inv_det * dot3(dir, q);
    if v < -eps || u + v > 1.0 + eps {
        return None;
    }
    let t = inv_det * dot3(e2, q);
    if t > eps { Some((t, u, v)) } else { None }
}
