use super::helpers::*;

#[test]
fn intersecting_translucent_planes_keep_reference_depth_order() {
    let tl = timeline(
        r#"#0s
s: Space3D, at:(32,32), view:"top" {
  a: Plane, mount:"top" { paint_a:Rect, size:(40,40), opacity:0.5 }
  b: Plane, mount:"top", rotate:(45deg, 0, 0) { paint_b:Rect, size:(40,40), opacity:0.5 }
  mesh: SurfacePlot, func:(x,y)=>0, x_domain:(-12,12), y_domain:(-12,12), resolution:4
}"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let reference = tl.evaluate(0., dims);
    tl.set_gpu_spatial(true);
    let gpu = tl.evaluate(0., dims);
    let layer = gpu
        .draws()
        .iter()
        .find_map(|draw| match draw {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("intersecting translucent planes should stay on GPU via BSP split");
    assert!(
        layer
            .patches
            .iter()
            .any(|p| matches!(p.shape, crate::scene::SpatialShape::Mesh(_))),
        "opaque mesh stays in the GPU layer"
    );
    let split_planes = layer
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
    assert!(split_planes >= 2, "expected BSP-split plane sub-triangles, got {split_planes}");
    let samples = reference
        .draws()
        .iter()
        .find_map(|draw| match draw {
            Draw::Sampled(sampled) => Some(&sampled.scene),
            _ => None,
        })
        .expect("reference uses a sample grid");
    assert!(color(samples, 32, 32)[3] > 0);
}

#[test]
fn advancing_spatial_hold_keeps_identical_draws() {
    let tl = timeline(
        r#"
config { canvas: (640, 360), bg: #0f172a, duration: 2.0 }
#0s
  stage: Space3D, at: (320, 180), view: ortho(-30deg, 22deg) {
    base: Cylinder, xyz: (0, 0, -20), radius: 36, height: 14, color: #334155
    stem: Cylinder, xyz: (0, 0, 20), radius: 6, height: 64, color: #94a3b8
    globe: Sphere, xyz: (0, 0, 62), radius: 22, color: #fbbf24
  }
#0.5s
  stage.view = ortho(15deg, 34deg) [1.0s, in_out]
"#,
    );
    tl.set_gpu_spatial(true);
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    let eval = |t| {
        tl.evaluate_for_presentation_with_inputs(t, dims, &mut None, &Default::default())
            .unwrap()
    };
    let early = eval(0.01);
    let later = eval(0.042);
    assert!(early == later);
    assert!(later != eval(1.));
}

#[test]
fn cylinder_preserves_shared_depth_when_gpu_spatial_is_enabled() {
    let tl = timeline(
        r#"#0s
space: Space3D, at:(32,32), view:"top" {
  saddle: SurfacePlot, func:(x,y)=>0, x_domain:(-22,22), y_domain:(-22,22),
    resolution:4, color:hex_color("ff0000"), shade:"flat"
  drum: Cylinder, radius:12, height:12, color:hex_color("0000ff")
}"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(0., dims);
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("Cylinder and SurfacePlot share the GPU depth pass");
    assert_eq!(layer.patches.len(), 2);
    assert!(
        layer
            .patches
            .iter()
            .any(|patch| matches!(patch.shape, crate::scene::SpatialShape::Mesh(_)))
    );
    assert!(
        layer
            .patches
            .iter()
            .any(|patch| matches!(patch.shape, crate::scene::SpatialShape::Cylinder(_)))
    );
}

#[test]
fn perspective_sphere_uses_gpu_depth_path() {
    let tl = timeline(
        r#"#0s
space: Space3D, at:(32,32), view:perspective(45deg, 25deg, 220) {
  orb: Sphere, radius:14, color:hex_color("3388ff")
}"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(0., dims);
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("perspective Sphere stays on the GPU depth pass");
    assert!(layer.inverse_distance > 0.);
    assert_eq!(layer.patches.len(), 1);
    match &layer.patches[0].shape {
        crate::scene::SpatialShape::Sphere(s) => {
            assert_eq!(s.radius, 14.0);
            assert!(!s.canvas_rect.is_zero_area());
        },
        _ => panic!("expected analytic perspective SpatialShape::Sphere patch"),
    }
}

#[test]
fn spatial_render_path_reports_gpu_and_fallback_reasons() {
    let gpu = timeline(
        r#"#0s
space: Space3D, at:(32,32), view:perspective(45deg, 25deg, 220) {
  orb: Sphere, radius:14, color:hex_color("3388ff")
  drum: Cylinder, radius:8, height:16, xyz:(20,0,0), color:hex_color("ff8833")
}"#,
    );
    let info = gpu.spatial_render_path("space", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);
    assert!(gpu.spatial_render_path("orb", 0).is_none());

    let translucent = timeline(
        r#"#0s
space: Space3D, at:(32,32) {
  orb: Sphere, radius:12, opacity:0.5
}"#,
    );
    let info = translucent.spatial_render_path("space", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);

    let sectioned = timeline(
        r#"#0s
space: Space3D, at:(32,32), section_normal:(1,0,0), section_offset:0 {
  orb: Sphere, radius:12
  col: Cylinder, xyz:(16,0,0), radius:6, height:16
}"#,
    );
    let info = sectioned.spatial_render_path("space", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);

    let too_many_sections = timeline(
        r#"#0s
space: Space3D, at:(32,32), section_normal:(1,0,0), section_offset:0 {
  g1: Group, section_normal:(0,1,0), section_offset:0 {
    g2: Group, section_normal:(0,0,1), section_offset:0 {
      g3: Group, section_normal:(1,1,0), section_offset:0 {
        g4: Group, section_normal:(1,0,1), section_offset:0 {
          orb: Sphere, radius:12
        }
      }
    }
  }
}"#,
    );
    let info = too_many_sections.spatial_render_path("space", 0).unwrap();
    assert_eq!(info.render_path, "reference");
    assert_eq!(info.fallback_reason.as_deref(), Some("too_many_section_planes"));
}

#[test]
fn cutting_the_occluder_exposes_a_sibling_tube_in_render_and_pick_on_reverse_seek() {
    let tl = timeline(
        r#"
#0s
  stage: Space3D, at:(32,32), view:"top" {
    part: Group, section_offset:-20, section_normal:(1,0,0) {
      ball: Sphere, radius:14, color:hex_color("ee3300"), shade:"flat"
    }
    pipe: Tube, func:(u)=>(u,0,-20), domain:(-22,22), radius:3,
      color:hex_color("0022ee"), shade:"flat"
  }
#1s
  part.section_offset = 20 [1s]
"#,
    );
    for (time, expected, blue) in [(2., "pipe", true), (0., "ball", false), (2., "pipe", true)] {
        let frame = sample(&tl, time);
        let rgba = color(&frame, 32, 32);
        assert_eq!(rgba[2] > rgba[0], blue, "{time}: {rgba:?}");
        assert_eq!(hit(&tl, 32, 32).as_deref(), Some(expected), "{time}");
    }
}

#[test]
fn section_keeps_the_layer_until_it_touches_geometry_and_seeks_back() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", section_normal:(1,0,0), section_offset:-40 {
  body: Sphere, radius:6, xyz:(0,0,2)
}
#1s
stage.section_offset = 0
#2s
stage.section_offset = 40
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let options = DebugRenderOptions {
        spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let ref_options = DebugRenderOptions {
        spatial_depth: crate::timeline::SpatialDepthMode::Reference,
        ..Default::default()
    };
    let draw = |time| tl.evaluate_with_debug(time, dims, options, &mut None);
    let draw_ref = |time| tl.evaluate_with_debug(time, dims, ref_options, &mut None);
    let spatial =
        |scene: &Scene| scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. }));
    assert!(spatial(&draw(0.)));
    let clipped = draw(1.);
    assert!(spatial(&clipped));
    let clipped_ref = draw_ref(1.);
    assert_eq!(color(&clipped_ref, 30, 32)[3], 0);
    assert_ne!(color(&clipped_ref, 34, 32)[3], 0);
    let culled = draw(2.);
    assert!(!spatial(&culled));
    assert_eq!(color(&culled, 34, 32)[3], 0);
    assert!(spatial(&draw(0.)));
}

#[test]
fn a_canvas_pixel_query_matches_reference_after_cuts_and_rewinds() {
    use crate::timeline::SpatialHitMode;
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", section_normal:(1,0,0), section_offset:-20 {
  base: Box3D, size:(40,40,8), xyz:(0,0,-5)
  ball: Sphere, radius:12, xyz:(0,0,1)
  sheet: Plane, xyz:(8,0,18), mount:"top" {
    label: Rect, size:(12,10)
  }
}
#1s
stage.section_offset = 0
#2s
stage.view = "bottom"
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    for time in [0., 1., 2., 0.] {
        sample(&tl, time);
        let points = [(20, 32), (32, 32), (40, 33), (4, 60)];
        let full = points.map(|(x, y)| hit(&tl, x, y));
        for ((x, y), expected) in points.into_iter().zip(full) {
            let frame = tl.evaluate_with_debug(
                time,
                dims,
                DebugRenderOptions {
                    spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
                    compute_hit_regions: true,
                    spatial_hits: SpatialHitMode::Pixel([x, y]),
                    ..Default::default()
                },
                &mut None,
            );
            assert_eq!(hit(&tl, x, y), expected, "at {time}s ({x},{y})");
            assert!(!frame.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })));
            assert_eq!(color(&frame, x, y)[3], 0, "the point query must not paint the model");
        }
    }
}

#[test]
fn perspective_rays_preserve_scale_and_interpolate_depth_and_uv() {
    use super::super::{Vertex, geometry::HitFace};
    let camera = Camera::with_perspective([0., std::f32::consts::FRAC_PI_2], 0.01);
    let [x, _] = camera.project([10., 0., 0.]).unwrap();
    assert!((x - 10.).abs() < 1e-10);
    let [x, _] = camera.project([10., 0., 50.]).unwrap();
    assert!((x - 20.).abs() < 1e-10);
    assert!(camera.project([1., 2., 100.]).is_none());
    let ([a, b], _) = camera.segment([0., 0., 0.], [10., 0., 110.]).unwrap();
    assert_eq!(a, [0.; 3]);
    assert!((camera.weight(b[2]) - Camera::NEAR_W).abs() < 1e-10);
    let [far_x, _] = Camera::with_perspective([0., std::f32::consts::FRAC_PI_2], 1e-12)
        .project([10., 0., 50.])
        .unwrap();
    assert!((far_x - 10.).abs() < 1e-8);

    let points = [[0., 0., 0.], [10., 0., 50.], [0., 10., 0.]];
    let (triangle, _) =
        Geometry::triangle(points.map(|p| Vertex::new(camera, p)), [0., 0., 1.], Affine::IDENTITY)
            .unwrap();
    let Some((depth, HitFace::Triangle([u, v]))) =
        triangle.intersect_sectioned(Point::new(10., 2.5), camera.inverse_distance, None)
    else {
        panic!("triangle should cover the sample");
    };
    assert!((depth - 100. / 3.).abs() < 1e-4, "depth={depth}");
    assert!((u - 2. / 3.).abs() < 1e-5 && (v - 1. / 6.).abs() < 1e-5, "u={u}, v={v}");
}

#[test]
fn translated_cylinder_caps_keep_camera_depth_in_both_projections() {
    use super::super::geometry::HitFace;

    let pose = Pose {
        o: [30., 0., 20.],
        ..Pose::ID
    };
    for (inverse_distance, x) in [(0., 30.), (0.01, 37.5)] {
        let camera = Camera::with_perspective([0., std::f32::consts::FRAC_PI_2], inverse_distance);
        let (cylinder, _) = Geometry::cylinder(pose, 2., 4., camera, Affine::IDENTITY);
        let point = Point::new(x, 0.);
        let [
            Some((front, HitFace::Normal(front_normal))),
            Some((back, HitFace::Normal(back_normal))),
        ] = cylinder.surfaces(point, inverse_distance, None)
        else {
            panic!("expected front and back caps on the ray through the projected center");
        };
        assert!((front - 24.).abs() < 1e-10);
        assert!((back - 16.).abs() < 1e-10);
        assert_eq!(front_normal, [0., 0., 1.]);
        assert_eq!(back_normal, [0., 0., -1.]);
        let (nearest, _) = cylinder.intersect_sectioned(point, inverse_distance, None).unwrap();
        assert!((nearest - front).abs() < 1e-10);
    }
}

#[test]
fn transparent_closed_solids_contribute_two_surfaces_in_reference() {
    for view in [r#""top""#, "perspective(pitch: 90deg, distance:100)"] {
        for primitive in [
            "Box3D, size:(32,32,12)",
            "Sphere, radius:14",
            "Cylinder, radius:14,height:12",
        ] {
            for (ink, expected) in [("ff0000bf", 239), ("ff000000", 0), ("ff0000ff", 255)] {
                let source = format!(
                    r#"
#0s
    view: Space3D, at:(32,32), view:{view} {{
        model: {primitive}, color:hex_color("{ink}"), shade:"flat"
    }}
"#
                );
                assert_eq!(
                    color(&sample(&timeline(&source), 0.), 32, 32),
                    [expected, 0, 0, expected],
                    "{view} {primitive} {ink}"
                );
            }
        }
    }
}

#[test]
fn intersecting_shells_compose_in_ray_order_and_ignore_declaration_order() {
    let first = r#"first: Box3D, size:(45,38,4), rotate:(0, -25deg, 0), shade:"flat", color:hex_color("ff000080")"#;
    let second = r#"second: Box3D, size:(45,38,4), rotate:(0, 25deg, 0), shade:"flat", color:hex_color("0000ff80")"#;
    let a = sample(&timeline(&fixture(first, second)), 0.);
    let b = sample(&timeline(&fixture(second, first)), 0.);
    // Two 128/255 red surfaces are ahead of two blue surfaces at x=40.
    let foreground = 1. - (1. - 128. / 255_f64).powi(2);
    let background = foreground * (1. - foreground);
    let to_byte = |v: f64| (v * 255.).round() as u8;
    let (near, far, alpha) =
        (to_byte(foreground), to_byte(background), to_byte(foreground + background));
    assert_eq!(color(&a, 40, 32), [near, 0, far, alpha]);
    assert_eq!(color(&a, 23, 32), [far, 0, near, alpha]);
    for x in [23, 40] {
        assert_eq!(color(&a, x, 32), color(&b, x, 32));
    }
}

#[test]
fn opaque_internal_stroke_occludes_the_far_surface() {
    let source = r#"
#0s
    stage: Space3D, at:(32,32), view:perspective(pitch: 90deg, distance:100) {
        wire: Line, from:(-26,0,0), to:(26,0,0), stroke_width:4, stroke:hex_color("00ff00")
        shell: Box3D, size:(36,36,20), shade:"flat", color:hex_color("0000ff80")
    }
"#;
    let scene = sample(&timeline(source), 0.);
    assert_eq!(color(&scene, 32, 32), [0, 127, 128, 255]);
    assert_eq!(color(&scene, 32, 40), [0, 0, 192, 192]);
    assert_eq!(color(&scene, 55, 32), [0, 255, 0, 255]);
}

#[test]
fn depth_group_fade_isolated_from_material_transmission() {
    let source = r#"
#0s
    stage: Space3D, at:(32,32), view:"top" {
        control: Box3D, size:(4,4,4), xyz:(-28,-28,0), shade:"flat"
        rig: Group {
            shell: Box3D, size:(40,40,20), shade:"flat", color:hex_color("ff0000bf")
        }
    }
    rig.opacity = 0 [1s,ease:linear]
"#;
    let tl = timeline(source);
    assert_eq!(color(&sample(&tl, 0.), 32, 32), [239, 0, 0, 239]);
    assert_eq!(color(&sample(&tl, 0.5), 32, 32), [119, 0, 0, 119]);
    assert_eq!(color(&sample(&tl, 1.), 32, 32), [0; 4]);
}

#[test]
fn perspective_view_sample_switches_at_keyframes_and_accepts_overrides() {
    use super::super::super::Value;
    let tl = timeline(
        r#"
#0s
    stage: Space3D, view:perspective(azimuth: 10deg, pitch: 90deg, distance:100) {
        box: Box3D, size:(3,3,3)
    }
    stage.view = perspective(azimuth: 50deg, pitch: 30deg, distance:50) [1s,ease:linear]
#1s
    stage.view = ortho(azimuth: 90deg, pitch: 30deg) [1s,ease:linear]
"#,
    );
    let id = tl.world().get_id("stage").unwrap();
    let schema = crate::timeline::lookup_property("view").unwrap();
    let midpoint = tl.world().read_property_value_or_default(id, schema, 500);
    let crate::timeline::PropertyValue::Vec3([azimuth, pitch, distance]) = midpoint else {
        panic!("sample must be a perspective view: {midpoint:?}");
    };
    assert!(
        (azimuth - 30.0_f32.to_radians()).abs() < 1e-5
            && (pitch - 60.0_f32.to_radians()).abs() < 1e-5,
        "{azimuth}, {pitch}"
    );
    assert!((distance - 200. / 3.).abs() < 1e-4);
    let crate::timeline::PropertyValue::Vec2([end_az, end_pitch]) =
        tl.world().read_property_value_or_default(id, schema, 2000)
    else {
        panic!("expected Vec2 ortho sample");
    };
    assert!(
        (end_az - 90.0_f32.to_radians()).abs() < 1e-5
            && (end_pitch - 30.0_f32.to_radians()).abs() < 1e-5,
        "{end_az}, {end_pitch}"
    );
    let mut overrides = crate::timeline::modifiers::FrameOverrides::new();
    overrides.set_by_world_label(
        tl.world(),
        "stage",
        "view",
        Value::Vec3([0., std::f64::consts::FRAC_PI_2, 20.]),
    );
    let sample = tl
        .model_sample(id, 2000, crate::timeline::modifiers::FrameOverridesRef::from(&overrides))
        .unwrap();
    assert!((sample.camera().project([3., 0., 10.]).unwrap()[0] - 6.).abs() < 1e-6);
}
