//! Integration parity tests for reused `GpuScene`, `TextureBindings`, stack,
//! paint-transform tracking, and `FrameGpu::paint` effect rasterization.

use animatix::scene::{CompositePlacement, Scene};
use animatix::timeline::SceneDimensions;
use animatix::timeline::effects::{
    EffectChain, EffectId, EffectInstance, EffectParamValue, EffectParams, EffectRegion,
    PendingBackdrop,
};
use animatix_render::frame_gpu::FrameGpu;
use animatix_render::raster_gpu::{ExternalTextures, RasterGpu};
use animatix_render::testing::skip_if_no_gpu;
use kurbo::{Affine, Rect, RoundedRect, Stroke};
use peniko::{
    BlendMode, Color, Compose, Fill, Gradient, ImageAlphaType, ImageBrush, ImageData, ImageFormat,
    ImageQuality, Mix,
};
use vello_gpu::{ClearSettings, TargetInit};
use wgpu::{Texture, TextureFormat, TextureUsages, TextureView};

struct Target {
    texture: Texture,
    view: TextureView,
    size: [u32; 2],
}

fn headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let force_fallback_adapter = std::env::var_os("ANIMATIX_TEST_FORCE_FALLBACK_GPU").is_some();
    pollster::block_on(async move {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                compatible_surface: None,
                force_fallback_adapter,
                apply_limit_buckets: false,
            })
            .await
            .ok()?;
        let limits = wgpu::Limits::default().using_resolution(adapter.limits());
        adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Animatix raster reuse test device"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                memory_hints: Default::default(),
                ..Default::default()
            })
            .await
            .ok()
    })
}

fn render_target(device: &wgpu::Device, size: [u32; 2], label: &str) -> Target {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::RENDER_ATTACHMENT
            | TextureUsages::TEXTURE_BINDING
            | TextureUsages::COPY_SRC
            | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Target {
        texture,
        view,
        size,
    }
}

fn readback(device: &wgpu::Device, queue: &wgpu::Queue, target: &Target) -> Vec<u8> {
    let unpadded = target.size[0] * 4;
    let padded = unpadded.next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("raster reuse readback"),
        size: u64::from(padded * target.size[1]),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        target.texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(target.size[1]),
            },
        },
        wgpu::Extent3d {
            width: target.size[0],
            height: target.size[1],
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("poll");
    rx.recv().unwrap().expect("map");
    let mapped = slice.get_mapped_range().unwrap();
    let mut compact = Vec::with_capacity((unpadded * target.size[1]) as usize);
    for row in 0..target.size[1] as usize {
        let start = row * padded as usize;
        compact.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    buffer.unmap();
    compact
}

fn upload_external_texture(device: &wgpu::Device, queue: &wgpu::Queue) -> Target {
    let target = render_target(device, [16, 16], "external pattern");
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16u32 {
        for x in 0..16u32 {
            let edge = x == 0 || y == 0;
            rgba.extend_from_slice(if edge {
                &[255, 220, 40, 255]
            } else {
                &[30, 170, 210, 255]
            });
        }
    }
    queue.write_texture(
        target.texture.as_image_copy(),
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(16 * 4),
            rows_per_image: Some(16),
        },
        wgpu::Extent3d {
            width: 16,
            height: 16,
            depth_or_array_layers: 1,
        },
    );
    target
}

fn test_image() -> ImageData {
    let mut rgba = Vec::with_capacity(4 * 4 * 4);
    for i in 0..16usize {
        if i % 2 == 0 {
            rgba.extend_from_slice(&[240, 80, 40, 255]);
        } else {
            rgba.extend_from_slice(&[40, 210, 120, 200]);
        }
    }
    ImageData {
        data: rgba.into(),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 4,
        height: 4,
    }
}

fn rich_scene(image: &ImageData, ext_id: u64) -> Scene {
    let mut scene = Scene::new();
    // Solid fill with identity paint transform.
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(18, 26, 42, 255),
        None,
        &Rect::new(0.0, 0.0, 128.0, 96.0),
    );
    // Gradient fill with non-identity brush_transform.
    let gradient = Gradient::new_linear((0.0, 0.0), (40.0, 0.0)).with_stops([
        Color::from_rgba8(255, 64, 64, 255),
        Color::from_rgba8(64, 128, 255, 255),
    ]);
    scene.fill(
        Fill::NonZero,
        Affine::translate((12.0, 10.0)),
        gradient,
        Some(Affine::scale(1.5)),
        &Rect::new(0.0, 0.0, 48.0, 28.0),
    );
    // Solid fill immediately following must reset paint transform back to identity.
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(240, 210, 50, 255),
        None,
        &Rect::new(14.0, 46.0, 38.0, 70.0),
    );
    // Nested clip + SrcOver layer stack + image brush + stroke.
    scene.push_clip(Fill::NonZero, Affine::IDENTITY, &Rect::new(8.0, 8.0, 120.0, 88.0));
    scene.push_layer(
        Fill::NonZero,
        BlendMode::new(Mix::Normal, Compose::SrcOver),
        0.85,
        Affine::IDENTITY,
        &Rect::new(40.0, 40.0, 118.0, 86.0),
    );
    let brush = ImageBrush::new(image.clone()).with_quality(ImageQuality::Medium);
    scene.draw_image(&brush, Affine::translate((44.0, 44.0)) * Affine::scale(6.0));
    scene.stroke(
        &Stroke::new(2.5),
        Affine::IDENTITY,
        Color::from_rgba8(255, 255, 255, 255),
        None,
        &RoundedRect::new(44.0, 44.0, 74.0, 74.0, 4.0),
    );
    scene.pop_layer();
    scene.pop_layer();
    // Blurred rounded rect resets paint transform.
    scene.draw_blurred_rounded_rect(
        Affine::IDENTITY,
        Rect::new(76.0, 14.0, 108.0, 34.0),
        Color::from_rgba8(80, 220, 180, 255),
        4.0,
        2.5,
    );
    // External Draw::Texture sets a non-identity paint transform.
    scene.draw_texture(ext_id, Rect::new(82.0, 46.0, 114.0, 78.0), 0.9, Affine::IDENTITY);
    // Trailing solid fill after Draw::Texture verifies paint_transform resets again.
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(220, 50, 190, 255),
        None,
        &Rect::new(4.0, 76.0, 20.0, 90.0),
    );
    scene
}

fn alt_scene(width: f64, height: f64) -> Scene {
    let mut scene = Scene::new();
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(24, 48, 32, 255),
        None,
        &Rect::new(0.0, 0.0, width, height),
    );
    scene.draw_blurred_rounded_rect(
        Affine::IDENTITY,
        Rect::new(10.0, 10.0, width - 10.0, height - 10.0),
        Color::from_rgba8(200, 120, 40, 255),
        3.0,
        1.5,
    );
    scene
}

fn brightness_chain(brightness: f32) -> EffectChain {
    EffectChain {
        instances: vec![EffectInstance {
            id: EffectId::new("ColorGrade"),
            enabled: true,
            params: EffectParams {
                values: [brightness, 1.0, 1.0, 0.0, 0.0]
                    .into_iter()
                    .map(EffectParamValue::F32)
                    .collect(),
            },
        }],
        ..Default::default()
    }
}

#[test]
fn reused_gpu_scene_and_bindings_match_fresh_renders_across_resizes() {
    let Some((device, queue)) = headless_device() else {
        return skip_if_no_gpu();
    };
    let mut reused = RasterGpu::new(&device, &queue);
    let image = test_image();
    let ext = upload_external_texture(&device, &queue);
    let ext_id = 7;
    let external = ExternalTextures::from([(ext_id, ext.view.clone())]);

    let rich = rich_scene(&image, ext_id);
    let alt_128 = alt_scene(128.0, 96.0);
    let alt_64 = alt_scene(64.0, 48.0);

    let target_128 = render_target(&device, [128, 96], "reused 128x96");
    let target_192 = render_target(&device, [192, 144], "reused 192x144");
    let target_64 = render_target(&device, [64, 48], "reused 64x48");

    let fresh_pixels =
        |scene: &Scene, size: [u32; 2], raster: Affine, ext: Option<&ExternalTextures>| {
            let mut fresh = RasterGpu::new(&device, &queue);
            let target = render_target(&device, size, "fresh reference");
            fresh.render_scene(scene, &target.view, raster, ext).unwrap();
            readback(&device, &queue, &target)
        };

    // Frame 0: rich scene at 128x96 (identity raster)
    reused
        .render_scene(&rich, &target_128.view, Affine::IDENTITY, Some(&external))
        .unwrap();
    let frame0 = readback(&device, &queue, &target_128);
    assert_eq!(frame0, fresh_pixels(&rich, [128, 96], Affine::IDENTITY, Some(&external)));

    // Frame 1: alternate scene at same size without external textures
    reused.render_scene(&alt_128, &target_128.view, Affine::IDENTITY, None).unwrap();
    let frame1 = readback(&device, &queue, &target_128);
    assert_eq!(frame1, fresh_pixels(&alt_128, [128, 96], Affine::IDENTITY, None));

    // Frame 2: grow dimensions + non-identity raster + external textures
    let scale_up = Affine::scale(1.5);
    reused.render_scene(&rich, &target_192.view, scale_up, Some(&external)).unwrap();
    let frame2 = readback(&device, &queue, &target_192);
    assert_eq!(frame2, fresh_pixels(&rich, [192, 144], scale_up, Some(&external)));

    // Frame 3: shrink dimensions + fractional scale
    let scale_down = Affine::scale(0.5);
    reused.render_scene(&alt_64, &target_64.view, scale_down, None).unwrap();
    let frame3 = readback(&device, &queue, &target_64);
    assert_eq!(frame3, fresh_pixels(&alt_64, [64, 48], scale_down, None));

    // Frame 4: return to 128x96 rich scene — must match Frame 0 bit-for-bit
    reused
        .render_scene(&rich, &target_128.view, Affine::IDENTITY, Some(&external))
        .unwrap();
    let frame4 = readback(&device, &queue, &target_128);
    assert_eq!(frame4, frame0, "reused scene after multiple resizes must match cold render");
}

#[test]
fn frame_gpu_paint_handles_trailing_and_inline_effects_across_rasters() {
    let Some((device, queue)) = headless_device() else {
        return skip_if_no_gpu();
    };
    let mut frame = FrameGpu::new(&device, &queue);

    // 1. Trailing deferred AfterScene filter (direct base slice path without Vec<Draw> clone)
    let mut trailing = Scene::new();
    trailing.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(40, 60, 80, 255),
        None,
        &Rect::new(0.0, 0.0, 64.0, 48.0),
    );
    let mut filtered_child = Scene::new();
    filtered_child.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(100, 120, 140, 255),
        None,
        &Rect::new(16.0, 12.0, 48.0, 36.0),
    );
    trailing.push_filter(
        filtered_child,
        Some(EffectRegion {
            origin: [16.0, 12.0],
            size: SceneDimensions {
                width: 32,
                height: 24,
            },
        }),
        brightness_chain(1.5),
        1.0,
        CompositePlacement::AfterScene,
    );

    // 2. Inline filter + Backdrop + later base sibling (base vec with raster passed directly)
    let mut interleaved = Scene::new();
    interleaved.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(40, 60, 80, 255),
        None,
        &Rect::new(0.0, 0.0, 64.0, 48.0),
    );
    let mut inline_child = Scene::new();
    inline_child.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(80, 100, 120, 255),
        None,
        &Rect::new(8.0, 8.0, 32.0, 28.0),
    );
    interleaved.push_filter(
        inline_child,
        Some(EffectRegion {
            origin: [8.0, 8.0],
            size: SceneDimensions {
                width: 24,
                height: 20,
            },
        }),
        brightness_chain(1.5),
        1.0,
        CompositePlacement::Inline,
    );
    interleaved.push_backdrop(
        PendingBackdrop {
            region: EffectRegion {
                origin: [20.0, 16.0],
                size: SceneDimensions {
                    width: 24,
                    height: 20,
                },
            },
            clip: EffectRegion {
                origin: [20.0, 16.0],
                size: SceneDimensions {
                    width: 24,
                    height: 20,
                },
            },
            chain: brightness_chain(0.5),
            corner_radius: 0.0,
            alpha: 1.0,
        },
        Scene::new(),
    );
    interleaved.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(20, 200, 60, 255),
        None,
        &Rect::new(24.0, 20.0, 36.0, 32.0),
    );

    for (size, raster) in [([64, 48], Affine::IDENTITY), ([96, 72], Affine::scale(1.5))] {
        let target_a = render_target(&device, size, "trailing effects");
        frame.render_frame_into(&trailing, &target_a.view, raster).unwrap();
        let pixels_a = readback(&device, &queue, &target_a);
        let mut fresh_a = FrameGpu::new(&device, &queue);
        fresh_a.render_frame_into(&trailing, &target_a.view, raster).unwrap();
        assert_eq!(pixels_a, readback(&device, &queue, &target_a));

        let target_b = render_target(&device, size, "interleaved effects");
        frame.render_frame_into(&interleaved, &target_b.view, raster).unwrap();
        let pixels_b = readback(&device, &queue, &target_b);
        let mut fresh_b = FrameGpu::new(&device, &queue);
        fresh_b.render_frame_into(&interleaved, &target_b.view, raster).unwrap();
        assert_eq!(pixels_b, readback(&device, &queue, &target_b));

        // Verify expected transformed pixel locations.
        let sx = |x: u32| ((f64::from(x) * raster.as_coeffs()[0]).round() as u32).min(size[0] - 1);
        let sy = |y: u32| ((f64::from(y) * raster.as_coeffs()[3]).round() as u32).min(size[1] - 1);
        let px_b = |x: u32, y: u32| {
            let off = ((sy(y) * size[0] + sx(x)) * 4) as usize;
            [
                pixels_b[off],
                pixels_b[off + 1],
                pixels_b[off + 2],
                pixels_b[off + 3],
            ]
        };
        assert_eq!(px_b(2, 2), [40, 60, 80, 255], "base background");
        assert_eq!(px_b(14, 14), [120, 150, 180, 255], "inline filter outside backdrop");
        assert_eq!(px_b(28, 24), [10, 100, 30, 255], "backdrop darkens later sibling");
    }
}

const WIDTH: u32 = 160;
const HEIGHT: u32 = 120;

fn scene_rect() -> Rect {
    Rect::new(0.0, 0.0, f64::from(WIDTH), f64::from(HEIGHT))
}

fn screen() -> BlendMode {
    BlendMode::from(Mix::Screen)
}

fn plate(scene: &mut Scene) {
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(14, 20, 30, 255),
        None,
        &scene_rect(),
    );
}

fn screen_glow(scene: &mut Scene, color: Color) {
    scene.push_layer(Fill::NonZero, screen(), 1.0, Affine::IDENTITY, &scene_rect());
    let gradient = Gradient::new_radial((60.0, 44.0), 88.0).with_stops([
        (0.0f32, color),
        (0.45f32, color.with_alpha(0.3)),
        (1.0f32, Color::TRANSPARENT),
    ]);
    scene.fill(Fill::NonZero, Affine::IDENTITY, gradient, None, &scene_rect());
    scene.pop_layer();
}

fn moving_rect(scene: &mut Scene, x: f64) {
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(230, 92, 52, 255),
        None,
        &Rect::new(x, 64.0, x + 26.0, 96.0),
    );
}

fn retained_prefix_scene(moving_x: f64) -> Scene {
    let mut scene = Scene::new();
    plate(&mut scene);
    screen_glow(&mut scene, Color::from_rgba8(84, 176, 228, 220));
    moving_rect(&mut scene, moving_x);
    scene
}

fn blended_suffix_scene(moving_x: f64) -> Scene {
    let mut scene = Scene::new();
    plate(&mut scene);
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(56, 108, 148, 190),
        None,
        &Rect::new(8.0, 8.0, 72.0, 42.0),
    );
    moving_rect(&mut scene, moving_x);
    screen_glow(&mut scene, Color::from_rgba8(82, 190, 128, 220));
    scene
}

fn assert_repeated_frames_match(scenes: &[Scene]) {
    let Some((device, queue)) = headless_device() else {
        skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = render_target(&device, [WIDTH, HEIGHT], "retained blend reuse target");
    let expected = render_target(&device, [WIDTH, HEIGHT], "retained blend reuse expected");
    for (step, scene) in scenes.iter().enumerate() {
        frame
            .render_frame_into(scene, &dst.view, Affine::IDENTITY)
            .expect("retained frame");
        reference
            .render_draws(
                scene.draws(),
                &expected.view,
                Affine::IDENTITY,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: Color::BLACK,
                }),
            )
            .expect("reference frame");
        assert_eq!(
            readback(&device, &queue, &dst),
            readback(&device, &queue, &expected),
            "step {step} pixels must match a fresh direct rasterization"
        );
    }
}

#[test]
fn blended_prefix_reuse_matches_direct_rasterization() {
    let scenes: Vec<_> = (0..4u32)
        .map(|step| retained_prefix_scene(10.0 + f64::from(step) * 22.0))
        .collect();
    assert_repeated_frames_match(&scenes);
}

#[test]
fn blended_suffix_fallback_matches_direct_rasterization() {
    let scenes: Vec<_> = (0..3u32)
        .map(|step| blended_suffix_scene(10.0 + f64::from(step) * 22.0))
        .collect();
    assert_repeated_frames_match(&scenes);
}
