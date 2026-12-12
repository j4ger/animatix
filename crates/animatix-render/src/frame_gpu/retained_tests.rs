use super::*;
use animatix::scene::{Draw, DrawBrush, Scene};
use kurbo::{BezPath, Rect};
use peniko::{BlendMode, Color, Fill, Gradient, Mix};
use std::sync::Arc;

const WIDTH: u32 = 160;
const HEIGHT: u32 = 120;

fn scene_rect() -> Rect {
    Rect::new(0.0, 0.0, f64::from(WIDTH), f64::from(HEIGHT))
}

fn screen() -> BlendMode {
    BlendMode::from(Mix::Screen)
}

fn create_test_device(label: &str) -> Option<(wgpu::Device, wgpu::Queue)> {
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
                label: Some(label),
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

fn plate(scene: &mut Scene, color: Color) {
    scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &scene_rect());
}

fn screen_radial_gradient(scene: &mut Scene, center: (f32, f32), radius: f32, color: Color) {
    scene.push_layer(Fill::NonZero, screen(), 1.0, Affine::IDENTITY, &scene_rect());
    let gradient = Gradient::new_radial(center, radius).with_stops([
        (0.0f32, color),
        (0.45f32, color.with_alpha(0.35)),
        (1.0f32, Color::TRANSPARENT),
    ]);
    scene.fill(Fill::NonZero, Affine::IDENTITY, gradient, None, &scene_rect());
    scene.pop_layer();
}

fn complex_fill(scene: &mut Scene, segments: usize, color: Color) {
    let mut path = BezPath::new();
    path.move_to((4.0, 4.0));
    for index in 1..=segments {
        let x = 4.0 + index as f64 * 3.0;
        let y = if index % 2 == 0 { 18.0 } else { 52.0 };
        path.line_to((x, y));
    }
    path.close_path();
    scene.fill_path(Fill::NonZero, Affine::IDENTITY, color, None, Arc::new(path));
}

fn moving_rect(scene: &mut Scene, x: f64, color: Color) {
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        color,
        None,
        &Rect::new(x, 64.0, x + 26.0, 96.0),
    );
}

fn blended_prefix_scene(inner: Color, moving_x: f64) -> Scene {
    let mut scene = Scene::new();
    plate(&mut scene, Color::from_rgba8(14, 20, 30, 255));
    screen_radial_gradient(&mut scene, (44.0, 32.0), 92.0, inner);
    moving_rect(&mut scene, moving_x, Color::from_rgba8(230, 92, 52, 255));
    scene
}

fn suffix_blend_scene(moving_x: f64) -> Scene {
    let mut scene = Scene::new();
    plate(&mut scene, Color::from_rgba8(14, 20, 30, 255));
    complex_fill(&mut scene, 24, Color::from_rgba8(56, 108, 148, 190));
    moving_rect(&mut scene, moving_x, Color::from_rgba8(230, 92, 52, 255));
    screen_radial_gradient(&mut scene, (92.0, 58.0), 76.0, Color::from_rgba8(82, 190, 128, 220));
    scene
}

fn clamped_prefix_scene(inner: Color, moving_x: f64) -> Scene {
    let mut scene = Scene::new();
    plate(&mut scene, Color::from_rgba8(14, 20, 30, 255));
    complex_fill(&mut scene, 24, Color::from_rgba8(56, 108, 148, 190));
    screen_radial_gradient(&mut scene, (92.0, 58.0), 76.0, inner);
    moving_rect(&mut scene, moving_x, Color::from_rgba8(230, 92, 52, 255));
    scene
}

fn readback_view(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView) -> Vec<u8> {
    let texture = view.texture();
    let (width, height) = (texture.width(), texture.height());
    let unpadded = width * 4;
    let padded = unpadded.next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("retained blend test readback"),
        size: u64::from(padded * height),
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
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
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
        .expect("poll retained blend readback");
    rx.recv().expect("readback callback").expect("map readback");
    let mapped = slice.get_mapped_range().expect("mapped readback");
    let mut pixels = Vec::with_capacity((unpadded * height) as usize);
    for row in 0..height as usize {
        let start = row * padded as usize;
        pixels.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    buffer.unmap();
    pixels
}

#[test]
fn balanced_blended_prefix_is_retained_and_matches_direct_raster() {
    let Some((device, queue)) = create_test_device("retained blended prefix") else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);
    let mut retained_counts = Vec::new();

    for step in 0..4u32 {
        let scene = blended_prefix_scene(
            Color::from_rgba8(84, 176, 228, 220),
            12.0 + f64::from(step) * 18.0,
        );
        frame
            .render_frame_into(&scene, &dst, Affine::IDENTITY)
            .expect("retained blended frame");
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
            .expect("reference blended frame");
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} pixels must match direct rasterization"
        );
        retained_counts.push(frame.retained.cached.as_ref().map(|(count, ..)| *count));
    }

    assert_eq!(retained_counts[0], None, "the first frame only records the prefix");
    assert_eq!(
        retained_counts[1],
        Some(4),
        "the second frame caches the plate and screen-blended gradient group"
    );
    assert_eq!(retained_counts[2], Some(4), "steady-state frames reuse the cache");
    assert_eq!(retained_counts[3], Some(4), "steady-state frames reuse the cache");
}

#[test]
fn suffix_blend_falls_back_to_one_direct_pass() {
    let Some((device, queue)) = create_test_device("retained suffix blend") else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);

    for step in 0..3u32 {
        let scene = suffix_blend_scene(10.0 + f64::from(step) * 22.0);
        frame
            .render_frame_into(&scene, &dst, Affine::IDENTITY)
            .expect("suffix blend frame");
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
            .expect("reference suffix blend frame");
        assert!(
            frame.retained.cached.is_none(),
            "a blended suffix must keep the whole frame on the direct path on step {step}"
        );
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} suffix blend pixels must match direct rasterization"
        );
    }
}

#[test]
fn changing_draw_inside_blended_group_clamps_to_balanced_prefix() {
    let Some((device, queue)) = create_test_device("retained blend clamp") else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let stable = Color::from_rgba8(84, 176, 228, 220);
    let changed = Color::from_rgba8(220, 122, 168, 220);
    let first = clamped_prefix_scene(stable, 10.0);
    let second = clamped_prefix_scene(stable, 32.0);
    let third = clamped_prefix_scene(changed, 54.0);

    let candidate = prefix_candidate_len(first.draws());
    assert_eq!(candidate, 6, "plate, complex fill, push, gradient, pop, moving rect");
    let mut probe = RetainedPrefix::default();
    assert_eq!(probe.common(first.draws(), candidate), 0);
    assert_eq!(probe.common(second.draws(), candidate), 5);
    let common = probe.common(third.draws(), candidate);
    assert_eq!(common, 3, "the changed gradient draw is inside the screen layer");
    assert_eq!(balanced_prefix_len(third.draws(), common), 2);
    assert!(suffix_has_backdrop_blend(&third.draws()[2..]));

    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);
    for (step, scene) in [first, second, third].into_iter().enumerate() {
        frame
            .render_frame_into(&scene, &dst, Affine::IDENTITY)
            .expect("clamped retained frame");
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
            .expect("reference clamped frame");
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} clamped pixels must match direct rasterization"
        );
        let cached = frame.retained.cached.as_ref().map(|(count, ..)| *count);
        let expected_cache = match step {
            0 => None,
            1 => Some(5),
            _ => None,
        };
        assert_eq!(
            cached, expected_cache,
            "step {step} must never cache a prefix that splits the screen layer"
        );
    }
}

#[test]
fn candidate_prefix_breaks_on_unmatched_pop() {
    let path = Arc::new(scene_rect().to_path(0.1));
    let fill = Draw::Fill {
        path: Arc::clone(&path),
        rule: Fill::NonZero,
        transform: Affine::IDENTITY,
        brush: DrawBrush::Solid(Color::WHITE),
        brush_transform: None,
    };
    let pop = Draw::Pop;
    let push = Draw::Push {
        clip: path,
        fill: Fill::NonZero,
        transform: Affine::IDENTITY,
        blend: Some(screen()),
        alpha: 1.0,
    };
    assert_eq!(prefix_candidate_len(&[fill.clone(), pop, fill.clone()]), 1);
    assert_eq!(prefix_candidate_len(&[fill.clone(), push, fill.clone()]), 1);
}
