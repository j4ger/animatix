use super::*;
use animatix::scene::{Draw, DrawBrush, Scene, SpatialLayer, SpatialPatch, SpatialShape};
use kurbo::{BezPath, Rect, Shape, Stroke};
use peniko::{BlendMode, Color, Fill, Gradient, Mix};
use std::sync::Arc;

fn solid_rect_draw(rect: Rect, color: Color) -> Draw {
    Draw::Fill {
        path: Arc::new(rect.to_path(0.1)),
        rule: Fill::NonZero,
        transform: Affine::IDENTITY,
        brush: DrawBrush::Solid(color),
        brush_transform: None,
    }
}

fn complex_path_draw(segments: usize, color: Color) -> Draw {
    let mut path = BezPath::new();
    path.move_to((8.0, 8.0));
    for i in 1..=segments {
        let x = 8.0 + (i as f64) * 4.0;
        let y = if i % 2 == 0 { 12.0 } else { 28.0 };
        path.line_to((x, y));
    }
    path.close_path();
    Draw::Fill {
        path: Arc::new(path),
        rule: Fill::NonZero,
        transform: Affine::IDENTITY,
        brush: DrawBrush::Solid(color),
        brush_transform: None,
    }
}

fn spatial_quad_draw() -> Draw {
    let layer = SpatialLayer {
        bounds: Rect::new(32.0, 16.0, 96.0, 80.0),
        size: [64, 64],
        quality: 1.0,
        inverse_distance: 0.0,
        patches: vec![SpatialPatch {
            corners: [
                [32.0, 16.0, 0.0],
                [96.0, 16.0, 0.0],
                [32.0, 80.0, 0.0],
                [96.0, 80.0, 0.0],
            ],
            color: [1.0, 0.0, 0.0, 1.0],
            shape: SpatialShape::Face,
            section_planes: Vec::new(),
            clip_positions: [
                [32.0, 16.0, 0.0],
                [96.0, 16.0, 0.0],
                [32.0, 80.0, 0.0],
                [96.0, 80.0, 0.0],
            ],
            artwork: None,
            translucent: None,
        }],
    };
    Draw::Spatial {
        layer: Arc::new(layer),
        transform: Affine::IDENTITY,
    }
}

fn readback_view(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView) -> Vec<u8> {
    let texture = view.texture();
    let (width, height) = (texture.width(), texture.height());
    let unpadded = width * 4;
    let padded = unpadded.next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("retained test readback"),
        size: u64::from(padded * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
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
    let mut out = Vec::with_capacity((unpadded * height) as usize);
    for row in 0..height as usize {
        let start = row * padded as usize;
        out.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    buffer.unmap();
    out
}

#[test]
fn draw_eq_uses_arc_ptr_shortcut_for_fill_stroke_and_push() {
    let shared_path = Arc::new(Rect::new(0.0, 0.0, 32.0, 32.0).to_path(0.1));
    let cloned_path = Arc::new((*shared_path).clone());
    let mut prefix = RetainedPrefix::default();

    let fill_a = Draw::Fill {
        path: Arc::clone(&shared_path),
        rule: Fill::NonZero,
        transform: Affine::IDENTITY,
        brush: DrawBrush::Solid(Color::WHITE),
        brush_transform: None,
    };
    let fill_b = Draw::Fill {
        path: Arc::clone(&shared_path),
        rule: Fill::NonZero,
        transform: Affine::IDENTITY,
        brush: DrawBrush::Solid(Color::WHITE),
        brush_transform: None,
    };
    let stroke_a = Draw::Stroke {
        path: Arc::clone(&shared_path),
        style: Stroke::new(2.0).into(),
        transform: Affine::IDENTITY,
        brush: DrawBrush::Solid(Color::BLACK),
        brush_transform: None,
    };
    let stroke_b = Draw::Stroke {
        path: cloned_path,
        style: Stroke::new(2.0).into(),
        transform: Affine::IDENTITY,
        brush: DrawBrush::Solid(Color::BLACK),
        brush_transform: None,
    };
    let push_a = Draw::Push {
        clip: Arc::clone(&shared_path),
        fill: Fill::NonZero,
        transform: Affine::IDENTITY,
        blend: None,
        alpha: 1.0,
    };
    let push_b = Draw::Push {
        clip: Arc::clone(&shared_path),
        fill: Fill::NonZero,
        transform: Affine::IDENTITY,
        blend: None,
        alpha: 1.0,
    };

    assert!(draw_eq(&fill_a, &fill_b));
    assert!(draw_eq(&stroke_a, &stroke_b));
    assert!(draw_eq(&push_a, &push_b));

    let frame0 = [fill_a, stroke_a];
    let frame1 = [fill_b, stroke_b];
    assert_eq!(prefix.common(&frame0, frame0.len()), 0);
    assert_eq!(prefix.common(&frame1, frame1.len()), 2);
}

#[test]
fn plain_2d_animated_scene_skips_retained_prefix_allocation() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained plain 2d"))
    else {
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, 128, 96);
    let expected = target(&device, 128, 96);

    for step in 0..4u32 {
        let moving_x = 10.0 + f64::from(step) * 16.0;
        let mut scene = Scene::new();
        scene.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(20, 30, 45, 255),
            None,
            Rect::new(0.0, 0.0, 128.0, 96.0),
        );
        scene.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(40, 60, 80, 255),
            None,
            Rect::new(8.0, 8.0, 48.0, 40.0),
        );
        scene.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(240, 120, 40, 255),
            None,
            Rect::new(moving_x, 30.0, moving_x + 24.0, 54.0),
        );
        frame.render_frame_into(&scene, &dst, Affine::IDENTITY).unwrap();
        assert!(
            frame.retained.cached.is_none(),
            "plain 2D animation must not allocate retained.cached on step {step}"
        );
        assert!(
            frame.retained.previous.is_empty(),
            "plain 2D animation must not retain prefix draws on step {step}"
        );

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
            .unwrap();
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} pixels must match direct rasterization"
        );
    }
}

#[test]
fn spatial_and_complex_prefixes_retain_while_clearing_if_only_bg_matches() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained complex"))
    else {
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, 128, 96);
    let expected = target(&device, 128, 96);
    let bg = solid_rect_draw(Rect::new(0.0, 0.0, 128.0, 96.0), Color::from_rgba8(16, 24, 36, 255));

    // Spatial draw qualifies even with a single solid background rect.
    let spatial_draws = [bg.clone(), spatial_quad_draw()];
    let mut encoder = device.create_command_encoder(&Default::default());
    frame
        .encode_plain(
            &spatial_draws,
            SceneFlags::from_draws(&spatial_draws),
            &dst,
            Affine::IDENTITY,
            Color::BLACK,
            &mut encoder,
            None,
        )
        .unwrap();
    queue.submit([encoder.finish()]);
    assert!(frame.retained.cached.is_some(), "spatial route must retain prefix");

    // Switching back to a plain 2D frame with only a solid background drops the spatial cache.
    let plain_draws = [
        bg.clone(),
        solid_rect_draw(Rect::new(10.0, 10.0, 30.0, 30.0), Color::WHITE),
    ];
    let mut encoder = device.create_command_encoder(&Default::default());
    frame
        .encode_plain(
            &plain_draws,
            SceneFlags::from_draws(&plain_draws),
            &dst,
            Affine::IDENTITY,
            Color::BLACK,
            &mut encoder,
            None,
        )
        .unwrap();
    queue.submit([encoder.finish()]);
    assert!(
        frame.retained.cached.is_none(),
        "plain 2D scene must release prior spatial retained cache"
    );

    // Nontrivial vector prefix qualifies once repeated, then clears when invalidated to bg only.
    let mut frame = FrameGpu::new(&device, &queue);
    let complex = complex_path_draw(24, Color::from_rgba8(60, 180, 220, 255));
    for step in 0..3u32 {
        let x = 20.0 + f64::from(step) * 20.0;
        let moving = solid_rect_draw(
            Rect::new(x, 48.0, x + 20.0, 68.0),
            Color::from_rgba8(230, 80, 60, 255),
        );
        let draws = [bg.clone(), complex.clone(), moving];
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                &dst,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .unwrap();
        queue.submit([encoder.finish()]);
        assert_eq!(frame.retained.cached.is_some(), step >= 1, "complex prefix on step {step}");

        reference
            .render_draws(
                &draws,
                &expected,
                Affine::IDENTITY,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: Color::BLACK,
                }),
            )
            .unwrap();
        assert_eq!(readback_view(&device, &queue, &dst), readback_view(&device, &queue, &expected),);
    }

    // Changing the complex draw leaves only the single solid background matching -> cache drops.
    let changed = complex_path_draw(24, Color::from_rgba8(90, 200, 120, 255));
    let moving =
        solid_rect_draw(Rect::new(70.0, 48.0, 90.0, 68.0), Color::from_rgba8(230, 80, 60, 255));
    let draws = [bg, changed, moving];
    let mut encoder = device.create_command_encoder(&Default::default());
    frame
        .encode_plain(
            &draws,
            SceneFlags::from_draws(&draws),
            &dst,
            Affine::IDENTITY,
            Color::BLACK,
            &mut encoder,
            None,
        )
        .unwrap();
    queue.submit([encoder.finish()]);
    assert!(
        frame.retained.cached.is_none(),
        "single solid bg match must drop retained cache"
    );
}

const WIDTH: u32 = 160;
const HEIGHT: u32 = 120;

fn scene_rect() -> Rect {
    Rect::new(0.0, 0.0, f64::from(WIDTH), f64::from(HEIGHT))
}

fn screen() -> BlendMode {
    BlendMode::from(Mix::Screen)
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

#[test]
fn balanced_blended_prefix_is_retained_and_matches_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained blended prefix"))
    else {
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
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained suffix blend"))
    else {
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
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained blend clamp"))
    else {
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
