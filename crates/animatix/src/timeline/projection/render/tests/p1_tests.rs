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
stage: Space3D, at:(32,32), view:perspective(45, 25, 220), section_normal:(1,0,0), section_offset:0 {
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
        .filter(|p| matches!(p.shape, SpatialShape::Mesh { .. }) && !p.section_planes.is_empty())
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
