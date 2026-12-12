//! Repeated-frame parity for retained vector prefixes with blend layers.

use animatix::scene::Scene;
use animatix_render::frame_gpu::FrameGpu;
use animatix_render::raster_gpu::RasterGpu;
use animatix_render::testing::skip_if_no_gpu;
use kurbo::{Affine, Rect};
use peniko::{BlendMode, Color, Fill, Gradient, Mix};
use vello_gpu::{ClearSettings, TargetInit};
use wgpu::{Texture, TextureUsages, TextureView};

const WIDTH: u32 = 160;
const HEIGHT: u32 = 120;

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
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("retained blend reuse test device"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                memory_hints: Default::default(),
                ..Default::default()
            })
            .await
            .ok()?;
        Some((device, queue))
    })
}

fn target(device: &wgpu::Device) -> (Texture, TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("retained blend reuse target"),
        size: wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: TextureUsages::RENDER_ATTACHMENT
            | TextureUsages::TEXTURE_BINDING
            | TextureUsages::COPY_SRC
            | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn screen() -> BlendMode {
    BlendMode::from(Mix::Screen)
}

fn scene_rect() -> Rect {
    Rect::new(0.0, 0.0, f64::from(WIDTH), f64::from(HEIGHT))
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

fn readback(device: &wgpu::Device, queue: &wgpu::Queue, texture: &Texture) -> Vec<u8> {
    let unpadded = WIDTH * 4;
    let padded = unpadded.next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("retained blend reuse readback"),
        size: u64::from(padded * HEIGHT),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(HEIGHT),
            },
        },
        wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("poll retained blend reuse readback");
    rx.recv().expect("readback callback").expect("map readback");
    let mapped = slice.get_mapped_range().expect("mapped readback");
    let mut pixels = Vec::with_capacity((unpadded * HEIGHT) as usize);
    for row in 0..HEIGHT as usize {
        let start = row * padded as usize;
        pixels.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    buffer.unmap();
    pixels
}

fn assert_repeated_frames_match(scenes: &[Scene]) {
    let Some((device, queue)) = headless_device() else {
        skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let (dst_texture, dst) = target(&device);
    let (expected_texture, expected) = target(&device);
    for (step, scene) in scenes.iter().enumerate() {
        frame.render_frame_into(scene, &dst, Affine::IDENTITY).expect("retained frame");
        reference
            .render_draws(
                scene.draws(),
                &expected,
                Affine::IDENTITY,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: Color::BLACK,
                }),
            )
            .expect("reference frame");
        assert_eq!(
            readback(&device, &queue, &dst_texture),
            readback(&device, &queue, &expected_texture),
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
