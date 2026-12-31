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
  persp: Space3D, anchor: center, view: perspective(azimuth: 20deg, pitch: 10deg, distance: 800) {
    cube: Box3D, size: (40, 40, 40), color: #f9b980
  }
  flat: Space3D, anchor: center, view: ortho(15deg, 0) {
    cube2: Box3D, size: (40, 40, 40), color: #69c0ff
  }

#0s
  persp.view.azimuth = 120deg [1s, linear]
  persp.view.pitch = 50deg [0.5s, linear]
  persp.view.distance = 400 [0.8s, linear]
  flat.view.pitch = 30deg [0.5s, linear]
"#;
    let timeline = build_clean(source);

    // At 250ms: azimuth = 20 + 100*0.25 = 45, pitch = 10 + 40*0.5 = 30.
    assert!(
        (read_view_num(&timeline, "persp", "view.azimuth", 250) - 45.0_f64.to_radians()).abs()
            < 1e-3
    );
    assert!(
        (read_view_num(&timeline, "persp", "view.pitch", 250) - 30.0_f64.to_radians()).abs() < 1e-3
    );
    // At 500ms: pitch settled at 50, azimuth still halfway at 70!
    assert!(
        (read_view_num(&timeline, "persp", "view.azimuth", 500) - 70.0_f64.to_radians()).abs()
            < 1e-3
    );
    assert!(
        (read_view_num(&timeline, "persp", "view.pitch", 500) - 50.0_f64.to_radians()).abs() < 1e-3
    );
    // At 400ms (halfway through 0.8s distance tween from 800 -> 400 via inverse_distance):
    // inv_d = 0.5 * (1/800 + 1/400) = 3/1600 => distance = 1600/3 ≈ 533.333.
    let mid_dist = read_view_num(&timeline, "persp", "view.distance", 400);
    assert!(
        (mid_dist - (1600.0 / 3.0)).abs() < 0.5,
        "expected harmonic-midpoint distance ~533.33, got {mid_dist}"
    );
    assert!((read_view_num(&timeline, "persp", "view.distance", 800) - 400.0).abs() < 1e-2);
    assert!(
        (read_view_num(&timeline, "persp", "view.azimuth", 1000) - 120.0_f64.to_radians()).abs()
            < 1e-3
    );

    // Ortho Space3D keeps azimuth 15 and remains orthographic (distance == 0 / non-perspective)
    // while pitch tweens independently.
    assert!(
        (read_view_num(&timeline, "flat", "view.azimuth", 500) - 15.0_f64.to_radians()).abs()
            < 1e-3
    );
    assert!(
        (read_view_num(&timeline, "flat", "view.pitch", 250) - 15.0_f64.to_radians()).abs() < 1e-3
    );
    assert!(
        (read_view_num(&timeline, "flat", "view.pitch", 500) - 30.0_f64.to_radians()).abs() < 1e-3
    );
}

#[test]
fn space3d_orbit_a_coil_builds_and_evaluates() {
    let source = r#"
config { canvas: (640, 360), bg: #202c39, ease: in_out }
let pitch = 90deg
let helix = (u) => (83*cos(u), 83*sin(u), 15*u - 70)

#0s
  coil: Space3D, anchor: center, view: ortho(0, 0) {
    wire: Tube(helix, (0, 3*tau/2)), radius: 5, color: #f9b980
  }
  angle: Text("View elevation  {pitch}°"), at: (50%, 85%), font_size: 22, color: #c4d2df, opacity: 0

#>0.7s
  coil.view.pitch = pitch * 0.36 [0.85s]
#>0.6s
  coil.view.pitch = pitch [0.95s]
#>
  angle.opacity = 1 [0.3s]
"#;
    let timeline = build_clean(source);

    assert!(
        (timeline.playback_duration_seconds() - 3.4).abs() < 1e-6,
        "expected auto duration 3.4s, got {}",
        timeline.playback_duration_seconds()
    );
    assert!((read_view_num(&timeline, "coil", "view.azimuth", 0) - 0.0).abs() < 1e-3);
    assert!((read_view_num(&timeline, "coil", "view.pitch", 0) - 0.0).abs() < 1e-3);
    assert!(
        (read_view_num(&timeline, "coil", "view.pitch", 1550) - 32.4_f64.to_radians()).abs() < 1e-3
    );
    assert!(
        (read_view_num(&timeline, "coil", "view.pitch", 2150) - 32.4_f64.to_radians()).abs() < 1e-3
    );
    assert!(
        (read_view_num(&timeline, "coil", "view.pitch", 3100) - 90.0_f64.to_radians()).abs() < 1e-3
    );
    assert!((read_view_num(&timeline, "coil", "view.azimuth", 3100) - 0.0).abs() < 1e-3);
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
    // 1. Reading `coil.view.{pitch, azimuth, distance}` in build & `always` expressions,
    //    and `always { coil.view.pitch = 60deg }` overriding pitch without wiping azimuth.
    let dynamic = build_clean(
        r#"
#0s
  coil: Space3D, anchor: center, view: perspective(azimuth: 45deg, pitch: 20deg, distance: 600) {
    cube: Box3D, size: (50, 50, 50), color: #f9b980
  }
  marker: Rect((10, 10)), at: (coil.view.azimuth, coil.view.pitch)
  always {
    coil.view.pitch = 60deg
    marker.at = (coil.view.pitch, coil.view.distance / 2)
  }
"#,
    );
    let marker_pos = dynamic.resolve_actor_world_position("marker", 0, [640.0, 360.0]).unwrap();
    assert!(
        (marker_pos[0] - 45.0_f32.to_radians()).abs() < 1e-3
            && (marker_pos[1] - 20.0_f32.to_radians()).abs() < 1e-3,
        "marker={marker_pos:?}"
    );
    // In frame evaluation, `marker` reads the updated `coil.view.pitch` (60deg in rad) and `coil.view.distance / 2` (300).
    let marker_frame = frame_item_pos(&dynamic, "marker", 0.5);
    assert!(
        (marker_frame[0] - 60.0_f64.to_radians()).abs() < 1e-2
            && (marker_frame[1] - 300.0).abs() < 1e-2,
        "expected marker center (60deg, 300) from always read of coil.view.*, got {marker_frame:?}"
    );

    let reference = build_clean(
        r#"
#0s
  coil: Space3D, anchor: center, view: perspective(azimuth: 45deg, pitch: 60deg, distance: 600) {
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
  coil.view.pitch = 120deg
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
  coil: Space3D, anchor: center, view: perspective(azimuth: 10deg, pitch: 15deg, distance: 500) {
    cube: Box3D, size: (40, 40, 40), color: #f9b980
  }
  coil.view.pitch = 55deg [1s, linear]
#1s
  persist(target: coil)
  play s2

# s2
config { duration: 1s }
#0s
  coil.view.azimuth = 70deg [1s, linear]
"#;
    let comp = build_composition(comp_src);
    let s2 = &comp.scenes["s2"].timeline;
    assert!((read_view_num(s2, "coil", "view.pitch", 0) - 55.0_f64.to_radians()).abs() < 1e-2);
    assert!((read_view_num(s2, "coil", "view.azimuth", 0) - 10.0_f64.to_radians()).abs() < 1e-2);
    assert!((read_view_num(s2, "coil", "view.azimuth", 1000) - 70.0_f64.to_radians()).abs() < 1e-2);
    assert!((read_view_num(s2, "coil", "view.distance", 0) - 500.0).abs() < 1.0);
}

#[test]
fn spatial_material_tracks_and_shading_response() {
    let source = r#"
#0s
stage: Space3D, at: (200, 150), view: ortho(20deg, 20deg), light_dir: (0, 0, 1) {
    orb: Sphere, at: (0, 0, 0), radius: 40, color: #e0b354, metallic: 0.9, roughness: 0.2, rim: 0.5, emissive: 0.4, surface_pattern: "brushed"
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
        ..Default::default()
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
stage: Space3D, at: (200, 150), size: (400, 300), scale: 80, view: perspective(25deg, 25deg, 10) {
    orbit: Tube, func: (t) => (t * 2.0, 0.3 * sin(t * 3.0), 0), domain: (0, 1), radius: 0.2, taper: 0.9, surface_pattern: "trail", pattern_phase: 0.0, color: #ffaa44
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
                        if let crate::scene::SpatialShape::Mesh(m) = &patch.shape {
                            let (material, data) = (&m.material, &m.data);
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
stage: Space3D, at: (200, 150), size: (400, 300), scale: 80, view: perspective(25deg, 25deg, 10) {
    sun: Sphere, at: (1.5, 0, 0), radius: 0.4, color: #f59e0b, emissive: 0.5, surface_pattern: "star"
    planet: Sphere, at: (0, 0, 0), radius: 0.8, color: #2b5b84, roughness: 0.75, surface_pattern: "marble"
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
                    match &patch.shape {
                        crate::scene::SpatialShape::Mesh(m) => out.push(m.material.pattern),
                        crate::scene::SpatialShape::Sphere(s) => out.push(s.material.pattern),
                        crate::scene::SpatialShape::Cylinder(c) => out.push(c.material.pattern),
                        _ => {},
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
        stage: Space3D, at: (200, 150), size: (400, 300), scale: 80, view: perspective(20deg, 25deg, 8) {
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
        stage: Space3D, at: (200, 150), size: (400, 300), view: ortho(34.0deg, 28.0deg) {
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
                        if let crate::scene::SpatialShape::Mesh(m) = &patch.shape {
                            found = m.wireframe;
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

fn find_spatial_layer(scene: &crate::scene::Scene) -> crate::scene::SpatialLayer {
    let mut stack = vec![scene];
    while let Some(cur) = stack.pop() {
        for draw in cur.draws() {
            match draw {
                crate::scene::Draw::Sampled(s) => {
                    stack.push(&s.scene);
                    if let Some((alt, _)) = &s.alternative {
                        stack.push(alt);
                    }
                },
                crate::scene::Draw::Filter(f) => stack.push(&f.scene),
                crate::scene::Draw::Backdrop(b) => stack.push(&b.children),
                crate::scene::Draw::Spatial { layer, .. } => return layer.as_ref().clone(),
                _ => {},
            }
        }
    }
    panic!("expected SpatialLayer in evaluated scene");
}

#[test]
fn declarative_lights_inherit_group3d_and_support_omni_and_spot_modes() {
    let source = r#"
        config { duration: 1s }
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso,
            look_at: (10, 0, 0) {
            floor: Box3D, size: (120, 120, 8), color: #888888
            rig: Group, at: (20, 0, 10), rotate: (0, 0, 90deg), scale: 2.0 {
                head: Light, at: (5, 0, 0), radius: 50, intensity: 1.5,
                    spot_dir: (1, 0, 0), cone: 30deg, penumbra: 0.5, color: #00ffff
                bulb: Light, at: (0, 10, 0), radius: 40, intensity: 0.6, color: #ff00ff
            }
            fill: Light, at: (30, 0, 0), color: #ffaa00, radius: 100, intensity: 0.8
            hidden_rig: Group, at: (0, 0, 0), opacity: 0.0 {
                off: Light, at: (0, 0, 5), radius: 80, intensity: 2.0, color: #ffffff
            }
        }
    "#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let scene = report.output.evaluate_with_debug(
        0.0,
        SceneDimensions {
            width: 400,
            height: 300,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let layer = find_spatial_layer(&scene);
    // Slot 0: spotlight Light (rotated +90 deg around Z: (1,0,0) -> (0,1,0),
    // local (5,0,0) scaled by 2 -> (0,10,0), plus rig (20,0,10) minus look_at (10,0,0) = (10,10,10))
    let spot = layer.point_lights[0];
    assert!(spot.is_active(), "spot should be active: {spot:?}");
    assert!((spot.position[0] - 10.0).abs() < 1e-2, "spot pos={:?}", spot.position);
    assert!((spot.position[1] - 10.0).abs() < 1e-2, "spot pos={:?}", spot.position);
    assert!((spot.position[2] - 10.0).abs() < 1e-2, "spot pos={:?}", spot.position);
    assert!((spot.radius - 100.0).abs() < 1e-2, "radius scaled by Group3D: {}", spot.radius);
    assert!(
        spot.direction[0].abs() < 1e-2 && (spot.direction[1] - 1.0).abs() < 1e-2,
        "spot dir={:?}",
        spot.direction
    );
    assert!((spot.cos_outer - 30.0_f32.to_radians().cos()).abs() < 1e-3);
    assert!((spot.cos_inner - 15.0_f32.to_radians().cos()).abs() < 1e-3);

    // Slot 1: omnidirectional Light (cone defaults to 0 -> cos_outer < -1.0)
    let bulb = layer.point_lights[1];
    assert!(bulb.is_active());
    assert!(bulb.cos_outer < -1.0, "default Light should be omni: {}", bulb.cos_outer);
    assert!((bulb.radius - 80.0).abs() < 1e-2, "bulb radius={}", bulb.radius);

    // Slot 2: direct child Light shifted by root_pose.o = -look_at = (-10,0,0) -> (20,0,0)
    let fill = layer.point_lights[2];
    assert!(fill.is_active(), "fill light should occupy slot 2");
    assert!((fill.position[0] - 20.0).abs() < 1e-2, "fill pos={:?}", fill.position);
    assert!((fill.intensity - 0.8).abs() < 1e-3);

    // Slot 3: empty (hidden_rig opacity 0.0 skipped)
    assert!(!layer.point_lights[3].is_active(), "hidden light must not occupy slot 3");
}

#[test]
fn space3d_fog_properties_reach_spatial_layer() {
    let source = r#"
        config { duration: 1s }
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso,
            fog_color: #112233, fog_density: 0.004, fog_near: 100.0, fog_far: 500.0 {
            cube: Box3D, size: (40, 40, 40), color: #cccccc
        }
    "#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let scene = report.output.evaluate_with_debug(
        0.0,
        SceneDimensions {
            width: 400,
            height: 300,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let layer = find_spatial_layer(&scene);
    assert!(layer.fog.is_active(), "fog should be active: {:?}", layer.fog);
    assert!((layer.fog.density - 0.004).abs() < 1e-6);
    assert!((layer.fog.near - 100.0).abs() < 1e-3);
    assert!((layer.fog.far - 500.0).abs() < 1e-3);
    assert!(
        layer.fog.color[2] > layer.fog.color[0],
        "expected cool blue fog color: {:?}",
        layer.fog.color
    );
}

#[test]
fn group_hierarchy_transforms_inside_space3d() {
    let valid = r#"
        config { duration: 1s }
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso {
            rig: Group, at: (10, 0, 0), rotate: (0, 0, 90deg), scale: 2.0 {
                part: Box3D, at: (5, 0, 0), size: (10, 10, 10), color: #ff5555
            }
        }
    "#;
    let report = build(valid);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    let b = report
        .output
        .spatial_actor_box("stage.rig.part", 0)
        .or_else(|| report.output.spatial_actor_box("part", 0))
        .expect("Group child actor box");
    let center = [
        (b.model_min[0] + b.model_max[0]) * 0.5,
        (b.model_min[1] + b.model_max[1]) * 0.5,
        (b.model_min[2] + b.model_max[2]) * 0.5,
    ];
    assert!((center[0] - 10.0).abs() < 1e-2, "center={center:?}");
    assert!((center[1] - 10.0).abs() < 1e-2, "center={center:?}");
}

#[test]
fn anchor_z_positions_box_cylinder_sphere_with_rotate_deg() {
    let source = r#"
        config { duration: 1s }
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso {
            b_bot: Box3D, size: (20, 20, 40), anchor: bottom, rotate: (0, 0, 45deg)
            b_top: Box3D, size: (20, 20, 40), anchor: top
            c_bot: Cylinder, radius: 10, height: 30, anchor: bottom
            s_bot: Sphere, radius: 12, anchor: bottom
        }
    "#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let box_of = |name: &str| {
        report
            .output
            .spatial_actor_box(&format!("stage.{name}"), 0)
            .or_else(|| report.output.spatial_actor_box(name, 0))
            .unwrap_or_else(|| panic!("missing box for {name}"))
    };
    let b_bot = box_of("b_bot");
    let b_top = box_of("b_top");
    let c_bot = box_of("c_bot");
    let s_bot = box_of("s_bot");
    assert!(
        b_bot.model_min[2].abs() < 1e-2 && (b_bot.model_max[2] - 40.0).abs() < 1e-2,
        "b_bot={b_bot:?}"
    );
    assert!(
        (b_top.model_min[2] + 40.0).abs() < 1e-2 && b_top.model_max[2].abs() < 1e-2,
        "b_top={b_top:?}"
    );
    assert!(
        c_bot.model_min[2].abs() < 1e-2 && (c_bot.model_max[2] - 30.0).abs() < 1e-2,
        "c_bot={c_bot:?}"
    );
    assert!(
        s_bot.model_min[2].abs() < 1e-2 && (s_bot.model_max[2] - 24.0).abs() < 1e-2,
        "s_bot={s_bot:?}"
    );
}

#[test]
fn box3d_bevel_and_new_surface_patterns_route_to_mesh_unless_face_children() {
    let source = r#"
        config { duration: 1s }
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso {
            beveled: Box3D, size: (40, 40, 20), bevel: 3.0, surface_pattern: wet_asphalt, color: #222222
            tiled: Box3D, size: (30, 30, 10), surface_pattern: tile, color: #cccccc
            rippled: Box3D, size: (30, 30, 10), surface_pattern: ripple, color: #3366aa
            faced: Box3D, size: (40, 40, 40), bevel: 3.0, color: #999999 {
                @front { lbl: Text("Hi") }
            }
        }
    "#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let scene = report.output.evaluate_with_debug(
        0.0,
        SceneDimensions {
            width: 400,
            height: 300,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let layer = find_spatial_layer(&scene);
    let mut mesh_patterns = Vec::new();
    let mut saw_plain_box_plane = false;
    for patch in &layer.patches {
        match &patch.shape {
            crate::scene::SpatialShape::Mesh(m) => {
                let material = &m.material;
                mesh_patterns.push(material.pattern);
            },
            crate::scene::SpatialShape::Face => {
                saw_plain_box_plane = true;
            },
            _ => {},
        }
    }
    assert!(
        mesh_patterns.contains(&crate::scene::SpatialPattern::WetAsphalt),
        "patterns={mesh_patterns:?}"
    );
    assert!(
        mesh_patterns.contains(&crate::scene::SpatialPattern::Tile),
        "patterns={mesh_patterns:?}"
    );
    assert!(
        mesh_patterns.contains(&crate::scene::SpatialPattern::Ripple),
        "patterns={mesh_patterns:?}"
    );
    assert!(saw_plain_box_plane, "Box3D with face children must fall back to face planes");
}

#[test]
fn lighting_none_darkroom_skips_directional_shadows_and_accepts_aliases() {
    let source = r#"
        config { duration: 1s }
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso, lighting: none {
            floor: Box3D, size: (120, 120, 8), color: #cc8844
            lamp: Light, at: (0, 0, 60), radius: 140, intensity: 2.0,
                spot_dir: (0, 0, -1), cone: 35deg, penumbra: 0.4, color: #ffd080
        }
    "#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let scene = report.output.evaluate_with_debug(
        0.0,
        SceneDimensions {
            width: 400,
            height: 300,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let layer = find_spatial_layer(&scene);
    assert_eq!(layer.lighting, crate::scene::SpatialLightingPreset::None);
    assert!(layer.shadows.is_none(), "lighting: none must skip directional shadow map pass");
    assert!(layer.point_lights[0].is_active());

    // CPU darkroom shading produces zero base illumination for non-emissive surfaces.
    let shaded = crate::scene::SpatialMaterial::default().shade_rgb_with_profile(
        [0.8, 0.5, 0.3],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        false,
        1.0,
        crate::scene::SpatialLightingPreset::None.profile(),
    );
    assert_eq!(shaded, [0.0, 0.0, 0.0]);

    // Short aliases parse to canonical presets.
    use crate::scene::SpatialLightingPreset as P;
    assert_eq!(P::from_str_opt("dark"), Some(P::None));
    assert_eq!(P::from_str_opt("studio"), Some(P::StudioPbr));
    assert_eq!(P::from_str_opt("cyber"), Some(P::CyberRim));
    assert_eq!(P::from_str_opt("matte"), Some(P::MatteDraft));
}

#[test]
fn section_cap_color_and_hatch_propagate_to_spatial_material() {
    let source = r#"
        config { duration: 1s }
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso {
            cut: Group, section_normal: (0, 1, 0), section_offset: 0,
                section_cap_color: #f59e0b, section_hatch: true {
                block: Box3D, size: (80, 80, 60), color: #334155
            }
        }
    "#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let scene = report.output.evaluate_with_debug(
        0.0,
        SceneDimensions {
            width: 400,
            height: 300,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let layer = find_spatial_layer(&scene);
    let mats: Vec<_> = layer
        .patches
        .iter()
        .filter_map(|p| match &p.shape {
            crate::scene::SpatialShape::Mesh(m) => Some(m.material),
            _ => None,
        })
        .collect();
    assert!(!mats.is_empty(), "expected mesh patches for sliced Box3D");
    for mat in mats {
        assert!(mat.section_hatch, "section_hatch must propagate to child mesh");
        assert!(
            mat.section_cap_color[3] > 0.99 && mat.section_cap_color[0] > 0.9,
            "section_cap_color must propagate to child mesh: {:?}",
            mat.section_cap_color
        );
    }
}

#[test]
fn pattern_speed_integrates_smoothly_across_ramps_without_backward_flow() {
    let source = r#"
        config { duration: 3s }
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso {
            steady: Cylinder, at: (-40, 0, 0), radius: 6, height: 60,
                color: #5eead4, surface_pattern: pulse, pattern_phase: 0.25, pattern_speed: 0.5
            ramped: Cylinder, at: (40, 0, 0), radius: 6, height: 60,
                color: #5eead4, surface_pattern: pulse, pattern_speed: 0.0
        }
        #0.5s
        stage.ramped.pattern_speed = 0.8 [0.6s, out]
        #1.8s
        stage.ramped.pattern_speed = 0.0 [0.4s, in_out]
    "#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let eval_phases = |t_s: f64| -> (f32, f32) {
        let scene = report.output.evaluate_with_debug(
            t_s,
            SceneDimensions {
                width: 400,
                height: 300,
            },
            DebugRenderOptions {
                spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
                ..Default::default()
            },
            &mut None,
        );
        let layer = find_spatial_layer(&scene);
        let phases: Vec<f32> = layer
            .patches
            .iter()
            .filter_map(|p| match &p.shape {
                crate::scene::SpatialShape::Mesh(m) => Some(m.material.pattern_phase),
                _ => None,
            })
            .collect();
        assert_eq!(phases.len(), 2, "expected 2 cylinder meshes, got {phases:?}");
        (phases[0], phases[1])
    };

    // Constant speed: phase(t) = 0.25 + 0.5 * t
    let (s0, _) = eval_phases(0.0);
    let (s1, _) = eval_phases(1.0);
    let (s2, _) = eval_phases(2.0);
    assert!((s0 - 0.25).abs() < 1e-4, "s0={s0}");
    assert!((s1 - 0.75).abs() < 1e-4, "s1={s1}");
    assert!((s2 - 1.25).abs() < 1e-4, "s2={s2}");

    // Ramped speed (0 -> 0.8 -> 0): strictly non-decreasing across entire timeline,
    // and frozen once speed returns to 0 after t=2.2s.
    let mut prev = -1.0_f32;
    for step in 0..=30 {
        let t_s = step as f64 * 0.1;
        let (_, r) = eval_phases(t_s);
        assert!(
            r + 1e-5 >= prev,
            "ramped pattern_phase moved backward at t={t_s:.1}s: {prev} -> {r}"
        );
        prev = r;
    }
    let (_, r_stop_a) = eval_phases(2.3);
    let (_, r_stop_b) = eval_phases(2.9);
    assert!(r_stop_a > 0.8, "ramped phase should have accumulated flow, got {r_stop_a}");
    assert!(
        (r_stop_b - r_stop_a).abs() < 1e-5,
        "phase must stay frozen after speed returns to 0: {r_stop_a} vs {r_stop_b}"
    );
}

#[test]
fn tube_polyline_uvs_are_arc_length_parameterized() {
    let source = r#"
        config { duration: 1s }
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso {
            pipe: Tube, points: {(0, 0, 0), (10, 0, 0), (100, 0, 0)}, radius: 2,
                color: #5eead4, surface_pattern: pulse, pattern_speed: 0.5
        }
    "#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let scene = report.output.evaluate_with_debug(
        0.5,
        SceneDimensions {
            width: 400,
            height: 300,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let layer = find_spatial_layer(&scene);
    let mesh_data = layer
        .patches
        .iter()
        .find_map(|p| match &p.shape {
            crate::scene::SpatialShape::Mesh(m) => Some(&m.data),
            _ => None,
        })
        .expect("expected tube mesh");
    let uv = mesh_data.uv.as_ref().expect("tube mesh must have UVs");
    // 3 points -> 3 rings * 16 sides + 2 cap vertices = 50 vertices.
    assert!(uv.len() >= 3 * 16, "uv.len()={}", uv.len());
    let u0 = uv[0][0];
    let u1 = uv[16][0];
    let u2 = uv[32][0];
    assert!(u0.abs() < 1e-5, "u0={u0}");
    assert!(
        (u1 - 0.1).abs() < 1e-4,
        "middle ring UV should reflect 10/100 arc-length (0.1), got {u1}"
    );
    assert!((u2 - 1.0).abs() < 1e-5, "u2={u2}");
}

#[test]
fn auto_duration_includes_dof_and_model_path_keyframes() {
    let source = r#"
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso, dof_blur: 2, dof_focus: 0 {
            beam: Line, from: (0, 0, 0), to: (10, 0, 0), stroke: #ffffff
        }
        #2s
        stage.dof_focus = 80 [1.5s]
        beam.to = (40, 0, 0) [2s]
    "#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    assert!(
        (report.output.duration_seconds() - 4.0).abs() < 1e-3,
        "expected auto duration 4.0s (beam.to finishes at 4s), got {}",
        report.output.duration_seconds()
    );

    let dof_only = r#"
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso, dof_blur: 2, dof_focus: 0 {
            orb: Sphere(20)
        }
        #1s
        stage.dof_focus = 60 [2.5s]
    "#;
    let dof_report = build(dof_only);
    let dof_errors: Vec<_> = dof_report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(dof_errors.is_empty(), "unexpected errors: {dof_errors:?}");
    assert!(
        (dof_report.output.duration_seconds() - 3.5).abs() < 1e-3,
        "expected auto duration 3.5s (dof_focus finishes at 3.5s), got {}",
        dof_report.output.duration_seconds()
    );

    let surface_only = r#"
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), view: iso {
            sheet: SurfacePlot, func: (x, y) => 0, resolution: 5
        }
        #1s
        sheet.func = (x, y) => x * y [2s]
    "#;
    let surf_report = build(surface_only);
    let surf_errors: Vec<_> = surf_report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(surf_errors.is_empty(), "unexpected errors: {surf_errors:?}");
    assert!(
        (surf_report.output.duration_seconds() - 3.0).abs() < 1e-3,
        "expected auto duration 3.0s (surface.func finishes at 3.0s), got {}",
        surf_report.output.duration_seconds()
    );
}

#[test]
fn unreferenced_empty_solid_faces_are_not_synthesized() {
    let (stmts, errors) = animatix_syntax::parser::parse_source(
        r#"
#0s
stage: Space3D, at: (320, 180), view: front {
    plain_box: Box3D, size: (40, 20, 30)
    plain_cyl: Cylinder, radius: 10, height: 20
    marked_box: Box3D, size: (40, 20, 30) {
        @front { badge: Rect, size: (50%, 50%) }
    }
}
"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&stmts.unwrap(), &Default::default());
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let tl = report.output;
    assert!(!tl.faces_referenced);
    assert!(tl.get_entity_id("plain_box").is_some());
    assert!(tl.get_entity_id("plain_box.faces.front").is_none());
    assert!(tl.get_entity_id("plain_cyl").is_some());
    assert!(tl.get_entity_id("plain_cyl.faces.top").is_none());
    assert!(tl.get_entity_id("marked_box.faces.front").is_some());
    assert!(tl.get_entity_id("marked_box.faces.back").is_none());
}

#[test]
fn free_function_face_call_synthesizes_solid_faces() {
    let (stmts, errors) = animatix_syntax::parser::parse_source(
        r#"
#0s
stage: Space3D, at: (320, 180), view: front {
    cube: Box3D, size: (40, 20, 30)
}
let f = face(cube, "front")
"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&stmts.unwrap(), &Default::default());
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let tl = report.output;
    assert!(tl.faces_referenced);
    assert!(tl.get_entity_id("cube.faces.front").is_some());
}

#[test]
fn persisted_solid_preserves_faces_when_referenced_in_later_scene() {
    let (stmts, errors) = animatix_syntax::parser::parse_source(
        r#"
# SceneA
#0s
stage: Space3D, at: (320, 180), view: front {
    cube: Box3D, size: (40, 20, 30)
}
#1s
persist(target: stage)
play SceneB

# SceneB
#0s
dot: Circle, at: cube.faces.front.center, radius: 4
#1s
"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    let report = crate::composition::Composition::build_with_options(
        &stmts.unwrap(),
        &Default::default(),
        Default::default(),
    );
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let scene_b = report.output.scenes.get("SceneB").expect("SceneB");
    assert!(scene_b.timeline.get_entity_id("cube.faces.front").is_some());
}

#[test]
fn space3d_rotate_axis_constructor() {
    let timeline = build_clean(
        r#"
#0s
  stage: Space3D, at: (320, 180), view: ortho(0deg, 0deg) {
    cube: Box3D, size: (50, 50, 50), rotate: axis((0, 1, 0), 90deg), color: #f9b980
    cube_x: Box3D, size: (50, 50, 50), rotate: axis((1, 0, 0), 35deg), color: #f9b980
  }
"#,
    );
    let schema = crate::timeline::property_registry::lookup_property("rotate").unwrap();
    let id = timeline.world().get_id("cube").expect("cube entity");
    let val = timeline.world().read_property_value_or_default(id, schema, 0);
    let crate::timeline::PropertyValue::Vec3([rx, ry, rz]) = val else {
        panic!("expected Vec3 rotation from axis((0, 1, 0), 90deg), got {val:?}");
    };
    assert!(
        rx.abs() < 1e-4 && (ry - std::f32::consts::FRAC_PI_2).abs() < 1e-4 && rz.abs() < 1e-4,
        "expected (0, FRAC_PI_2, 0) from axis((0, 1, 0), 90deg), got ({rx}, {ry}, {rz})"
    );
    let id_x = timeline.world().get_id("cube_x").expect("cube_x entity");
    let val_x = timeline.world().read_property_value_or_default(id_x, schema, 0);
    let crate::timeline::PropertyValue::Vec3([rx2, ry2, rz2]) = val_x else {
        panic!("expected Vec3 rotation from axis((1, 0, 0), 35deg), got {val_x:?}");
    };
    let expected_x = 35.0_f32.to_radians();
    assert!(
        (rx2 - expected_x).abs() < 1e-4 && ry2.abs() < 1e-4 && rz2.abs() < 1e-4,
        "expected (+35deg, 0, 0) from axis((1, 0, 0), 35deg), got ({rx2}, {ry2}, {rz2})"
    );
}

#[test]
fn multi_anchor_component_ports_bind_and_detect_cycles() {
    let source = r#"
pub component Link() {
  big_end: Anchor, at: (0, 0, 0)
  small_end: Anchor, at: (0, 0, 60)
  body: Box3D, size: (12, 12, 60), anchor: bottom
}

#0s
  stage: Space3D {
    base: Group, at: (0, 0, 0) {
      port_a: Anchor, at: (40, 0, 20)
    }
    arm: Link, at: base.port_a, anchor: small_end
  }
"#;
    let report = super::support::build_with_modules(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(
        errors.is_empty(),
        "expected multi-Anchor component port binding to build cleanly, got errors: {errors:?}"
    );
    let arm_id = report.output.world().get_id("arm").expect("arm entity");
    let [arm_o, _, _, _] =
        report.output.debug_model_pose_at(arm_id, 0).expect("arm evaluated 3D pose");
    // base.port_a is (40, 0, 20), arm.small_end is local (0, 0, 60) => arm origin is (40, 0, -40).
    assert!(
        (arm_o[0] - 40.0).abs() < 1e-3
            && arm_o[1].abs() < 1e-3
            && (arm_o[2] - (-40.0)).abs() < 1e-3,
        "expected arm pose origin (40, 0, -40), got {:?}",
        arm_o
    );
    let small_end_id = report.output.world().get_id("arm.small_end").expect("arm.small_end");
    let [se_o, _, _, _] = report
        .output
        .debug_model_pose_at(small_end_id, 0)
        .expect("arm.small_end evaluated 3D pose");
    assert!(
        (se_o[0] - 40.0).abs() < 1e-3 && se_o[1].abs() < 1e-3 && (se_o[2] - 20.0).abs() < 1e-3,
        "expected arm.small_end to align onto base.port_a (40, 0, 20), got {:?}",
        se_o
    );

    let _ = report.output.evaluate(
        0.0,
        SceneDimensions {
            width: 800,
            height: 600,
        },
    );

    // Direct 2-node 3D cycle must produce an error diagnostic rather than looping.
    let cycle_src = r#"
#0s
  stage: Space3D {
    a: Group, at: b.p {
      p: Anchor, at: (0, 0, 10)
    }
    b: Group, at: a.p {
      p: Anchor, at: (0, 0, 10)
    }
  }
"#;
    let cycle_report = build(cycle_src);
    let _ = cycle_report.output.evaluate(
        0.0,
        SceneDimensions {
            width: 800,
            height: 600,
        },
    );
    assert!(
        cycle_report
            .diagnostics
            .iter()
            .any(|d| d.is_error() && d.message.to_lowercase().contains("cycl")),
        "expected cycle diagnostic for 2-node cyclic 3D anchor refs, got: {:?}",
        cycle_report.diagnostics
    );

    // 3-node cycle (a -> b -> c -> a) must also produce a cycle diagnostic.
    let cycle3_src = r#"
#0s
  stage: Space3D {
    a: Group, at: b.p {
      p: Anchor, at: (0, 0, 10)
    }
    b: Group, at: c.p {
      p: Anchor, at: (0, 0, 10)
    }
    c: Group, at: a.p {
      p: Anchor, at: (0, 0, 10)
    }
  }
"#;
    let cycle3_report = build(cycle3_src);
    let _ = cycle3_report.output.evaluate(
        0.0,
        SceneDimensions {
            width: 800,
            height: 600,
        },
    );
    assert!(
        cycle3_report
            .diagnostics
            .iter()
            .any(|d| d.is_error() && d.message.to_lowercase().contains("cycl")),
        "expected cycle diagnostic for 3-node cyclic 3D anchor refs, got: {:?}",
        cycle3_report.diagnostics
    );
}

#[test]
fn orient_controls_rotated_anchor_inheritance_in_3d() {
    let source = r#"
#0s
  stage: Space3D {
    hub: Group, at: (0, 0, 0) {
      socket: Anchor, at: (0, 0, 20), rotate: (0, 90deg, 0)
    }
    inherited: Box3D, size: (10, 10, 20), at: hub.socket, orient: true
    upright: Box3D, size: (10, 10, 20), at: hub.socket, orient: false
  }
"#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(
        errors.is_empty(),
        "expected orient test scene to build cleanly, got errors: {errors:?}"
    );
    let _ = report.output.evaluate(
        0.0,
        SceneDimensions {
            width: 800,
            height: 600,
        },
    );
    let inh_id = report.output.world().get_id("inherited").expect("inherited");
    let up_id = report.output.world().get_id("upright").expect("upright");
    let orient_prop =
        crate::timeline::property_registry::lookup_property("orient").expect("orient");
    assert_eq!(
        report.output.world().read_property_value_or_default(inh_id, orient_prop, 0),
        crate::timeline::PropertyValue::Bool(true)
    );
    assert_eq!(
        report.output.world().read_property_value_or_default(up_id, orient_prop, 0),
        crate::timeline::PropertyValue::Bool(false)
    );

    let [inh_o, inh_u, _, inh_n] =
        report.output.debug_model_pose_at(inh_id, 0).expect("inherited pose");
    let [up_o, up_u, _, up_n] = report.output.debug_model_pose_at(up_id, 0).expect("upright pose");
    // Both share the target anchor origin (0, 0, 20).
    assert!((inh_o[2] - 20.0).abs() < 1e-3 && (up_o[2] - 20.0).abs() < 1e-3);
    // `orient: false` keeps identity basis (u = (1,0,0), n = (0,0,1)).
    assert!(
        (up_u[0] - 1.0).abs() < 1e-3 && up_u[2].abs() < 1e-3,
        "expected upright u=(1,0,0), got {:?}",
        up_u
    );
    assert!(
        up_n[0].abs() < 1e-3 && (up_n[2] - 1.0).abs() < 1e-3,
        "expected upright n=(0,0,1), got {:?}",
        up_n
    );
    // `orient: true` inherits the 90deg Y rotation from hub.socket.
    assert!(
        inh_u[0].abs() < 1e-3 && inh_u[2].abs() > 0.99,
        "expected inherited u rotated by 90deg around Y, got {:?}",
        inh_u
    );
    assert!(
        inh_n[0].abs() > 0.99 && inh_n[2].abs() < 1e-3,
        "expected inherited n rotated by 90deg around Y, got {:?}",
        inh_n
    );
}

#[test]
fn lathe_and_extrude_anchor_bottom_vs_top_shift_z() {
    let source = r#"
#0s
  stage: Space3D, at: (200, 150), size: (400, 300), view: iso {
    ex_bot: Extrude, depth: 30, anchor: bottom {
      p1: Rect, size: (20, 20)
    }
    ex_top: Extrude, depth: 30, anchor: top {
      p2: Rect, size: (20, 20)
    }
    lt_bot: Lathe, segments: 12, anchor: bottom {
      p3: Path, commands: {
        move_to(10, 0),
        line_to(20, 0),
        line_to(20, 40),
        line_to(10, 40)
      }
    }
    lt_top: Lathe, segments: 12, anchor: top {
      p4: Path, commands: {
        move_to(10, 0),
        line_to(20, 0),
        line_to(20, 40),
        line_to(10, 40)
      }
    }
  }
"#;
    let report = build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let box_of = |name: &str| {
        report
            .output
            .spatial_actor_box(&format!("stage.{name}"), 0)
            .or_else(|| report.output.spatial_actor_box(name, 0))
            .unwrap_or_else(|| panic!("missing box for {name}"))
    };
    let ex_bot = box_of("ex_bot");
    let ex_top = box_of("ex_top");
    assert!(
        ex_bot.model_min[2].abs() < 1e-2 && (ex_bot.model_max[2] - 30.0).abs() < 1e-2,
        "ex_bot={ex_bot:?}"
    );
    assert!(
        (ex_top.model_min[2] + 30.0).abs() < 1e-2 && ex_top.model_max[2].abs() < 1e-2,
        "ex_top={ex_top:?}"
    );

    let lt_bot = box_of("lt_bot");
    let lt_top = box_of("lt_top");
    assert!(
        lt_bot.model_min[2].abs() < 1e-2 && lt_bot.model_max[2] > 1.0,
        "lt_bot={lt_bot:?}"
    );
    assert!(
        lt_top.model_max[2].abs() < 1e-2 && lt_top.model_min[2] < -1.0,
        "lt_top={lt_top:?}"
    );
    assert!(
        (lt_bot.model_max[2] - lt_top.model_max[2]) > 1.0,
        "Lathe bottom vs top should shift Z: lt_bot={lt_bot:?} lt_top={lt_top:?}"
    );
}
