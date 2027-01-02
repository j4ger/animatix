use super::materials::{attachment, mesh_sampler_descriptor};
use super::*;
use animatix::scene::SpatialPatch;
use animatix::scene::SpatialSphereData;
use animatix::scene::{SpatialTexture, SpatialTextureFilter};
use kurbo::Affine;
use kurbo::Rect;

#[test]
fn tiles_partition_odd_spatial_extents_without_gaps_or_overlap() {
    let size = [2051, 1033];
    let tiles = raster_tiles(size, 1024);
    assert_eq!(tiles.len(), 6);
    assert_eq!(
        tiles.iter().map(|tile| tile.size[0] * tile.size[1]).sum::<u32>(),
        size[0] * size[1]
    );
    for tile in &tiles {
        assert!(tile.size[0] > 0 && tile.size[1] > 0);
        assert!(tile.origin[0] + tile.size[0] <= size[0]);
        assert!(tile.origin[1] + tile.size[1] <= size[1]);
    }
    for (index, a) in tiles.iter().enumerate() {
        for b in &tiles[index + 1..] {
            let overlaps_x =
                a.origin[0] < b.origin[0] + b.size[0] && b.origin[0] < a.origin[0] + a.size[0];
            let overlaps_y =
                a.origin[1] < b.origin[1] + b.size[1] && b.origin[1] < a.origin[1] + a.size[1];
            assert!(!(overlaps_x && overlaps_y), "overlapping tiles: {a:?}, {b:?}");
        }
    }
}

#[test]
fn tile_projection_keeps_global_sample_positions_at_shared_edges() {
    use kurbo::{Affine, Point};
    let bounds = Rect::new(-13.25, 4.75, 2037.25, 1037.75);
    let placement = Affine::translate((13.625, -4.4375));
    let grid = SpatialGrid::new(bounds, placement, [3000, 2000], 1.).unwrap();
    assert_eq!(grid.size(), [2051, 1034]);
    for tile in raster_tiles(grid.size(), 1024) {
        let projection = grid.clip(tile.origin, tile.size);
        for x in [0.25, f64::from(tile.size[0]) - 0.25] {
            for y in [0.75, f64::from(tile.size[1]) - 0.75] {
                let pixel =
                    Point::new(x + f64::from(tile.origin[0]), y + f64::from(tile.origin[1]));
                let clip = projection * (placement.inverse() * pixel);
                assert!(((clip.x + 1.) * f64::from(tile.size[0]) / 2. - x).abs() < 1e-9);
                assert!(((1. - clip.y) * f64::from(tile.size[1]) / 2. - y).abs() < 1e-9);
            }
        }
    }
}

#[test]
fn tile_resolve_samples_the_two_by_two_pixel_centres() {
    let source_texel =
        |tile_origin: f64, output_pixel_center: f64| (output_pixel_center - tile_origin) * 2.;
    assert_eq!(source_texel(0., 0.5), 1.);
    assert_eq!(source_texel(0., 1023.5), 2047.);
    assert_eq!(source_texel(1024., 1024.5), 1.);
    // Texture sampling subtracts half a texel, so coordinates 1 and
    // 2047 average the two interior subpixels of the output pixel.
    assert_eq!(source_texel(0., 0.5) - 0.5, 0.5);
    assert_eq!(source_texel(1024., 1024.5) - 0.5, 0.5);
}

#[test]
fn mesh_sampler_descriptor_enables_trilinear_anisotropy_only_when_valid() {
    let make_tex = |w: u32, h: u32, filter: [SpatialTextureFilter; 2]| SpatialTexture {
        image: peniko::ImageData {
            data: peniko::Blob::from(vec![255u8; (w * h * 4) as usize]),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
            width: w,
            height: h,
        },
        wrap: [peniko::Extend::Repeat; 2],
        filter,
    };

    let linear_2d = mesh_sampler_descriptor(&make_tex(16, 16, [SpatialTextureFilter::Linear; 2]));
    assert_eq!(linear_2d.min_filter, wgpu::FilterMode::Linear);
    assert_eq!(linear_2d.mag_filter, wgpu::FilterMode::Linear);
    assert_eq!(linear_2d.mipmap_filter, wgpu::MipmapFilterMode::Linear);
    assert_eq!(linear_2d.anisotropy_clamp, 16);
    assert!(linear_2d.lod_max_clamp >= 16.0);

    let linear_1d = mesh_sampler_descriptor(&make_tex(64, 1, [SpatialTextureFilter::Linear; 2]));
    assert_eq!(linear_1d.mipmap_filter, wgpu::MipmapFilterMode::Linear);
    assert_eq!(linear_1d.anisotropy_clamp, 1);

    let linear_both = mesh_sampler_descriptor(&make_tex(16, 16, [SpatialTextureFilter::Linear; 2]));
    assert_eq!(linear_both.min_filter, wgpu::FilterMode::Linear);
    assert_eq!(linear_both.mag_filter, wgpu::FilterMode::Linear);
    assert_eq!(linear_both.mipmap_filter, wgpu::MipmapFilterMode::Linear);
    assert_eq!(linear_both.anisotropy_clamp, 16);
    assert!(linear_both.lod_max_clamp >= 16.0);

    let linear_min_nearest_mag = mesh_sampler_descriptor(&make_tex(
        16,
        16,
        [SpatialTextureFilter::Linear, SpatialTextureFilter::Nearest],
    ));
    assert_eq!(linear_min_nearest_mag.mipmap_filter, wgpu::MipmapFilterMode::Linear);
    assert_eq!(linear_min_nearest_mag.anisotropy_clamp, 1);
    assert!(linear_min_nearest_mag.lod_max_clamp >= 16.0);

    let nearest_min_linear_mag = mesh_sampler_descriptor(&make_tex(
        16,
        16,
        [SpatialTextureFilter::Nearest, SpatialTextureFilter::Linear],
    ));
    assert_eq!(nearest_min_linear_mag.mipmap_filter, wgpu::MipmapFilterMode::Nearest);
    assert_eq!(nearest_min_linear_mag.anisotropy_clamp, 1);
    assert_eq!(nearest_min_linear_mag.lod_max_clamp, 0.0);

    let nearest_both =
        mesh_sampler_descriptor(&make_tex(16, 16, [SpatialTextureFilter::Nearest; 2]));
    assert_eq!(nearest_both.mipmap_filter, wgpu::MipmapFilterMode::Nearest);
    assert_eq!(nearest_both.anisotropy_clamp, 1);
    assert_eq!(nearest_both.lod_max_clamp, 0.0);
}

#[test]
fn crop_pool_deduplicates_within_frame_grows_and_invalidates_bind_groups() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("spatial crop pool"))
    else {
        return;
    };
    let mut spatial = SpatialGpu::new(&device);
    let stride = spatial.crop_uniform_stride as u32;
    assert_eq!(spatial.alloc_crop_offset(&device, &queue, None), 0);

    let crop_a = [1., 0., 0., 1., 0., 1., 0., 0.];
    let crop_b = [0.5, 0., 0., 1., 0., 0.5, 0., 0.];
    let off_a = spatial.alloc_crop_offset(&device, &queue, Some(crop_a));
    assert_eq!(off_a, stride);
    // Same crop in the same frame reuses the slot without advancing cursor.
    assert_eq!(spatial.alloc_crop_offset(&device, &queue, Some(crop_a)), off_a);
    assert_eq!(spatial.crop_uniform_cursor, 2);
    let off_b = spatial.alloc_crop_offset(&device, &queue, Some(crop_b));
    assert_eq!(off_b, stride * 2);
    assert_eq!(spatial.crop_uniform_cursor, 3);

    // Populate bind group caches and verify growth invalidates them.
    let view = attachment(&device, 4, 4, false, 1);
    let qbg1 = spatial.quad_bind_group(&device, &view);
    assert_eq!(spatial.quad_bind_group(&device, &view), qbg1);
    let mbg1 = spatial.mesh_bind_group(&device, Some(&view), None).unwrap();
    assert_eq!(spatial.mesh_bind_group(&device, Some(&view), None).unwrap(), mbg1);
    assert_eq!(spatial.quad_bind_groups.len(), 1);
    assert_eq!(spatial.mesh_bind_groups.len(), 1);

    // Force crop_uniform_buf growth beyond INITIAL_CROP_SLOTS.
    for i in 0..INITIAL_CROP_SLOTS {
        let rows = [i as f32 + 2.0, 0., 0., 1., 0., 1., 0., 0.];
        spatial.alloc_crop_offset(&device, &queue, Some(rows));
    }
    assert!(spatial.crop_uniform_buf.size() > (INITIAL_CROP_SLOTS as u64) * u64::from(stride));
    assert!(spatial.quad_bind_groups.is_empty());
    assert!(spatial.mesh_bind_groups.is_empty());
    assert_ne!(spatial.quad_bind_group(&device, &view), qbg1);

    // begin_frame resets crop pool cursor and per-frame dedup table.
    spatial.begin_frame();
    assert_eq!(spatial.crop_uniform_cursor, 1);
    assert!(spatial.crop_frame_slots.is_empty());
    assert_eq!(spatial.alloc_crop_offset(&device, &queue, Some(crop_a)), stride);
}

#[test]
fn textured_quads_coalesce_by_bind_group_and_kind() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("spatial quad batch"))
    else {
        return;
    };
    let mut spatial = SpatialGpu::new(&device);
    let view_a = attachment(&device, 4, 4, false, 1);
    let view_b = attachment(&device, 4, 4, false, 1);
    let make_patch = |translucent: Option<bool>| SpatialPatch {
        corners: [[0., 0., 0.], [10., 0., 0.], [0., 10., 0.], [10., 10., 0.]],
        color: [1., 1., 1., 1.],
        shape: SpatialShape::Face,
        section_planes: Vec::new(),
        clip_positions: [[0.; 3]; 4],
        artwork: None,
        translucent,
        face_shadow: None,
    };
    let layer = SpatialLayer {
        bounds: Rect::new(0., 0., 64., 64.),
        size: [64, 64],
        quality: 1.0,
        inverse_distance: 0.0,
        patches: vec![
            make_patch(None),
            make_patch(None),
            make_patch(None),
            make_patch(Some(true)),
            make_patch(Some(true)),
        ],
        shadows: None,
        lighting: animatix::scene::SpatialLightingPreset::Default,
        point_lights: Default::default(),
        fog: Default::default(),
        dof: Default::default(),
        npr: Default::default(),
    };
    let faces = vec![
        Some(view_a.clone()),
        Some(view_a.clone()),
        Some(view_b.clone()),
        Some(view_b.clone()),
        Some(view_b.clone()),
    ];
    let grid = SpatialGrid::new(layer.bounds, Affine::IDENTITY, [64, 64], 1.0).unwrap();
    let tile = RasterTile {
        origin: [0, 0],
        size: [64, 64],
    };
    let buf = spatial.batches(&device, &queue, &layer, &faces, grid, tile);
    assert!(buf.is_some());
    // Patches 0..2 share (kind=0, view_a), patch 2 is (kind=0, view_b),
    // patches 3..5 share (kind=2, view_b) => 3 coalesced batches instead of 5.
    assert_eq!(spatial.batches_scratch.len(), 3);
    match &spatial.batches_scratch[0] {
        Batch::Quads { range, kind, .. } => {
            assert_eq!(*range, 0..2);
            assert_eq!(*kind, 0);
        },
        _ => panic!("expected quad batch 0"),
    }
    match &spatial.batches_scratch[1] {
        Batch::Quads { range, kind, .. } => {
            assert_eq!(*range, 2..3);
            assert_eq!(*kind, 0);
        },
        _ => panic!("expected quad batch 1"),
    }
    match &spatial.batches_scratch[2] {
        Batch::Quads { range, kind, .. } => {
            assert_eq!(*range, 3..5);
            assert_eq!(*kind, 2);
        },
        _ => panic!("expected quad batch 2"),
    }
    assert_eq!(spatial.quad_bind_groups.len(), 2);
}

#[test]
fn shadow_cache_skips_redundant_passes_across_camera_orbit_and_auto_skips_lone_solids() {
    use animatix::scene::{SpatialFaceShadow, SpatialMaterial, SpatialShadowConfig};

    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("spatial shadow cache"))
    else {
        return;
    };
    let mut spatial = SpatialGpu::new(&device);
    let cfg = SpatialShadowConfig {
        light_dir: [0.3, 0.2, 1.0],
        bias: 0.0015,
    };
    let make_sphere = |world_center: [f64; 3], right: [f32; 3], down: [f32; 3]| SpatialPatch {
        corners: [
            [10., 10., 0.],
            [30., 10., 0.],
            [10., 30., 0.],
            [30., 30., 0.],
        ],
        color: [0.8, 0.3, 0.2, 1.0],
        shape: SpatialShape::Sphere(Box::new(SpatialSphereData {
            canvas_rect: Rect::new(10., 10., 30., 30.),
            canvas_to_camera: Affine::IDENTITY,
            q_rows: [[1., 0., 0., 20.], [0., 1., 0., 20.], [0., 0., 1., 0.]],
            radius: 10.0,
            light: Some(cfg.light_dir),
            material: SpatialMaterial::default(),
            world_center,
            camera_center: [20., 20., 0.],
            camera_right: right,
            camera_down: down,
            camera_eye: [0., 0., 1.],
        })),
        section_planes: Vec::new(),
        clip_positions: [[0.; 3]; 4],
        artwork: None,
        translucent: None,
        face_shadow: None,
    };
    let make_floor = |screen_x: f64| SpatialPatch {
        corners: [
            [screen_x, 0., -20.],
            [screen_x + 60., 0., -20.],
            [screen_x, 60., -20.],
            [screen_x + 60., 60., -20.],
        ],
        color: [0.85, 0.85, 0.85, 1.0],
        shape: SpatialShape::Face,
        section_planes: Vec::new(),
        clip_positions: [[0.; 3]; 4],
        artwork: None,
        translucent: None,
        face_shadow: Some(SpatialFaceShadow {
            world_corners: [
                [-40., -40., -15.],
                [40., -40., -15.],
                [-40., 40., -15.],
                [40., 40., -15.],
            ],
            world_normal: [0., 0., 1.],
            shadow_rgb: Some([0.2, 0.2, 0.2]),
        }),
    };
    let run_prepare = |spatial: &mut SpatialGpu, layer: &SpatialLayer| {
        spatial.begin_frame();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let _ =
            spatial
                .shadows
                .prepare(&device, &queue, &mut encoder, layer, &mut spatial.geometry);
        queue.submit(Some(encoder.finish()));
    };

    // 1. Lone convex sphere auto-skips shadow pass (0 renders).
    let lone_layer = SpatialLayer {
        bounds: Rect::new(0., 0., 64., 64.),
        size: [64, 64],
        quality: 1.0,
        inverse_distance: 0.0,
        patches: vec![make_sphere([0., 0., 10.], [1., 0., 0.], [0., -1., 0.])],
        shadows: Some(cfg),
        lighting: animatix::scene::SpatialLightingPreset::Default,
        point_lights: Default::default(),
        fog: Default::default(),
        dof: Default::default(),
        npr: Default::default(),
    };
    run_prepare(&mut spatial, &lone_layer);
    assert_eq!(
        spatial.shadows.render_count(),
        0,
        "lone convex sphere must auto-skip shadow map"
    );

    // 2. Sphere + lit floor renders shadow map once.
    let mut layer = SpatialLayer {
        bounds: Rect::new(0., 0., 64., 64.),
        size: [64, 64],
        quality: 1.0,
        inverse_distance: 0.0,
        patches: vec![
            make_floor(0.0),
            make_sphere([0., 0., 10.], [1., 0., 0.], [0., -1., 0.]),
        ],
        shadows: Some(cfg),
        lighting: animatix::scene::SpatialLightingPreset::Default,
        point_lights: Default::default(),
        fog: Default::default(),
        dof: Default::default(),
        npr: Default::default(),
    };
    run_prepare(&mut spatial, &layer);
    assert_eq!(spatial.shadows.render_count(), 1);

    // 3. Camera orbit changes screen corners, camera basis, and bounds, but NOT world geometry:
    // shadow cache must hit and skip re-rendering!
    layer.bounds = Rect::new(4., 2., 70., 68.);
    layer.patches = vec![
        make_floor(12.0),
        make_sphere([0., 0., 10.], [0.707, -0.707, 0.], [0.5, 0.5, -0.707]),
    ];
    run_prepare(&mut spatial, &layer);
    assert_eq!(
        spatial.shadows.render_count(),
        1,
        "camera-only orbit must reuse cached shadow map"
    );

    // 4. Moving the sphere in world space invalidates the cache.
    layer.patches = vec![
        make_floor(12.0),
        make_sphere([5., 0., 10.], [0.707, -0.707, 0.], [0.5, 0.5, -0.707]),
    ];
    run_prepare(&mut spatial, &layer);
    assert_eq!(spatial.shadows.render_count(), 2, "world motion must re-render shadow map");

    // 5. Changing light_dir invalidates the cache.
    layer.shadows = Some(SpatialShadowConfig {
        light_dir: [-0.4, 0.3, 1.0],
        bias: 0.0015,
    });
    run_prepare(&mut spatial, &layer);
    assert_eq!(spatial.shadows.render_count(), 3, "light_dir change must re-render shadow map");
}

#[test]
fn shadow_pool_isolates_multiple_spaces_in_same_frame() {
    use animatix::scene::{
        SpatialFaceShadow, SpatialLightingPreset, SpatialMaterial, SpatialShadowConfig,
    };

    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("spatial shadow pool"))
    else {
        return;
    };
    let mut spatial = SpatialGpu::new(&device);
    let make_layer = |light_dir: [f32; 3], sphere_x: f64| SpatialLayer {
        bounds: Rect::new(0., 0., 64., 64.),
        size: [64, 64],
        quality: 1.0,
        inverse_distance: 0.0,
        patches: vec![
            SpatialPatch {
                corners: [
                    [0., 0., -20.],
                    [60., 0., -20.],
                    [0., 60., -20.],
                    [60., 60., -20.],
                ],
                color: [0.85, 0.85, 0.85, 1.0],
                shape: SpatialShape::Face,
                section_planes: Vec::new(),
                clip_positions: [[0.; 3]; 4],
                artwork: None,
                translucent: None,
                face_shadow: Some(SpatialFaceShadow {
                    world_corners: [
                        [-40., -40., -15.],
                        [40., -40., -15.],
                        [-40., 40., -15.],
                        [40., 40., -15.],
                    ],
                    world_normal: [0., 0., 1.],
                    shadow_rgb: Some([0.2, 0.2, 0.2]),
                }),
            },
            SpatialPatch {
                corners: [
                    [10., 10., 0.],
                    [30., 10., 0.],
                    [10., 30., 0.],
                    [30., 30., 0.],
                ],
                color: [0.8, 0.3, 0.2, 1.0],
                shape: SpatialShape::Sphere(Box::new(SpatialSphereData {
                    canvas_rect: Rect::new(10., 10., 30., 30.),
                    canvas_to_camera: Affine::IDENTITY,
                    q_rows: [[1., 0., 0., 20.], [0., 1., 0., 20.], [0., 0., 1., 0.]],
                    radius: 10.0,
                    light: Some(light_dir),
                    material: SpatialMaterial::default(),
                    world_center: [sphere_x, 0., 10.],
                    camera_center: [20., 20., 0.],
                    camera_right: [1., 0., 0.],
                    camera_down: [0., -1., 0.],
                    camera_eye: [0., 0., 1.],
                })),
                section_planes: Vec::new(),
                clip_positions: [[0.; 3]; 4],
                artwork: None,
                translucent: None,
                face_shadow: None,
            },
        ],
        shadows: Some(SpatialShadowConfig {
            light_dir,
            bias: 0.0015,
        }),
        lighting: SpatialLightingPreset::Default,
        point_lights: Default::default(),
        fog: Default::default(),
        dof: Default::default(),
        npr: Default::default(),
    };

    let layer_a = make_layer([0.3, 0.2, 1.0], -6.0);
    let layer_b = make_layer([-0.4, -0.2, 1.0], 6.0);
    assert_eq!(spatial.shadows.slot_count(), 0);
    assert_eq!(spatial.shadows.compiled_pipelines(), (false, false));

    // Prepare both layers in the SAME frame/encoder: pool must grow to 2 slots without evicting layer_a.
    spatial.begin_frame();
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let bg_a = spatial
        .shadows
        .prepare(&device, &queue, &mut encoder, &layer_a, &mut spatial.geometry)
        .clone();
    let bg_b = spatial
        .shadows
        .prepare(&device, &queue, &mut encoder, &layer_b, &mut spatial.geometry)
        .clone();
    queue.submit(Some(encoder.finish()));

    assert_eq!(spatial.shadows.slot_count(), 2);
    assert_eq!(spatial.shadows.render_count(), 2);
    assert_ne!(bg_a, bg_b);

    // Next frame: both layers hit their cached slots without re-rendering!
    spatial.begin_frame();
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let _ = spatial
        .shadows
        .prepare(&device, &queue, &mut encoder, &layer_a, &mut spatial.geometry);
    let _ = spatial
        .shadows
        .prepare(&device, &queue, &mut encoder, &layer_b, &mut spatial.geometry);
    queue.submit(Some(encoder.finish()));

    assert_eq!(spatial.shadows.slot_count(), 2);
    assert_eq!(spatial.shadows.render_count(), 2);
}

#[test]
fn analytic_perspective_sphere_and_cylinder_match_reference_pixels_and_depth_intersections() {
    use crate::offscreen::OffscreenRenderer;
    use animatix::scene::Draw;
    use animatix::timeline::{DebugRenderOptions, SceneDimensions, SpatialDepthMode, Timeline};
    use animatix_syntax::parser::parse_source;

    let Some(mut renderer) = OffscreenRenderer::new().ok() else {
        return;
    };
    let dims = SceneDimensions {
        width: 240,
        height: 180,
    };
    for view in ["ortho(35deg, 28deg)", "perspective(42deg, 24deg, 210)"] {
        let source = format!(
            r#"
config {{ canvas_size: (240, 180), bg_color: #0f172a }}
#0s
stage: Space3D, at: (120, 90), view: {view}, shadows: false {{
    slab: Box3D, xyz: (0, 0, -4), size: (96, 68, 12), color: #475569
    orb: Sphere, xyz: (-18, -6, 6), radius: 22, color: #38bdf8
    pillar: Cylinder, xyz: (20, 8, 6), radius: 14, height: 42, rotate: (35deg, -22deg, 18deg), color: #f97316
}}
"#
        );
        let (ast, parse_errs) = parse_source(&source);
        assert!(parse_errs.is_empty(), "parse errors: {parse_errs:?}");
        let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
        assert!(
            !report.diagnostics.iter().any(|d| d.is_error()),
            "build errors: {:?}",
            report.diagnostics
        );
        let tl = report.output;
        let (reference, ref_obs) = renderer
            .render_timeline_observable(
                &tl,
                0.0,
                dims,
                DebugRenderOptions {
                    spatial_depth: SpatialDepthMode::Reference,
                    ..Default::default()
                },
            )
            .expect("reference render");
        assert!(!ref_obs.scene.draws().iter().any(|d| matches!(d, Draw::Spatial { .. })));

        let (gpu, gpu_obs) = renderer
            .render_timeline_observable(&tl, 0.0, dims, DebugRenderOptions::default())
            .expect("gpu analytic render");
        let layer = gpu_obs
            .scene
            .draws()
            .iter()
            .find_map(|d| match d {
                Draw::Spatial { layer, .. } => Some(layer),
                _ => None,
            })
            .expect("expected GPU SpatialLayer");
        assert!(
            layer.patches.iter().any(|p| matches!(p.shape, SpatialShape::Sphere(_))),
            "expected analytic SpatialShape::Sphere in {view}"
        );
        assert!(
            layer.patches.iter().any(|p| matches!(p.shape, SpatialShape::Cylinder(_))),
            "expected analytic SpatialShape::Cylinder in {view}"
        );
        assert!(
            !layer.patches.iter().any(|p| matches!(p.shape, SpatialShape::Mesh(_))),
            "unsectioned smooth Sphere/Cylinder must not fall back to SpatialShape::Mesh in {view}"
        );

        let total_px = (dims.width * dims.height) as usize;
        let mismatched = gpu
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(reference.rgba.as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 10))
            .count();
        assert!(
            mismatched * 50 < total_px,
            "analytic GPU vs Reference differed on {mismatched}/{total_px} pixels in {view}"
        );
    }
}

#[test]
fn analytic_perspective_cylinder_and_sphere_cast_directional_shadows() {
    use crate::offscreen::OffscreenRenderer;
    use animatix::timeline::{SceneDimensions, Timeline};
    use animatix_syntax::parser::parse_source;

    let Some(mut renderer) = OffscreenRenderer::new().ok() else {
        return;
    };
    let dims = SceneDimensions {
        width: 200,
        height: 160,
    };
    let render_with_shadows = |renderer: &mut OffscreenRenderer, shadows: bool| {
        let source = format!(
            r#"
config {{ canvas_size: (200, 160), bg_color: #0b1120 }}
#0s
stage: Space3D, at: (100, 86), view: perspective(38deg, 30deg, 240), light_dir: (0.45, -0.35, 0.82), shadows: {shadows} {{
    floor: Box3D, xyz: (0, 0, -22), size: (130, 130, 8), color: #cbd5e1
    col: Cylinder, xyz: (10, -8, 2), radius: 14, height: 40, color: #ef4444
    orb: Sphere, xyz: (-18, 12, 0), radius: 14, color: #3b82f6
}}
"#
        );
        let (ast, errs) = parse_source(&source);
        assert!(errs.is_empty(), "{errs:?}");
        let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
        assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
        renderer.render_timeline(&report.output, 0.0, dims).expect("render frame")
    };
    let lit = render_with_shadows(&mut renderer, false);
    let shadowed = render_with_shadows(&mut renderer, true);
    let darkened_pixels = shadowed
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(lit.rgba.as_chunks::<4>().0)
        .filter(|(s, l)| {
            let s_luma = u16::from(s[0]) + u16::from(s[1]) + u16::from(s[2]);
            let l_luma = u16::from(l[0]) + u16::from(l[1]) + u16::from(l[2]);
            l_luma > s_luma + 30
        })
        .count();
    assert!(
        darkened_pixels >= 60,
        "expected directional shadows from analytic perspective Cylinder & Sphere onto floor, got {darkened_pixels} darkened pixels"
    );
}

#[test]
fn lazy_pipelines_compile_only_used_variants() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("spatial lazy pipelines"))
    else {
        return;
    };
    let mut spatial = SpatialGpu::new(&device);
    assert!(spatial.quads.iter().all(Option::is_none));
    assert!(spatial.analytic.iter().all(Option::is_none));
    assert!(spatial.mesh.iter().all(Option::is_none));
    assert!(spatial.dof.is_none());
    assert!(spatial.npr.is_none());
    assert_eq!(spatial.shadows.compiled_pipelines(), (false, false));

    let layer = SpatialLayer {
        bounds: Rect::new(0., 0., 64., 64.),
        size: [64, 64],
        quality: 1.0,
        inverse_distance: 0.0,
        patches: vec![SpatialPatch {
            corners: [[8., 8., 0.], [56., 8., 0.], [8., 56., 0.], [56., 56., 0.]],
            color: [0.8, 0.2, 0.2, 1.0],
            shape: SpatialShape::Face,
            section_planes: Vec::new(),
            clip_positions: [[0.; 3]; 4],
            artwork: None,
            translucent: None,
            face_shadow: None,
        }],
        shadows: None,
        lighting: Default::default(),
        point_lights: Default::default(),
        fog: Default::default(),
        dof: Default::default(),
        npr: Default::default(),
    };

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("spatial lazy pipelines test"),
    });
    spatial.begin_frame();
    let grid = SpatialGrid::new(layer.bounds, Affine::IDENTITY, [64, 64], 1.0).unwrap();
    let _ = spatial.encode(&device, &queue, &mut encoder, &layer, &[None], 0, grid, false);
    queue.submit([encoder.finish()]);

    assert!(spatial.quads[0].is_some(), "opaque quad pipeline should compile on first use");
    assert!(
        spatial.quads[1..].iter().all(Option::is_none),
        "unused quad variants stay uncompiled"
    );
    assert!(
        spatial.analytic.iter().all(Option::is_none),
        "analytic pipelines stay uncompiled"
    );
    assert!(spatial.mesh.iter().all(Option::is_none), "mesh pipelines stay uncompiled");
    assert!(spatial.dof.is_none(), "DoF subsystem stays uninitialized when inactive");
    assert!(spatial.npr.is_none(), "NPR subsystem stays uninitialized when inactive");
    assert_eq!(
        spatial.shadows.compiled_pipelines(),
        (false, false),
        "shadow pipelines stay uncompiled"
    );
}

#[test]
fn instanced_mesh_batches_coalesce_opaque_and_preserve_translucent_order() {
    use animatix::scene::{SpatialMaterial, SpatialMesh, SpatialMeshData};
    use std::sync::Arc;

    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("spatial mesh instancing"))
    else {
        return;
    };
    let mut spatial = SpatialGpu::new(&device);
    let shared_mesh = Arc::new(SpatialMesh {
        id: 4242,
        vertices: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        triangles: vec![[0, 1, 2]],
        bounds: [[0.0, 0.0, 0.0], [10.0, 10.0, 1.0]],
        buffer_origin: [0.0, 0.0, 0.0],
        prefix: None,
        uv: None,
        normals: None,
        two_sided: false,
    });
    let mat_a = SpatialMaterial {
        roughness: 0.25,
        ..Default::default()
    };
    let mat_b = SpatialMaterial {
        roughness: 0.75,
        ..Default::default()
    };
    let make_patch = |dx: f64, color: [f32; 4], material: SpatialMaterial| SpatialPatch {
        corners: [
            [dx, 0., 0.],
            [dx + 10., 0., 0.],
            [dx, 10., 0.],
            [dx + 10., 10., 0.],
        ],
        color,
        shape: SpatialShape::Mesh(Box::new(SpatialMeshData {
            rows: [
                [1.0, 0.0, 0.0, dx],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            world_rows: [
                [1.0, 0.0, 0.0, dx],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            light: Some([0.0, 0.0, 1.0]),
            view_dir: [0.0, 0.0, 1.0],
            material,
            texture: None,
            wireframe: None,
            data: shared_mesh.clone(),
        })),
        section_planes: Vec::new(),
        clip_positions: [[0.; 3]; 4],
        artwork: None,
        translucent: (color[3] < 1.0).then_some(false),
        face_shadow: None,
    };

    // 40 interleaved opaque mat_a + 10 opaque mat_b -> should coalesce into 2 opaque batches (40, 10).
    let mut patches = Vec::new();
    for i in 0..40 {
        patches.push(make_patch(f64::from(i), [1.0, 0.2, 0.2, 1.0], mat_a));
        if i % 4 == 0 {
            patches.push(make_patch(f64::from(i) + 0.5, [0.2, 0.8, 0.2, 1.0], mat_b));
        }
    }
    // Translucent: [mat_a, mat_b, mat_a, mat_a] -> must preserve painter's order as [1, 1, 2].
    patches.push(make_patch(100.0, [1.0, 0.2, 0.2, 0.5], mat_a));
    patches.push(make_patch(101.0, [0.2, 0.8, 0.2, 0.5], mat_b));
    patches.push(make_patch(102.0, [0.2, 0.2, 1.0, 0.5], mat_a));
    patches.push(make_patch(103.0, [0.8, 0.8, 0.2, 0.5], mat_a));

    let faces = vec![None; patches.len()];
    let layer = SpatialLayer {
        bounds: Rect::new(0., 0., 128., 128.),
        size: [128, 128],
        quality: 1.0,
        inverse_distance: 0.0,
        patches,
        shadows: None,
        lighting: Default::default(),
        point_lights: Default::default(),
        fog: Default::default(),
        dof: Default::default(),
        npr: Default::default(),
    };
    let grid = SpatialGrid::new(layer.bounds, Affine::IDENTITY, [128, 128], 1.0).unwrap();
    let tile = RasterTile {
        origin: [0, 0],
        size: [128, 128],
    };
    spatial.begin_frame();
    let _ = spatial.batches(&device, &queue, &layer, &faces, grid, tile);

    let mesh_counts: Vec<(bool, u32)> = spatial
        .batches_scratch
        .iter()
        .filter_map(|b| match b {
            Batch::Mesh {
                translucent,
                instance_count,
                ..
            } => Some((*translucent, *instance_count)),
            _ => None,
        })
        .collect();
    assert_eq!(
        mesh_counts,
        vec![(false, 40), (false, 10), (true, 1), (true, 1), (true, 2)],
        "expected opaque interleaved meshes to coalesce without limit and translucent runs to preserve order"
    );
    assert_eq!(
        spatial.mesh_uniform_cursor, 5,
        "expected 1 material uniform slot per coalesced mesh batch, not per instance"
    );
}

#[test]
fn shadow_casters_batch_into_instanced_draws() {
    use animatix::scene::{SpatialCylinderData, SpatialShadowConfig};

    let Some((device, queue)) = pollster::block_on(crate::test_support::create_headless_device(
        "spatial shadow instancing",
    )) else {
        return;
    };
    let mut spatial = SpatialGpu::new(&device);
    let mut patches = Vec::new();
    for i in 0..70 {
        let x = f64::from(i % 10) * 6.0 - 27.0;
        let y = f64::from(i / 10) * 6.0 - 18.0;
        patches.push(SpatialPatch {
            corners: [
                [x - 2., y - 2., 0.],
                [x + 2., y - 2., 0.],
                [x - 2., y + 2., 0.],
                [x + 2., y + 2., 0.],
            ],
            color: [0.3, 0.6, 0.9, 1.0],
            shape: SpatialShape::Sphere(Box::new(SpatialSphereData {
                canvas_rect: Rect::new(x - 2., y - 2., x + 2., y + 2.),
                canvas_to_camera: Affine::IDENTITY,
                q_rows: [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, 0.0]],
                radius: 2.0,
                light: Some([0.4, -0.3, 0.85]),
                material: Default::default(),
                world_center: [x, y, 0.0],
                camera_center: [x, y, 0.0],
                camera_right: [1.0, 0.0, 0.0],
                camera_down: [0.0, 1.0, 0.0],
                camera_eye: [0.0, 0.0, 1.0],
            })),
            section_planes: Vec::new(),
            clip_positions: [[0.; 3]; 4],
            artwork: None,
            translucent: None,
            face_shadow: None,
        });
    }
    for i in 0..5 {
        let x = f64::from(i) * 10.0 - 20.0;
        patches.push(SpatialPatch {
            corners: [
                [x - 2., -2., 0.],
                [x + 2., -2., 0.],
                [x - 2., 2., 0.],
                [x + 2., 2., 0.],
            ],
            color: [0.9, 0.4, 0.3, 1.0],
            shape: SpatialShape::Cylinder(Box::new(SpatialCylinderData {
                canvas_rect: Rect::new(x - 2., -2., x + 2., 2.),
                canvas_to_camera: Affine::IDENTITY,
                q_rows: [
                    [1.0, 0.0, 0.0, x],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ],
                radius: 2.0,
                half_height: 5.0,
                light: Some([0.4, -0.3, 0.85]),
                material: Default::default(),
                world_center: [x, 0.0, 0.0],
                pose_axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                camera_in_local: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            })),
            section_planes: Vec::new(),
            clip_positions: [[0.; 3]; 4],
            artwork: None,
            translucent: None,
            face_shadow: None,
        });
    }
    let faces = vec![None; patches.len()];
    let layer = SpatialLayer {
        bounds: Rect::new(-40., -40., 40., 40.),
        size: [80, 80],
        quality: 1.0,
        inverse_distance: 0.0,
        patches,
        shadows: Some(SpatialShadowConfig {
            light_dir: [0.4, -0.3, 0.85],
            bias: 0.002,
        }),
        lighting: Default::default(),
        point_lights: Default::default(),
        fog: Default::default(),
        dof: Default::default(),
        npr: Default::default(),
    };

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("shadow instancing test"),
    });
    spatial.begin_frame();
    let grid = SpatialGrid::new(layer.bounds, Affine::IDENTITY, [80, 80], 1.0).unwrap();
    let _ = spatial.encode(&device, &queue, &mut encoder, &layer, &faces, 0, grid, false);
    queue.submit([encoder.finish()]);

    assert_eq!(
        spatial.shadows.last_caster_draw_stats(),
        (2, 75),
        "expected 70 spheres + 5 cylinders to batch into 2 instanced shadow draw calls for 75 instances"
    );
}
