use std::sync::Arc;

use crate::scene::geom_kernel::{bezpath_to_polygons, mesh_signed_volume, ring_signed_area};
use crate::scene::{SpatialMesh, SpatialShape};

use super::helpers::*;

fn gpu_mesh_patches(tl: &Timeline, time_s: f64) -> Vec<([f32; 4], Arc<SpatialMesh>)> {
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(
        time_s,
        SceneDimensions {
            width: 160,
            height: 160,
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
            SpatialShape::Mesh(m) => Some((p.color, Arc::clone(&m.data))),
            _ => None,
        })
        .collect()
}

fn total_mesh_volume(patches: &[([f32; 4], Arc<SpatialMesh>)]) -> f64 {
    patches.iter().map(|(_, m)| mesh_signed_volume(m)).sum()
}

fn polygon_area(path: &kurbo::BezPath) -> (usize, usize, f64) {
    let polys = bezpath_to_polygons(path, 0.25);
    let holes: usize = polys.iter().map(|p| p.holes.len()).sum();
    let area: f64 = polys
        .iter()
        .map(|p| {
            ring_signed_area(&p.outer) + p.holes.iter().map(|h| ring_signed_area(h)).sum::<f64>()
        })
        .sum();
    (polys.len(), holes, area)
}

#[test]
fn boolean_2d_union_subtract_intersect_and_children_consumed() {
    let tl = timeline(
        r#"#0s
u: Boolean, op: union, at: (80, 80), color: #44aaee {
  a: Rect, size: (40, 40)
  b: Rect, size: (40, 40), at: (20, 0)
}
s: Boolean, op: subtract, at: (180, 80), color: #ee8844, stroke: #ffffff, stroke_width: 2 {
  outer: Rect, size: (80, 80)
  hole: Circle, radius: 20
}
i: Boolean, op: intersect, at: (280, 80), color: #55cc88 {
  ia: Rect, size: (40, 40)
  ib: Rect, size: (40, 40), at: (20, 0)
}
"#,
    );

    let dims = SceneDimensions {
        width: 400,
        height: 200,
    };
    let scene = tl.evaluate(0.0, dims);
    // Only the 3 Boolean containers draw (u fill, s fill + stroke, i fill) — children must NOT draw separately!
    let fill_count = scene.draws().iter().filter(|d| matches!(d, Draw::Fill { .. })).count();
    let stroke_count = scene.draws().iter().filter(|d| matches!(d, Draw::Stroke { .. })).count();
    assert_eq!(fill_count, 3, "expected exactly 3 Boolean fills, children must be consumed");
    assert_eq!(stroke_count, 1, "expected exactly 1 Boolean stroke on `s`");

    let empty = crate::timeline::modifiers::FrameOverridesRef::Empty;
    let u_id = tl.world.get_id("u").unwrap();
    let s_id = tl.world.get_id("s").unwrap();
    let i_id = tl.world.get_id("i").unwrap();

    // Union of two 40x40 squares shifted by 20: area = 1600 + 1600 - 800 = 2400
    let u_path = tl.evaluate_2d_boolean_path(u_id, 0, dims, empty).unwrap();
    let (_, _, u_area) = polygon_area(&u_path);
    assert!((u_area - 2400.0).abs() < 20.0, "2D union area = {u_area}");

    // Subtract radius-20 circle from 80x80 square: 1 hole, area = 6400 - pi*400 ≈ 5143.36
    let s_path = tl.evaluate_2d_boolean_path(s_id, 0, dims, empty).unwrap();
    let (s_outer, s_holes, s_area) = polygon_area(&s_path);
    assert_eq!(s_outer, 1);
    assert_eq!(s_holes, 1, "2D subtract must preserve hole");
    let expected_s = 6400.0 - std::f64::consts::PI * 400.0;
    assert!(
        (s_area - expected_s).abs() < 40.0,
        "2D subtract area = {s_area} vs {expected_s}"
    );

    // Intersect of two 40x40 squares shifted by 20: area = 20*40 = 800
    let i_path = tl.evaluate_2d_boolean_path(i_id, 0, dims, empty).unwrap();
    let (_, _, i_area) = polygon_area(&i_path);
    assert!((i_area - 800.0).abs() < 20.0, "2D intersect area = {i_area}");
}

#[test]
fn extrude_consumes_2d_boolean_child_seamlessly() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at: (80, 80), view: ortho(30deg, 25deg) {
  plate: Extrude, depth: 30, color: #55cc88 {
    profile: Boolean, op: subtract {
      outer: Rect, size: (80, 80)
      hole: Circle, radius: 18
    }
  }
}
"#,
    );

    let patches = gpu_mesh_patches(&tl, 0.0);
    assert_eq!(patches.len(), 1, "Extrude with 2D Boolean child emits 1 mesh");
    let vol = total_mesh_volume(&patches);
    let expected = (6400.0 - std::f64::consts::PI * 18.0 * 18.0) * 30.0;
    assert!(
        (vol - expected).abs() / expected < 0.03,
        "Extrude(Boolean) volume = {vol} vs expected {expected}"
    );
}

#[test]
fn boolean_3d_box_minus_cylinder_roof_cut_and_per_operand_colors() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at: (80, 80), view: ortho(35deg, 25deg) {
  drilled: Boolean, op: subtract, color: #44aaee {
    block: Box3D, size: (60, 60, 40)
    bore: Cylinder, radius: 14, height: 60, color: #ee4444
  }
}
"#,
    );

    let patches = gpu_mesh_patches(&tl, 0.0);
    // Block inherits parent blue (#44aaee), bore has explicit red (#ee4444) -> 2 colored batches!
    assert_eq!(patches.len(), 2, "expected 2 per-operand color batches");
    let has_blue = patches.iter().any(|(c, _)| c[2] > c[0] + 0.3);
    let has_red = patches.iter().any(|(c, _)| c[0] > c[2] + 0.3);
    assert!(
        has_blue && has_red,
        "expected parent blue and explicit child red batches: {patches:?}"
    );

    let vol = total_mesh_volume(&patches);
    let expected = 60.0 * 60.0 * 40.0 - std::f64::consts::PI * 14.0 * 14.0 * 40.0;
    assert!(
        (vol - expected).abs() / expected < 0.03,
        "Box3D - Cylinder volume = {vol} vs expected {expected}"
    );

    // RoofCut solid: Cylinder minus two angled Box3D cuts
    let roof_tl = timeline(
        r#"#0s
stage: Space3D, at: (80, 80), view: ortho(35deg, 25deg) {
  roof: Boolean, op: subtract, color: #5aa9e6 {
    body: Cylinder, radius: 40, height: 80
    cut_a: Box3D, size: (120, 120, 80), xyz: (0, 28, 42), rotate: (35deg, 0, 0)
    cut_b: Box3D, size: (120, 120, 80), xyz: (0, -28, 42), rotate: (-35deg, 0, 0)
  }
}
"#,
    );
    let roof_patches = gpu_mesh_patches(&roof_tl, 0.0);
    assert!(!roof_patches.is_empty());
    let roof_vol = total_mesh_volume(&roof_patches);
    let full_cyl_vol = std::f64::consts::PI * 40.0 * 40.0 * 80.0;
    assert!(
        roof_vol > full_cyl_vol * 0.2 && roof_vol < full_cyl_vol * 0.95,
        "RoofCut volume {roof_vol} should be a substantial fraction of full cylinder {full_cyl_vol}"
    );
}

#[test]
fn boolean_3d_nested_animated_and_arc_ptr_eq_cache_hit() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at: (80, 80), view: ortho(30deg, 25deg) {
  assembly: Boolean, op: union, color: #66bbee {
    base: Boolean, op: subtract {
      block: Box3D, size: (50, 50, 30)
      hole: Cylinder, radius: 10, height: 50
    }
    cap: Sphere, radius: 14, xyz: (0, 0, 22)
  }
}
#1s
stage.view.azimuth = 120deg [1s]
assembly.rotate = (0, 0, 45deg) [1s]
"#,
    );

    let p0 = gpu_mesh_patches(&tl, 0.0);
    assert!(!p0.is_empty());
    let vol0 = total_mesh_volume(&p0);
    assert!(vol0 > 50_000.0, "nested 3D Boolean volume too small: {vol0}");

    // During camera orbit + rigid-body rotation of the Boolean container,
    // the local operand transforms are unchanged -> 0ms CSG recompute + Arc::ptr_eq hit!
    let p1 = gpu_mesh_patches(&tl, 1.5);
    assert_eq!(p0.len(), p1.len());
    for (a, b) in p0.iter().zip(p1.iter()) {
        assert!(
            Arc::ptr_eq(&a.1, &b.1),
            "camera orbit and rigid-body transform on Boolean must hit BooleanMeshCache (Arc::ptr_eq)"
        );
    }

    // Animated child transform must invalidate the cache key and produce updated geometry
    let anim_tl = timeline(
        r#"#0s
stage: Space3D, at: (80, 80), view: ortho(30deg, 25deg) {
  cut: Boolean, op: subtract, color: #77ccaa {
    block: Box3D, size: (60, 60, 40)
    cutter: Box3D, size: (30, 30, 60), xyz: (0, 0, 0)
  }
}
#1s
cutter.xyz = (30, 0, 0) [1s]
"#,
    );
    let a0 = gpu_mesh_patches(&anim_tl, 0.0);
    let a1 = gpu_mesh_patches(&anim_tl, 2.0);
    assert!(!a0.is_empty() && !a1.is_empty());
    assert!(!Arc::ptr_eq(&a0[0].1, &a1[0].1), "moving child operand must recompute CSG mesh");
    let v0 = total_mesh_volume(&a0);
    let v1 = total_mesh_volume(&a1);
    // Centered cutter removes 30*30*40 = 36000; half-overlapping cutter at x=30 removes 15*30*40 = 18000
    assert!(
        v1 > v0 + 10_000.0,
        "half-overlapping cutter should leave more volume ({v1}) than centered cutter ({v0})"
    );
}

#[test]
fn boolean_multi_operand_subtract_scenes_evaluate_on_gpu() {
    let src = r#"
config { canvas: (960, 540), ease: in_out }

#0s
stage: Space3D, at: (480, 285), view: ortho(azimuth: 36deg, pitch: 26deg) {
  roof_cut: Boolean, op: subtract, xyz: (-120, 0, 0), color: #5aa9e6, metallic: 0.15, roughness: 0.45 {
    body: Cylinder, radius: 52, height: 110
    slope_pos: Box3D, size: (160, 140, 110), xyz: (0, 36, 56), rotate: (35deg, 0, 0), color: #f5b700
    slope_neg: Box3D, size: (160, 140, 110), xyz: (0, -36, 56), rotate: (-35deg, 0, 0), color: #f5b700
  }

  drilled_block: Boolean, op: subtract, xyz: (125, 0, 0), color: #70c1b3, metallic: 0.2, roughness: 0.4 {
    block: Box3D, size: (100, 100, 90)
    bore: Cylinder, radius: 28, height: 120, color: #ff6b6b
  }
}

#1s
stage.view = ortho(azimuth: 156deg, pitch: 32deg) [3s, ease: in_out]
"#;
    let tl = timeline(src);
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(
        0.5,
        SceneDimensions {
            width: 960,
            height: 540,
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
    let patches: Vec<([f32; 4], Arc<SpatialMesh>)> = layer
        .patches
        .iter()
        .filter_map(|p| match &p.shape {
            SpatialShape::Mesh(m) => Some((p.color, Arc::clone(&m.data))),
            _ => None,
        })
        .collect();
    assert!(
        patches.len() >= 4,
        "expected RoofCut + drilled_block operand batches from example, got {}",
        patches.len()
    );
    assert!(
        total_mesh_volume(&patches) > 0.0,
        "example CSG meshes must have positive total volume"
    );
}
