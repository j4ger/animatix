use std::sync::Arc;

use crate::scene::geom_kernel::mesh_signed_volume;
use crate::scene::{SpatialMesh, SpatialShape};

use super::helpers::*;

fn gpu_meshes(tl: &Timeline, time_s: f64) -> Vec<Arc<SpatialMesh>> {
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(
        time_s,
        SceneDimensions {
            width: 128,
            height: 128,
        },
    );
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("expected GPU Draw::Spatial layer");
    layer
        .patches
        .iter()
        .filter_map(|p| match &p.shape {
            SpatialShape::Mesh { data, .. } => Some(Arc::clone(data)),
            _ => None,
        })
        .collect()
}

#[test]
fn tapered_cylinder_cone_frustum_and_animation_with_cache_reuse() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(64,64), view:ortho(35, 25) {
  cyl: Cylinder, radius:40, height:60, color:#44aaee
}
#1s
cyl.top_radius = 0 [1s]
"#,
    );

    // At t=0.0s, top_radius == radius -> untapered analytical GPU SpatialShape::Cylinder path
    assert!(gpu_meshes(&tl, 0.0).is_empty());
    let scene0 = tl.evaluate(
        0.0,
        SceneDimensions {
            width: 128,
            height: 128,
        },
    );
    let layer0 = scene0
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("expected GPU Draw::Spatial layer at t=0.0s");
    assert_eq!(layer0.patches.len(), 1);
    assert!(matches!(
        layer0.patches[0].shape,
        SpatialShape::Cylinder {
            radius,
            half_height,
            ..
        } if (radius - 40.0).abs() < 1e-5 && (half_height - 30.0).abs() < 1e-5
    ));

    // At t=1.5s, top_radius is interpolated to ~20 -> Frustum via geom_kernel::mesh_cylinder
    let m_mid = gpu_meshes(&tl, 1.5);
    assert_eq!(m_mid.len(), 1);
    assert!(!m_mid[0].triangles.is_empty());
    let vol_mid = mesh_signed_volume(&m_mid[0]);
    let expected_mid =
        (1.0 / 3.0) * std::f64::consts::PI * 60.0 * (40.0 * 40.0 + 40.0 * 20.0 + 20.0 * 20.0);
    assert!(
        (vol_mid - expected_mid).abs() / expected_mid < 0.02,
        "frustum volume {vol_mid} vs expected {expected_mid}"
    );

    // At t=2.0s, top_radius == 0 -> Cone via geom_kernel::mesh_cylinder
    let m_end = gpu_meshes(&tl, 2.0);
    assert_eq!(m_end.len(), 1);
    assert!(!m_end[0].triangles.is_empty());
    let vol_cone = mesh_signed_volume(&m_end[0]);
    let expected_cone = (1.0 / 3.0) * std::f64::consts::PI * 40.0 * 40.0 * 60.0;
    assert!(
        (vol_cone - expected_cone).abs() / expected_cone < 0.02,
        "cone volume {vol_cone} vs expected {expected_cone}"
    );

    // Identical frames at t=2.0s and t=2.5s must reuse the exact same Arc<SpatialMesh> via ptr_eq
    let m_end_repeat = gpu_meshes(&tl, 2.5);
    assert_eq!(m_end_repeat.len(), 1);
    assert!(
        Arc::ptr_eq(&m_end[0], &m_end_repeat[0]),
        "unchanged cone must hit procedural cache (Arc::ptr_eq)"
    );
}

#[test]
fn torus_evaluates_watertight_mesh_and_reuses_cache() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(64,64), view:ortho(30, 25) {
  ring: Torus, radius:60, tube_radius:18, segments:48, color:#ee8844, metallic:0.4, roughness:0.3
}
#1s
stage.view.azimuth_deg = 120 [1s]
"#,
    );

    let m0 = gpu_meshes(&tl, 0.0);
    assert_eq!(m0.len(), 1);
    assert!(!m0[0].vertices.is_empty());
    assert!(!m0[0].triangles.is_empty());
    let vol = mesh_signed_volume(&m0[0]);
    let expected = 2.0 * std::f64::consts::PI * std::f64::consts::PI * 60.0 * 18.0 * 18.0;
    assert!(
        (vol - expected).abs() / expected < 0.03,
        "torus volume {vol} vs expected {expected}"
    );

    // Camera orbit must reuse the exact same Arc<SpatialMesh>
    let m1 = gpu_meshes(&tl, 1.5);
    assert_eq!(m1.len(), 1);
    assert!(
        Arc::ptr_eq(&m0[0], &m1[0]),
        "torus under camera orbit must hit procedural cache (Arc::ptr_eq)"
    );
}

#[test]
fn extrude_consumes_2d_children_with_holes_and_bevel_and_reuses_cache() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(64,64), view:ortho(30, 25) {
  plate: Extrude, depth:40, bevel:4, color:#55cc88 {
    outer: Rect, size:(80, 80)
    hole: Circle, radius:16
  }
}
#1s
stage.view.azimuth_deg = 90 [1s]
"#,
    );

    tl.set_gpu_spatial(true);
    let scene0 = tl.evaluate(
        0.0,
        SceneDimensions {
            width: 128,
            height: 128,
        },
    );
    let layer = scene0
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("expected GPU Draw::Spatial layer");

    // Only the Extrude solid mesh should be emitted — children are consumed and NOT drawn separately!
    assert_eq!(
        layer.patches.len(),
        1,
        "Extrude children must be consumed as profile geometry and not drawn separately"
    );
    let mesh0 = match &layer.patches[0].shape {
        SpatialShape::Mesh { data, .. } => Arc::clone(data),
        _ => panic!("expected SpatialShape::Mesh for Extrude"),
    };
    assert!(!mesh0.triangles.is_empty());
    let vol = mesh_signed_volume(&mesh0);
    // 80*80 - pi*16^2 ≈ 5595.75, times depth 40 ≈ 223830 (slightly reduced by bevel 4)
    assert!(vol > 180_000.0 && vol < 230_000.0, "unexpected beveled extrude volume: {vol}");

    // Cache reuse under camera orbit
    let m1 = gpu_meshes(&tl, 1.5);
    assert_eq!(m1.len(), 1);
    assert!(
        Arc::ptr_eq(&mesh0, &m1[0]),
        "Extrude under camera orbit must hit procedural cache (Arc::ptr_eq)"
    );
}

#[test]
fn lathe_consumes_2d_profile_with_partial_sweep_and_reuses_cache() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(64,64), view:ortho(30, 25) {
  vase: Lathe, sweep_deg:180, segments:32, color:#cc66dd {
    profile: Path, commands: {
      move_to(0, -30),
      line_to(20, -30),
      line_to(20, 30),
      line_to(0, 30)
    }
  }
}
#1s
stage.view.azimuth_deg = 100 [1s]
"#,
    );

    tl.set_gpu_spatial(true);
    let scene0 = tl.evaluate(
        0.0,
        SceneDimensions {
            width: 128,
            height: 128,
        },
    );
    let layer = scene0
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("expected GPU Draw::Spatial layer");

    assert_eq!(
        layer.patches.len(),
        1,
        "Lathe children must be consumed as profile geometry and not drawn separately"
    );
    let mesh0 = match &layer.patches[0].shape {
        SpatialShape::Mesh { data, .. } => Arc::clone(data),
        _ => panic!("expected SpatialShape::Mesh for Lathe"),
    };
    assert!(!mesh0.triangles.is_empty());
    let vol = mesh_signed_volume(&mesh0);
    // Half cylinder of radius 20, height 60 -> 0.5 * pi * 20^2 * 60 = 12000 * pi ≈ 37699
    let expected = 0.5 * std::f64::consts::PI * 20.0 * 20.0 * 60.0;
    assert!(
        (vol - expected).abs() / expected < 0.03,
        "half-lathe volume {vol} vs expected {expected}"
    );

    // Cache reuse under camera orbit
    let m1 = gpu_meshes(&tl, 1.5);
    assert_eq!(m1.len(), 1);
    assert!(
        Arc::ptr_eq(&mesh0, &m1[0]),
        "Lathe under camera orbit must hit procedural cache (Arc::ptr_eq)"
    );
}

#[test]
fn p1_solids_render_on_cpu_reference_and_support_section_planes() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(64,64), view:ortho(35, 25), section_normal:(1,0,0), section_offset:0 {
  cone: Cylinder, radius:20, top_radius:0, height:40, xyz:(-30,0,0), color:#44aaee
  ring: Torus, radius:20, tube_radius:6, xyz:(30,0,0), color:#ee8844
}
"#,
    );

    // GPU path stays on GPU even with section_normal active
    let info = tl.spatial_render_path("stage", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);

    // CPU reference rasterizer also produces non-empty output
    let cpu_scene = tl.evaluate_with_debug(
        0.0,
        SceneDimensions {
            width: 128,
            height: 128,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Reference,
            ..Default::default()
        },
        &mut None,
    );
    assert!(!cpu_scene.draws().is_empty(), "CPU reference path should draw P1 solids");
}
