//! Integration tests for `Space3D` view sub-field tweening, spatial materials,
//! surface patterns, tubes, and surface-plot UVs.

use super::support::{
    build, build_clean, build_composition, frame_item_pos, opacity_at, read_view_num,
};
use super::*;
use crate::scene::Draw;
use crate::timeline::SceneDimensions;

#[test]
fn space3d_view_subfields_tween_independently_and_concurrently() {
    let source = r#"
#0s
  persp: Space3D, anchor: center, view: perspective(azimuth_deg: 20, pitch_deg: 10, distance: 800) {
    cube: Box3D, size: (40, 40, 40), color: #f9b980
  }
  flat: Space3D, anchor: center, view: ortho(15, 0) {
    cube2: Box3D, size: (40, 40, 40), color: #69c0ff
  }

#0s
  persp.view.azimuth_deg = 120 [1s, linear]
  persp.view.pitch_deg = 50 [0.5s, linear]
  persp.view.distance = 400 [0.8s, linear]
  flat.view.pitch_deg = 30 [0.5s, linear]
"#;
    let timeline = build_clean(source);

    // At 250ms: azimuth = 20 + 100*0.25 = 45, pitch = 10 + 40*0.5 = 30.
    assert!((read_view_num(&timeline, "persp", "view.azimuth_deg", 250) - 45.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "persp", "view.pitch_deg", 250) - 30.0).abs() < 1e-3);
    // At 500ms: pitch settled at 50, azimuth still halfway at 70!
    assert!((read_view_num(&timeline, "persp", "view.azimuth_deg", 500) - 70.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "persp", "view.pitch_deg", 500) - 50.0).abs() < 1e-3);
    // At 400ms (halfway through 0.8s distance tween from 800 -> 400 via inverse_distance):
    // inv_d = 0.5 * (1/800 + 1/400) = 3/1600 => distance = 1600/3 ≈ 533.333.
    let mid_dist = read_view_num(&timeline, "persp", "view.distance", 400);
    assert!(
        (mid_dist - (1600.0 / 3.0)).abs() < 0.5,
        "expected harmonic-midpoint distance ~533.33, got {mid_dist}"
    );
    assert!((read_view_num(&timeline, "persp", "view.distance", 800) - 400.0).abs() < 1e-2);
    assert!((read_view_num(&timeline, "persp", "view.azimuth_deg", 1000) - 120.0).abs() < 1e-3);

    // Ortho Space3D keeps azimuth 15 and remains orthographic (distance == 0 / non-perspective)
    // while pitch_deg tweens independently.
    assert!((read_view_num(&timeline, "flat", "view.azimuth_deg", 500) - 15.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "flat", "view.pitch_deg", 250) - 15.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "flat", "view.pitch_deg", 500) - 30.0).abs() < 1e-3);
}

#[test]
fn space3d_orbit_a_coil_builds_and_evaluates() {
    let source = r#"
config { canvas: (640, 360), bg: #202c39, ease: in_out }
let pitch = 90
let helix = (u) => (83*cos(u), 83*sin(u), 15*u - 70)

#0s
  coil: Space3D, anchor: center, view: ortho(0, 0) {
    wire: Tube(helix, (0, 3*tau/2)), radius: 5, color: #f9b980
  }
  angle: Text("View elevation  {pitch}°"), at: (50%, 85%), font_size: 22, color: #c4d2df, opacity: 0

#>0.7s
  coil.view.pitch_deg = pitch * 0.36 [0.85s]
#>0.6s
  coil.view.pitch_deg = pitch [0.95s]
#>
  angle.opacity = 1 [0.3s]
"#;
    let timeline = build_clean(source);

    assert!(
        (timeline.playback_duration_seconds() - 3.4).abs() < 1e-6,
        "expected auto duration 3.4s, got {}",
        timeline.playback_duration_seconds()
    );
    assert!((read_view_num(&timeline, "coil", "view.azimuth_deg", 0) - 0.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.pitch_deg", 0) - 0.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.pitch_deg", 1550) - 32.4).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.pitch_deg", 2150) - 32.4).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.pitch_deg", 3100) - 90.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.azimuth_deg", 3100) - 0.0).abs() < 1e-3);
    assert!((opacity_at(&timeline, "angle", 3100) - 0.0).abs() < 1e-4);
    assert!((opacity_at(&timeline, "angle", 3400) - 1.0).abs() < 1e-4);

    timeline.set_gpu_spatial(true);
    for t in [0.0, 1.5, 3.2] {
        let scene = timeline.evaluate(
            t,
            SceneDimensions {
                width: 640,
                height: 360,
            },
        );
        let spatial = scene.draws().iter().find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        });
        assert!(
            spatial.is_some_and(|layer| !layer.patches.is_empty()),
            "expected non-empty Space3D patches at t={t}s"
        );
    }
}

#[test]
fn space3d_view_subfield_reads_always_overrides_validation_and_carry() {
    // 1. Reading `coil.view.{pitch_deg, azimuth_deg, distance}` in build & `always` expressions,
    //    and `always { coil.view.pitch_deg = 60 }` overriding pitch without wiping azimuth.
    let dynamic = build_clean(
        r#"
#0s
  coil: Space3D, anchor: center, view: perspective(azimuth_deg: 45, pitch_deg: 20, distance: 600) {
    cube: Box3D, size: (50, 50, 50), color: #f9b980
  }
  marker: Rect((10, 10)), at: (coil.view.azimuth_deg, coil.view.pitch_deg)
  always {
    coil.view.pitch_deg = 60
    marker.at = (coil.view.pitch_deg, coil.view.distance / 2)
  }
"#,
    );
    let marker_pos = dynamic.resolve_actor_world_position("marker", 0, [640.0, 360.0]).unwrap();
    assert!(
        (marker_pos[0] - 45.0).abs() < 1e-3 && (marker_pos[1] - 20.0).abs() < 1e-3,
        "marker={marker_pos:?}"
    );
    // In frame evaluation, `marker` reads the updated `coil.view.pitch_deg` (60) and `coil.view.distance / 2` (300).
    let marker_frame = frame_item_pos(&dynamic, "marker", 0.5);
    assert!(
        (marker_frame[0] - 60.0).abs() < 1e-2 && (marker_frame[1] - 300.0).abs() < 1e-2,
        "expected marker center (60, 300) from always read of coil.view.*, got {marker_frame:?}"
    );

    let reference = build_clean(
        r#"
#0s
  coil: Space3D, anchor: center, view: perspective(azimuth_deg: 45, pitch_deg: 60, distance: 600) {
    cube: Box3D, size: (50, 50, 50), color: #f9b980
  }
"#,
    );
    dynamic.set_gpu_spatial(true);
    reference.set_gpu_spatial(true);
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    let dyn_layer = dynamic
        .evaluate(0.5, dims)
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer.patches.len()),
            _ => None,
        })
        .expect("dynamic Space3D layer");
    let ref_layer = reference
        .evaluate(0.5, dims)
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer.patches.len()),
            _ => None,
        })
        .expect("reference Space3D layer");
    assert_eq!(dyn_layer, ref_layer);
    assert!(dyn_layer > 0);

    // 2. Out-of-range pitch and non-positive distance produce build errors.
    let bad = build(
        r#"
#0s
  coil: Space3D, anchor: center, view: ortho(0, 0)
#1s
  coil.view.pitch_deg = 120
  coil.view.distance = 0
"#,
    );
    let error_count = bad.diagnostics.iter().filter(|d| d.is_error()).count();
    assert!(error_count >= 2, "expected >=2 validation errors, got: {:?}", bad.diagnostics);

    // 3. Carry-forward persistence keeps independent view tracks intact.
    let comp_src = r#"
# s1
config { duration: 1s }
#0s
  coil: Space3D, anchor: center, view: perspective(azimuth_deg: 10, pitch_deg: 15, distance: 500) {
    cube: Box3D, size: (40, 40, 40), color: #f9b980
  }
  coil.view.pitch_deg = 55 [1s, linear]
#1s
  persist(target: coil)
  play s2

# s2
config { duration: 1s }
#0s
  coil.view.azimuth_deg = 70 [1s, linear]
"#;
    let comp = build_composition(comp_src);
    let s2 = &comp.scenes["s2"].timeline;
    assert!((read_view_num(s2, "coil", "view.pitch_deg", 0) - 55.0).abs() < 1e-2);
    assert!((read_view_num(s2, "coil", "view.azimuth_deg", 0) - 10.0).abs() < 1e-2);
    assert!((read_view_num(s2, "coil", "view.azimuth_deg", 1000) - 70.0).abs() < 1e-2);
    assert!((read_view_num(s2, "coil", "view.distance", 0) - 500.0).abs() < 1.0);
}

#[test]
fn spatial_material_tracks_and_shading_response() {
    let source = r#"
#0s
stage: Space3D, at: (200, 150), view: (20, 20), light_dir: (0, 0, 1) {
    orb: Sphere, xyz: (0, 0, 0), radius: 40, color: #e0b354, metallic: 0.9, roughness: 0.2, rim: 0.5, emissive: 0.4, surface_pattern: "brushed"
}
#1s
stage.orb.roughness = 0.8 [1s]
"#;
    let tl = build_timeline(source);
    let mat_default = crate::scene::SpatialMaterial::default();
    assert!(mat_default.is_legacy_diffuse());
    let mat_gold = crate::scene::SpatialMaterial {
        metallic: 0.9,
        roughness: 0.2,
        rim: 0.5,
        emissive: 0.4,
        pattern: crate::scene::SpatialPattern::Brushed,
        pattern_phase: 0.0,
    };
    assert!(!mat_gold.is_legacy_diffuse());
    let base = [0.88_f32, 0.70, 0.33];
    let n = [0.0, 0.0, 1.0];
    let l = [0.0, 0.0, 1.0];
    let v = [0.0, 0.0, 1.0];
    let lit_gold = mat_gold.shade_rgb(base, n, l, v, false);
    let lit_matte = mat_default.shade_rgb(base, n, l, v, false);
    assert!(
        lit_gold[0] > lit_matte[0] || lit_gold[1] > lit_matte[1],
        "glossy metallic highlight should brighten direct reflection: gold={lit_gold:?} matte={lit_matte:?}"
    );
    let _ = tl;
}

#[test]
fn spatial_tube_taper_pattern_phase_and_surface_plot_uvs() {
    let source = r#"
#0s
stage: Space3D, at: (200, 150), size: (400, 300), scale: 80, view: (25, 25, 10) {
    orbit: Tube, func: (t) => (t * 2.0, 0.3 * sin(t * 3.0), 0), t_domain: (0, 1), radius: 0.2, taper: 0.9, surface_pattern: "trail", pattern_phase: 0.0, color: #ffaa44
    well: SurfacePlot, x_domain: (-2, 2), y_domain: (-2, 2), resolution: 8, surface_pattern: "grid", pattern_phase: 0.25, color: #4488ff, func: (x, y) => -0.2 * (x * x + y * y)
}
stage.orbit.pattern_phase = 2.0 [1s]
"#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let scene = report.output.evaluate_with_debug(
        0.5,
        SceneDimensions::default(),
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let mut saw_tapered_tube = false;
    let mut saw_surface_uv = false;
    let mut stack: Vec<&crate::scene::Scene> = vec![&scene];
    while let Some(cur) = stack.pop() {
        for draw in cur.draws() {
            match draw {
                crate::scene::Draw::Sampled(sampled) => {
                    stack.push(&sampled.scene);
                    if let Some((alt, _)) = &sampled.alternative {
                        stack.push(alt);
                    }
                },
                crate::scene::Draw::Filter(f) => stack.push(&f.scene),
                crate::scene::Draw::Backdrop(b) => stack.push(&b.children),
                crate::scene::Draw::Spatial { layer, .. } => {
                    for patch in &layer.patches {
                        if let crate::scene::SpatialShape::Mesh { material, data, .. } =
                            &patch.shape
                        {
                            if material.pattern == crate::scene::SpatialPattern::Trail {
                                assert!(
                                    (material.pattern_phase - 1.0).abs() < 0.05,
                                    "expected pattern_phase ~1.0 at t=0.5s, got {}",
                                    material.pattern_phase
                                );
                                // First ring is at u=0 (narrow tail), last ring before caps is at u=1 (wide head)
                                let sides = 16;
                                let ring_count = (data.vertices.len() - 2) / sides;
                                let first_ring = &data.vertices[..sides];
                                let last_ring =
                                    &data.vertices[(ring_count - 1) * sides..ring_count * sides];
                                let ring_radius = |ring: &[[f64; 3]]| -> f64 {
                                    let cy =
                                        ring.iter().map(|v| v[1]).sum::<f64>() / ring.len() as f64;
                                    let cz =
                                        ring.iter().map(|v| v[2]).sum::<f64>() / ring.len() as f64;
                                    ring.iter()
                                        .map(|v| ((v[1] - cy).powi(2) + (v[2] - cz).powi(2)).sqrt())
                                        .sum::<f64>()
                                        / ring.len() as f64
                                };
                                let r_start = ring_radius(first_ring);
                                let r_end = ring_radius(last_ring);
                                assert!(
                                    r_start < r_end * 0.4,
                                    "taper=0.9 should narrow start ring vs end ring: r_start={r_start:.3}, r_end={r_end:.3}"
                                );
                                saw_tapered_tube = true;
                            }
                            if material.pattern == crate::scene::SpatialPattern::Grid {
                                let uvs = data
                                    .uv
                                    .as_ref()
                                    .expect("SurfacePlot should emit normalized UVs");
                                assert_eq!(uvs.len(), data.vertices.len());
                                let min_u = uvs.iter().map(|u| u[0]).fold(f32::INFINITY, f32::min);
                                let max_u =
                                    uvs.iter().map(|u| u[0]).fold(f32::NEG_INFINITY, f32::max);
                                let min_v = uvs.iter().map(|u| u[1]).fold(f32::INFINITY, f32::min);
                                let max_v =
                                    uvs.iter().map(|u| u[1]).fold(f32::NEG_INFINITY, f32::max);
                                assert!(
                                    min_u.abs() < 1e-4 && (max_u - 1.0).abs() < 1e-4,
                                    "u range: {min_u}..{max_u}"
                                );
                                assert!(
                                    min_v.abs() < 1e-4 && (max_v - 1.0).abs() < 1e-4,
                                    "v range: {min_v}..{max_v}"
                                );
                                saw_surface_uv = true;
                            }
                        }
                    }
                },
                _ => {},
            }
        }
    }
    assert!(saw_tapered_tube, "expected tapered Tube mesh (diags={:?})", report.diagnostics);
    assert!(saw_surface_uv, "expected SurfacePlot mesh with UVs");
}

#[test]
fn spatial_star_magma_and_keyframed_surface_pattern_switching() {
    let source = r#"
#0s
stage: Space3D, at: (200, 150), size: (400, 300), scale: 80, view: (25, 25, 10) {
    sun: Sphere, xyz: (1.5, 0, 0), radius: 0.4, color: #f59e0b, emissive: 0.5, surface_pattern: "star"
    planet: Sphere, xyz: (0, 0, 0), radius: 0.8, color: #2b5b84, roughness: 0.75, surface_pattern: "marble"
}
#2s
stage.planet.surface_pattern = "magma"
stage.planet.roughness = 0.85 [0.2s]
#4s
stage.planet.surface_pattern = "grain"
stage.planet.roughness = 0.90 [0.2s]
"#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let patterns_at = |t: f64| -> Vec<crate::scene::SpatialPattern> {
        let scene = report.output.evaluate_with_debug(
            t,
            SceneDimensions::default(),
            DebugRenderOptions {
                spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
                ..Default::default()
            },
            &mut None,
        );
        let mut out = Vec::new();
        for draw in scene.draws() {
            if let crate::scene::Draw::Spatial { layer, .. } = draw {
                for patch in &layer.patches {
                    if let crate::scene::SpatialShape::Mesh { material, .. }
                    | crate::scene::SpatialShape::Sphere { material, .. } = &patch.shape
                    {
                        out.push(material.pattern);
                    }
                }
            }
        }
        out
    };

    let planet_id = report
        .output
        .world()
        .get_id("stage.planet")
        .or_else(|| report.output.world().get_id("planet"))
        .expect("planet");
    let proj = report
        .output
        .world()
        .geometry(planet_id)
        .projection
        .as_ref()
        .expect("planet projection");
    assert_eq!(
        proj.read("surface_pattern", 1000),
        Some(crate::timeline::Value::Str("marble".into()))
    );
    assert_eq!(
        proj.read("surface_pattern", 3000),
        Some(crate::timeline::Value::Str("magma".into()))
    );
    assert_eq!(
        proj.read("surface_pattern", 5000),
        Some(crate::timeline::Value::Str("grain".into()))
    );
    let p1 = patterns_at(1.0);
    assert!(p1.contains(&crate::scene::SpatialPattern::Star));
    assert!(p1.contains(&crate::scene::SpatialPattern::Marble));

    let p3 = patterns_at(3.0);
    let p5 = patterns_at(5.0);
    assert!(
        p3.contains(&crate::scene::SpatialPattern::Magma),
        "p1={p1:?} p3={p3:?} p5={p5:?} diags={:?}",
        report.diagnostics
    );

    assert!(
        p5.contains(&crate::scene::SpatialPattern::Grain),
        "p1={p1:?} p3={p3:?} p5={p5:?}"
    );
}

#[test]
fn spatial_tube_accepts_direct_points_polyline() {
    let source = r#"
        config { duration: 1s }
        let pts = {(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 1.0, 0.5)}
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), scale: 80, view: (20, 25, 8) {
            path: Tube, points: pts, radius: 0.08, color: #38bdf8, stroke_progress: 1.0
        }
    "#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    let scene = report.output.evaluate_with_debug(
        0.0,
        SceneDimensions::default(),
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let has_mesh = scene.draws().iter().any(|draw| {
        matches!(draw, crate::scene::Draw::Spatial { layer, .. } if !layer.patches.is_empty())
    });
    assert!(has_mesh, "Tube with direct points should emit a spatial mesh patch");
}

#[test]
fn surface_plot_accepts_stroke_and_stroke_width_for_gpu_wireframe() {
    let source = r#"
        config { duration: 1s }
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: ortho(34.0, 28.0) {
            lobe: SurfacePlot,
                x_domain: (-2.0, 2.0), y_domain: (-2.0, 2.0), resolution: 16,
                func: (x, y) => exp(-(x * x + y * y)),
                color: #f59e0b, stroke: #38bdf8, stroke_width: 0.65, opacity: 0.78
        }
    "#;
    let report = build(source);
    assert!(
        report.diagnostics.is_empty(),
        "expected zero diagnostics, got {:?}",
        report.diagnostics
    );
    let dims = crate::timeline::SceneDimensions {
        width: 400,
        height: 300,
    };
    let scene = report.output.evaluate_with_debug(
        0.0,
        dims,
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let mut found = None;
    let mut stack: Vec<&crate::scene::Scene> = vec![&scene];
    while let Some(cur) = stack.pop() {
        for draw in cur.draws() {
            match draw {
                crate::scene::Draw::Sampled(sampled) => {
                    stack.push(&sampled.scene);
                    if let Some((alt, _)) = &sampled.alternative {
                        stack.push(alt);
                    }
                },
                crate::scene::Draw::Spatial { layer, .. } => {
                    for patch in &layer.patches {
                        if let crate::scene::SpatialShape::Mesh { wireframe, .. } = &patch.shape {
                            found = *wireframe;
                        }
                    }
                },
                _ => {},
            }
        }
    }
    let wf = found.expect("expected GPU SpatialShape::Mesh with wireframe payload");
    assert!((wf.cells - 15.0).abs() < 1e-5, "wf={wf:?}");
    assert!(wf.width_px > 0.5, "wf={wf:?}");
    assert!((wf.color[3] - 0.78).abs() < 1e-3, "wf={wf:?}");

    // Also exercise the CPU reference fallback on the same wireframe SurfacePlot.
    let ref_scene = report.output.evaluate_with_debug(
        0.0,
        dims,
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Reference,
            ..Default::default()
        },
        &mut None,
    );
    assert!(!ref_scene.draws().is_empty());
}
