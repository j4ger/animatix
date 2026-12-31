use super::helpers::*;

#[test]
fn plane_order_many_layers_and_sandwich_stay_on_gpu() {
    let mut planes = String::from("#0s\nstage: Space3D, at:(32,32), view:\"top\" {\n");
    for i in 0..18 {
        planes.push_str(&format!(
            "  p{i}: Plane, xyz:(0,0,{i}) {{ r{i}: Rect, size:(20,20), color:hex_color(\"3366ff40\") }}\n"
        ));
    }
    planes.push_str("}\n");
    let tl = timeline(&planes);
    tl.set_gpu_spatial(true);
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let scene = tl.evaluate(0., dims);
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("> 16 translucent planes should stay on GPU via painter's order");
    assert_eq!(layer.patches.len(), 18);

    let sandwich = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top" {
  a: Box3D, size:(20,20,10), xyz:(0,0,0), color:#ff4444
  mid: Plane, xyz:(0,0,5) {
    label: Rect, size:(16,16), color:hex_color("ffffff80")
  }
  b: Box3D, size:(20,20,10), xyz:(0,0,0), color:#4444ff
}"#,
    );
    sandwich.set_gpu_spatial(true);
    let scene = sandwich.evaluate(0., dims);
    assert!(
        scene.draws().iter().any(|d| matches!(d, Draw::Spatial { .. })),
        "plane sandwiched between opaque solids should stay on GPU via painter's order"
    );
}

#[test]
fn sectioned_cylinder_perspective_sphere_stroke_and_plane_stay_on_gpu() {
    use crate::scene::SpatialShape;

    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:perspective(45deg, 25deg, 220), section_normal:(1,0,0), section_offset:0 {
  drum: Cylinder, radius:8, height:16, xyz:(0,0,0), color:#44aaee
  orb: Sphere, radius:10, xyz:(0,0,12), color:#ee8844
  axis: Arrow, from:(-18,0,0), to:(18,0,0), stroke:#ffffff, stroke_width:2
  card: Plane, xyz:(0,0,-12) {
    ink: Rect, size:(24,12), color:#55dd77
  }
}"#,
    );
    let info = tl.spatial_render_path("stage", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);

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
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("sectioned cylinder, perspective sphere, stroke, and plane must stay on GPU");
    let mesh_count = layer
        .patches
        .iter()
        .filter(|p| matches!(p.shape, SpatialShape::Mesh(_)) && !p.section_planes.is_empty())
        .count();
    assert!(
        mesh_count >= 2,
        "Cylinder and perspective Sphere must carry GPU section_planes (got {mesh_count})"
    );
    assert!(
        layer
            .patches
            .iter()
            .any(|p| matches!(p.shape, SpatialShape::Stroke { .. }) && !p.section_planes.is_empty()),
        "sectioned stroke must carry GPU section_planes"
    );
    assert!(
        layer
            .patches
            .iter()
            .any(|p| matches!(p.shape, SpatialShape::Plane { .. }) && !p.section_planes.is_empty()),
        "sectioned plane must carry GPU section_planes"
    );

    let ortho_cyl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"iso", section_normal:(1,0,0), section_offset:0 {
  drum: Cylinder, radius:8, height:16, color:#44aaee
}"#,
    );
    let info = ortho_cyl.spatial_render_path("stage", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);
    let scene = ortho_cyl.evaluate_with_debug(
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
    assert!(scene.draws().iter().any(|d| matches!(d, Draw::Spatial { .. })));
}

#[test]
fn oversized_mesh_texture_downsamples_proportionally_and_caches() {
    use crate::scene::{SpatialTexture, SpatialTextureFilter};

    let pixels = vec![200u8; 4096 * 2048 * 4];
    let oversized = SpatialTexture {
        image: peniko::ImageData {
            data: pixels.into(),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
            width: 4096,
            height: 2048,
        },
        wrap: [peniko::Extend::Repeat; 2],
        filter: [SpatialTextureFilter::Linear; 2],
    };
    let clamped = super::super::objects::clamp_gpu_texture(&oversized);
    assert_eq!(clamped.image.width, 2048);
    assert_eq!(clamped.image.height, 1024);
    assert_eq!(clamped.image.data.data().len(), 2048 * 1024 * 4);
    assert_eq!(clamped.image.data.data()[0], 200);

    let cached = super::super::objects::clamp_gpu_texture(&oversized);
    assert_eq!(clamped.image.data.id(), cached.image.data.id());

    let small = SpatialTexture {
        image: peniko::ImageData {
            data: vec![128u8; 64 * 32 * 4].into(),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
            width: 64,
            height: 32,
        },
        wrap: [peniko::Extend::Pad; 2],
        filter: [SpatialTextureFilter::Nearest; 2],
    };
    let untouched = super::super::objects::clamp_gpu_texture(&small);
    assert_eq!(untouched.image.data.id(), small.image.data.id());
    assert_eq!((untouched.image.width, untouched.image.height), (64, 32));
}

#[test]
fn intersecting_orthogonal_planes_bsp_split_on_gpu() {
    use crate::scene::SpatialShape;

    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:perspective(35deg, 25deg, 220) {
  xy: Plane, mount:"top" { r0: Rect, size:(30,30), color:hex_color("ff444480") }
  xz: Plane, mount:"top", rotate:(90deg, 0, 0) { r1: Rect, size:(30,30), color:hex_color("44ff4480") }
  yz: Plane, mount:"top", rotate:(0, 90deg, 0) { r2: Rect, size:(30,30), color:hex_color("4444ff80") }
}"#,
    );
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(
        0.,
        SceneDimensions {
            width: 64,
            height: 64,
        },
    );
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("3 mutually intersecting orthogonal planes should stay on GPU via BSP split");
    let split_count = layer
        .patches
        .iter()
        .filter(|p| {
            matches!(
                p.shape,
                SpatialShape::Plane {
                    uv_map: Some(_),
                    ..
                }
            )
        })
        .count();
    assert!(
        split_count >= 4,
        "expected BSP-split plane triangles, got {split_count} (total patches={}): {:?}",
        layer.patches.len(),
        layer.patches.iter().map(|p| (p.corners, p.translucent)).collect::<Vec<_>>()
    );
    assert!(!scene.draws().iter().any(|d| matches!(d, Draw::Sampled(_))));
}

#[test]
fn component_3d_solids_and_planes_stay_on_gpu_across_acts() {
    fn count_draws(draws: &[Draw], spatial: &mut usize, sampled: &mut usize) {
        for draw in draws {
            match draw {
                Draw::Spatial { layer, .. } => {
                    assert!(!layer.patches.is_empty());
                    *spatial += 1;
                },
                Draw::Sampled(_) => {
                    *sampled += 1;
                },
                Draw::Filter(filter) => {
                    count_draws(filter.scene.draws(), spatial, sampled);
                },
                Draw::Backdrop(backdrop) => {
                    count_draws(backdrop.children.draws(), spatial, sampled);
                },
                _ => {},
            }
        }
    }

    let source = r#"
config { canvas: (1280, 720), bg: #0c1220, duration: 10.0, ease: in_out }
component SolidRig() {
  core: Box3D, size: (90, 90, 90), color: #38bdf8, shade: matte
  collar: Cylinder, xyz: (0, 0, 48), radius: 34, height: 24, color: #fbbf24, shade: matte
  ring: Tube, func: (u) => (58 * cos(tau * u), 58 * sin(tau * u), 0), domain: (0, 1), radius: 2.5, color: #f8fafc, shade: flat
}
#0s
  stage: Space3D, at: (640, 360), scale: 1.4, view: ortho(-35deg, 25deg) {
    floor: Plane, mount: top, xyz: (0, 0, -70) {
      shadow_sq: Rect((140, 140)), color: #1e293b88, stroke: #475569, stroke_width: 1.5
    }
    wall: Plane, mount: front, xyz: (0, -90, 0) {
      shadow_circ: Circle(56), color: #1e293b88, stroke: #475569, stroke_width: 1.5
    }
    rig: SolidRig
  }
#2.5s
  stage.view = ortho(-55deg, 32deg) [2.0s]
#5.5s
  stage.view = ortho(-15deg, 18deg) [2.0s]
  stage.rig.opacity = 0.65 [1.5s]
#8.0s
  stage.rig.opacity = 1.0 [1.0s]
"#;
    let mut modules = animatix_syntax::module::ModuleGraph::new();
    let program = modules
        .load_program_with_source(
            std::path::Path::new("virtual:///component-3d-gpu.amx"),
            Some(source),
        )
        .expect("load synthetic component 3D scene");
    let expanded = program.expand_components().expect("expand SolidRig component");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        !report.diagnostics.iter().any(|d| d.is_error()),
        "build diagnostics: {:?}",
        report.diagnostics
    );
    let tl = report.output;
    tl.set_gpu_spatial(true);
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };

    for t in [1.0, 3.5, 6.5, 9.0] {
        let scene = tl.evaluate(t, dims);
        let mut spatial_count = 0usize;
        let mut sampled_count = 0usize;
        count_draws(scene.draws(), &mut spatial_count, &mut sampled_count);
        assert!(
            spatial_count >= 1,
            "t={t}s: expected Draw::Spatial layer in synthetic component 3D scene, got 0"
        );
        assert_eq!(
            sampled_count, 0,
            "t={t}s: synthetic component 3D scene fell back to CPU Draw::Sampled ({sampled_count} draws)"
        );
    }
}

#[test]
fn hidden_strokes_stay_in_single_gpu_spatial_layer() {
    use crate::scene::SpatialShape;

    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", section_normal:(0,1,0), section_offset:-20 {
  block: Box3D, size:(24,24,10), xyz:(0,0,4), color:#467ba0
  label: Plane, xyz:(0,0,12) { badge: Rect, size:(10,10), color:#22cc66 }
  wire: Line, from:(-26,0,0), to:(26,0,0), stroke_width:3, stroke:white, hidden_stroke:hex_color("fa3765")
}"#,
    );
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(
        0.,
        SceneDimensions {
            width: 64,
            height: 64,
        },
    );
    let spatial: Vec<_> = scene
        .draws()
        .iter()
        .filter_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .collect();
    assert_eq!(spatial.len(), 1, "hidden_strokes must stay in a single GPU SpatialLayer");
    assert!(!scene.draws().iter().any(|d| matches!(d, Draw::Stroke { .. })));
    assert!(!scene.draws().iter().any(|d| matches!(d, Draw::Sampled(_))));
    let last_opaque = spatial[0]
        .patches
        .iter()
        .rposition(|p| matches!(p.shape, SpatialShape::Face | SpatialShape::Stroke { .. }))
        .unwrap();
    let hidden = spatial[0]
        .patches
        .iter()
        .position(|p| matches!(p.shape, SpatialShape::HiddenStroke { .. }))
        .expect("GPU HiddenStroke patch");
    let plane = spatial[0]
        .patches
        .iter()
        .position(|p| matches!(p.shape, SpatialShape::Plane { .. }))
        .unwrap();
    assert!(last_opaque < hidden && hidden < plane);
}

#[test]
fn sectioned_line_curve_arrow_strokes_stay_on_gpu_past_four_planes() {
    use crate::scene::SpatialShape;

    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", section_normal:(1,0,0), section_offset:-12 {
  g1: Group, section_normal:(-1,0,0), section_offset:-12 {
    g2: Group, section_normal:(0,1,0), section_offset:-12 {
      g3: Group, section_normal:(0,-1,0), section_offset:-12 {
        g4: Group, section_normal:(1,1,0), section_offset:-14 {
          seg: Line, from:(-24,0,0), to:(24,0,0), stroke:white, stroke_width:2
          arc: PlotCurve, kind:"parametric", domain:(0,1), func:(u)=>(32*u-16, 12*(2*u-1)*(2*u-1)-6, 0), stroke:#44ddff, stroke_width:2
          vec: Arrow, from:(-18,-6,0), to:(18,6,0), stroke:#ffaa44, stroke_width:2
          clipped_out: Line, from:(-30,0,0), to:(-20,0,0), stroke:#ff00ff, stroke_width:2
        }
      }
    }
  }
}"#,
    );
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(
        0.,
        SceneDimensions {
            width: 64,
            height: 64,
        },
    );
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("strokes clipped by >4 section planes must stay on GPU via analytic clipping");
    assert!(
        layer.patches.iter().any(|p| matches!(p.shape, SpatialShape::Stroke { .. })),
        "expected analytically clipped GPU Stroke patches"
    );
    assert!(
        layer.patches.iter().all(|p| p.section_planes.len() <= 4),
        "all GPU patches must respect MAX_GPU_SECTION_PLANES"
    );
    assert!(
        !layer
            .patches
            .iter()
            .any(|p| p.color[0] > 0.9 && p.color[1] < 0.1 && p.color[2] > 0.9),
        "segment completely outside section volume must be dropped"
    );
}

#[test]
fn perspective_sectioned_sphere_and_cylinder_caps_separate_in_eye_depth() {
    use crate::scene::SpatialShape;

    let tl = timeline(
        r#"#0s
stage: Space3D, at:(80,80), view:perspective(-48deg, 26deg, 400), section_normal:(1,0,0), section_offset:6 {
  core: Cylinder, xyz:(0,0,4), radius:20, height:52, color:#336699
  orb: Sphere, xyz:(0,0,34), radius:21, color:#ee8844
}"#,
    );
    let scene = tl.evaluate_with_debug(
        0.,
        SceneDimensions {
            width: 160,
            height: 160,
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
        .find_map(|c| match c {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("perspective sectioned cylinder + sphere must emit a GPU SpatialLayer");

    // Extract section-cap meshes (caps have `normals: None`, unlike smooth shells).
    let caps: Vec<_> = layer
        .patches
        .iter()
        .filter_map(|patch| match &patch.shape {
            SpatialShape::Mesh(m) if m.data.normals.is_none() => Some((m.rows, &m.data)),
            _ => None,
        })
        .collect();
    assert_eq!(caps.len(), 2, "expected two section cap meshes (core + orb)");

    // Shared world point `(6, 0, 20)` lies inside both coplanar section caps:
    // core local = (6, 0, 16), orb local = (6, 0, -14).
    let eval_eye_z = |rows: [[f64; 4]; 3], local: [f64; 3]| {
        rows[2][0] * local[0] + rows[2][1] * local[1] + rows[2][2] * local[2] + rows[2][3]
    };
    let core_z = eval_eye_z(caps[0].0, [6., 0., 16.]);
    let orb_z = eval_eye_z(caps[1].0, [6., 0., -14.]);
    assert!(
        orb_z - core_z > 1e-3,
        "later-authored sphere section cap must be biased strictly in front of coplanar cylinder cap to prevent Z-fighting (core_z={core_z}, orb_z={orb_z})"
    );
}
