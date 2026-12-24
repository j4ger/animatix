use super::materials::{attachment, mesh_sampler_descriptor};
use super::*;
use animatix::scene::{SpatialTexture, SpatialTextureFilter};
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
