//! Pure-Rust, WASM-friendly 2D/3D procedural mesh and CSG boolean geometry kernel.
//!
//! Provides:
//! - 2D `kurbo::BezPath` flattening, polygon-with-holes earcut triangulation, and 2D CSG
//!   (`Union`, `Subtract`, `Intersect`) preserving holes.
//! - Watertight Z-up `SpatialMesh` procedural generators: `mesh_box`, `mesh_sphere`,
//!   `mesh_cylinder` (cylinder / frustum / cone), `mesh_torus`, `mesh_extrude`, and `mesh_lathe`.
//! - BVH-accelerated 3D manifold mesh CSG with AABB early-outs, coplanar handling, N-ary
//!   disjoint tool batching, crease-aware normals, and per-operand material provenance.
//! - Thread-safe content-hash LRU [`BooleanMeshCache`] returning `Arc`-backed mesh batches.

pub mod bvh;
pub mod cache;
pub mod csg;
pub mod math;
pub mod poly2d;
pub mod primitives;

/// Boolean set operation supported in both 2D (`BezPath`) and 3D (`SpatialMesh`) CSG.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BooleanOp {
    /// Set union (`A ∪ B`).
    Union,
    /// Set difference (`A \ B`).
    Subtract,
    /// Set intersection (`A ∩ B`).
    Intersect,
}

pub use cache::{BooleanCacheKey, BooleanMeshCache, CachedCsgBatches};
pub use csg::{
    CsgOperand, CsgOutput, DEFAULT_CREASE_ANGLE_DEG, boolean_3d, boolean_3d_with_crease,
    csg_output_signed_volume, merge_spatial_meshes,
};
pub use math::{Aabb3, Affine3, Vec2, Vec3, hash_spatial_mesh, mesh_signed_volume};
pub use poly2d::{
    Polygon2D, bezpath_to_polygons, boolean_2d, boolean_polygons_2d, polygons_to_bezpath,
    ring_signed_area, triangulate_polygon,
};
pub use primitives::{mesh_box, mesh_cylinder, mesh_extrude, mesh_lathe, mesh_sphere, mesh_torus};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::SpatialMesh;
    use kurbo::{BezPath, Circle, Point, Rect, Shape};
    use std::collections::HashMap;
    use std::f64::consts::PI;
    use std::sync::Arc;
    use std::time::Instant;

    /// Check that every vertex and normal is finite, non-empty, has positive signed volume,
    /// and passes a quantized-position watertight manifold edge check (every undirected edge
    /// is shared by an even number of directed half-edges, with balanced opposite orientations).
    fn assert_valid_closed_mesh(mesh: &SpatialMesh, label: &str) {
        assert!(!mesh.vertices.is_empty(), "{label}: vertices empty");
        assert!(!mesh.triangles.is_empty(), "{label}: triangles empty");
        for (i, v) in mesh.vertices.iter().enumerate() {
            assert!(
                v[0].is_finite() && v[1].is_finite() && v[2].is_finite(),
                "{label}: non-finite vertex {i}: {v:?}"
            );
        }
        if let Some(ref ns) = mesh.normals {
            assert_eq!(ns.len(), mesh.vertices.len(), "{label}: normals len mismatch");
            for (i, n) in ns.iter().enumerate() {
                assert!(
                    n[0].is_finite() && n[1].is_finite() && n[2].is_finite(),
                    "{label}: non-finite normal {i}: {n:?}"
                );
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                assert!((l - 1.0).abs() < 1e-3, "{label}: non-unit normal {i}: {n:?} (len={l})");
            }
        }
        let vol = mesh_signed_volume(mesh);
        assert!(vol > 0.0, "{label}: expected positive signed volume, got {vol}");

        // Watertight directed half-edge balance check on quantized vertex positions.
        let quant = |p: [f64; 3]| -> (i64, i64, i64) {
            (
                (p[0] * 1e5).round() as i64,
                (p[1] * 1e5).round() as i64,
                (p[2] * 1e5).round() as i64,
            )
        };
        let mut edge_balance: HashMap<((i64, i64, i64), (i64, i64, i64)), i32> = HashMap::new();
        for &[i0, i1, i2] in &mesh.triangles {
            let qs = [
                quant(mesh.vertices[i0]),
                quant(mesh.vertices[i1]),
                quant(mesh.vertices[i2]),
            ];
            for e in 0..3 {
                let a = qs[e];
                let b = qs[(e + 1) % 3];
                assert_ne!(a, b, "{label}: degenerate zero-length edge in triangle");
                if a < b {
                    *edge_balance.entry((a, b)).or_insert(0) += 1;
                } else {
                    *edge_balance.entry((b, a)).or_insert(0) -= 1;
                }
            }
        }
        let open_edges: usize = edge_balance.values().filter(|&&c| c != 0).count();
        assert_eq!(
            open_edges, 0,
            "{label}: mesh is not watertight ({open_edges} unbalanced edges)"
        );
    }

    #[test]
    fn test_procedural_box_sphere_torus() {
        let b = mesh_box([2.0, 3.0, 4.0]);
        assert_valid_closed_mesh(&b, "box");
        assert!((mesh_signed_volume(&b) - 24.0).abs() < 1e-9);

        let s = mesh_sphere(1.5, 32, 16);
        assert_valid_closed_mesh(&s, "sphere");
        let expected_sphere_vol = (4.0 / 3.0) * PI * 1.5_f64.powi(3);
        let rel_err = (mesh_signed_volume(&s) - expected_sphere_vol).abs() / expected_sphere_vol;
        assert!(rel_err < 0.03, "sphere volume rel_err={rel_err}");

        let t = mesh_torus(2.0, 0.5, 32, 16);
        assert_valid_closed_mesh(&t, "torus");
        let expected_torus_vol = 2.0 * PI * PI * 2.0 * 0.5 * 0.5;
        let rel_err_t = (mesh_signed_volume(&t) - expected_torus_vol).abs() / expected_torus_vol;
        assert!(rel_err_t < 0.05, "torus volume rel_err={rel_err_t}");
    }

    #[test]
    fn test_procedural_cylinder_cone_frustum() {
        let cyl = mesh_cylinder(1.0, 1.0, 3.0, 48);
        assert_valid_closed_mesh(&cyl, "cylinder");
        let expected_cyl = PI * 1.0 * 1.0 * 3.0;
        assert!((mesh_signed_volume(&cyl) - expected_cyl).abs() / expected_cyl < 0.01);

        let cone = mesh_cylinder(1.5, 0.0, 4.0, 48);
        assert_valid_closed_mesh(&cone, "cone");
        let expected_cone = (1.0 / 3.0) * PI * 1.5 * 1.5 * 4.0;
        assert!((mesh_signed_volume(&cone) - expected_cone).abs() / expected_cone < 0.01);

        let frustum = mesh_cylinder(2.0, 1.0, 3.0, 48);
        assert_valid_closed_mesh(&frustum, "frustum");
        let expected_frustum = (1.0 / 3.0) * PI * 3.0 * (4.0 + 2.0 + 1.0);
        assert!((mesh_signed_volume(&frustum) - expected_frustum).abs() / expected_frustum < 0.01);
    }

    #[test]
    fn test_procedural_extrude_with_hole_and_bevel() {
        // 4x4 outer square with 2x2 centered square hole -> area = 12, depth = 2 -> vol = 24.
        let mut path = BezPath::new();
        path.move_to(Point::new(-2.0, -2.0));
        path.line_to(Point::new(2.0, -2.0));
        path.line_to(Point::new(2.0, 2.0));
        path.line_to(Point::new(-2.0, 2.0));
        path.close_path();

        // Inner hole.
        path.move_to(Point::new(-1.0, -1.0));
        path.line_to(Point::new(-1.0, 1.0));
        path.line_to(Point::new(1.0, 1.0));
        path.line_to(Point::new(1.0, -1.0));
        path.close_path();

        let ext = mesh_extrude(&path, 2.0, 0.0, 0.05);
        assert_valid_closed_mesh(&ext, "extrude_with_hole");
        assert!(
            (mesh_signed_volume(&ext) - 24.0).abs() < 1e-6,
            "extrude volume = {}",
            mesh_signed_volume(&ext)
        );

        let ext_bevel = mesh_extrude(&path, 2.0, 0.15, 0.05);
        assert_valid_closed_mesh(&ext_bevel, "extrude_with_hole_bevel");
        assert!(mesh_signed_volume(&ext_bevel) < 24.0 && mesh_signed_volume(&ext_bevel) > 20.0);
    }

    #[test]
    fn test_procedural_lathe_full_and_partial_caps() {
        // Simple rectangle profile in (r, z): r in [0, 1], z in [-1, 1] -> cylinder vol = 2*pi.
        let mut profile = BezPath::new();
        profile.move_to(Point::new(0.0, -1.0));
        profile.line_to(Point::new(1.0, -1.0));
        profile.line_to(Point::new(1.0, 1.0));
        profile.line_to(Point::new(0.0, 1.0));

        let full = mesh_lathe(&profile, 360.0, 48, 0.05);
        assert_valid_closed_mesh(&full, "lathe_360");
        let expected_full = 2.0 * PI;
        assert!((mesh_signed_volume(&full) - expected_full).abs() / expected_full < 0.01);

        let half = mesh_lathe(&profile, 180.0, 24, 0.05);
        assert_valid_closed_mesh(&half, "lathe_180_capped");
        let expected_half = PI;
        assert!((mesh_signed_volume(&half) - expected_half).abs() / expected_half < 0.02);
    }

    #[test]
    fn test_2d_boolean_union_subtract_intersect_disjoint() {
        let a = Rect::new(-2.0, -2.0, 2.0, 2.0).to_path(0.01); // area 16
        let b_overlap = Rect::new(0.0, -1.0, 3.0, 1.0).to_path(0.01); // area 6, overlap 2x2 = 4

        let u = boolean_2d(&a, &b_overlap, BooleanOp::Union, 0.01);
        let u_polys = bezpath_to_polygons(&u, 0.01);
        let u_area: f64 = u_polys
            .iter()
            .map(|p| {
                ring_signed_area(&p.outer)
                    + p.holes.iter().map(|h| ring_signed_area(h)).sum::<f64>()
            })
            .sum();
        assert!((u_area - 18.0).abs() < 1e-3, "2D union area = {u_area}");

        let inter = boolean_2d(&a, &b_overlap, BooleanOp::Intersect, 0.01);
        let i_polys = bezpath_to_polygons(&inter, 0.01);
        let i_area: f64 = i_polys
            .iter()
            .map(|p| {
                ring_signed_area(&p.outer)
                    + p.holes.iter().map(|h| ring_signed_area(h)).sum::<f64>()
            })
            .sum();
        assert!((i_area - 4.0).abs() < 1e-3, "2D intersect area = {i_area}");

        // Subtract an interior circle from square -> creates a hole!
        let hole_circle = Circle::new((0.0, 0.0), 1.0).to_path(0.01);
        let sub = boolean_2d(&a, &hole_circle, BooleanOp::Subtract, 0.01);
        let s_polys = bezpath_to_polygons(&sub, 0.01);
        assert_eq!(s_polys.len(), 1, "expected 1 outer polygon");
        assert_eq!(s_polys[0].holes.len(), 1, "expected 1 hole preserved");
        let s_area = ring_signed_area(&s_polys[0].outer) + ring_signed_area(&s_polys[0].holes[0]);
        let expected_s = 16.0 - PI;
        assert!(
            (s_area - expected_s).abs() < 0.05,
            "2D subtract hole area = {s_area}, expected {expected_s}"
        );

        // Disjoint intersect -> empty.
        let far = Rect::new(10.0, 10.0, 12.0, 12.0).to_path(0.01);
        let disj = boolean_2d(&a, &far, BooleanOp::Intersect, 0.01);
        assert!(bezpath_to_polygons(&disj, 0.01).is_empty());
    }

    #[test]
    fn test_3d_csg_box_minus_cylinder_through_hole() {
        let bx = Arc::new(mesh_box([2.0, 2.0, 2.0])); // vol = 8.0
        let cyl = Arc::new(mesh_cylinder(0.5, 0.5, 3.0, 32)); // cuts through z in [-1, 1], removed vol = pi * 0.25 * 2 = pi/2
        let out = boolean_3d(
            &[
                CsgOperand {
                    mesh: bx,
                    transform: Affine3::IDENTITY,
                    operand_id: 1,
                },
                CsgOperand {
                    mesh: cyl,
                    transform: Affine3::IDENTITY,
                    operand_id: 2,
                },
            ],
            BooleanOp::Subtract,
        );
        assert_eq!(out.batches.len(), 2, "expected both box and cylinder-wall batches");
        let vol = csg_output_signed_volume(&out);
        let expected = 8.0 - PI * 0.5 * 0.5 * 2.0;
        assert!(
            (vol - expected).abs() / expected < 0.02,
            "box - cylinder vol={vol}, expected={expected}"
        );
    }

    #[test]
    fn test_3d_csg_box_union_and_intersect_sphere() {
        let bx = Arc::new(mesh_box([2.0, 2.0, 2.0])); // vol = 8.0
        let sp = Arc::new(mesh_sphere(1.2, 24, 14)); // vol = 4/3 * pi * 1.2^3 ≈ 7.238

        let u = boolean_3d(
            &[
                CsgOperand {
                    mesh: Arc::clone(&bx),
                    transform: Affine3::IDENTITY,
                    operand_id: 0,
                },
                CsgOperand {
                    mesh: Arc::clone(&sp),
                    transform: Affine3::IDENTITY,
                    operand_id: 1,
                },
            ],
            BooleanOp::Union,
        );
        let inter = boolean_3d(
            &[
                CsgOperand {
                    mesh: Arc::clone(&bx),
                    transform: Affine3::IDENTITY,
                    operand_id: 0,
                },
                CsgOperand {
                    mesh: Arc::clone(&sp),
                    transform: Affine3::IDENTITY,
                    operand_id: 1,
                },
            ],
            BooleanOp::Intersect,
        );

        let v_a = mesh_signed_volume(&bx);
        let v_b = mesh_signed_volume(&sp);
        let v_u = csg_output_signed_volume(&u);
        let v_i = csg_output_signed_volume(&inter);

        assert!(v_u > v_a && v_u < v_a + v_b, "union vol={v_u}");
        assert!(v_i > 0.0 && v_i < v_b, "intersect vol={v_i}");
        // Inclusion-exclusion: V(A ∪ B) + V(A ∩ B) ≈ V(A) + V(B).
        let ie_err = ((v_u + v_i) - (v_a + v_b)).abs() / (v_a + v_b);
        assert!(ie_err < 0.02, "inclusion-exclusion error = {ie_err}");
    }

    #[test]
    fn test_3d_csg_coplanar_box_minus_box() {
        // 2x2x2 box minus a flush-top/flush-right 1x2x1 box -> L-shaped solid, vol = 8 - 2 = 6.
        let a = Arc::new(mesh_box([2.0, 2.0, 2.0]));
        let b = Arc::new(mesh_box([1.0, 2.0, 1.0]));
        let out = boolean_3d(
            &[
                CsgOperand {
                    mesh: a,
                    transform: Affine3::IDENTITY,
                    operand_id: 0,
                },
                CsgOperand {
                    mesh: b,
                    transform: Affine3::from_translation([0.5, 0.0, 0.5]),
                    operand_id: 1,
                },
            ],
            BooleanOp::Subtract,
        );
        let vol = csg_output_signed_volume(&out);
        assert!((vol - 6.0).abs() < 1e-4, "coplanar box-box vol={vol}, expected 6.0");
    }

    #[test]
    fn test_3d_csg_nested_box_minus_cylinder_intersect_sphere() {
        let bx = Arc::new(mesh_box([2.0, 2.0, 2.0]));
        let cyl = Arc::new(mesh_cylinder(0.4, 0.4, 3.0, 24));
        let sp = Arc::new(mesh_sphere(1.3, 24, 14));

        let step1 = boolean_3d(
            &[
                CsgOperand {
                    mesh: bx,
                    transform: Affine3::IDENTITY,
                    operand_id: 0,
                },
                CsgOperand {
                    mesh: cyl,
                    transform: Affine3::IDENTITY,
                    operand_id: 1,
                },
            ],
            BooleanOp::Subtract,
        );

        let step2 = boolean_3d(
            &[
                CsgOperand {
                    mesh: Arc::clone(&step1.combined),
                    transform: Affine3::IDENTITY,
                    operand_id: 0,
                },
                CsgOperand {
                    mesh: sp,
                    transform: Affine3::IDENTITY,
                    operand_id: 2,
                },
            ],
            BooleanOp::Intersect,
        );

        let v1 = csg_output_signed_volume(&step1);
        let v2 = csg_output_signed_volume(&step2);
        assert!(v2 > 3.0 && v2 < v1, "nested CSG vol={v2}, step1={v1}");
    }

    #[test]
    fn test_3d_csg_roofcut_three_view_solid() {
        // RoofCut solid: cylinder (r=1, h=2, z in [-1, 1]) subtracted by two symmetric
        // 45° angled cutting boxes forming a pitched gable roof along the Y axis:
        // Planes z = 1 - x (for x >= 0) and z = 1 + x (for x <= 0).
        // Analytical volume:
        // Base half-cylinder z in [-1, 0]: pi * r^2 * 1 = pi.
        // Upper roof z in [0, 1 - |x|]:
        //   Integral_{-1}^{1} 2 * sqrt(1 - x^2) * (1 - |x|) dx
        // = pi - 4 * Integral_0^1 x * sqrt(1 - x^2) dx = pi - 4/3.
        // Total analytical volume = 2*pi - 4/3 ≈ 4.94985197.
        let cyl = Arc::new(mesh_cylinder(1.0, 1.0, 2.0, 48));
        let cutter_box = Arc::new(mesh_box([4.0, 4.0, 4.0]));

        // Right cutter: plane z + x = 1 (normal (+1, 0, +1)/sqrt(2), center shifted along normal by +2.0 + 1/sqrt(2)).
        // Using RotY(+45°): local +Z maps to (+sin45, 0, +cos45) = (+1, 0, +1)/sqrt(2).
        // Local bottom face is z_local = -2. Placing center at (0, 0, 1) + 2 * normal puts bottom face on x + z = 1!
        let s2 = std::f64::consts::FRAC_1_SQRT_2;
        let rot_pos = Affine3::from_rotation_y(45.0_f64.to_radians());
        let tf_right =
            Affine3::from_translation([2.0 * s2, 0.0, 1.0 + 2.0 * s2]).then_after(&rot_pos);

        // Left cutter: plane z - x = 1 (normal (-1, 0, +1)/sqrt(2) via RotY(-45°)).
        let rot_neg = Affine3::from_rotation_y(-45.0_f64.to_radians());
        let tf_left =
            Affine3::from_translation([-2.0 * s2, 0.0, 1.0 + 2.0 * s2]).then_after(&rot_neg);

        let out = boolean_3d(
            &[
                CsgOperand {
                    mesh: cyl,
                    transform: Affine3::IDENTITY,
                    operand_id: 0,
                },
                CsgOperand {
                    mesh: Arc::clone(&cutter_box),
                    transform: tf_right,
                    operand_id: 1,
                },
                CsgOperand {
                    mesh: cutter_box,
                    transform: tf_left,
                    operand_id: 2,
                },
            ],
            BooleanOp::Subtract,
        );

        let mesh = &out.combined;
        assert!(!mesh.triangles.is_empty());
        // Verify bounding box matches [-1, 1] x [-1, 1] x [-1, 1].
        let [bmin, bmax] = mesh.bounds;
        assert!(
            (bmin[0] + 1.0).abs() < 0.02 && (bmax[0] - 1.0).abs() < 0.02,
            "x bounds: {bmin:?}..{bmax:?}"
        );
        assert!(
            (bmin[1] + 1.0).abs() < 0.02 && (bmax[1] - 1.0).abs() < 0.02,
            "y bounds: {bmin:?}..{bmax:?}"
        );
        assert!(
            (bmin[2] + 1.0).abs() < 0.02 && (bmax[2] - 1.0).abs() < 0.02,
            "z bounds: {bmin:?}..{bmax:?}"
        );

        let vol = csg_output_signed_volume(&out);
        let expected = 2.0 * PI - 4.0 / 3.0;
        let rel_err = (vol - expected).abs() / expected;
        assert!(
            rel_err < 0.015,
            "RoofCut volume={vol:.6}, expected={expected:.6}, rel_err={rel_err:.4}"
        );
    }

    #[test]
    fn test_3d_csg_disjoint_early_outs() {
        let a = Arc::new(mesh_box([1.0, 1.0, 1.0]));
        let b = Arc::new(mesh_box([1.0, 1.0, 1.0]));
        let ops = [
            CsgOperand {
                mesh: a,
                transform: Affine3::IDENTITY,
                operand_id: 0,
            },
            CsgOperand {
                mesh: b,
                transform: Affine3::from_translation([5.0, 0.0, 0.0]),
                operand_id: 1,
            },
        ];

        let u = boolean_3d(&ops, BooleanOp::Union);
        assert!((csg_output_signed_volume(&u) - 2.0).abs() < 1e-6);

        let s = boolean_3d(&ops, BooleanOp::Subtract);
        assert!((csg_output_signed_volume(&s) - 1.0).abs() < 1e-6);

        let i = boolean_3d(&ops, BooleanOp::Intersect);
        assert!(i.combined.triangles.is_empty());
    }

    #[test]
    fn test_boolean_mesh_cache_hit_and_ptr_eq() {
        let cache = BooleanMeshCache::new(8);
        let bx = Arc::new(mesh_box([2.0, 2.0, 2.0]));
        let cyl = Arc::new(mesh_cylinder(0.5, 0.5, 3.0, 24));
        let ops = [
            CsgOperand {
                mesh: bx,
                transform: Affine3::IDENTITY,
                operand_id: 0,
            },
            CsgOperand {
                mesh: cyl,
                transform: Affine3::IDENTITY,
                operand_id: 1,
            },
        ];

        let first = cache.get_or_eval(BooleanOp::Subtract, &ops);
        let second = cache.get_or_eval(BooleanOp::Subtract, &ops);

        assert!(Arc::ptr_eq(&first, &second), "expected outer Arc::ptr_eq cache hit");
        assert_eq!(first.len(), second.len());
        for (a, b) in first.iter().zip(second.iter()) {
            assert_eq!(a.0, b.0);
            assert!(Arc::ptr_eq(&a.1, &b.1), "expected inner SpatialMesh Arc::ptr_eq");
        }
        assert_eq!(cache.stats(), (1, 1));
    }

    #[test]
    fn test_3d_csg_timing_box_minus_cylinder_48() {
        let bx = Arc::new(mesh_box([2.0, 2.0, 2.0]));
        let cyl = Arc::new(mesh_cylinder(0.5, 0.5, 3.0, 48));
        let ops = [
            CsgOperand {
                mesh: bx,
                transform: Affine3::IDENTITY,
                operand_id: 0,
            },
            CsgOperand {
                mesh: cyl,
                transform: Affine3::IDENTITY,
                operand_id: 1,
            },
        ];

        let start = Instant::now();
        let out = boolean_3d(&ops, BooleanOp::Subtract);
        let elapsed = start.elapsed();

        let ms = elapsed.as_secs_f64() * 1000.0;
        eprintln!(
            "Box - Cylinder(48 segs) CSG: {:.3} ms ({} tris)",
            ms,
            out.combined.triangles.len()
        );
        assert!(!out.combined.triangles.is_empty());
        // Generous ceiling in debug builds; release is well under 20 ms.
        assert!(ms < 500.0, "Box - Cylinder(48) CSG took too long: {ms:.3} ms");
    }
}
