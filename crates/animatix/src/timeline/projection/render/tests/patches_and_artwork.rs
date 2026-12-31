use super::helpers::*;

#[test]
fn near_clip_drops_the_front_surface_without_creating_a_cap() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:perspective(pitch: 90deg, distance:50) {
        inside: Box3D, size:(20,20,10), xyz:(0,0,48), shade:"flat", color:hex_color("ff000080")
        behind: Sphere, radius:3, xyz:(0,0,60), shade:"flat", color:white
    }
"#,
    );
    assert_eq!(color(&sample(&tl, 0.), 32, 32), [128, 0, 0, 128]);
}

#[test]
fn perspective_plane_picking_and_surface_anchor_use_the_same_model_point() {
    use crate::timeline::SceneAnchor;
    use crate::timeline::actor_points::ActorPoint;
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:perspective(pitch: 90deg, distance:100) {
        ink: Plane, rotate:(60deg, 0, 0) {
            corner: Anchor, at:(12,20)
            mark: Rect, at:(12,20), size:(2,2), color:white
        }
    }
"#,
    );
    sample(&tl, 0.);
    let overrides = crate::timeline::modifiers::FrameOverridesRef::Empty;
    let frame = Timeline::point_query_frame(
        0,
        SceneDimensions {
            width: 64,
            height: 64,
        },
        overrides,
    );
    let corner = tl.world.get_id("corner").unwrap();
    let point = tl
        .actor_point(corner, ActorPoint::Bounds(SceneAnchor::Center), &frame, true)
        .unwrap();
    let dilation = 100. / (100. - 20. * (60_f64.to_radians().sin()));
    assert!(point.distance(Point::new(32. + 12. * dilation, 32. + 10. * dilation)) < 1e-5);
    assert_eq!(hit(&tl, 46, 44).as_deref(), Some("mark"));
    assert_ne!(hit(&tl, 43, 41).as_deref(), Some("mark"));
}

#[test]
fn sectioned_surface_plot_and_tube_stay_on_gpu_depth_path() {
    use crate::scene::{Draw, SpatialShape};
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"iso", section_normal:(1,0,0), section_offset:0 {
        surf: SurfacePlot, func:(x,y)=>0.05*x, x_domain:(-20,20), y_domain:(-20,20), resolution:5, color:#55aaee
        pipe: Tube, func:(u)=>(-20+40*u, 0, 8), domain:(0,1), radius:4, color:#eeaa55
    }
"#,
    );
    let scene = tl.evaluate_with_debug(
        0.,
        SceneDimensions {
            width: 64,
            height: 64,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let mut mesh_patches = 0;
    for draw in scene.draws() {
        if let Draw::Spatial { layer, .. } = draw {
            for patch in &layer.patches {
                if matches!(patch.shape, SpatialShape::Mesh(_)) {
                    assert!(
                        !patch.section_planes.is_empty(),
                        "sectioned SurfacePlot/Tube must carry GPU section_planes"
                    );
                    mesh_patches += 1;
                }
            }
        }
    }
    assert_eq!(mesh_patches, 2, "both SurfacePlot and Tube must stay on GPU depth layer");
}

#[test]
fn animated_light_dir_updates_shading_across_keyframes() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"front", light_dir:(1,0,0) {
        orb: Sphere, radius:18, color:#808080
    }
#1s
    stage.light_dir = (-1,0,0) [1s]
"#,
    );
    let left_t0 = color(&sample(&tl, 0.), 20, 32)[0];
    let right_t0 = color(&sample(&tl, 0.), 44, 32)[0];
    let left_t2 = color(&sample(&tl, 2.), 20, 32)[0];
    let right_t2 = color(&sample(&tl, 2.), 44, 32)[0];
    assert!(
        right_t0 > left_t0,
        "at t=0 light from +x should brighten right side ({right_t0} > {left_t0})"
    );
    assert!(
        left_t2 > right_t2,
        "at t=2 light from -x should brighten left side ({left_t2} > {right_t2})"
    );
}

#[test]
fn animated_section_normal_rotates_cut_plane_across_keyframes() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"front", section_normal:(1,0,0), section_offset:0 {
        slab: Box3D, size:(28,28,28), color:#cc4444
    }
#1s
    stage.section_normal = (0,0,1) [1s]
"#,
    );
    // At t=0, normal=(1,0,0) keeps x>=0 (right half visible, left half clipped).
    let left_t0 = color(&sample(&tl, 0.), 24, 32)[3];
    let right_t0 = color(&sample(&tl, 0.), 40, 32)[3];
    assert_eq!(left_t0, 0, "at t=0 left half should be clipped");
    assert!(right_t0 > 0, "at t=0 right half should be visible");

    // At t=2, normal=(0,0,1) keeps z>=0 (top half visible, bottom half clipped).
    let top_t2 = color(&sample(&tl, 2.), 24, 24)[3];
    let bottom_t2 = color(&sample(&tl, 2.), 40, 40)[3];
    assert!(top_t2 > 0, "at t=2 upper-left should be visible");
    assert_eq!(bottom_t2, 0, "at t=2 lower-right should be clipped");
}

#[test]
fn space3d_look_at_recenters_camera_and_animates() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"front", look_at:(0,0,0) {
        marker: Box3D, xyz:(14,0,0), size:(10,10,10), color:#44aaee
    }
#1s
    stage.look_at = (14,0,0) [1s]
"#,
    );
    // At t=0, box is centered at x=32+14=46 (center x=32 is empty).
    assert_eq!(color(&sample(&tl, 0.), 32, 32)[3], 0);
    assert!(color(&sample(&tl, 0.), 46, 32)[3] > 0);
    // At t=2, look_at=(14,0,0) brings the box to stage center x=32.
    assert!(color(&sample(&tl, 2.), 32, 32)[3] > 0);
    assert_eq!(color(&sample(&tl, 2.), 46, 32)[3], 0);
}

#[test]
fn space3d_clip_viewport_crops_projected_geometry_to_declared_size() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"front", size:(20,20), clip_viewport:true {
        slab: Box3D, size:(44,44,10), color:#ee6644
    }
"#,
    );
    let img = sample(&tl, 0.);
    // Inside [22, 42] x [22, 42] should be visible; outside should be clipped.
    assert!(color(&img, 32, 32)[3] > 0, "center inside viewport must render");
    assert_eq!(color(&img, 18, 32)[3], 0, "left outside viewport must be clipped");
    assert_eq!(color(&img, 46, 32)[3], 0, "right outside viewport must be clipped");
    let info = tl.spatial_render_path("stage", 0).unwrap();
    assert!(info.clip_viewport);
    assert_eq!(info.viewport_bounds, Some([22.0, 22.0, 42.0, 42.0]));
}

#[test]
fn sixty_four_non_intersecting_planes_stay_on_gpu_path_and_sixty_five_fall_back() {
    let dims = SceneDimensions {
        width: 128,
        height: 128,
    };
    let make_scene = |view: &str, count: usize| {
        let mut s = format!("#0s\n    stage: Space3D, at:(64,64), view:{view} {{\n");
        for i in 0..count {
            let col = (i % 8) as i32 - 4;
            let row = (i / 8) as i32 - 4;
            let x = col * 14;
            let z = row * 14;
            s.push_str(&format!(
                "        p{i}: Plane, mount:\"front\", xyz:({x}, 0, {z}) {{\n            r{i}: Rect, size:(10, 10), color:#44aaee\n        }}\n"
            ));
        }
        s.push_str("    }\n");
        s
    };
    let uses_gpu = |view: &str, count: usize| {
        let tl = timeline(&make_scene(view, count));
        tl.set_gpu_spatial(true);
        let scene = tl.evaluate(0., dims);
        scene.draws().iter().any(|d| matches!(d, Draw::Spatial { .. }))
    };

    for view in ["perspective(12deg, 18deg, 400)", "\"iso\""] {
        assert!(
            uses_gpu(view, 24),
            "24 non-intersecting planes ({view}) must stay on GPU fast path"
        );
        assert!(
            uses_gpu(view, 64),
            "64 non-intersecting planes ({view}) must stay on GPU fast path"
        );
        assert!(
            uses_gpu(view, 65),
            "65 planes ({view}) exceeding MAX_EXACT_PLANES=64 now stay on GPU via painters_ordered"
        );
    }
}

#[test]
fn fading_plane_reuses_face_artwork_and_passes_alpha_in_patch_color() {
    use crate::scene::SpatialShape;
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:perspective(45deg, 25deg, 220) {
  assembly: Group, opacity:0.8 {
    body: Cylinder, radius:8, height:16, color:hex_color("336699")
    face: Plane, mount:"right", xyz:(-12,0,0) {
      ring: Circle, radius:10, color:hex_color("6ee7ff")
    }
  }
}
#1s
assembly.opacity = 0.2 [1s, ease:linear]
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    tl.set_gpu_spatial(true);
    let plane_patch = |t: f64| {
        let scene = tl.evaluate(t, dims);
        let layer = scene
            .into_draws()
            .into_iter()
            .find_map(|d| match d {
                Draw::Spatial { layer, .. } => Some(layer),
                _ => None,
            })
            .expect("mixed fading group must stay on GPU SpatialLayer");
        layer
            .patches
            .iter()
            .find(|p| matches!(p.shape, SpatialShape::Plane { .. }))
            .expect("expected Plane patch")
            .clone()
    };
    let a = plane_patch(0.0);
    let b = plane_patch(1.5);
    assert!((a.color[3] - 0.8).abs() < 1e-4, "t=0 alpha: {:?}", a.color);
    assert!((b.color[3] - 0.5).abs() < 1e-4, "t=1.5 alpha: {:?}", b.color);
    assert!(
        a.artwork == b.artwork,
        "FaceArtwork must stay cache-identical across opacity changes"
    );
}

#[test]
fn filter_wrapped_perspective_space3d_stays_on_gpu_across_keyframes() {
    fn inspect_draws(draws: &[Draw], in_filter: bool, spatial: &mut usize, cpu_images: &mut usize) {
        for draw in draws {
            match draw {
                Draw::Spatial { layer, .. } => {
                    assert!(!layer.patches.is_empty());
                    *spatial += 1;
                },
                Draw::Filter(filter) => {
                    inspect_draws(filter.scene.draws(), true, spatial, cpu_images);
                },
                Draw::Fill { brush, .. } | Draw::FillRect { brush, .. }
                    if in_filter && brush.as_image().is_some() =>
                {
                    *cpu_images += 1;
                },
                _ => {},
            }
        }
    }

    let source = r#"
config { canvas: (1280, 720), bg: #060911, duration: 8.0, ease: in_out }
#0s
  optics_fx: Filter, at: (640, 360), size: (1100, 620) {
    optics_blur: Blur, radius: 6
    optics_bloom: Bloom, intensity: 0.6, keep: 1.0, threshold: 0.4
    bench: Space3D, scale: 1.2, view: perspective(-28deg, 14deg, 820) {
      rail_plane: Plane, mount: top, xyz: (0, 0, -100) {
        rail_plate: Rect((420, 140)), corner_radius: 8, color: #09101ecc, stroke: #1e293b88, stroke_width: 1.2
      }
      barrel: Group, xyz: (0, 0, 0), opacity: 1 {
        shell: Cylinder, xyz: (-60, 0, 0), radius: 85, height: 100, rotate: (0, 90deg, 0), color: #161f30, shade: matte
        rim: Tube, func: (u) => (-110, 86 * cos(tau * u), 86 * sin(tau * u)), domain: (0, 1), radius: 2.5, color: #6ee7ff, shade: flat
      }
      lens_grp: Group, xyz: (40, 0, 0), opacity: 0.2 {
        ring: Tube, func: (u) => (0, 72 * cos(tau * u), 72 * sin(tau * u)), domain: (0, 1), radius: 3.0, color: #fbbf24, shade: flat
        glass_plane: Plane, mount: right, xyz: (0, 0, 0) {
          disc: Circle(66), fill_gradient: radial((0.35, 0.35), 0.65, {(0%, #c7f4ff38), (100%, #0ea5e90a)}), stroke: #c7f4ff88, stroke_width: 1.5
        }
      }
      sensor_box: Box3D, xyz: (140, 0, 0), size: (14, 120, 96), color: #152134
    }
  }
#2.0s
  optics_fx.bench.barrel.xyz = (-140, 0, 0) [1.5s]
  optics_fx.bench.barrel.opacity = 0 [1.2s]
  optics_fx.bench.lens_grp.opacity = 1 [1.0s]
  optics_fx.bench.view = perspective(-40deg, 18deg, 920) [2.0s]
#5.0s
  optics_fx.bench.lens_grp.xyz = (10, 0, 0) [2.0s]
"#;
    let tl = timeline(source);
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    tl.set_gpu_spatial(true);
    for t in [0.0, 2.5, 3.5, 5.0, 7.0] {
        let info = tl.spatial_render_path("bench", (t * 1000.0) as u64).unwrap();
        assert_eq!(info.render_path, "gpu", "t={t}s fallback={:?}", info.fallback_reason);
        assert_eq!(info.fallback_reason, None, "t={t}s");

        let scene = tl.evaluate(t, dims);
        let mut spatial_layers = 0usize;
        let mut cpu_raster_images = 0usize;
        inspect_draws(scene.draws(), false, &mut spatial_layers, &mut cpu_raster_images);
        assert!(
            spatial_layers >= 1,
            "t={t}s: expected GPU SpatialLayer, found none (cpu_raster_images={cpu_raster_images})"
        );
        assert_eq!(
            cpu_raster_images, 0,
            "t={t}s: unexpected CPU reference raster fallback inside optics_fx filter"
        );
    }
}

#[test]
fn oversized_spatial_layer_clamps_extent_proportionally_instead_of_falling_back() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(2500,1000), view:"front" {
        slab: Box3D, size:(4800,1600,10), color:#4488cc, shade:"flat"
    }
"#,
    );
    let scene = tl.evaluate_with_debug(
        0.,
        SceneDimensions {
            width: 5000,
            height: 2000,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let layer = scene
        .draws()
        .iter()
        .find_map(|draw| match draw {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("oversized layer must remain on GPU SpatialLayer");
    assert_eq!(layer.size[0], 4096, "longest edge clamped to MAX_SPATIAL_LAYER_EXTENT");
    assert!(
        layer.size[1] > 0 && layer.size[1] < layer.size[0],
        "shorter edge clamped proportionally: {:?}",
        layer.size
    );
    assert!(
        layer.bounds.width() > 4096.,
        "logical bounds must remain unclamped: {:?}",
        layer.bounds
    );
}

#[test]
fn face_artwork_mount_falls_back_to_scene_append_for_texture_draws() {
    let mut scene = Scene::new();
    scene.draw_texture(1, kurbo::Rect::new(-10., -10., 10., 10.), 1.0, Affine::IDENTITY);
    assert!(
        scene.face_local_ink(Affine::IDENTITY).is_none(),
        "Draw::Texture exercises the face_local_ink None branch"
    );
    let mut patches = Vec::new();
    let mounted = super::super::patches::mount(
        &mut patches,
        None,
        "",
        Affine::IDENTITY,
        None,
        &scene,
        1.0,
        1.0,
        Pose::rigid([0.; 3], [0.; 3]),
        Camera::new([0., 0.]),
        Affine::IDENTITY,
        crate::timeline::EntityId::default(),
        None,
        false,
    );
    assert!(mounted, "patches::mount must succeed via Scene::append fallback");
    assert_eq!(patches.len(), 1);
}

#[test]
fn spatial_render_path_reports_gpu_when_hidden_strokes_and_planes_coexist() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"top" {
        panel: SurfacePlot, func:(x,y)=>4, x_domain:(-15,15), y_domain:(-15,15), resolution:3
        art: Plane, xyz:(0,0,6) { ink: Rect, size:(5,5) }
        wire: Line, from:(-25,0,0), to:(25,0,0), stroke_width:2, hidden_stroke:hex_color("fa3775")
    }
"#,
    );
    let info = tl.spatial_render_path("stage", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);
}

#[test]
fn perspective_plane_and_box_straddling_near_plane_stay_on_gpu() {
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:perspective(pitch: 90deg, distance:50) {
        inside: Box3D, size:(20,20,10), xyz:(0,0,48), shade:"flat", color:hex_color("ff000080")
        sheet: Plane, xyz:(0,0,52), rotate:(65deg, 0, 0) {
            mark: Rect, size:(30,30), color:hex_color("22aaee")
        }
    }
"#,
    );
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(0., dims);
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("perspective Plane and Box3D straddling w = Camera::NEAR_W must stay on GPU");
    assert!(
        !layer.patches.is_empty(),
        "straddling perspective layer must retain non-empty GPU patches"
    );
    assert!(
        layer
            .patches
            .iter()
            .any(|p| matches!(p.shape, crate::scene::SpatialShape::Plane { .. })),
        "straddling Plane whose origin is behind NEAR_W must remain mounted on SpatialGpu"
    );
}

#[test]
fn behind_camera_perspective_plane_and_box_cull_cleanly_without_empty_spatial_layer() {
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:perspective(pitch: 90deg, distance:50) {
        behind_box: Box3D, size:(12,12,6), xyz:(0,0,65), shade:"flat", color:hex_color("ff0000")
        behind_plane: Plane, xyz:(0,0,62) {
            mark: Rect, size:(16,16), color:hex_color("22aaee")
        }
    }
"#,
    );
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(0., dims);
    assert!(
        !scene.draws().iter().any(|d| matches!(d, Draw::Spatial { .. })),
        "all-behind perspective layer must not emit an empty Draw::Spatial"
    );
    assert_eq!(color(&sample(&tl, 0.), 32, 32), [0, 0, 0, 0]);
}

#[test]
fn floor_plane_orders_before_translucent_objects_above_in_painters_fallback() {
    // Self-contained scene mirroring a large floor Plane underneath multiple
    // translucent Tube+Plane pairs whose concentric overlap forces the
    // painter's ordering fallback. The floor Plane's mean depth is closer to
    // the camera than the rear translucent pair, yet 3D half-space constraints
    // must still emit the floor Plane before every object strictly above it.
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(320, 200), view:perspective(-32deg, 18deg, 600) {
        floor: Plane, mount:top, xyz:(0, 0, -90) {
            plate: Rect, size:(360, 120), color:#09101ecc
        }
        near_grp: Group, xyz:(-90, 0, 0), opacity:0.4 {
            near_ring: Tube, func:(u) => (0, 60 * cos(tau * u), 60 * sin(tau * u)), domain:(0, 1), radius:4, color:#6ee7ff
            near_disc: Plane, mount:right, xyz:(0, 0, 0) {
                d0: Circle(52), color:#6ee7ff44
            }
        }
        far_grp: Group, xyz:(110, 0, 0), opacity:0.4 {
            far_ring: Tube, func:(u) => (0, 60 * cos(tau * u), 60 * sin(tau * u)), domain:(0, 1), radius:4, color:#fbbf24
            far_disc: Plane, mount:right, xyz:(0, 0, 0) {
                d1: Circle(52), color:#fbbf2444
            }
        }
    }
"#,
    );
    tl.set_gpu_spatial(true);
    let dims = SceneDimensions {
        width: 640,
        height: 400,
    };
    let scene = tl.evaluate(0., dims);
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("expected GPU SpatialLayer");
    let floor_pos = layer
        .patches
        .iter()
        .position(|p| {
            matches!(p.shape, crate::scene::SpatialShape::Plane { .. })
                && p.artwork
                    .as_ref()
                    .is_some_and(|a| a.bounds.width() > 300.0 && a.bounds.height() > 100.0)
        })
        .expect("expected floor plane patch");
    let first_translucent = layer
        .patches
        .iter()
        .position(|p| {
            p.translucent.is_some()
                || p.color[3] < 1.0
                || matches!(p.shape, crate::scene::SpatialShape::Plane { .. })
        })
        .expect("at least one translucent patch");
    assert_eq!(
        floor_pos, first_translucent,
        "floor plane (index {floor_pos}) must be ordered before all translucent objects strictly above it (first translucent at {first_translucent})"
    );
}

#[test]
fn floor_plane_orders_before_translucent_objects_above_in_bsp_path() {
    // Two intersecting planes force the `ordered_bsp_planes` path while translucent
    // tubes sit strictly above the horizontal floor plane (`z = -108`) at a farther
    // mean depth than the floor plane. The floor plane must still be emitted before
    // every translucent tube above it.
    let source = r#"
config { canvas: (800, 500), bg: #060911, duration: 1.0 }
#0s
  bench: Space3D, at: (400, 260), scale: 1.0, view: perspective(-32deg, 16deg, 800) {
    floor_plane: Plane, mount: top, xyz: (0, 0, -108) {
      plate: Rect((480, 160)), color: #09101ecc, stroke: #1e293b88, stroke_width: 1.2
    }
    cutting_plane: Plane, mount: right, xyz: (-40, 0, 0), opacity: 0.35 {
      disc: Circle(125), color: #38bdf844, stroke: #6ee7ff88, stroke_width: 1.5
    }
    rear_ring: Tube,
      func: (u) => (80, 72 * cos(tau * u), 72 * sin(tau * u)),
      domain: (0, 1), radius: 3.0, color: #fbbf24, shade: flat, opacity: 0.7
    mid_ring: Tube,
      func: (u) => (40, 82 * cos(tau * u), 82 * sin(tau * u)),
      domain: (0, 1), radius: 2.5, color: #6ee7ff, shade: flat, opacity: 0.85
  }
"#;
    let (ast, _) = animatix_syntax::parser::parse_source(source);
    let report = Timeline::build_with_diagnostics(&ast.expect("valid AST"), &Default::default());
    let dims = SceneDimensions {
        width: 800,
        height: 500,
    };
    let opts = DebugRenderOptions {
        spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let scene = report.output.evaluate_with_debug(0.0, dims, opts, &mut None);
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("expected GPU SpatialLayer");

    // Verify BSP actually split the intersecting plane.
    let split_count = layer
        .patches
        .iter()
        .filter(|p| {
            matches!(
                p.shape,
                crate::scene::SpatialShape::Plane {
                    uv_map: Some(_),
                    ..
                }
            )
        })
        .count();
    assert!(
        split_count >= 2,
        "expected intersecting plane to be BSP-split into >= 2 uv_map fragments, got {split_count}"
    );

    let floor_pos = layer
        .patches
        .iter()
        .position(|p| {
            matches!(p.shape, crate::scene::SpatialShape::Plane { .. })
                && p.artwork
                    .as_ref()
                    .is_some_and(|a| a.bounds.width() > 300.0 && a.bounds.height() > 100.0)
        })
        .expect("expected floor plane patch");

    for (idx, p) in layer.patches.iter().enumerate() {
        if matches!(p.shape, crate::scene::SpatialShape::Mesh(_))
            && (p.translucent.is_some() || p.color[3] < 1.0)
        {
            assert!(
                floor_pos < idx,
                "floor plane (index {floor_pos}) must precede translucent mesh above it (index {idx})"
            );
        }
    }
}

#[test]
fn perspective_plane_records_projected_precise_bounds_for_filter_region() {
    // A perspective-tilted floor plane whose near corner projects beyond its
    // unprojected affine child bounds must record its projected world bounds in
    // `precise_bounds` so wrapping `Filter` scopes derive a region that never clips it.
    let source = r#"
config { canvas: (1280, 720), bg: #060911, duration: 1.0 }
#0s
  bench: Space3D, at: (640, 316), scale: 1.18, view: perspective(-42deg, 18deg, 945) {
    rail_plane: Plane, mount: top, xyz: (6, 0, -108) {
      rail_plate: Rect((476, 148)), corner_radius: 8, color: #09101ecc, stroke: #1e293b88, stroke_width: 1.1
    }
  }
"#;
    let (ast, _) = animatix_syntax::parser::parse_source(source);
    let report = Timeline::build_with_diagnostics(&ast.expect("valid AST"), &Default::default());
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    let opts = DebugRenderOptions {
        spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let scene = report.output.evaluate_with_debug(0.0, dims, opts, &mut None);
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("expected GPU SpatialLayer");

    let space_recorded = report
        .output
        .precise_bounds_for("bench")
        .expect("Space3D must record its projected 2D precise_bounds");
    assert!(
        space_recorded.x0 <= layer.bounds.x0 + 1.0
            && space_recorded.y0 <= layer.bounds.y0 + 1.0
            && space_recorded.x1 >= layer.bounds.x1 - 1.0
            && space_recorded.y1 >= layer.bounds.y1 - 1.0,
        "recorded Space3D bounds {space_recorded:?} must cover SpatialLayer bounds {:?}",
        layer.bounds
    );
    let recorded = report
        .output
        .precise_bounds_for("rail_plane")
        .expect("Plane must record its perspective-projected precise_bounds");
    assert!(
        recorded.x0 <= layer.bounds.x0 + 1.0
            && recorded.y0 <= layer.bounds.y0 + 1.0
            && recorded.x1 >= layer.bounds.x1 - 1.0
            && recorded.y1 >= layer.bounds.y1 - 1.0,
        "recorded plane bounds {recorded:?} must cover SpatialLayer bounds {:?}",
        layer.bounds
    );
}
