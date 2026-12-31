use kurbo::{Circle, Point, Rect, Shape};

use crate::scene::geom_kernel::{mesh_loft, mesh_signed_volume, mesh_sweep};
use crate::timeline::Timeline;

fn assert_valid_mesh(mesh: &crate::scene::SpatialMesh, label: &str, expect_positive_vol: bool) {
    assert!(!mesh.vertices.is_empty(), "{label}: vertices empty");
    assert!(!mesh.triangles.is_empty(), "{label}: triangles empty");
    for (i, v) in mesh.vertices.iter().enumerate() {
        assert!(
            v[0].is_finite() && v[1].is_finite() && v[2].is_finite(),
            "{label}: non-finite vertex {i}: {v:?}"
        );
    }
    let normals = mesh.normals.as_ref().expect("normals must be present");
    assert_eq!(normals.len(), mesh.vertices.len(), "{label}: normals len mismatch");
    for (i, n) in normals.iter().enumerate() {
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        assert!(
            len.is_finite() && (len - 1.0).abs() < 1e-3,
            "{label}: non-unit normal {i}: {n:?} (len={len})"
        );
    }
    for (axis, lo, hi) in [
        (0, mesh.bounds[0][0], mesh.bounds[1][0]),
        (1, mesh.bounds[0][1], mesh.bounds[1][1]),
        (2, mesh.bounds[0][2], mesh.bounds[1][2]),
    ] {
        assert!(
            lo.is_finite() && hi.is_finite() && hi >= lo,
            "{label}: invalid bounds axis {axis}"
        );
    }
    if expect_positive_vol {
        let vol = mesh_signed_volume(mesh);
        assert!(vol > 0.0, "{label}: expected positive signed volume, got {vol}");
    }
}

fn build_timeline(src: &str) -> Timeline {
    let parsed = animatix_syntax::parser::parse_source_complete(src);
    assert!(parsed.errors.is_empty(), "parse errors: {:?}", parsed.errors);
    let stmts = parsed.ast.as_deref().expect("ast");
    Timeline::build(stmts)
}

#[test]
fn sweep_helix_twist_taper_caps() {
    let profile = Rect::new(-8.0, -5.0, 8.0, 5.0).to_path(0.1);
    let spine: Vec<[f64; 3]> = (0..=40)
        .map(|i| {
            let u = i as f64 / 40.0;
            let theta = u * std::f64::consts::PI * 1.5;
            [40.0 * theta.cos(), 40.0 * theta.sin(), u * 80.0]
        })
        .collect();

    let capped = mesh_sweep(&profile, &spine, std::f64::consts::FRAC_PI_2, 0.5, false, true);
    let open = mesh_sweep(&profile, &spine, std::f64::consts::FRAC_PI_2, 0.5, false, false);

    assert_valid_mesh(&capped, "sweep_capped", true);
    assert_valid_mesh(&open, "sweep_open", false);
    assert!(
        capped.triangles.len() > open.triangles.len(),
        "capped sweep ({}) must have more triangles than open ({})",
        capped.triangles.len(),
        open.triangles.len()
    );
}

#[test]
fn loft_square_to_circle_linear_and_smooth() {
    let sq: Vec<[f64; 3]> = vec![
        [-20.0, -20.0, 0.0],
        [20.0, -20.0, 0.0],
        [20.0, 20.0, 0.0],
        [-20.0, 20.0, 0.0],
    ];
    let circle_pts: Vec<[f64; 3]> = (0..24)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / 24.0;
            [14.0 * a.cos(), 14.0 * a.sin(), 80.0]
        })
        .collect();

    let linear = mesh_loft(&[sq.clone(), circle_pts.clone()], 8, false, false, true);
    let smooth = mesh_loft(&[sq, circle_pts], 12, true, false, true);

    assert_valid_mesh(&linear, "loft_linear", true);
    assert_valid_mesh(&smooth, "loft_smooth", true);
    assert!(
        smooth.triangles.len() > linear.triangles.len(),
        "12-segment loft should have more triangles than 8-segment loft"
    );
    assert!((smooth.bounds[0][2] - 0.0).abs() < 1e-4, "loft min z should be ~0");
    assert!((smooth.bounds[1][2] - 80.0).abs() < 1e-4, "loft max z should be ~80");
}

#[test]
fn sweep_and_loft_dsl_build_boolean_and_anchors() {
    let src = r#"
sp: Space3D, size: (640, 480) {
    duct: Sweep, spine: (t) => (t * 60, sin(t * 3.14159) * 20, t * 40), domain: (0, 1), segments: 24, twist: 0.75, taper: 0.65, anchor: bottom, color: #44aaff {
        prof: Rect, size: (18, 12)
    }
    poly_pipe: Sweep, spine: {(0, 0, 0), (30, 0, 20), (60, 20, 40)}, caps: true, anchor: top, color: #ff8844 {
        c: Circle, radius: 10
    }
    nozzle: Loft, segments: 12, interpolation: smooth, anchor: bottom, color: #55cc88 {
        base: Rect, size: (36, 36)
        tip: Circle, radius: 14, at: (0, 0, 60)
    }
    drilled: Boolean, op: subtract, color: #ccaa55 {
        body: Loft, segments: 8, interpolation: linear {
            s0: Rect, size: (40, 40)
            s1: Rect, size: (28, 28), at: (0, 0, 50)
        }
        bore: Cylinder, radius: 8, height: 80, at: (0, 0, 25)
    }
}
"#;
    let tl = build_timeline(src);
    let overrides = crate::timeline::modifiers::FrameOverridesRef::Empty;
    let dims = tl.canvas_dimensions();

    for name in ["duct", "poly_pipe", "nozzle"] {
        let id = tl.world.get_id(name).unwrap_or_else(|| panic!("missing actor {name}"));
        let g = tl.world.geometry(id).projection.as_ref().expect("projection");
        let sample = tl.model_sample(id, 0, overrides).expect("sample");
        let mesh = tl
            .procedural_mesh_for(id, g, sample, 0, dims, overrides)
            .unwrap_or_else(|| panic!("procedural mesh for {name}"));
        assert_valid_mesh(&mesh, name, true);
    }

    // Verify anchor: bottom vs anchor: top shifts Z bounds to 0.
    let duct_id = tl.world.get_id("duct").unwrap();
    let duct_g = tl.world.geometry(duct_id).projection.as_ref().unwrap();
    let duct_s = tl.model_sample(duct_id, 0, overrides).unwrap();
    let duct_mesh = tl.procedural_mesh_for(duct_id, duct_g, duct_s, 0, dims, overrides).unwrap();
    let bottom_off = duct_s.anchor_offset(duct_g, 1.0, Some(duct_mesh.bounds));
    assert!(
        (bottom_off[2] + duct_mesh.bounds[0][2]).abs() < 1e-6,
        "bottom anchor must shift min_z to 0"
    );

    let pipe_id = tl.world.get_id("poly_pipe").unwrap();
    let pipe_g = tl.world.geometry(pipe_id).projection.as_ref().unwrap();
    let pipe_s = tl.model_sample(pipe_id, 0, overrides).unwrap();
    let pipe_mesh = tl.procedural_mesh_for(pipe_id, pipe_g, pipe_s, 0, dims, overrides).unwrap();
    let top_off = pipe_s.anchor_offset(pipe_g, 1.0, Some(pipe_mesh.bounds));
    assert!(
        (top_off[2] + pipe_mesh.bounds[1][2]).abs() < 1e-6,
        "top anchor must shift max_z to 0"
    );

    // Verify CSG Boolean(subtract) combining Loft + Cylinder produces non-empty mesh.
    let drilled_id = tl.world.get_id("drilled").unwrap();
    let drilled_g = tl.world.geometry(drilled_id).projection.as_ref().unwrap();
    let drilled_s = tl.model_sample(drilled_id, 0, overrides).unwrap();
    let frame = Timeline::point_query_frame(0, dims, overrides);
    let batches = tl.evaluate_3d_boolean_batches(
        drilled_id,
        drilled_g,
        drilled_s,
        [0.8, 0.7, 0.3, 1.0],
        1.0,
        &frame,
    );
    let total_tris: usize = batches.iter().map(|b| b.mesh.triangles.len()).sum();
    assert!(total_tris > 0, "Boolean subtract(Loft, Cylinder) must produce triangles");

    // Suppress unused import warnings in case kurbo Circle/Point used in future assertions.
    let _ = Circle::new(Point::ZERO, 1.0);
}

#[test]
fn loft_cap_winding_matches_outward_normals() {
    let square = vec![
        [-10.0, -10.0, 0.0],
        [10.0, -10.0, 0.0],
        [10.0, 10.0, 0.0],
        [-10.0, 10.0, 0.0],
    ];
    let top_square = vec![
        [-10.0, -10.0, 40.0],
        [10.0, -10.0, 40.0],
        [10.0, 10.0, 40.0],
        [-10.0, 10.0, 40.0],
    ];
    let mesh = crate::scene::geom_kernel::mesh_loft(&[square, top_square], 4, false, false, true);
    assert!(!mesh.triangles.is_empty());
    for tri in &mesh.triangles {
        let p0 = mesh.vertices[tri[0]];
        let p1 = mesh.vertices[tri[1]];
        let p2 = mesh.vertices[tri[2]];
        let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
        let gn = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let vn = mesh.normals.as_ref().expect("normals")[tri[0]];
        let dot = gn[0] * f64::from(vn[0]) + gn[1] * f64::from(vn[1]) + gn[2] * f64::from(vn[2]);
        assert!(dot > 0.0, "inverted loft triangle winding: gn={gn:?}, vn={vn:?}, dot={dot}");
    }
}
