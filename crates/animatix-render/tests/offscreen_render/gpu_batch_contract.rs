//! GPU instanced line/curve, batched blit, and filter texture pool offscreen contracts.

use super::*;

#[test]
fn instanced_gpu_lines_render_smooth_polyline() {
    let Some(renderer) = new_renderer() else {
        return;
    };
    let (device, queue, core) = (renderer.device(), renderer.queue(), renderer.core());

    const SIZE: u32 = 64;
    let target = gpu_texture(
        device,
        SIZE,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        "line target",
    );
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    clear_texture(device, queue, &target_view, "line target clear");

    let points = [[10.0, 32.0], [54.0, 32.0]];
    let width = 6.0;
    let feather = 1.0;
    let color = [1.0, 0.0, 0.0, 1.0];
    core.render_line_strip(
        device,
        queue,
        &target_view,
        [SIZE as f32, SIZE as f32],
        &points,
        width,
        feather,
        color,
    );

    let data = readback_texture(device, queue, &target, SIZE, "line readback");

    let center = pixel(&data, SIZE, 32, 32);
    assert!(center[0] > 240, "line center must be red: {center:?}");
    assert_eq!(center[3], 255, "line center must be fully opaque: {center:?}");

    let exterior = pixel(&data, SIZE, 32, 5);
    assert_eq!(exterior, [0, 0, 0, 0], "exterior must be empty: {exterior:?}");

    // Feathered edge (radius=3.0, feather=1.0): y=35 should have partial alpha anti-aliasing
    let edge = pixel(&data, SIZE, 32, 35);
    assert!(edge[3] > 0 && edge[3] < 255, "edge must be anti-aliased: {edge:?}");
}

#[test]
fn batched_blit_pipeline_multiple_layers() {
    let Some(renderer) = new_renderer() else {
        return;
    };
    let (device, queue, core) = (renderer.device(), renderer.queue(), renderer.core());

    const SIZE: u32 = 64;
    let src1 = solid_texture(device, queue, 32, [0, 255, 0, 255], "src1 green");
    let src2 = solid_texture(device, queue, 32, [0, 0, 255, 255], "src2 blue");
    let dst = gpu_texture(
        device,
        SIZE,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        "dst",
    );
    let dst_view = dst.create_view(&wgpu::TextureViewDescriptor::default());
    clear_texture(device, queue, &dst_view, "dst clear");

    let src1_view = src1.create_view(&wgpu::TextureViewDescriptor::default());
    let src2_view = src2.create_view(&wgpu::TextureViewDescriptor::default());

    let batch = [
        animatix_render::fullscreen_blit::BatchedBlitItem {
            src_view: &src1_view,
            dst_origin: [0.0, 0.0],
            dst_size: [32, 32],
            alpha: 1.0,
            corner_radius: None,
            src_rect: None,
        },
        animatix_render::fullscreen_blit::BatchedBlitItem {
            src_view: &src2_view,
            dst_origin: [32.0, 32.0],
            dst_size: [32, 32],
            alpha: 1.0,
            corner_radius: None,
            src_rect: None,
        },
    ];

    core.blit_texture_rect_masked_batch(device, queue, &dst_view, &batch);

    let data = readback_texture(device, queue, &dst, SIZE, "batch readback");

    assert_eq!(pixel(&data, SIZE, 16, 16), [0, 255, 0, 255]);
    assert_eq!(pixel(&data, SIZE, 48, 48), [0, 0, 255, 255]);
    assert_eq!(pixel(&data, SIZE, 48, 16), [0, 0, 0, 0]);
}

#[test]
fn encoded_blits_keep_distinct_parameters_in_one_submission() {
    use animatix_render::fullscreen_blit::BlitMask;

    let Some(renderer) = new_renderer() else {
        return;
    };
    let (device, queue) = (renderer.device(), renderer.queue());
    let blit = renderer.core().blit.as_ref().expect("blit pipeline");
    let src = solid_texture(device, queue, 32, [255; 4], "encoded source");
    let src_view = src.create_view(&Default::default());
    let dst = gpu_texture(
        device,
        64,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        "encoded destination",
    );
    let dst_view = dst.create_view(&Default::default());
    clear_texture(device, queue, &dst_view, "encoded clear");
    let mut encoder = device.create_command_encoder(&Default::default());
    blit.blit_rect_masked_with_encoder(
        device,
        queue,
        &mut encoder,
        &src_view,
        &dst_view,
        [0.0, 0.0],
        Some([32, 32]),
        0.25,
        Some(&BlitMask {
            src_rect: [0.0, 0.0, 32.0, 32.0],
            corner_radius: 12.0,
        }),
    );
    blit.blit_rect_with_encoder(
        device,
        queue,
        &mut encoder,
        &src_view,
        &dst_view,
        [32.0, 0.0],
        Some([32, 32]),
        0.75,
    );
    queue.submit([encoder.finish()]);
    let data = readback_texture(device, queue, &dst, 64, "encoded readback");
    assert_eq!(pixel(&data, 64, 16, 16), [64; 4]);
    assert_eq!(pixel(&data, 64, 48, 16), [191; 4]);
    assert_eq!(pixel(&data, 64, 0, 0), [0; 4], "first blit retains its rounded mask");
}

#[test]
fn encoded_batch_chunks_keep_parameters_and_all_layers() {
    use animatix_render::fullscreen_blit::{BatchedBlitItem, MAX_BATCH_LAYERS};

    let Some(renderer) = new_renderer() else {
        return;
    };
    let (device, queue) = (renderer.device(), renderer.queue());
    let blit = renderer.core().blit.as_ref().expect("blit pipeline");
    let src = solid_texture(device, queue, 4, [255; 4], "chunk source");
    let src_view = src.create_view(&Default::default());
    let mut items: Vec<_> = (0..MAX_BATCH_LAYERS)
        .map(|i| BatchedBlitItem {
            src_view: &src_view,
            dst_origin: [(i % 8 * 4) as f32, (i / 8 * 4) as f32],
            dst_size: [4, 4],
            alpha: 0.25,
            corner_radius: None,
            src_rect: None,
        })
        .collect();
    items.push(BatchedBlitItem {
        dst_origin: [48.0, 48.0],
        alpha: 0.75,
        ..items[0]
    });

    // Exercise both several calls on one encoder and a call exceeding one chunk.
    for split_calls in [true, false] {
        let dst = gpu_texture(
            device,
            64,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            "chunk destination",
        );
        let dst_view = dst.create_view(&Default::default());
        clear_texture(device, queue, &dst_view, "chunk clear");
        let mut encoder = device.create_command_encoder(&Default::default());
        if split_calls {
            for chunk in items.chunks(MAX_BATCH_LAYERS) {
                blit.blit_batch_chunk_with_encoder(device, queue, &mut encoder, &dst_view, chunk);
            }
        } else {
            blit.blit_batch_chunk_with_encoder(device, queue, &mut encoder, &dst_view, &items);
        }
        queue.submit([encoder.finish()]);
        let data = readback_texture(device, queue, &dst, 64, "chunk readback");
        assert_eq!(pixel(&data, 64, 1, 1), [64; 4], "first chunk's alpha");
        assert_eq!(pixel(&data, 64, 29, 29), [64; 4], "first chunk's last layer");
        assert_eq!(pixel(&data, 64, 49, 49), [191; 4], "65th layer must be drawn");
    }
}

#[test]
fn filter_backend_texture_pool_recycles_allocations() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build(
        r#"
#0s
card: Rect, at: (20, 20), size: (40, 40), color: (1, 0, 0, 1)

#1s
card.at = (30, 30)
"#,
    );
    let dims = SceneDimensions {
        width: 80,
        height: 80,
    };

    // Render 3 consecutive frames to exercise texture pooling and recycling across frames
    for t in [0.0, 0.5, 1.0] {
        let frame = render(&mut renderer, &timeline, t, dims);
        assert_eq!(frame.width, 80);
        assert_eq!(frame.height, 80);
    }
}

#[test]
fn instanced_gpu_parametric_curves() {
    let Some(renderer) = new_renderer() else {
        return;
    };
    let (device, queue, core) = (renderer.device(), renderer.queue(), renderer.core());

    const SIZE: u32 = 64;
    let target = gpu_texture(
        device,
        SIZE,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        "curve target",
    );
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());

    core.render_parametric_curve(
        device,
        queue,
        &target_view,
        [SIZE as f32, SIZE as f32],
        |t| [t, 32.0 + 16.0 * (t * 0.1).sin()],
        [0.0, 64.0],
        32,
        4.0,
        1.0,
        [0.0, 1.0, 1.0, 1.0],
    );
}
