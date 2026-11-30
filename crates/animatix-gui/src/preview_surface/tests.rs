use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use super::PreviewSurface;
use animatix::composition::{BuildTarget, Composition};
use animatix::timeline::{BuildOptions, DebugRenderOptions, SceneDimensions, Timeline};

struct ThreadWake(std::thread::Thread);

impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park_timeout(Duration::from_millis(10)),
        }
    }
}

fn headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::default(),
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .ok()?;
    eprintln!("[preview-texture-adapter] {:?}", adapter.get_info());
    let limits = wgpu::Limits::default().using_resolution(adapter.limits());
    block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("Animatix GUI Preview Texture Test Device"),
        required_features: wgpu::Features::empty(),
        required_limits: limits,
        memory_hints: Default::default(),
        ..Default::default()
    }))
    .ok()
}

fn device_or_skip() -> Option<(wgpu::Device, wgpu::Queue)> {
    match headless_device() {
        Some(device) => Some(device),
        None => {
            animatix_render::testing::skip_if_no_gpu();
            None
        },
    }
}

fn make_texture(
    device: &wgpu::Device,
    size: SceneDimensions,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
    view_formats: &[wgpu::TextureFormat],
    label: &'static str,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats,
    })
}

struct SamplingPipeline {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

impl SamplingPipeline {
    fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Preview sRGB Sampling Test Bind Group Layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Preview sRGB Sampling Test Pipeline Layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Preview sRGB Sampling Test Shader"),
            source: wgpu::ShaderSource::Wgsl(
                r#"
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var image_sampler: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let position = positions[index];
    var output: VertexOutput;
    output.position = vec4<f32>(position, 0.0, 1.0);
    output.uv = vec2<f32>(position.x * 0.5 + 0.5, 0.5 - position.y * 0.5);
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return textureSample(image, image_sampler, input.uv);
}
"#
                .into(),
            ),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Preview sRGB Sampling Test Pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Preview sRGB Sampling Test Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        Self {
            layout,
            pipeline,
            sampler,
        }
    }

    fn bind(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Preview sRGB Sampling Test Bind Group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }
}

fn output_target(device: &wgpu::Device, size: SceneDimensions) -> wgpu::Texture {
    make_texture(
        device,
        size,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        &[],
        "Preview sRGB Sampling Test Output",
    )
}

fn render_sample(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &SamplingPipeline,
    bind_group: &wgpu::BindGroup,
    target: &wgpu::TextureView,
) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("Preview sRGB Sampling Test Encoder"),
    });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Preview sRGB Sampling Test Pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
    queue.submit(std::iter::once(encoder.finish()));
}

fn read_pixels(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Vec<u8> {
    let bytes_per_row = (texture.width() * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Preview sRGB Sampling Test Readback"),
        size: u64::from(bytes_per_row) * u64::from(texture.height()),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("Preview sRGB Sampling Test Readback Encoder"),
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(texture.height()),
            },
        },
        texture.size(),
    );
    queue.submit(std::iter::once(encoder.finish()));
    let slice = buffer.slice(..);
    let (send, receive) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = send.send(result);
    });
    wait_for_gpu(device);
    receive.recv().expect("map callback").expect("map readback");
    let mapped = slice.get_mapped_range().expect("mapped readback range");
    let result = mapped
        .chunks_exact(bytes_per_row as usize)
        .flat_map(|row| row[..(texture.width() * 4) as usize].iter().copied())
        .collect();
    drop(mapped);
    buffer.unmap();
    result
}

fn sample_preview(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &SamplingPipeline,
    view: &wgpu::TextureView,
    size: SceneDimensions,
) -> Vec<u8> {
    let target = output_target(device, size);
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = pipeline.bind(device, view);
    render_sample(device, queue, pipeline, &bind_group, &target_view);
    read_pixels(device, queue, &target)
}

fn sample_pixel(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &SamplingPipeline,
    view: &wgpu::TextureView,
) -> [u8; 4] {
    sample_preview(
        device,
        queue,
        pipeline,
        view,
        SceneDimensions {
            width: 1,
            height: 1,
        },
    )
    .try_into()
    .unwrap()
}

fn clear_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    view: &wgpu::TextureView,
    color: wgpu::Color,
) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("Preview Texture Target Test Clear Encoder"),
    });
    {
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Preview Texture Target Test Clear Pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(color),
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
    queue.submit(std::iter::once(encoder.finish()));
}

fn wait_for_gpu(device: &wgpu::Device) {
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("GPU poll");
}

fn assert_no_validation_error(device: &wgpu::Device, scope: wgpu::ErrorScopeGuard) {
    wait_for_gpu(device);
    let error = block_on(scope.pop());
    assert!(error.is_none(), "unexpected WebGPU validation error: {error:?}");
}

fn copy_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    source: &wgpu::Texture,
    target: &wgpu::Texture,
    size: SceneDimensions,
) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("Legacy Egui Preview Copy Encoder"),
    });
    encoder.copy_texture_to_texture(
        source.as_image_copy(),
        target.as_image_copy(),
        wgpu::Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(std::iter::once(encoder.finish()));
}

#[test]
fn direct_srgb_view_matches_legacy_copy() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

    let one = SceneDimensions {
        width: 1,
        height: 1,
    };
    let source = make_texture(
        &device,
        one,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::TEXTURE_BINDING,
        &[wgpu::TextureFormat::Rgba8UnormSrgb],
        "Legacy and Direct Preview Source",
    );
    let encoded_srgb = [64_u8, 128, 192, 255];
    queue.write_texture(
        source.as_image_copy(),
        &encoded_srgb,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    let direct_view = source.create_view(&wgpu::TextureViewDescriptor {
        label: Some("Direct Preview sRGB View"),
        format: Some(wgpu::TextureFormat::Rgba8UnormSrgb),
        usage: Some(wgpu::TextureUsages::TEXTURE_BINDING),
        ..Default::default()
    });
    let legacy_texture = make_texture(
        &device,
        one,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        &[],
        "Legacy Egui Preview sRGB Sample Texture",
    );
    copy_texture(&device, &queue, &source, &legacy_texture, one);
    let legacy_view = legacy_texture.create_view(&wgpu::TextureViewDescriptor::default());
    let sampling = SamplingPipeline::new(&device);
    let legacy_pixel = sample_pixel(&device, &queue, &sampling, &legacy_view);
    let direct_pixel = sample_pixel(&device, &queue, &sampling, &direct_view);
    assert_eq!(direct_pixel, legacy_pixel, "sRGB sampling must preserve preview colors");
    assert_ne!(direct_pixel, encoded_srgb, "the test pixel must exercise sRGB decode");

    assert_no_validation_error(&device, validation_scope);
}

const FADE_COMPOSITION: &str = r##"
# From
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 2.0 }
#0s
red: Rect, size: (2000, 2000), at: (32, 32), color: hex_color("ff0000")
play To [fade, 500ms]

# To
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 2.0 }
#0s
blue: Rect, size: (2000, 2000), at: (32, 32), color: hex_color("0000ff")
"##;

const MIXED_FILTER_COMPOSITION: &str = r##"
# From
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 2.0 }
#0s
red: Rect, size: (2000, 2000), at: (32, 32), color: hex_color("ff0000")
play To [fade, 500ms]

# To
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 2.0 }
#0s
fx: Filter {
    soft: Blur, radius: 3
    blue: Rect, size: (2000, 2000), color: hex_color("0000ff")
}
"##;

fn build_composition(source: &str) -> Composition {
    let (statements, parse_errors) = animatix_syntax::parser::parse_source(source);
    assert!(parse_errors.is_empty(), "fade fixture parse errors: {parse_errors:?}");
    let statements = statements.expect("fade composition parses");
    let report = BuildTarget::build_with_options(
        &statements,
        &std::collections::HashMap::new(),
        None,
        BuildOptions::default(),
    );
    let errors: Vec<_> = report.diagnostics.iter().filter(|item| item.is_error()).collect();
    assert!(errors.is_empty(), "fade fixture diagnostics: {errors:?}");
    match report.output {
        BuildTarget::MultiScene(composition) => composition,
        BuildTarget::SingleScene(_) => panic!("fade fixture must build a composition"),
    }
}

fn fade_composition() -> Composition {
    build_composition(FADE_COMPOSITION)
}

#[test]
fn composition_preview_switches_sample_view_across_fade_frames() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let composition = fade_composition();
    let transition_start = composition.scene_start_times["To"];
    let transition_time = transition_start + 0.25;
    let from_end = composition.scene_start_times["From"] + composition.scenes["From"].duration_s;
    let after_time = from_end + 0.01;
    assert!(composition.evaluate(0.0).2.is_none(), "time zero is a single-scene frame");
    assert!(
        composition.evaluate(transition_time).2.is_some(),
        "middle sample must be inside the fade"
    );
    assert!(
        composition.evaluate(after_time).2.is_none(),
        "last sample must be after the fade"
    );

    let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut preview = PreviewSurface::new(&device, &queue).expect("preview surface");
    preview.set_dimensions(
        &device,
        SceneDimensions {
            width: 64,
            height: 64,
        },
    );
    let sampling = SamplingPipeline::new(&device);
    preview
        .render_composition(&device, &queue, &composition, 0.0, DebugRenderOptions::default())
        .expect("single-scene composition frame");
    let from = sample_pixel(
        &device,
        &queue,
        &sampling,
        preview.sample_view().expect("from scene sample view"),
    );
    assert_eq!(from, [255, 0, 0, 255]);

    preview
        .render_composition(
            &device,
            &queue,
            &composition,
            transition_time,
            DebugRenderOptions::default(),
        )
        .expect("transition composition frame");
    let transition = sample_pixel(
        &device,
        &queue,
        &sampling,
        preview.sample_view().expect("transition sample view"),
    );
    assert!(
        transition[0] > 0 && transition[2] > 0,
        "fade pixel should blend red and blue: {transition:?}"
    );

    preview
        .render_composition(
            &device,
            &queue,
            &composition,
            after_time,
            DebugRenderOptions::default(),
        )
        .expect("post-transition composition frame");
    let to = sample_pixel(
        &device,
        &queue,
        &sampling,
        preview.sample_view().expect("to scene sample view"),
    );
    assert_eq!(to, [0, 0, 255, 255]);

    assert_no_validation_error(&device, validation_scope);
}

#[test]
fn mixed_filter_transition_preserves_both_scenes() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let composition = build_composition(MIXED_FILTER_COMPOSITION);
    let transition_time = composition.scene_start_times["To"] + 0.25;
    assert!(composition.evaluate(transition_time).2.is_some());

    let mut preview = PreviewSurface::new(&device, &queue).expect("preview surface");
    let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let first = SceneDimensions {
        width: 64,
        height: 64,
    };
    preview.set_dimensions(&device, first);
    let sampling = SamplingPipeline::new(&device);
    preview
        .render_composition(
            &device,
            &queue,
            &composition,
            transition_time,
            DebugRenderOptions::default(),
        )
        .expect("plain to Filter transition");

    let transition = sample_pixel(
        &device,
        &queue,
        &sampling,
        preview.sample_view().expect("mixed transition sample view"),
    );
    assert!(
        transition[0] > 0 && transition[2] > 0,
        "transition must retain both scene colors after the Filter pass: {transition:?}"
    );

    let after_transition = composition.scene_start_times["To"] + 0.75;
    preview
        .render_composition(
            &device,
            &queue,
            &composition,
            after_transition,
            DebugRenderOptions::default(),
        )
        .expect("single Filter scene after transition");

    preview
        .render(&composition.scenes["From"].timeline, 0.0, DebugRenderOptions::default())
        .expect("plain scene after Filter frame");

    let plain_pixel = sample_pixel(
        &device,
        &queue,
        &sampling,
        preview.sample_view().expect("plain scene sample view"),
    );
    assert_eq!(plain_pixel, [255, 0, 0, 255]);

    let resized = SceneDimensions {
        width: 96,
        height: 80,
    };
    preview.set_dimensions(&device, resized);
    preview
        .render_composition(
            &device,
            &queue,
            &composition,
            transition_time,
            DebugRenderOptions::default(),
        )
        .expect("resized plain to Filter transition");

    assert_no_validation_error(&device, validation_scope);
}

const BACKDROP_SCENE: &str = r##"
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 2.0 }
#0s
plate: Rect, size: (60, 60), at: (32, 32), color: hex_color("304050")
card: Filter, at: (32, 32), size: (28, 22), corner_radius: 4 {
    frost: BackdropBlur, radius: 3
    surface: Rect, size: (28, 22), color: hex_color("ffffff1a")
}
"##;

const TRANSITION_BACKDROP_COMPOSITION: &str = r##"
# From
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 2.0 }
#0s
backdrop: Rect, size: (2000, 2000), at: (32, 32), color: hex_color("ff0000")
card: Filter, at: (32, 32), size: (64, 64), corner_radius: 0 {
    frost: BackdropBlur, radius: 6
    surface: Rect, size: (64, 64), color: hex_color("ffffff")
}
play To [fade, 500ms]

# To
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 2.0 }
#0s
backdrop: Rect, size: (2000, 2000), at: (32, 32), color: hex_color("0000ff")
card: Filter, at: (32, 32), size: (64, 64), corner_radius: 0 {
    frost: BackdropBlur, radius: 6
    surface: Rect, size: (64, 64), color: hex_color("ffffff")
}
"##;

fn backdrop_timeline() -> Timeline {
    let (statements, parse_errors) = animatix_syntax::parser::parse_source(BACKDROP_SCENE);
    assert!(
        parse_errors.is_empty(),
        "backdrop preview fixture parse errors: {parse_errors:?}"
    );
    let statements = statements.expect("backdrop preview fixture parses");
    let report = Timeline::build_with_options(
        &statements,
        &std::collections::HashMap::new(),
        BuildOptions::default(),
    );
    let errors: Vec<_> = report.diagnostics.iter().filter(|item| item.is_error()).collect();
    assert!(errors.is_empty(), "backdrop preview fixture diagnostics: {errors:?}");
    report.output
}

#[test]
fn transition_backdrop_layers_render_after_resize() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let composition = build_composition(TRANSITION_BACKDROP_COMPOSITION);
    let transition_time = composition.scene_start_times["To"] + 0.25;
    assert!(
        composition.evaluate(transition_time).2.is_some(),
        "sample must be in the fade window"
    );

    let mut preview = PreviewSurface::new(&device, &queue).expect("preview surface");
    let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let first = SceneDimensions {
        width: 64,
        height: 64,
    };
    preview.set_dimensions(&device, first);
    preview
        .render_composition(
            &device,
            &queue,
            &composition,
            transition_time,
            DebugRenderOptions::default(),
        )
        .expect("first backdrop transition frame");

    let sampling = SamplingPipeline::new(&device);
    let first_pixel = sample_pixel(
        &device,
        &queue,
        &sampling,
        preview.sample_view().expect("first transition sample view"),
    );
    assert_eq!(first_pixel, [255, 255, 255, 255]);

    let resized = SceneDimensions {
        width: 96,
        height: 80,
    };
    preview.set_dimensions(&device, resized);

    preview
        .render_composition(
            &device,
            &queue,
            &composition,
            transition_time,
            DebugRenderOptions::default(),
        )
        .expect("resized backdrop transition frame");

    let resized_pixel = sample_pixel(
        &device,
        &queue,
        &sampling,
        preview.sample_view().expect("resized transition sample view"),
    );
    assert_eq!(resized_pixel, [255, 255, 255, 255]);
    assert_no_validation_error(&device, validation_scope);
}

#[test]
fn backdrop_preview_keeps_backdrop_copy_valid_and_rebuilds_after_resize() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let timeline = backdrop_timeline();
    let mut preview = PreviewSurface::new(&device, &queue).expect("preview surface");
    let debug = DebugRenderOptions::default();
    let first = SceneDimensions {
        width: 64,
        height: 64,
    };
    let first_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    preview.set_dimensions(&device, first);
    preview.render(&timeline, 0.0, debug).expect("backdrop preview render");

    assert_no_validation_error(&device, first_scope);

    let resized = SceneDimensions {
        width: 96,
        height: 80,
    };
    let resized_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    preview.set_dimensions(&device, resized);

    preview.render(&timeline, 0.0, debug).expect("resized backdrop preview render");

    assert_no_validation_error(&device, resized_scope);
}

#[test]
fn backdrop_preview_remains_visible_after_resize() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let mut preview = PreviewSurface::new(&device, &queue).expect("Vello GPU preview surface");
    let timeline = backdrop_timeline();
    let sampling = SamplingPipeline::new(&device);
    let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

    for dimensions in [
        SceneDimensions {
            width: 64,
            height: 64,
        },
        SceneDimensions {
            width: 96,
            height: 80,
        },
    ] {
        preview.set_dimensions(&device, dimensions);
        preview
            .render(&timeline, 0.0, DebugRenderOptions::default())
            .expect("Vello GPU backdrop preview render");
        let pixel = sample_pixel(
            &device,
            &queue,
            &sampling,
            preview.sample_view().expect("Vello GPU sample view"),
        );
        assert!(
            pixel[0] > 0 && pixel[1] > 0 && pixel[2] > 0,
            "backdrop render is blank: {pixel:?}"
        );
    }

    assert_no_validation_error(&device, validation_scope);
}

fn median_ms(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

#[test]
#[ignore = "manual GPU A/B for legacy copy versus direct sRGB view presentation"]
fn benchmark_legacy_copy_versus_direct_srgb_view() {
    const SIZE: SceneDimensions = SceneDimensions {
        width: 1280,
        height: 720,
    };
    const WARMUP: usize = 8;
    const SAMPLES: usize = 120;

    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let mut preview = PreviewSurface::new(&device, &queue).expect("preview surface");
    preview.set_dimensions(&device, SIZE);
    clear_view(
        &device,
        &queue,
        preview.render_view.as_ref().expect("render view"),
        wgpu::Color {
            r: 0.2,
            g: 0.4,
            b: 0.7,
            a: 1.0,
        },
    );

    let legacy_texture = make_texture(
        &device,
        SIZE,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        &[],
        "Legacy Preview Benchmark Sample Texture",
    );
    let legacy_view = legacy_texture.create_view(&wgpu::TextureViewDescriptor::default());
    let direct_view = preview.sample_view().expect("direct sRGB sample view");
    let legacy_group = SamplingPipeline::new(&device);
    let direct_bind_group = legacy_group.bind(&device, direct_view);
    let legacy_bind_group = legacy_group.bind(&device, &legacy_view);
    let output = output_target(&device, SIZE);
    let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());

    let run_direct = || {
        render_sample(&device, &queue, &legacy_group, &direct_bind_group, &output_view);
        wait_for_gpu(&device);
    };
    let run_legacy = || {
        copy_texture(
            &device,
            &queue,
            preview.render_texture.as_ref().expect("render texture"),
            &legacy_texture,
            SIZE,
        );
        render_sample(&device, &queue, &legacy_group, &legacy_bind_group, &output_view);
        wait_for_gpu(&device);
    };

    for _ in 0..WARMUP {
        run_legacy();
        run_direct();
    }
    let mut legacy_samples = Vec::with_capacity(SAMPLES);
    let mut direct_samples = Vec::with_capacity(SAMPLES);
    for index in 0..SAMPLES {
        let start = Instant::now();
        if index % 2 == 0 {
            run_legacy();
        } else {
            run_direct();
        }
        let first_ms = start.elapsed().as_secs_f64() * 1000.0;
        let start = Instant::now();
        if index % 2 == 0 {
            run_direct();
        } else {
            run_legacy();
        }
        let second_ms = start.elapsed().as_secs_f64() * 1000.0;
        if index % 2 == 0 {
            legacy_samples.push(first_ms);
            direct_samples.push(second_ms);
        } else {
            direct_samples.push(first_ms);
            legacy_samples.push(second_ms);
        }
    }
    eprintln!(
        "[preview-texture-bench] {}x{} samples={} legacy-copy+sample p50={:.3}ms direct-srgb-view+sample p50={:.3}ms",
        SIZE.width,
        SIZE.height,
        SAMPLES,
        median_ms(legacy_samples),
        median_ms(direct_samples),
    );
}

#[test]
fn composition_preview_renders_shared_overlay_at_exact_incoming_keyframe() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let composition = build_composition(
        r#"
# From
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 0.5 }
#0s
hero: Rect, at: (16, 32), size: (10, 10), color: hex_color("ff0000"), shared_id: "hero"
play To [fade, 400ms]

# To
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 0.5 }
#0s
arrival: Rect, at: (48, 32), size: (10, 10), color: hex_color("ff0000"), shared_id: "hero"
#0.2s
cue: Rect, at: (56, 8), size: (5, 5), color: blue
"#,
    );
    let exact = 0.3_f64;
    assert_eq!(composition.scene_start_times["To"], 0.1);
    assert_eq!(composition.evaluate(exact).2.unwrap().to_local, 0.2);

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut preview = PreviewSurface::new(&device, &queue).unwrap();
    preview.set_dimensions(
        &device,
        SceneDimensions {
            width: 64,
            height: 64,
        },
    );
    let debug = DebugRenderOptions {
        compute_hit_regions: true,
        ..Default::default()
    };
    preview
        .render_composition(&device, &queue, &composition, exact.next_down(), debug)
        .unwrap();
    assert!(!preview.hit_regions().bounds().any(|(name, _)| name == "cue"));
    preview.render_composition(&device, &queue, &composition, exact, debug).unwrap();
    assert!(preview.hit_regions().bounds().any(|(name, _)| name == "cue"));

    let hero = preview.hit_regions().bounds().find(|(name, _)| *name == "hero").unwrap();
    assert!((hero.1.center().x - 32.).abs() < 0.001, "{hero:?}");
    assert!(!preview.hit_regions().bounds().any(|(name, _)| name == "arrival"));
    let [red, green, blue, _] = sample_pixel(
        &device,
        &queue,
        &SamplingPipeline::new(&device),
        preview.sample_view().unwrap(),
    );
    assert!(red > 200 && green < 50 && blue < 50, "midpoint pixel: {red} {green} {blue}");
    assert_no_validation_error(&device, scope);
}

#[test]
fn composition_preview_picks_only_painted_sources_at_whole_side_boundaries() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let mut preview = PreviewSurface::new(&device, &queue).unwrap();
    preview.set_dimensions(
        &device,
        SceneDimensions {
            width: 64,
            height: 64,
        },
    );
    let sampling = SamplingPipeline::new(&device);
    let debug = DebugRenderOptions {
        compute_hit_regions: true,
        ..Default::default()
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

    for (kind, hidden_time, visible_time, expected_after) in [
        ("fade", 0.0, 0.25, &["red", "blue"][..]),
        ("cut", 0.125, 0.25, &["blue"][..]),
        ("zoom_through", 0.25, 0.375, &["red", "blue"][..]),
    ] {
        let composition =
            build_composition(&FADE_COMPOSITION.replace("fade,", &format!("{kind},")));
        let start = composition.scene_start_times["To"];
        for (local, expected) in [(hidden_time, &["red"][..]), (visible_time, expected_after)] {
            let time = start + local;
            assert!(composition.evaluate(time).2.is_some(), "{kind} at {time}: fixture must blend");
            preview.render_composition(&device, &queue, &composition, time, debug).unwrap();
            let hit_labels =
                preview.hit_regions().bounds().map(|(label, _)| label).collect::<Vec<_>>();
            assert_eq!(hit_labels, expected, "{kind} at {time}");
            let pixel = sample_pixel(&device, &queue, &sampling, preview.sample_view().unwrap());
            assert_eq!(pixel[0] > 0, expected.contains(&"red"), "{kind} at {time}: {pixel:?}");
            assert_eq!(pixel[2] > 0, expected.contains(&"blue"), "{kind} at {time}: {pixel:?}");
        }
    }
    assert_no_validation_error(&device, scope);
}

#[test]
fn composition_preview_ignores_invisible_shared_title_at_fade_through_midpoint() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let composition = build_composition(
        r#"
# From
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 0.5 }
#0s
hero: Text, at: (32, 32), font_size: 40, text: "A", color: white, shared_id: "hero"
play To [fade, 400ms]
# To
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 0.5 }
#0s
arrival: Text, at: (32, 32), font_size: 40, text: "B", color: white, shared_id: "hero", shared_text_transition: "fade_through"
"#,
    );
    let mut preview = PreviewSurface::new(&device, &queue).unwrap();
    let size = SceneDimensions {
        width: 64,
        height: 64,
    };
    preview.set_dimensions(&device, size);
    let sampling = SamplingPipeline::new(&device);
    let debug = DebugRenderOptions {
        compute_hit_regions: true,
        ..Default::default()
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    for (time, visible) in [(0.25, true), (0.3, false), (0.35, true)] {
        preview.render_composition(&device, &queue, &composition, time, debug).unwrap();
        let pixels =
            sample_preview(&device, &queue, &sampling, preview.sample_view().unwrap(), size);
        assert_eq!(
            pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[0] > 10),
            visible,
            "title ink at {time}"
        );
        let hit = preview.hit_regions().bounds().any(|(label, bounds)| {
            label == "hero" && bounds.contains(kurbo::Point::new(32.0, 32.0))
        });
        assert_eq!(hit, visible, "title picking at {time}");
        assert!(!preview.hit_regions().bounds().any(|(label, _)| label == "arrival"));
    }
    assert_no_validation_error(&device, scope);
}

// Test real pixels and the same candidate function used by hover, left click,
// and the right-click context menu. Probe pixel centres, not AA boundaries.
fn assert_spatial_pick(
    preview: &PreviewSurface,
    pixels: &[u8],
    size: SceneDimensions,
    (x, y): (usize, usize),
    label: &str,
) {
    let index = 4 * (y * size.width as usize + x);
    let ink = [pixels[index], pixels[index + 1], pixels[index + 2]];
    let expected = match label {
        "from_actor" => 0,
        "hero" => 1,
        "to_actor" => 2,
        _ => panic!("no expected colour for {label}"),
    };
    assert!(
        ink[expected] > 30 && ink.iter().filter(|value| **value > 10).count() == 1,
        "point ({x}, {y}): expected only {label} ink, got {ink:?}"
    );
    let hits = crate::app::preview::selection::actors_at_point(
        preview.hit_regions(),
        kurbo::Point::new(x as f64 + 0.5, y as f64 + 0.5),
    );
    if label == "hero" {
        assert_eq!(
            hits.first().map(|hit| hit.label.as_str()),
            Some(label),
            "FLIP must remain on top of source actors"
        );
    } else {
        assert_eq!(
            hits.iter().map(|hit| hit.label.as_str()).collect::<Vec<_>>(),
            [label],
            "pick at ({x}, {y})"
        );
    }
}

fn spatial_composition(id: &str, from: &str, to: &str) -> Composition {
    build_composition(&format!(
        r#"
# From
config {{ colorscheme: "editorial-dark", canvas_size: (96, 64), duration: 0.5 }}
#0s
{from}
play To [{id}, 400ms]
# To
config {{ colorscheme: "editorial-dark", canvas_size: (96, 64), duration: 0.5 }}
#0s
{to}
"#
    ))
}

#[test]
fn composition_preview_hides_unpainted_wipe_hit_regions() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let size = SceneDimensions {
        width: 96,
        height: 64,
    };
    let debug = DebugRenderOptions {
        compute_hit_regions: true,
        ..Default::default()
    };
    let mut preview = PreviewSurface::new(&device, &queue).unwrap();
    preview.set_dimensions(&device, size);
    let sampling = SamplingPipeline::new(&device);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    for (id, time, from_point, to_point) in [
        ("wipe_left", 0.2, (84, 32), (12, 32)),
        ("wipe_right", 0.2, (12, 32), (84, 32)),
        ("wipe_up", 0.2, (48, 56), (48, 8)),
        ("wipe_down", 0.2, (48, 8), (48, 56)),
        ("iris", 0.3, (4, 4), (48, 32)),
        ("clock_wipe", 0.2, (24, 54), (72, 10)),
    ] {
        let composition = spatial_composition(
            id,
            r#"from_actor: Rect, at: (48, 32), size: (2000, 2000), color: hex_color("ff0000")"#,
            r#"to_actor: Rect, at: (48, 32), size: (2000, 2000), color: hex_color("0000ff")"#,
        );
        preview.render_composition(&device, &queue, &composition, time, debug).unwrap();
        let pixels =
            sample_preview(&device, &queue, &sampling, preview.sample_view().unwrap(), size);
        assert_spatial_pick(&preview, &pixels, size, from_point, "from_actor");
        assert_spatial_pick(&preview, &pixels, size, to_point, "to_actor");
    }
    assert_no_validation_error(&device, validation);
}

#[test]
fn composition_preview_picks_pushed_and_zoomed_positions_and_preserves_flip_priority() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let size = SceneDimensions {
        width: 96,
        height: 64,
    };
    let debug = DebugRenderOptions {
        compute_hit_regions: true,
        ..Default::default()
    };
    let mut preview = PreviewSurface::new(&device, &queue).unwrap();
    preview.set_dimensions(&device, size);
    let sampling = SamplingPipeline::new(&device);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    for (id, time, from_at, to_at, from_point, to_point) in [
        ("push_left", 0.3, (72, 32), (24, 32), (24, 32), (72, 32)),
        ("push_right", 0.3, (24, 32), (72, 32), (72, 32), (24, 32)),
        ("push_up", 0.3, (48, 48), (48, 16), (48, 16), (48, 48)),
        ("push_down", 0.3, (48, 16), (48, 48), (48, 48), (48, 16)),
        ("zoom_through", 0.4, (80, 32), (16, 32), (88, 32), (18, 32)),
    ] {
        let composition = spatial_composition(
            id,
            &format!(
                r#"from_actor: Rect, at: ({}, {}), size: (8, 8), color: hex_color("ff0000")"#,
                from_at.0, from_at.1
            ),
            &format!(
                r#"to_actor: Rect, at: ({}, {}), size: (8, 8), color: hex_color("0000ff")"#,
                to_at.0, to_at.1
            ),
        );
        preview.render_composition(&device, &queue, &composition, time, debug).unwrap();
        let pixels =
            sample_preview(&device, &queue, &sampling, preview.sample_view().unwrap(), size);
        assert_spatial_pick(&preview, &pixels, size, from_point, "from_actor");
        assert_spatial_pick(&preview, &pixels, size, to_point, "to_actor");
        if id == "zoom_through" {
            assert!(
                !preview
                    .hit_regions()
                    .actors_at(kurbo::Point::new(80.5, 32.5))
                    .any(|(_, label)| label == "from_actor")
            );
        }
    }
    let composition = spatial_composition(
        "wipe_left",
        r#"from_actor: Rect, at: (48, 32), size: (2000, 2000), color: hex_color("ff0000")
hero: Rect, at: (16, 16), size: (20, 20), fill_opacity: 0, stroke: hex_color("00ff00"), stroke_width: 4, shared_id: "tag""#,
        r#"to_actor: Rect, at: (48, 32), size: (2000, 2000), color: hex_color("0000ff")
arrival: Rect, at: (80, 16), size: (20, 20), fill_opacity: 0, stroke: hex_color("00ff00"), stroke_width: 4, shared_id: "tag""#,
    );
    preview.render_composition(&device, &queue, &composition, 0.3, debug).unwrap();
    let pixels = sample_preview(&device, &queue, &sampling, preview.sample_view().unwrap(), size);
    assert_spatial_pick(&preview, &pixels, size, (38, 16), "hero");
    let hole = pixels.as_chunks::<4>().0[16 * size.width as usize + 45];
    assert!(hole[2] > 30 && hole[1] < 10, "FLIP hole should show the source: {hole:?}");
    let picks: Vec<_> = preview
        .hit_regions()
        .actors_at(kurbo::Point::new(45.5, 16.5))
        .map(|(_, label)| label)
        .collect();
    assert_eq!(picks.first().copied(), Some("to_actor"));
    assert!(!picks.contains(&"hero"));
    assert_no_validation_error(&device, validation);
}

#[test]
fn same_named_actors_on_opposite_transition_sides_remain_distinct() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let size = SceneDimensions {
        width: 96,
        height: 64,
    };
    let composition = spatial_composition(
        "fade",
        r#"hero: Rect, at: (16, 32), size: (14, 14), color: hex_color("ff0000")"#,
        r#"hero: Rect, at: (80, 32), size: (14, 14), color: hex_color("0000ff")"#,
    );
    let mut preview = PreviewSurface::new(&device, &queue).unwrap();
    preview.set_dimensions(&device, size);
    preview
        .render_composition(
            &device,
            &queue,
            &composition,
            0.3,
            DebugRenderOptions {
                compute_hit_regions: true,
                ..Default::default()
            },
        )
        .unwrap();
    let pixels = sample_preview(
        &device,
        &queue,
        &SamplingPipeline::new(&device),
        preview.sample_view().unwrap(),
        size,
    );
    for (x, scene, channel) in [(16, "From", 0), (80, "To", 2)] {
        let pixel = pixels.as_chunks::<4>().0[32 * 96 + x];
        assert!(pixel[channel] > 30, "{scene} didn't paint: {pixel:?}");
        let hits: Vec<_> = preview
            .hit_regions()
            .actors_at(kurbo::Point::new(x as f64 + 0.5, 32.5))
            .collect();
        assert_eq!(hits, [(Some(scene), "hero")]);
    }
}

#[test]
fn canvas_picking_ignores_zero_opacity_and_the_unpainted_corner_of_a_mask() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let size = SceneDimensions {
        width: 64,
        height: 64,
    };
    let composition = build_composition(
        r#"
# Demo
config { colorscheme: "editorial-dark", canvas_size: (64, 64), duration: 1 }
#0s
ghost: Rect, at: (16, 10), size: (12, 12), color: hex_color("ff0000"), opacity: 0
cutout: Mask {
  clip_shape: Ellipse, at: (32, 42), size: (20, 20)
  ink: Rect, at: (32, 42), size: (58, 36), color: hex_color("ff0000")
}
"#,
    );
    let mut preview = PreviewSurface::new(&device, &queue).unwrap();
    preview.set_dimensions(&device, size);
    let debug = DebugRenderOptions {
        compute_hit_regions: true,
        ..Default::default()
    };
    // A second evaluation checks that cached subtrees preserve their clip geometry.
    for time in [0.0, 0.1] {
        preview.render_composition(&device, &queue, &composition, time, debug).unwrap();
        let pixels = sample_preview(
            &device,
            &queue,
            &SamplingPipeline::new(&device),
            preview.sample_view().unwrap(),
            size,
        );
        for (x, y, label, expected_visible) in [
            (16, 10, "ghost", false),
            (40, 50, "ink", false),
            (52, 42, "ink", false),
            (32, 42, "ink", true),
        ] {
            let point = kurbo::Point::new(x as f64 + 0.5, y as f64 + 0.5);
            let picked = preview.hit_regions().actors_at(point).any(|(_, name)| name == label);
            let ink = pixels.as_chunks::<4>().0[y * 64 + x][0];
            assert_eq!(ink > 100, expected_visible, "paint at {point:?}");
            assert_eq!(picked, expected_visible, "pick at {point:?}");
            if !expected_visible {
                assert!(
                    preview.hit_regions().actors_at(point).next().is_none(),
                    "invisible mask shell at {point:?}"
                );
            }
        }
    }
    assert!(composition.scenes["Demo"].timeline.has_actor("ghost"));
}

#[test]
fn push_transition_picks_nested_masks_in_source_coordinates() {
    let Some((device, queue)) = device_or_skip() else {
        return;
    };
    let size = SceneDimensions {
        width: 96,
        height: 64,
    };
    let composition = spatial_composition(
        "push_left",
        "",
        r#"outer: Mask {
  clip_shape: Rect, at: (18, 32), size: (18, 14)
  inner: Mask, clip: oval {
    oval: Ellipse, at: (20, 32), size: (20, 20)
    ink: Rect, at: (20, 32), size: (42, 30), color: hex_color("0000ff")
  }
}"#,
    );
    let mut preview = PreviewSurface::new(&device, &queue).unwrap();
    preview.set_dimensions(&device, size);
    preview
        .render_composition(
            &device,
            &queue,
            &composition,
            0.3,
            DebugRenderOptions {
                compute_hit_regions: true,
                ..Default::default()
            },
        )
        .unwrap();
    let pixels = sample_preview(
        &device,
        &queue,
        &SamplingPipeline::new(&device),
        preview.sample_view().unwrap(),
        size,
    );
    for (x, y, visible) in [
        (68, 32, true),
        (58, 38, false),
        (76, 32, false),
        (20, 32, false),
    ] {
        let at = kurbo::Point::new(x as f64 + 0.5, y as f64 + 0.5);
        assert_eq!(pixels.as_chunks::<4>().0[y * 96 + x][2] > 100, visible, "paint at {at:?}");
        assert_eq!(
            preview.hit_regions().actors_at(at).next(),
            visible.then_some((Some("To"), "ink")),
            "pick at {at:?}"
        );
    }
}
