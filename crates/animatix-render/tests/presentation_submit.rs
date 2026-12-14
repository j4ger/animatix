//! Consecutive Vello rendering and final presentation through one RendererCore.
//!
//! These GPU probes model separate player-owned targets interleaved through
//! the page's shared renderer and compare the merged path against the existing
//! render-then-present path over every pixel.

use animatix::scene::{CompositePlacement, Scene};
use animatix::timeline::SceneDimensions;
use animatix::timeline::effects::{
    EffectChain, EffectId, EffectInstance, EffectParamValue, EffectParams, EffectRegion,
    PendingBackdrop,
};
use animatix_render::core::RendererCore;
use animatix_render::frame_gpu::{FrameGpu, TransitionFrame};
use animatix_render::testing::skip_if_no_gpu;
use animatix_render::transition::TransitionCompositor;
use kurbo::{Affine, Rect};
use peniko::{Color, ImageAlphaType, ImageData as PenikoImageData, ImageFormat, ImageQuality};
use std::sync::Arc;
use wgpu::{AdapterInfo, Texture, TextureFormat, TextureUsages, TextureView};

struct Target {
    texture: Texture,
    view: TextureView,
    size: [u32; 2],
    format: TextureFormat,
}

fn headless_device() -> Option<(wgpu::Device, wgpu::Queue, AdapterInfo)> {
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
        let info = adapter.get_info();
        let limits = wgpu::Limits::default().using_resolution(adapter.limits());
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Animatix merged presentation test device"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                memory_hints: Default::default(),
                ..Default::default()
            })
            .await
            .ok()?;
        Some((device, queue, info))
    })
}

fn target(
    device: &wgpu::Device,
    size: [u32; 2],
    format: TextureFormat,
    usage: TextureUsages,
    label: &str,
) -> Target {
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
        format,
        usage,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Target {
        texture,
        view,
        size,
        format,
    }
}

fn render_target(device: &wgpu::Device, size: [u32; 2], label: &str) -> Target {
    target(
        device,
        size,
        TextureFormat::Rgba8Unorm,
        TextureUsages::RENDER_ATTACHMENT
            | TextureUsages::TEXTURE_BINDING
            | TextureUsages::COPY_SRC
            | TextureUsages::COPY_DST,
        label,
    )
}

fn surface_target(
    device: &wgpu::Device,
    size: [u32; 2],
    format: TextureFormat,
    label: &str,
) -> Target {
    target(
        device,
        size,
        format,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        label,
    )
}

fn solid_scene(size: [u32; 2], color: [u8; 4]) -> Scene {
    let mut scene = Scene::new();
    scene.fill(
        peniko::Fill::NonZero,
        kurbo::Affine::IDENTITY,
        Color::from_rgba8(color[0], color[1], color[2], color[3]),
        None,
        &kurbo::Rect::new(0.0, 0.0, size[0] as f64, size[1] as f64),
    );
    scene
}

fn test_image() -> PenikoImageData {
    let width = 8u32;
    let height = 8u32;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let checker = (x + y) % 2 == 0;
            rgba.extend_from_slice(if checker {
                &[236, 34, 28, 176]
            } else {
                &[24, 176, 224, 224]
            });
        }
    }
    PenikoImageData {
        data: rgba.into(),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    }
}

fn solid_image() -> PenikoImageData {
    let width = 4u32;
    let height = 4u32;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..width * height {
        rgba.extend_from_slice(&[236, 34, 28, 255]);
    }
    PenikoImageData {
        data: rgba.into(),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    }
}

fn image_scene(alpha: f32, size: [u32; 2], image: &PenikoImageData) -> Scene {
    let brush = peniko::ImageBrush::new(image.clone())
        .with_extend(peniko::Extend::Pad)
        .with_quality(ImageQuality::Medium)
        .with_alpha(alpha);
    let mut scene = Scene::new();
    scene.draw_image(
        &brush,
        kurbo::Affine::scale_non_uniform(
            size[0] as f64 / image.width as f64,
            size[1] as f64 / image.height as f64,
        ),
    );
    scene
}

fn mixed_scene(size: [u32; 2], image: &PenikoImageData) -> Scene {
    let mut scene = solid_scene(size, [15, 26, 48, 255]);
    let brush = peniko::ImageBrush::new(image.clone())
        .with_extend(peniko::Extend::Pad)
        .with_quality(ImageQuality::Medium)
        .with_alpha(0.73);
    let image_width = (size[0] as f64 * 0.58).max(1.0);
    let image_height = (size[1] as f64 * 0.72).max(1.0);
    scene.draw_image(
        &brush,
        kurbo::Affine::translate((size[0] as f64 * 0.11, size[1] as f64 * 0.07))
            * kurbo::Affine::scale_non_uniform(
                image_width / image.width as f64,
                image_height / image.height as f64,
            ),
    );
    let overlay = kurbo::Rect::new(
        size[0] as f64 * 0.37,
        size[1] as f64 * 0.31,
        size[0] as f64 * 0.89,
        size[1] as f64 * 0.84,
    );
    scene.fill(
        peniko::Fill::NonZero,
        kurbo::Affine::IDENTITY,
        Color::from_rgba8(244, 116, 28, 139),
        None,
        &overlay,
    );
    scene
}

fn present(
    core: &mut RendererCore,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    raster: &Target,
    scene: &Scene,
    surface: &Target,
) -> Result<(), animatix_core::error::RenderError> {
    core.render_scene_and_present(
        device,
        queue,
        &raster.view,
        raster.size,
        scene,
        &surface.view,
        surface.size,
        surface.format,
    )
}

fn readback(device: &wgpu::Device, queue: &wgpu::Queue, target: &Target) -> Vec<u8> {
    let unpadded_bytes_per_row = target.size[0] * 4;
    let padded_bytes_per_row = unpadded_bytes_per_row.next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("presentation test readback"),
        size: (padded_bytes_per_row * target.size[1]) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("presentation test readback encoder"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target.texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bytes_per_row),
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
    slice.map_async(wgpu::MapMode::Read, move |result| {
        tx.send(result).ok();
    });
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("poll readback");
    rx.recv().expect("readback callback").expect("map readback");
    let mapped = slice.get_mapped_range().expect("mapped readback");
    let mut compact = Vec::with_capacity((target.size[0] * target.size[1] * 4) as usize);
    for row in 0..target.size[1] as usize {
        let start = row * padded_bytes_per_row as usize;
        compact.extend_from_slice(&mapped[start..start + unpadded_bytes_per_row as usize]);
    }
    drop(mapped);
    buffer.unmap();
    compact
}

fn rgba_pixel(bytes: &[u8], target: &Target, x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * target.size[0] + x) * 4) as usize;
    let raw = [
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ];
    if target.format == TextureFormat::Bgra8Unorm {
        [raw[2], raw[1], raw[0], raw[3]]
    } else {
        raw
    }
}

fn assert_color(actual: [u8; 4], expected: [u8; 4], label: &str) {
    for channel in 0..4 {
        assert!(
            actual[channel].abs_diff(expected[channel]) <= 4,
            "{label}: expected {expected:?}, got {actual:?}"
        );
    }
}

fn clear_surface(device: &wgpu::Device, queue: &wgpu::Queue, target: &Target, color: [f64; 4]) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("presentation test clear"),
    });
    {
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("presentation test clear pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: color[0],
                        g: color[1],
                        b: color[2],
                        a: color[3],
                    }),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }
    queue.submit([encoder.finish()]);
}

fn render_path_suite(force_fallback_adapter: bool) {
    let Some((device, queue, info)) = headless_device() else {
        skip_if_no_gpu();
        return;
    };
    eprintln!(
        "[presentation-submit] adapter={} type={:?} fallback_requested={force_fallback_adapter}",
        info.name, info.device_type
    );
    device.on_uncaptured_error(Arc::new(|error| {
        panic!("uncaptured wgpu error during merged presentation: {error}");
    }));
    let mut core = RendererCore::new(&device, &queue).expect("renderer core");

    // A and B model two player-owned target sets sharing the process-wide core.
    let source_a = render_target(&device, [16, 16], "player A render target");
    let surface_a =
        surface_target(&device, [32, 24], TextureFormat::Rgba8Unorm, "player A rgba surface");
    let source_b = render_target(&device, [16, 16], "player B render target");
    let surface_b =
        surface_target(&device, [16, 16], TextureFormat::Bgra8Unorm, "player B bgra surface");

    // Reuse the exact same image blob across the image-free frame boundary.
    let image = solid_image();
    let alpha_zero_image = image_scene(0.0, source_a.size, &image);
    present(&mut core, &device, &queue, &source_a, &alpha_zero_image, &surface_a)
        .expect("alpha-zero image frame");

    let green = [28, 210, 52, 255];
    let no_image_scene = solid_scene(source_b.size, green);
    present(&mut core, &device, &queue, &source_b, &no_image_scene, &surface_b)
        .expect("no-image frame on second target");

    let opaque_image = image_scene(1.0, source_a.size, &image);
    present(&mut core, &device, &queue, &source_a, &opaque_image, &surface_a)
        .expect("opaque image after no-image frame");

    let image_pixels = readback(&device, &queue, &surface_a);
    assert_color(
        rgba_pixel(&image_pixels, &surface_a, 16, 12),
        [236, 34, 28, 255],
        "image -> no-image -> image on player A",
    );
    let green_pixels = readback(&device, &queue, &surface_b);
    assert_color(
        rgba_pixel(&green_pixels, &surface_b, 8, 8),
        green,
        "player B BGRA target remains independent",
    );

    let resized_source_a = render_target(&device, [24, 16], "player A resized render target");
    let resized_surface_a =
        surface_target(&device, [48, 32], TextureFormat::Rgba8Unorm, "player A resized surface");
    let blue = [24, 48, 224, 255];
    let resized_scene = solid_scene(resized_source_a.size, blue);
    present(
        &mut core,
        &device,
        &queue,
        &resized_source_a,
        &resized_scene,
        &resized_surface_a,
    )
    .expect("resized target frame");
    let resized_pixels = readback(&device, &queue, &resized_surface_a);
    assert_color(
        rgba_pixel(&resized_pixels, &resized_surface_a, 24, 16),
        blue,
        "resized frame is presented",
    );

    // Fail both invalid-raster and invalid-surface dimensions before encoding.
    clear_surface(&device, &queue, &surface_a, [0.13, 0.27, 0.61, 1.0]);
    let before_error = readback(&device, &queue, &surface_a);
    for (raster_size, surface_size) in [([0, 16], surface_a.size), (source_a.size, [0, 24])] {
        let error = core.render_scene_and_present(
            &device,
            &queue,
            &source_a.view,
            raster_size,
            &opaque_image,
            &surface_a.view,
            surface_size,
            surface_a.format,
        );
        assert!(error.is_err(), "zero dimensions must be rejected");
        let after_error = readback(&device, &queue, &surface_a);
        assert_eq!(
            after_error, before_error,
            "failed frame must not submit the presentation suffix"
        );
    }
}

#[test]
fn neutral_scene_renders_and_presents() {
    let Some((device, queue, info)) = headless_device() else {
        skip_if_no_gpu();
        return;
    };
    eprintln!(
        "[presentation-submit-neutral] adapter={} type={:?}",
        info.name, info.device_type
    );
    device.on_uncaptured_error(Arc::new(|error| {
        panic!("uncaptured wgpu error during neutral-scene compatibility render: {error}");
    }));
    let mut core = RendererCore::new(&device, &queue).expect("renderer core");
    let raster = render_target(&device, [12, 10], "neutral scene raster target");
    let surface = surface_target(
        &device,
        [24, 20],
        TextureFormat::Rgba8Unorm,
        "neutral scene presentation target",
    );
    let color = [62, 148, 226, 255];
    let mut scene = Scene::new();
    scene.fill(
        peniko::Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(color[0], color[1], color[2], color[3]),
        None,
        &Rect::new(0.0, 0.0, 12.0, 10.0),
    );

    core.render_scene_and_present(
        &device,
        &queue,
        &raster.view,
        raster.size,
        &scene,
        &surface.view,
        surface.size,
        surface.format,
    )
    .expect("neutral scene render and present");

    let pixels = readback(&device, &queue, &surface);
    assert_color(
        rgba_pixel(&pixels, &surface, 12, 10),
        color,
        "neutral scene compatibility adapter",
    );
}

#[test]
fn merged_present_keeps_shared_renderer_targets_images_formats_and_resize_ordered() {
    // Default adapter selection uses hardware where available. Setting this to
    // any value exercises the fallback/software adapter (e.g. lavapipe) instead.
    let force_fallback_adapter = std::env::var_os("ANIMATIX_TEST_FORCE_FALLBACK_GPU").is_some();
    render_path_suite(force_fallback_adapter);
}

#[test]
fn merged_present_matches_separate_full_image_for_rgba_bgra_and_resized_targets() {
    let force_fallback_adapter = std::env::var_os("ANIMATIX_TEST_FORCE_FALLBACK_GPU").is_some();
    let Some((device, queue, info)) = headless_device() else {
        skip_if_no_gpu();
        return;
    };
    eprintln!(
        "[presentation-submit-parity] adapter={} type={:?} fallback_requested={force_fallback_adapter}",
        info.name, info.device_type
    );
    device.on_uncaptured_error(Arc::new(|error| {
        panic!("uncaptured wgpu error during separate/merged parity: {error}");
    }));
    let mut frame = FrameGpu::new(&device, &queue);
    let image = test_image();

    for (index, raster_size, surface_size, format) in [
        (0, [32, 24], [32, 24], TextureFormat::Rgba8Unorm),
        (1, [24, 16], [48, 32], TextureFormat::Bgra8Unorm),
    ] {
        let separate_source = render_target(&device, raster_size, "separate comparison source");
        let merged_source = render_target(&device, raster_size, "merged comparison source");
        let separate_surface =
            surface_target(&device, surface_size, format, "separate comparison surface");
        let merged_surface =
            surface_target(&device, surface_size, format, "merged comparison surface");
        let scene = mixed_scene(raster_size, &image);
        let background = [0.14, 0.19, 0.31, 1.0];
        clear_surface(&device, &queue, &separate_surface, background);
        clear_surface(&device, &queue, &merged_surface, background);

        frame
            .render_frame_into(&scene, &separate_source.view, Affine::IDENTITY)
            .expect("separate Vello render");
        // Keep the shader and sampling identical so this checks submission order.
        frame.blit(&separate_source.view, &separate_surface.view, format, false);
        frame
            .render_and_present(
                &scene,
                &merged_source.view,
                &merged_surface.view,
                Affine::IDENTITY,
                format,
            )
            .expect("merged Vello render and present");

        let separate_pixels = readback(&device, &queue, &separate_surface);
        let merged_pixels = readback(&device, &queue, &merged_surface);
        assert_eq!(
            merged_pixels, separate_pixels,
            "full readback changed between separate and merged path for case {index}, format {format:?}, raster {raster_size:?}, surface {surface_size:?}"
        );
    }
}

#[test]
fn padded_spatial_layers_keep_their_active_bounds_with_and_without_foreground() {
    use animatix::scene::Draw;
    use animatix::timeline::Timeline;

    let Some((device, queue, _)) = headless_device() else {
        return skip_if_no_gpu();
    };
    let source = r#"
#0s
bg: Rect, at:(64,48), size:(128,96), color:hex_color("203040")
space: Space3D, at:(90,48), view:"top" {
    block: Box3D, size:(25,14,8), shade:"flat", color:hex_color("ff0000")
}
#1s
block.size = (34,20,8) [1s]
"#;
    let mut renderer = FrameGpu::new(&device, &queue);
    let mut presenter = FrameGpu::new(&device, &queue);
    let output = render_target(&device, [128, 96], "spatial output");
    let surface = surface_target(&device, [128, 96], TextureFormat::Rgba8Unorm, "surface");
    let dimensions = SceneDimensions {
        width: 128,
        height: 96,
    };
    for foreground in [
        "",
        "mark: Rect, at:(90,48), size:(6,6), color:hex_color(\"00ff00\")\n",
    ] {
        let source = source.replace("#1s", &format!("{foreground}#1s"));
        let (ast, errors) = animatix_syntax::parser::parse_source(&source);
        assert!(errors.is_empty(), "{errors:?}");
        let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
        assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
        let timeline = report.output;
        timeline.set_gpu_spatial(true);
        for time in [0.0, 2.0, 0.0] {
            let scene = timeline.evaluate(time, dimensions);
            assert!(scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })));
            renderer.render_frame_into(&scene, &output.view, Affine::IDENTITY).unwrap();
            let bytes = readback(&device, &queue, &output);
            presenter
                .present_frame(
                    &scene,
                    &output.view,
                    &surface.view,
                    Affine::IDENTITY,
                    surface.format,
                )
                .unwrap();
            let presented = readback(&device, &queue, &surface);
            let max_delta =
                presented.iter().zip(&bytes).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert_eq!(max_delta, 0, "presentation changes channel values at {time}s");
            let pixel = |x: usize, y: usize| &bytes[(y * 128 + x) * 4..(y * 128 + x + 1) * 4];
            assert_eq!(
                pixel(90, 48),
                if foreground.is_empty() {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 255, 0, 255]
                }
            );
            assert_eq!(pixel(100, 48), &[255, 0, 0, 255]);
            assert_eq!(
                pixel(103, 48),
                if time == 0. {
                    &[32, 48, 64, 255]
                } else {
                    &[255, 0, 0, 255]
                }
            );
            assert_eq!(pixel(111, 48), &[32, 48, 64, 255]);
        }
    }
}

#[test]
fn directly_composited_spatial_layers_match_full_raster_across_animation_and_edits() {
    use animatix::{scene::Draw, timeline::Timeline};
    use animatix_render::raster_gpu::RasterGpu;

    let Some((device, queue, _)) = headless_device() else {
        return skip_if_no_gpu();
    };
    let source = r#"
#0s
bg: Rect, at:(64,48), size:(128,96), color:hex_color("203040")
left_view: Space3D, at:(38,48), view:"top" {
    left_box: Box3D, size:(36,25,10), shade:"flat", color:hex_color("d24129")
}
right_view: Space3D, at:(56,43), view:"iso" {
    right_box: Box3D, size:(36,25,10), shade:"flat", color:hex_color("19b3d9")
}
#1s
left_view.view = "iso" [1s]
right_view.view = "top" [1s]
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let timeline = report.output;
    timeline.set_gpu_spatial(true);
    let logical = SceneDimensions {
        width: 128,
        height: 96,
    };
    let mut renderer = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);

    for (size, raster, format) in [
        ([128, 96], Affine::IDENTITY, TextureFormat::Rgba8Unorm),
        (
            [192, 144],
            Affine::translate((-3.25, 1.75)) * Affine::scale(1.5),
            TextureFormat::Bgra8Unorm,
        ),
    ] {
        let intermediate = render_target(&device, size, "retained foreground intermediate");
        let expected = render_target(&device, size, "uncached foreground reference");
        let surface = surface_target(&device, size, format, "foreground surface");
        timeline.set_raster_scale(raster.as_coeffs()[0]);
        for (time, alternate, direct) in [
            // The second target resizes a foreground whose commands are already stable.
            (1.0, false, format == TextureFormat::Bgra8Unorm),
            (1.5, false, true),
            (2.0, false, true),
            (1.5, true, false),
            (2.0, true, true),
            (1.0, false, false),
        ] {
            let mut scene = timeline.evaluate(time, logical);
            assert_eq!(
                scene.draws().iter().filter(|draw| matches!(draw, Draw::Spatial { .. })).count(),
                2,
            );
            // The cropped run includes out-of-bounds coverage and overlapping
            // translucent marks. A changed color exercises the texture key.
            for index in 0..10 {
                let x = f64::from(index) * 10. + 0.4 - 5.;
                let red = if alternate && index == 5 { 25 } else { 225 };
                scene.fill(
                    peniko::Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(red, 150, 45, 143),
                    None,
                    &Rect::new(x, 38.7, x + 17., 55.3),
                );
            }
            reference
                .render_draws(
                    scene.draws(),
                    &expected.view,
                    raster,
                    None,
                    vello_gpu::TargetInit::Clear(vello_gpu::ClearSettings::Viewport {
                        color: Color::BLACK,
                    }),
                )
                .unwrap();
            clear_surface(&device, &queue, &intermediate, [1., 0., 1., 1.]);
            renderer
                .present_frame(&scene, &intermediate.view, &surface.view, raster, surface.format)
                .unwrap();
            let actual = readback(&device, &queue, &surface);
            let mut expected_pixels = readback(&device, &queue, &expected);
            if format == TextureFormat::Bgra8Unorm {
                for pixel in expected_pixels.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
            }
            let max_delta =
                actual.iter().zip(&expected_pixels).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(
                max_delta <= 2,
                "{size:?} at {time}s, alternate={alternate}, max difference {max_delta}"
            );
            let unchanged = readback(&device, &queue, &intermediate)
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| *pixel == [255, 0, 255, 255]);
            assert_eq!(unchanged, direct, "{format:?}, {time}s, alternate={alternate}");
        }
    }
}

#[test]
fn spatial_sampling_keeps_destination_subpixels_across_transforms_and_tiles() {
    use animatix::timeline::Timeline;
    use animatix_render::raster_gpu::RasterGpu;

    let Some((device, queue, _)) = headless_device() else {
        return skip_if_no_gpu();
    };
    let mut presenter = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);

    for (width, block_width) in [(128, 80), (1344, 1270)] {
        let source = format!(
            r#"
#0s
bg: Rect, at:({},32), size:({width},64), color:hex_color("000000")
space: Space3D, at:({},32), view:"front" {{
    block: Box3D, size:({block_width},32,8), shade:"flat", color:hex_color("ff0000")
}}
"#,
            width / 2,
            12 + block_width / 2
        );
        let (ast, errors) = animatix_syntax::parser::parse_source(&source);
        assert!(errors.is_empty(), "{errors:?}");
        let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let timeline = report.output;
        timeline.set_gpu_spatial(true);
        let scene = timeline.evaluate(0., SceneDimensions { width, height: 64 });
        let (intermediate, expected, surface) = (
            render_target(&device, [width, 64], "spatial intermediate"),
            render_target(&device, [width, 64], "spatial reference"),
            surface_target(&device, [width, 64], TextureFormat::Rgba8Unorm, "spatial surface"),
        );
        let mut left_coverages = Vec::new();
        for dx in [0.125, 0.375, 0.625, 0.875, 0.375] {
            let raster = Affine::translate((dx, 0.3125));
            clear_surface(&device, &queue, &intermediate, [1., 0., 1., 1.]);
            presenter
                .present_frame(&scene, &intermediate.view, &surface.view, raster, surface.format)
                .unwrap();
            assert_eq!(
                rgba_pixel(&readback(&device, &queue, &intermediate), &intermediate, 0, 0),
                [255, 0, 255, 255]
            );
            reference.render_scene(&scene, &expected.view, raster, None).unwrap();
            let actual = readback(&device, &queue, &surface);
            let expected_bytes = readback(&device, &queue, &expected);
            // The translated background only partially covers the first row
            // and column. Compare interior pixels where both paths have the
            // same opaque backdrop.
            let row_bytes = width as usize * 4;
            let inner_delta = actual
                .chunks_exact(row_bytes)
                .skip(1)
                .zip(expected_bytes.chunks_exact(row_bytes).skip(1))
                .flat_map(|(a, b)| a[4..].iter().zip(&b[4..]))
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(inner_delta <= 1, "width {width}, dx {dx}: {inner_delta}");
            let pixel = |x| rgba_pixel(&actual, &surface, x, 32);
            let left = pixel(12);
            let right = pixel(12 + block_width);
            assert_eq!(pixel(13), [255, 0, 0, 255]);
            assert_eq!(left[1..], [0, 0, 255], "left edge channels for dx {dx}");
            assert_eq!(right[1..], [0, 0, 255], "right edge channels for dx {dx}");
            assert!(
                (u16::from(left[0]) + u16::from(right[0])).abs_diff(255) <= 4,
                "complementary edge coverage for dx {dx}: left={left:?}, right={right:?}"
            );
            left_coverages.push(left[0]);
            if width > 1024 {
                for x in 1033..=1038 {
                    assert_eq!(pixel(x), [255, 0, 0, 255], "tile edge at x={x}");
                }
            }
        }
        assert!(
            left_coverages[0] >= left_coverages[1]
                && left_coverages[1] >= left_coverages[2]
                && left_coverages[2] >= left_coverages[3]
                && left_coverages[0] > left_coverages[3],
            "expected monotonic subpixel edge coverage, got {left_coverages:?}"
        );
        assert_eq!(left_coverages[1], left_coverages[4], "repeated dx must be deterministic");
    }
}

#[test]
fn large_presentations_clear_a_solid_backdrop_and_composite_spatial_runs() {
    use animatix::timeline::Timeline;
    use animatix_render::raster_gpu::RasterGpu;

    let Some((device, queue, _)) = headless_device() else {
        return skip_if_no_gpu();
    };
    let source = r#"
#0s
bg: Rect, at:(1024,1036), size:(2050,2074), color:hex_color("151f31")
wide: Space3D, at:(860,1036), view:"front" {
    red: Box3D, size:(1680,32,8), shade:"flat", color:hex_color("ff0000")
}
narrow: Space3D, at:(1024,1036), view:"front" {
    blue: Box3D, size:(28,24,8), shade:"flat", color:hex_color("0000ff")
}
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let timeline = report.output;
    timeline.set_gpu_spatial(true);
    let size = [2048, 2072];
    let scene = timeline.evaluate(
        0.,
        SceneDimensions {
            width: size[0],
            height: size[1],
        },
    );
    let intermediate = render_target(&device, size, "large intermediate");
    let expected = render_target(&device, size, "large reference");
    let surface = surface_target(&device, size, TextureFormat::Bgra8Unorm, "large surface");
    let raster = Affine::translate((0.375, 0.3125));
    clear_surface(&device, &queue, &intermediate, [1., 0., 1., 1.]);
    FrameGpu::new(&device, &queue)
        .present_frame(&scene, &intermediate.view, &surface.view, raster, surface.format)
        .unwrap();
    let backdrop = readback(&device, &queue, &intermediate);
    let actual = readback(&device, &queue, &surface);
    assert_eq!(rgba_pixel(&backdrop, &intermediate, 1024, 1036), [255, 0, 255, 255]);
    assert_eq!(rgba_pixel(&actual, &surface, 10, 10), [21, 31, 49, 255]);
    assert_eq!(rgba_pixel(&actual, &surface, 1024, 1036), [0, 0, 255, 255]);
    assert_eq!(rgba_pixel(&actual, &surface, 1040, 1036), [255, 0, 0, 255]);
    RasterGpu::new(&device, &queue)
        .render_draws(
            scene.draws(),
            &expected.view,
            raster,
            None,
            vello_gpu::TargetInit::Clear(vello_gpu::ClearSettings::Viewport {
                color: Color::BLACK,
            }),
        )
        .unwrap();
    let expected = readback(&device, &queue, &expected);
    let max_delta = actual
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0)
        .flat_map(|(bgra, rgba)| [bgra[2], bgra[1], bgra[0], bgra[3]].into_iter().zip(rgba))
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(max_delta <= 1, "large composite maximum channel delta {max_delta}");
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
fn nested_effects_keep_uniforms_and_backdrop_order_through_presentation() {
    let Some((device, queue, _)) = headless_device() else {
        skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let size = [64, 48];
    let raster = render_target(&device, size, "effect raster");
    let surface = surface_target(&device, size, TextureFormat::Rgba8Unorm, "effect presentation");
    let mut scene = solid_scene(size, [80, 60, 40, 255]);

    let filter_region = EffectRegion {
        origin: [16.0, 16.0],
        size: SceneDimensions {
            width: 24,
            height: 16,
        },
    };
    let mut child = Scene::new();
    child.append(&solid_scene([24, 16], [96, 80, 64, 255]), Some(Affine::translate((16.0, 16.0))));
    let mut nested = Scene::new();
    nested.push_filter(
        child,
        Some(filter_region),
        brightness_chain(0.5),
        1.0,
        CompositePlacement::AfterScene,
    );
    scene.push_filter(
        nested,
        Some(filter_region),
        brightness_chain(1.5),
        1.0,
        CompositePlacement::Inline,
    );

    let backdrop_region = EffectRegion {
        origin: [24.0, 20.0],
        size: SceneDimensions {
            width: 29,
            height: 19,
        },
    };
    scene.push_backdrop(
        PendingBackdrop {
            region: backdrop_region,
            clip: backdrop_region,
            chain: brightness_chain(0.5),
            corner_radius: 0.0,
            alpha: 1.0,
        },
        Scene::new(),
    );

    frame
        .render_frame_into(&scene, &raster.view, Affine::IDENTITY)
        .expect("render effects");
    let offscreen = readback(&device, &queue, &raster);
    frame
        .render_and_present(&scene, &raster.view, &surface.view, Affine::IDENTITY, surface.format)
        .expect("present effects");
    let presented = readback(&device, &queue, &surface);
    assert_eq!(presented, offscreen);
    for (x, y, expected, label) in [
        (4, 4, [80, 60, 40, 255], "base"),
        (20, 24, [72, 60, 48, 255], "two nested filter uniforms"),
        (32, 24, [36, 30, 24, 255], "backdrop sees the inline filter"),
        (49, 24, [40, 30, 20, 255], "backdrop sees the base"),
    ] {
        assert_color(rgba_pixel(&presented, &surface, x, y), expected, label);
    }
}

#[test]
fn batched_transition_matches_split_blend_overlay_and_presentation() {
    let Some((device, queue, _)) = headless_device() else {
        skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let compositor = TransitionCompositor::new(&device).expect("transition compositor");
    let size = [24, 16];
    let from = render_target(&device, size, "outgoing");
    let to = render_target(&device, size, "incoming");
    let output = render_target(&device, size, "transition blend");
    let surface =
        surface_target(&device, [48, 32], TextureFormat::Bgra8Unorm, "transition surface");
    let outgoing = solid_scene(size, [200, 0, 0, 255]);
    let incoming = solid_scene(size, [0, 0, 200, 255]);
    let mut overlay = Scene::new();
    overlay.append(&solid_scene([8, 6], [40, 200, 60, 255]), Some(Affine::translate((8.0, 5.0))));
    let easing = animatix::easing::Easing::Linear;

    frame
        .render_frame_into(&incoming, &to.view, Affine::IDENTITY)
        .expect("rasterize incoming");
    for overlay in [None, Some(&overlay)] {
        frame
            .render_frame_into(&outgoing, &from.view, Affine::IDENTITY)
            .expect("rasterize outgoing");
        compositor
            .render(
                &device,
                &queue,
                &from.view,
                &to.view,
                &output.view,
                size[0],
                size[1],
                0.5,
                "fade",
                easing,
            )
            .expect("blend separately");
        if let Some(overlay) = overlay {
            frame
                .render_into(overlay, &from.view, Affine::IDENTITY)
                .expect("rasterize FLIP separately");
            frame.over(&output.view, &from.view, 1.0).expect("composite FLIP separately");
        }
        frame.blit(&output.view, &surface.view, surface.format, false);
        let split = readback(&device, &queue, &surface);

        frame
            .render_frame_into(&outgoing, &from.view, Affine::IDENTITY)
            .expect("restore outgoing");
        frame
            .render_transition(
                &compositor,
                TransitionFrame {
                    from: &from.view,
                    to: &to.view,
                    output: &output.view,
                    progress: 0.5,
                    id: "fade",
                    easing,
                    overlay: overlay.map(|scene| (scene, Affine::IDENTITY)),
                },
                Some((&surface.view, surface.format)),
            )
            .expect("batch and present transition");
        let batched = readback(&device, &queue, &surface);
        assert_eq!(batched, split);
        assert_color(rgba_pixel(&batched, &surface, 4, 4), [100, 0, 100, 255], "blend");
        if overlay.is_some() {
            assert_color(
                rgba_pixel(&batched, &surface, 24, 16),
                [40, 200, 60, 255],
                "FLIP overlay",
            );
        }
    }
}
