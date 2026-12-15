use super::*;
use animatix::scene::{
    Draw, DrawBrush, Glyph, GlyphRun, Scene, SpatialLayer, SpatialPatch, SpatialShape,
};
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
            None,
            None,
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
            None,
            None,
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
                None,
                None,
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
            None,
            None,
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
        retained_counts.push(frame.retained.cached.as_ref().map(|cache| cache.len));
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
        let cached = frame.retained.cached.as_ref().map(|cache| cache.len);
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

fn hud_overlay_draws(accent: Color) -> Vec<Draw> {
    let clip = Arc::new(Rect::new(4.0, 4.0, 156.0, 116.0).to_path(0.1));
    let mut draws = Vec::with_capacity(11);
    draws.push(Draw::Push {
        clip,
        fill: Fill::NonZero,
        transform: Affine::IDENTITY,
        blend: None,
        alpha: 1.0,
    });
    draws.push(complex_path_draw(24, accent));
    for i in 0..8 {
        let x = 10.0 + f64::from(i) * 16.0;
        draws.push(solid_rect_draw(
            Rect::new(x, 96.0, x + 12.0, 108.0),
            Color::from_rgba8(220, 230, 240, 255),
        ));
    }
    draws.push(Draw::Pop);
    draws
}

#[test]
fn suffix_candidate_handles_balanced_unbalanced_and_backdrop_blend() {
    let path = Arc::new(scene_rect().to_path(0.1));
    let fill = solid_rect_draw(Rect::new(0.0, 0.0, 16.0, 16.0), Color::WHITE);
    let push_plain = Draw::Push {
        clip: Arc::clone(&path),
        fill: Fill::NonZero,
        transform: Affine::IDENTITY,
        blend: None,
        alpha: 1.0,
    };
    let push_screen = Draw::Push {
        clip: Arc::clone(&path),
        fill: Fill::NonZero,
        transform: Affine::IDENTITY,
        blend: Some(screen()),
        alpha: 1.0,
    };
    let pop = Draw::Pop;

    // Balanced plain Push/Pop group is included in suffix candidate.
    let balanced = [
        spatial_quad_draw(),
        push_plain.clone(),
        fill.clone(),
        pop.clone(),
    ];
    assert_eq!(suffix_candidate_len(&balanced, 1), 3);
    assert!(has_balanced_layer_stack(&balanced[..1]));

    // Backdrop-dependent blend mode stops the suffix scan before the group.
    let blended_end = [
        spatial_quad_draw(),
        push_screen.clone(),
        fill.clone(),
        pop.clone(),
    ];
    assert_eq!(suffix_candidate_len(&blended_end, 1), 0);

    // Plain draws after a backdrop-blended group are still eligible.
    let after_blend = [
        spatial_quad_draw(),
        push_screen,
        fill.clone(),
        pop.clone(),
        fill.clone(),
        fill.clone(),
    ];
    assert_eq!(suffix_candidate_len(&after_blend, 1), 2);
    assert!(has_balanced_layer_stack(&after_blend[..4]));

    // Unclosed outer Push before the suffix fails the prefix stack balance check.
    let unclosed_outer = [
        push_plain.clone(),
        spatial_quad_draw(),
        fill.clone(),
        fill.clone(),
    ];
    assert_eq!(suffix_candidate_len(&unclosed_outer, 1), 2);
    assert!(!has_balanced_layer_stack(&unclosed_outer[..2]));

    // Unmatched Pop inside the candidate stops before the Pop.
    let unmatched_pop = [spatial_quad_draw(), pop, fill.clone()];
    assert_eq!(suffix_candidate_len(&unmatched_pop, 1), 1);
    assert!(!has_balanced_layer_stack(&unmatched_pop[..2]));

    // Changing a draw inside a balanced Push/Pop group clamps common suffix to 0.
    let mut suffix = RetainedSuffix::default();
    let other_fill = solid_rect_draw(Rect::new(2.0, 2.0, 18.0, 18.0), Color::BLACK);
    let group_a = [push_plain.clone(), fill.clone(), fill.clone(), Draw::Pop];
    let group_b = [push_plain, other_fill, fill, Draw::Pop];
    assert_eq!(suffix.common(&group_a), 0);
    let raw_common = suffix.common(&group_b);
    assert_eq!(raw_common, 2, "only the trailing fill and pop matched");
    assert_eq!(
        balanced_suffix_len(&group_b, raw_common),
        0,
        "clamped suffix must not split a Push/Pop group"
    );
}

#[test]
fn suffix_candidate_respects_draw_and_element_budgets() {
    let fill = solid_rect_draw(Rect::new(0.0, 0.0, 8.0, 8.0), Color::WHITE);
    let mut many = vec![spatial_quad_draw()];
    many.extend(std::iter::repeat_n(fill, MAX_RETAINED_DRAWS + 16));
    assert_eq!(suffix_candidate_len(&many, 1), MAX_RETAINED_DRAWS);

    let huge = complex_path_draw(MAX_RETAINED_ELEMENTS + 10, Color::WHITE);
    let over_budget = [
        spatial_quad_draw(),
        huge,
        solid_rect_draw(Rect::new(0.0, 0.0, 8.0, 8.0), Color::WHITE),
    ];
    assert_eq!(suffix_candidate_len(&over_budget, 1), 1);
}

#[test]
fn retained_suffix_caches_balanced_push_pop_overlay_after_spatial_and_matches_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained suffix spatial"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(18, 26, 40, 255));
    let hud = hud_overlay_draws(Color::from_rgba8(72, 196, 232, 255));

    for step in 0..3u32 {
        let mut draws = Vec::with_capacity(2 + hud.len());
        draws.push(bg.clone());
        draws.push(spatial_quad_draw());
        draws.extend(hud.iter().cloned());

        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                None,
                None,
                &dst,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .expect("retained suffix spatial frame");
        queue.submit([encoder.finish()]);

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
            .expect("reference spatial frame");

        assert_eq!(
            frame.suffix.cached.as_ref().map(|cache| cache.len),
            if step == 0 { None } else { Some(hud.len()) },
            "spatial foreground suffix cache state on step {step}"
        );
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} spatial suffix pixels must match direct rasterization"
        );
    }
}

#[test]
fn retained_suffix_caches_static_hud_after_animated_2d_middle_and_matches_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained suffix 2d"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(16, 22, 34, 255));
    let hud = hud_overlay_draws(Color::from_rgba8(90, 210, 160, 255));

    for step in 0..4u32 {
        let x = 12.0 + f64::from(step) * 20.0;
        let moving = solid_rect_draw(
            Rect::new(x, 56.0, x + 28.0, 84.0),
            Color::from_rgba8(235, 96, 56, 255),
        );
        let mut draws = Vec::with_capacity(2 + hud.len());
        draws.push(bg.clone());
        draws.push(moving);
        draws.extend(hud.iter().cloned());

        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                None,
                None,
                &dst,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .expect("retained suffix 2d frame");
        queue.submit([encoder.finish()]);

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
            .expect("reference 2d frame");

        assert_eq!(
            frame.suffix.cached.as_ref().map(|cache| cache.len),
            if step == 0 { None } else { Some(hud.len()) },
            "2d animated middle suffix cache state on step {step}"
        );
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} 2d suffix pixels must match direct rasterization"
        );
    }
}

#[test]
fn retained_suffix_invalidates_on_change_and_handles_resize() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained suffix resize"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(14, 20, 30, 255));
    let hud_a = hud_overlay_draws(Color::from_rgba8(72, 196, 232, 255));
    let hud_b = hud_overlay_draws(Color::from_rgba8(232, 140, 72, 255));

    let dst_small = target(&device, WIDTH, HEIGHT);
    let exp_small = target(&device, WIDTH, HEIGHT);
    let dst_large = target(&device, 192, 144);
    let exp_large = target(&device, 192, 144);

    // Step 0 & 1: warm up cache at 160x120.
    for step in 0..2u32 {
        let mut draws = vec![
            bg.clone(),
            solid_rect_draw(
                Rect::new(10.0 + f64::from(step) * 18.0, 58.0, 36.0 + f64::from(step) * 18.0, 82.0),
                Color::from_rgba8(230, 80, 60, 255),
            ),
        ];
        draws.extend(hud_a.iter().cloned());
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                None,
                None,
                &dst_small,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .expect("warmup frame");
        queue.submit([encoder.finish()]);
        reference
            .render_draws(
                &draws,
                &exp_small,
                Affine::IDENTITY,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: Color::BLACK,
                }),
            )
            .expect("reference warmup");
        assert_eq!(
            readback_view(&device, &queue, &dst_small),
            readback_view(&device, &queue, &exp_small)
        );
    }
    assert_eq!(
        frame.suffix.cached.as_ref().map(|c| (c.len, c.extent)),
        Some((hud_a.len(), (WIDTH, HEIGHT)))
    );

    // Step 2: resize to 192x144 with stable suffix -> cache re-rasterizes at new extent.
    let mut draws = vec![
        bg.clone(),
        solid_rect_draw(Rect::new(50.0, 58.0, 76.0, 82.0), Color::from_rgba8(230, 80, 60, 255)),
    ];
    draws.extend(hud_a.iter().cloned());
    let mut encoder = device.create_command_encoder(&Default::default());
    frame
        .encode_plain(
            &draws,
            SceneFlags::from_draws(&draws),
            None,
            None,
            &dst_large,
            Affine::scale(1.2),
            Color::BLACK,
            &mut encoder,
            None,
        )
        .expect("resized frame");
    queue.submit([encoder.finish()]);
    reference
        .render_draws(
            &draws,
            &exp_large,
            Affine::scale(1.2),
            None,
            TargetInit::Clear(ClearSettings::Viewport {
                color: Color::BLACK,
            }),
        )
        .expect("reference resized");
    assert_eq!(
        frame.suffix.cached.as_ref().map(|c| (c.len, c.extent)),
        Some((hud_a.len(), (192, 144)))
    );
    assert_eq!(
        readback_view(&device, &queue, &dst_large),
        readback_view(&device, &queue, &exp_large),
        "resized suffix pixels must match direct rasterization"
    );

    // Step 3: mutate the suffix inside the Push/Pop group -> invalidates cache immediately.
    let mut changed_draws = vec![
        bg,
        solid_rect_draw(Rect::new(68.0, 58.0, 94.0, 82.0), Color::from_rgba8(230, 80, 60, 255)),
    ];
    changed_draws.extend(hud_b.iter().cloned());
    let mut encoder = device.create_command_encoder(&Default::default());
    frame
        .encode_plain(
            &changed_draws,
            SceneFlags::from_draws(&changed_draws),
            None,
            None,
            &dst_large,
            Affine::scale(1.2),
            Color::BLACK,
            &mut encoder,
            None,
        )
        .expect("mutated suffix frame");
    queue.submit([encoder.finish()]);
    reference
        .render_draws(
            &changed_draws,
            &exp_large,
            Affine::scale(1.2),
            None,
            TargetInit::Clear(ClearSettings::Viewport {
                color: Color::BLACK,
            }),
        )
        .expect("reference mutated");
    assert!(
        frame.suffix.cached.is_none(),
        "mutating a draw inside the suffix group must invalidate the cache"
    );
    assert_eq!(
        readback_view(&device, &queue, &dst_large),
        readback_view(&device, &queue, &exp_large),
        "mutated suffix pixels must match direct rasterization"
    );
}

#[test]
fn plain_2d_scene_with_trivial_suffix_skips_suffix_allocation() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained suffix trivial"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(20, 30, 45, 255));
    let badge_a = solid_rect_draw(Rect::new(8.0, 8.0, 28.0, 20.0), Color::WHITE);
    let badge_b = solid_rect_draw(Rect::new(32.0, 8.0, 52.0, 20.0), Color::WHITE);

    for step in 0..3u32 {
        let x = 16.0 + f64::from(step) * 20.0;
        let moving = solid_rect_draw(
            Rect::new(x, 48.0, x + 24.0, 72.0),
            Color::from_rgba8(240, 120, 40, 255),
        );
        let draws = [bg.clone(), moving, badge_a.clone(), badge_b.clone()];
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                None,
                None,
                &dst,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .expect("trivial suffix frame");
        queue.submit([encoder.finish()]);

        assert!(
            frame.suffix.cached.is_none(),
            "trivial 2D suffix must not allocate a retained texture on step {step}"
        );
        assert!(
            frame.suffix.previous.is_empty(),
            "trivial 2D suffix must not retain previous draws on step {step}"
        );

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
            .expect("reference trivial suffix");
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} trivial suffix pixels must match direct rasterization"
        );
    }
}

#[test]
fn suffix_inside_outer_clip_around_spatial_skips_caching_and_matches_direct_raster() {
    let Some((device, queue)) = pollster::block_on(crate::test_support::create_headless_device(
        "retained suffix outer clip",
    )) else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(18, 26, 40, 255));
    let clip = Arc::new(Rect::new(20.0, 12.0, 120.0, 108.0).to_path(0.1));
    let hud = hud_overlay_draws(Color::from_rgba8(72, 196, 232, 255));

    for step in 0..3u32 {
        let mut draws = vec![
            bg.clone(),
            Draw::Push {
                clip: Arc::clone(&clip),
                fill: Fill::NonZero,
                transform: Affine::IDENTITY,
                blend: None,
                alpha: 1.0,
            },
            spatial_quad_draw(),
        ];
        draws.extend(hud.iter().cloned());
        draws.push(Draw::Pop);
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                None,
                None,
                &dst,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .expect("outer clip frame");
        queue.submit([encoder.finish()]);

        assert!(
            frame.suffix.cached.is_none(),
            "suffix enclosed by an outer Push across Spatial must not be cached on step {step}"
        );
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
            .expect("reference outer clip");
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} outer clip pixels must match direct rasterization"
        );
    }
}

fn build_hinted_test_scene(
    prefix_color: Color,
    middle_x: f64,
    suffix_color: Color,
    prefix_hint: Option<StaticSpanHint>,
    suffix_hint: Option<StaticSpanHint>,
) -> Scene {
    let mut scene = Scene::new();
    // Wide opaque background + nontrivial static prefix (10 draws total).
    scene.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(18, 22, 34, 255),
        None,
        Rect::new(0.0, 0.0, 160.0, 120.0),
    );
    for i in 0..9u32 {
        let mut path = BezPath::new();
        let ox = 6.0 + f64::from(i) * 14.0;
        path.move_to((ox, 8.0));
        for s in 1..=6 {
            let x = ox + f64::from(s) * 2.0;
            let y = if s % 2 == 0 { 12.0 } else { 26.0 };
            path.line_to((x, y));
        }
        path.close_path();
        scene.fill_path(Fill::NonZero, Affine::IDENTITY, prefix_color, None, Arc::new(path));
    }
    // Animated middle draw.
    scene.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(240, 110, 40, 255),
        None,
        Rect::new(middle_x, 42.0, middle_x + 28.0, 74.0),
    );
    // Nontrivial static suffix HUD (10 draws total).
    for i in 0..10u32 {
        let x0 = 12.0 + f64::from(i) * 13.0;
        scene.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            suffix_color,
            None,
            Rect::new(x0, 92.0, x0 + 9.0, 112.0),
        );
    }
    scene.set_static_prefix(prefix_hint);
    scene.set_static_suffix(suffix_hint);
    scene
}

#[test]
fn hinted_prefix_and_suffix_warm_up_on_frame_0_and_hit_in_o1_without_previous() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained hint warmup"))
    else {
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, 160, 120);
    let expected = target(&device, 160, 120);

    let prefix_hint = StaticSpanHint {
        len: 10,
        signature: 0xAAAA_0001,
    };
    let suffix_hint = StaticSpanHint {
        len: 10,
        signature: 0xBBBB_0001,
    };

    for step in 0..4u32 {
        let scene = build_hinted_test_scene(
            Color::from_rgba8(60, 110, 190, 255),
            10.0 + f64::from(step) * 24.0,
            Color::from_rgba8(220, 230, 245, 220),
            Some(prefix_hint),
            Some(suffix_hint),
        );
        frame.render_frame_into(&scene, &dst, Affine::IDENTITY).unwrap();

        // Both prefix and suffix warm up immediately on frame 0 and never populate `previous`.
        let cached_prefix =
            frame.retained.cached.as_ref().expect("hinted prefix must warm up on frame 0");
        assert_eq!(cached_prefix.len, 10);
        assert_eq!(cached_prefix.hint, Some(prefix_hint));
        assert!(
            frame.retained.previous.is_empty(),
            "hinted prefix O(1) path must not clone draws into previous on step {step}"
        );

        let cached_suffix =
            frame.suffix.cached.as_ref().expect("hinted suffix must warm up on frame 0");
        assert_eq!(cached_suffix.len, 10);
        assert_eq!(cached_suffix.hint, Some(suffix_hint));
        assert!(
            frame.suffix.previous.is_empty(),
            "hinted suffix O(1) path must not clone draws into previous on step {step}"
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
            "hinted step {step} must match direct rasterization pixel-for-pixel"
        );
    }
}

#[test]
fn hinted_prefix_and_suffix_invalidate_on_signature_change_and_match_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained hint invalidate"))
    else {
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, 160, 120);
    let expected = target(&device, 160, 120);

    let prefix_v1 = StaticSpanHint {
        len: 10,
        signature: 0x1111_0001,
    };
    let suffix_v1 = StaticSpanHint {
        len: 10,
        signature: 0x2222_0001,
    };
    let scene_v1 = build_hinted_test_scene(
        Color::from_rgba8(60, 110, 190, 255),
        20.0,
        Color::from_rgba8(220, 230, 245, 220),
        Some(prefix_v1),
        Some(suffix_v1),
    );
    frame.render_frame_into(&scene_v1, &dst, Affine::IDENTITY).unwrap();
    assert_eq!(frame.retained.cached.as_ref().unwrap().hint, Some(prefix_v1));
    assert_eq!(frame.suffix.cached.as_ref().unwrap().hint, Some(suffix_v1));

    // Edit prefix and suffix colors with updated signatures; cache must invalidate immediately.
    let prefix_v2 = StaticSpanHint {
        len: 10,
        signature: 0x1111_0002,
    };
    let suffix_v2 = StaticSpanHint {
        len: 10,
        signature: 0x2222_0002,
    };
    let scene_v2 = build_hinted_test_scene(
        Color::from_rgba8(40, 190, 90, 255),
        60.0,
        Color::from_rgba8(250, 210, 60, 230),
        Some(prefix_v2),
        Some(suffix_v2),
    );
    frame.render_frame_into(&scene_v2, &dst, Affine::IDENTITY).unwrap();
    assert_eq!(frame.retained.cached.as_ref().unwrap().hint, Some(prefix_v2));
    assert_eq!(frame.suffix.cached.as_ref().unwrap().hint, Some(suffix_v2));

    reference
        .render_draws(
            scene_v2.draws(),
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
        "invalidated hinted frame must match direct rasterization pixel-for-pixel"
    );
}

#[test]
fn benchmark_retained_hint_vs_draw_eq_matching_and_warmup() {
    use std::hint::black_box;
    use std::time::Instant;

    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained hint bench"))
    else {
        return;
    };

    // Realistic scene: 120-draw static prefix + 4-draw animated middle + 80-draw static suffix.
    let make_scene = |step: u32, with_hints: bool| -> Scene {
        let mut scene = Scene::new();
        scene.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(16, 20, 30, 255),
            None,
            Rect::new(0.0, 0.0, 320.0, 180.0),
        );
        for i in 0..119u32 {
            let x = f64::from((i % 20) * 15 + 4);
            let y = f64::from((i / 20) * 14 + 4);
            let mut path = BezPath::new();
            path.move_to((x, y));
            path.line_to((x + 10.0, y + 2.0));
            path.line_to((x + 8.0, y + 10.0));
            path.line_to((x + 1.0, y + 9.0));
            path.close_path();
            scene.fill_path(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(50, 90, 160, 255),
                None,
                Arc::new(path),
            );
        }
        for m in 0..4u32 {
            let mx = 20.0 + f64::from((step * 7 + m * 35) % 240);
            scene.fill_rect(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(240, 120, 40, 255),
                None,
                Rect::new(mx, 90.0, mx + 24.0, 114.0),
            );
        }
        for i in 0..80u32 {
            let x = f64::from((i % 20) * 15 + 4);
            let y = 124.0 + f64::from((i / 20) * 12);
            let mut path = BezPath::new();
            path.move_to((x, y));
            path.line_to((x + 11.0, y));
            path.line_to((x + 11.0, y + 8.0));
            path.line_to((x, y + 8.0));
            path.close_path();
            scene.fill_path(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(210, 220, 235, 200),
                None,
                Arc::new(path),
            );
        }
        if with_hints {
            scene.set_static_prefix(Some(StaticSpanHint {
                len: 120,
                signature: 0xDEAD_BEEF_0001,
            }));
            scene.set_static_suffix(Some(StaticSpanHint {
                len: 80,
                signature: 0xDEAD_BEEF_0002,
            }));
        }
        scene
    };

    // 1. Verify cold-frame warm-up frames (unhinted = 2 frames, hinted = 1 frame).
    let dst = target(&device, 320, 180);
    let mut unhinted_gpu = FrameGpu::new(&device, &queue);
    let mut unhinted_warmup_frames = 0u32;
    for step in 0..4u32 {
        let scene = make_scene(step, false);
        unhinted_gpu.render_frame_into(&scene, &dst, Affine::IDENTITY).unwrap();
        if unhinted_warmup_frames == 0
            && unhinted_gpu.retained.cached.is_some()
            && unhinted_gpu.suffix.cached.is_some()
        {
            unhinted_warmup_frames = step + 1;
        }
    }
    let mut hinted_gpu = FrameGpu::new(&device, &queue);
    let mut hinted_warmup_frames = 0u32;
    for step in 0..4u32 {
        let scene = make_scene(step, true);
        hinted_gpu.render_frame_into(&scene, &dst, Affine::IDENTITY).unwrap();
        if hinted_warmup_frames == 0
            && hinted_gpu.retained.cached.is_some()
            && hinted_gpu.suffix.cached.is_some()
        {
            hinted_warmup_frames = step + 1;
        }
    }
    assert_eq!(unhinted_warmup_frames, 2, "unhinted fallback warms up on frame 1 (2 frames)");
    assert_eq!(hinted_warmup_frames, 1, "hinted path warms up immediately on frame 0 (1 frame)");

    // 2. Measure pure per-frame CPU matching/cloning cost (O(N) draw_eq vs O(1) hint hit).
    // Simulate realistic per-frame re-evaluated scenes (distinct Arc<BezPath> allocations as in
    // uncached scenes, plus shared Arcs) over 1000 steady-state frames.
    let iters = 1000u32;
    let scenes_unhinted: Vec<Scene> = (0..16).map(|s| make_scene(s, false)).collect();
    let scenes_hinted: Vec<Scene> = (0..16).map(|s| make_scene(s, true)).collect();

    // Warm up RetainedPrefix + RetainedSuffix previous buffers for unhinted matching.
    let mut prefix_matcher = RetainedPrefix::default();
    let mut suffix_matcher = RetainedSuffix::default();
    let warm_draws = scenes_unhinted[0].draws();
    let _ = prefix_matcher.common(warm_draws, prefix_candidate_len(warm_draws));
    let _ = suffix_matcher
        .common(&warm_draws[warm_draws.len() - suffix_candidate_len(warm_draws, 1)..]);

    let t0 = Instant::now();
    let mut acc_unhinted = 0usize;
    for i in 0..iters {
        let draws = black_box(scenes_unhinted[(i as usize) % scenes_unhinted.len()].draws());
        let cand_p = prefix_candidate_len(draws);
        let common_p = if prefix_has_nontrivial_work(&draws[..cand_p]) {
            balanced_prefix_len(draws, prefix_matcher.common(draws, cand_p))
        } else {
            0
        };
        let cand_s = suffix_candidate_len(draws, common_p.max(1));
        let start_s = draws.len() - cand_s;
        let common_s = if suffix_has_nontrivial_work(&draws[start_s..]) {
            balanced_suffix_len(&draws[start_s..], suffix_matcher.common(&draws[start_s..]))
        } else {
            0
        };
        let balanced = has_balanced_layer_stack(&draws[..draws.len() - common_s]);
        acc_unhinted = acc_unhinted.wrapping_add(common_p + common_s + usize::from(balanced));
    }
    let unhinted_elapsed = t0.elapsed();

    let t1 = Instant::now();
    let mut acc_hinted = 0usize;
    for i in 0..iters {
        let scene = black_box(&scenes_hinted[(i as usize) % scenes_hinted.len()]);
        let draws = scene.draws();
        let flags = scene.flags();
        let p = hinted_gpu.try_hinted_prefix(
            draws,
            flags,
            scene.static_prefix(),
            false,
            Affine::IDENTITY,
            Color::BLACK,
            (320, 180),
        );
        let p_len = p.as_ref().map_or(0, |plan| plan.count);
        let s_hint = scene.static_suffix();
        let s_hit = hinted_gpu.suffix.cached.as_ref().is_some_and(|cache| {
            cache.hint == s_hint
                && cache.raster == Affine::IDENTITY
                && cache.extent == (320, 180)
                && cache.len <= draws.len().saturating_sub(p_len.max(1))
                && has_balanced_layer_stack(&draws[p_len..draws.len() - cache.len])
        });
        acc_hinted = acc_hinted.wrapping_add(p_len + usize::from(s_hit));
    }
    let hinted_elapsed = t1.elapsed();
    black_box((acc_unhinted, acc_hinted));

    let unhinted_us = unhinted_elapsed.as_secs_f64() * 1e6 / f64::from(iters);
    let hinted_us = hinted_elapsed.as_secs_f64() * 1e6 / f64::from(iters);
    let speedup = unhinted_us / hinted_us.max(1e-9);
    println!(
        "[BENCH retained hints (120 prefix + 4 dynamic + 80 suffix, {iters} iters)]          warmup_frames: unhinted={unhinted_warmup_frames} vs hinted={hinted_warmup_frames} |          matching+clone CPU/frame: unhinted={unhinted_us:.2}us vs hinted={hinted_us:.3}us ({speedup:.1}x faster)"
    );
    assert!(hinted_us < unhinted_us, "O(1) hinted matching must be faster than O(N) draw_eq");
}

fn blurred_card_draws(rect: Rect, shadow: Color, fill: Color) -> Vec<Draw> {
    vec![
        Draw::BlurredRect {
            clip: Arc::new(rect.inflate(18.0, 18.0).to_path(0.1)),
            transform: Affine::IDENTITY,
            rect,
            color: shadow,
            corner: 8.0,
            std_dev: 6.0,
        },
        solid_rect_draw(rect, fill),
    ]
}

#[test]
fn blurred_rect_is_allowlisted_for_retained_prefix_and_suffix_candidates() {
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(14, 20, 32, 255));
    let card = blurred_card_draws(
        Rect::new(16.0, 16.0, 72.0, 56.0),
        Color::from_rgba8(0, 0, 0, 110),
        Color::from_rgba8(32, 44, 66, 255),
    );
    let hud = blurred_card_draws(
        Rect::new(84.0, 64.0, 140.0, 104.0),
        Color::from_rgba8(0, 0, 0, 128),
        Color::from_rgba8(24, 34, 52, 240),
    );

    let mut draws = vec![bg];
    draws.extend(card.iter().cloned());
    draws.push(spatial_quad_draw());
    draws.extend(hud.iter().cloned());

    let prefix_len = prefix_candidate_len(&draws);
    assert_eq!(prefix_len, 1 + card.len());
    assert!(prefix_has_nontrivial_work(&draws[..prefix_len]));

    let suffix_len = suffix_candidate_len(&draws, prefix_len.max(1));
    assert_eq!(suffix_len, hud.len());
    assert!(suffix_has_nontrivial_work(&draws[draws.len() - suffix_len..]));
}

#[test]
fn blurred_rect_prefix_and_suffix_retain_and_match_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained blurred rect"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);

    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(16, 22, 36, 255));
    let card = blurred_card_draws(
        Rect::new(12.0, 14.0, 68.0, 54.0),
        Color::from_rgba8(0, 0, 0, 120),
        Color::from_rgba8(34, 48, 72, 255),
    );
    let hud = blurred_card_draws(
        Rect::new(86.0, 68.0, 148.0, 108.0),
        Color::from_rgba8(0, 0, 0, 130),
        Color::from_rgba8(28, 40, 60, 235),
    );

    for step in 0..3u32 {
        let mut draws = vec![bg.clone()];
        draws.extend(card.iter().cloned());
        draws.push(spatial_quad_draw());
        // Vary a small middle 2D indicator on step 1 to verify suffix cache stays valid.
        if step == 1 {
            draws.push(solid_rect_draw(
                Rect::new(40.0, 30.0, 52.0, 42.0),
                Color::from_rgba8(255, 200, 80, 255),
            ));
        }
        draws.extend(hud.iter().cloned());

        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                None,
                None,
                &dst,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .expect("blurred rect retained frame");
        queue.submit([encoder.finish()]);

        if step >= 1 {
            assert!(
                frame.retained.cached.is_some(),
                "blurred rect prefix should be cached on step {step}"
            );
            assert!(
                frame.suffix.cached.is_some(),
                "blurred rect suffix should be cached on step {step}"
            );
        }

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
            .expect("reference blurred rect frame");
        let got = readback_view(&device, &queue, &dst);
        let want = readback_view(&device, &queue, &expected);
        if step == 0 {
            assert_eq!(got, want, "cold frame must match direct rasterization bit-for-bit");
        } else {
            // Prefix copy is bit-for-bit exact; semi-transparent BlurredRect suffix composited
            // through an 8-bit Rgba8Unorm intermediate can differ by at most 1 LSB (1/255).
            let mut max_diff = 0u8;
            for (i, (g, w)) in
                got.as_chunks::<4>().0.iter().zip(want.as_chunks::<4>().0.iter()).enumerate()
            {
                let d = (0..4).map(|c| g[c].abs_diff(w[c])).max().unwrap();
                max_diff = max_diff.max(d);
                let x = i % WIDTH as usize;
                let y = i / WIDTH as usize;
                if x < 68 && y < 54 {
                    assert_eq!(
                        g, w,
                        "step {step} prefix blurred card pixel ({x}, {y}) must match bit-for-bit"
                    );
                }
            }
            assert!(
                max_diff <= 1,
                "step {step} blurred suffix max channel diff {max_diff} exceeded 1 LSB"
            );
        }
    }
}

fn synthetic_glyph_run(glyph_count: usize, color: Color) -> Arc<GlyphRun> {
    let font = peniko::FontData::new(peniko::Blob::from(vec![0u8; 8]), 0);
    let glyphs = (0..glyph_count)
        .map(|i| Glyph {
            id: (i as u32) + 1,
            x: (i as f32) * 8.0,
            y: 16.0,
        })
        .collect();
    Arc::new(GlyphRun {
        font,
        size: 16.0,
        transform: Affine::IDENTITY,
        glyph_transform: None,
        coords: Vec::new(),
        glyphs,
        hint: false,
        color,
    })
}

#[test]
fn draw_eq_uses_arc_ptr_shortcut_for_glyphs() {
    let shared_run = synthetic_glyph_run(300, Color::WHITE);
    let deep_equal_run = Arc::new((*shared_run).clone());
    let mut mutated_inner = (*shared_run).clone();
    mutated_inner.color = Color::BLACK;
    let mutated_run = Arc::new(mutated_inner);

    let a = Draw::Glyphs(Arc::clone(&shared_run));
    let b = Draw::Glyphs(Arc::clone(&shared_run));
    let c = Draw::Glyphs(deep_equal_run);
    let d = Draw::Glyphs(mutated_run);

    assert!(draw_eq(&a, &b));
    assert!(draw_eq(&a, &c));
    assert!(!draw_eq(&a, &d));

    let mut prefix = RetainedPrefix::default();
    assert_eq!(prefix.common(std::slice::from_ref(&a), 1), 0);
    assert_eq!(prefix.common(std::slice::from_ref(&b), 1), 1);
    assert_eq!(prefix.common(std::slice::from_ref(&d), 1), 0);
}

#[test]
fn static_texture_allowed_and_dynamic_texture_rejected_in_retained_candidates() {
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(20, 30, 45, 255));
    let static_tex_v1 = Draw::Texture {
        id: 7,
        rect: Rect::new(10.0, 10.0, 90.0, 70.0),
        opacity: 1.0,
        transform: Affine::IDENTITY,
        static_revision: Some(1),
    };
    let static_tex_v2 = Draw::Texture {
        id: 7,
        rect: Rect::new(10.0, 10.0, 90.0, 70.0),
        opacity: 1.0,
        transform: Affine::IDENTITY,
        static_revision: Some(2),
    };
    let dynamic_tex = Draw::Texture {
        id: 8,
        rect: Rect::new(10.0, 10.0, 90.0, 70.0),
        opacity: 1.0,
        transform: Affine::IDENTITY,
        static_revision: None,
    };
    let blurred = Draw::BlurredRect {
        clip: Arc::new(Rect::new(0.0, 0.0, 64.0, 64.0).to_path(0.1)),
        transform: Affine::IDENTITY,
        rect: Rect::new(8.0, 8.0, 56.0, 56.0),
        color: Color::from_rgba8(80, 160, 255, 200),
        corner: 8.0,
        std_dev: 4.0,
    };

    assert_eq!(prefix_candidate_len(&[bg.clone(), static_tex_v1.clone(), blurred.clone()]), 3);
    assert_eq!(prefix_candidate_len(&[bg.clone(), dynamic_tex.clone(), blurred.clone()]), 1);

    assert_eq!(
        suffix_candidate_len(&[bg.clone(), static_tex_v1.clone(), blurred.clone()], 1),
        2
    );
    assert_eq!(suffix_candidate_len(&[bg.clone(), dynamic_tex.clone(), blurred.clone()], 1), 1);
    assert_eq!(suffix_candidate_len(&[bg.clone(), blurred.clone(), dynamic_tex.clone()], 1), 0);

    assert!(draw_work_units(&static_tex_v1) > 0);
    assert!(draw_work_units(&blurred) > 0);
    assert_eq!(draw_work_units(&dynamic_tex), 0);

    assert!(prefix_has_nontrivial_work(&[bg.clone(), static_tex_v1.clone()]));
    assert!(prefix_has_nontrivial_work(std::slice::from_ref(&blurred)));
    assert!(!prefix_has_nontrivial_work(std::slice::from_ref(&dynamic_tex)));

    assert!(suffix_has_nontrivial_work(&[bg, static_tex_v1.clone()]));
    assert!(suffix_has_nontrivial_work(std::slice::from_ref(&blurred)));
    assert!(!suffix_has_nontrivial_work(std::slice::from_ref(&dynamic_tex)));

    assert!(draw_eq(&static_tex_v1, &static_tex_v1));
    assert!(!draw_eq(&static_tex_v1, &static_tex_v2));
}

#[test]
fn retained_prefix_and_suffix_with_blurred_rect_match_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained blurred rect"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);

    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(18, 24, 38, 255));
    let prefix_glow = Draw::BlurredRect {
        clip: Arc::new(Rect::new(4.0, 4.0, 92.0, 92.0).to_path(0.1)),
        transform: Affine::IDENTITY,
        rect: Rect::new(16.0, 16.0, 80.0, 80.0),
        color: Color::from_rgba8(64, 150, 240, 200),
        corner: 10.0,
        std_dev: 5.0,
    };
    let suffix_glow = Draw::BlurredRect {
        clip: Arc::new(Rect::new(68.0, 36.0, 152.0, 112.0).to_path(0.1)),
        transform: Affine::IDENTITY,
        rect: Rect::new(80.0, 48.0, 140.0, 100.0),
        color: Color::from_rgba8(240, 120, 80, 180),
        corner: 8.0,
        std_dev: 4.0,
    };

    for step in 0..3u32 {
        let x = 24.0 + f64::from(step) * 18.0;
        let moving = solid_rect_draw(
            Rect::new(x, 36.0, x + 28.0, 76.0),
            Color::from_rgba8(250, 220, 90, 255),
        );
        let draws = [bg.clone(), prefix_glow.clone(), moving, suffix_glow.clone()];
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                None,
                None,
                &dst,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .expect("blurred rect retained frame");
        queue.submit([encoder.finish()]);

        if step >= 1 {
            assert!(
                frame.retained.cached.is_some(),
                "blurred rect prefix should be cached on step {step}"
            );
            assert!(
                frame.suffix.cached.is_some(),
                "blurred rect suffix should be cached on step {step}"
            );
        }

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
            .expect("reference blurred rect");
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} blurred rect retained pixels must match direct rasterization"
        );
    }
}

#[test]
#[ignore = "microbenchmark for Arc<GlyphRun> clone + draw_eq shortcut"]
fn bench_glyph_run_arc_clone_and_draw_eq() {
    use std::hint::black_box;
    use std::time::Instant;

    const ITERATIONS: usize = 10_000;
    const GLYPHS: usize = 300;
    let run = synthetic_glyph_run(GLYPHS, Color::WHITE);
    let draw_arc = Draw::Glyphs(Arc::clone(&run));
    let frame_arc = vec![draw_arc.clone()];

    // Measure Arc<GlyphRun> clone + draw_eq with Arc::ptr_eq fast path
    let t0 = Instant::now();
    let mut arc_matches = 0usize;
    for _ in 0..ITERATIONS {
        let cloned = black_box(&frame_arc).clone();
        if draw_eq(black_box(&frame_arc[0]), black_box(&cloned[0])) {
            arc_matches += 1;
        }
    }
    let arc_elapsed = t0.elapsed();

    // Measure baseline: deep GlyphRun clone + deep PartialEq comparison (old Box<GlyphRun> cost)
    let t1 = Instant::now();
    let mut deep_matches = 0usize;
    for _ in 0..ITERATIONS {
        let deep_cloned = Vec::from([Draw::Glyphs(Arc::new((**black_box(&run)).clone()))]);
        let (Draw::Glyphs(a), Draw::Glyphs(b)) =
            (black_box(&frame_arc[0]), black_box(&deep_cloned[0]))
        else {
            unreachable!()
        };
        if **a == **b {
            deep_matches += 1;
        }
    }
    let deep_elapsed = t1.elapsed();

    assert_eq!(arc_matches, ITERATIONS);
    assert_eq!(deep_matches, ITERATIONS);
    let speedup = deep_elapsed.as_secs_f64() / arc_elapsed.as_secs_f64().max(1e-12);
    eprintln!(
        "GlyphRun({GLYPHS} glyphs) x {ITERATIONS} iterations:
  Arc clone + ptr_eq draw_eq: {:?} ({:.2} ns/iter)
  Deep clone + deep eq (Box baseline): {:?} ({:.2} ns/iter)
  Speedup: {:.1}x",
        arc_elapsed,
        arc_elapsed.as_nanos() as f64 / ITERATIONS as f64,
        deep_elapsed,
        deep_elapsed.as_nanos() as f64 / ITERATIONS as f64,
        speedup,
    );
}
