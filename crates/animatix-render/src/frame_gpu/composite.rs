use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use super::PixelRect;

const OVER_SHADER: &str = r#"
@fragment
fn fs_over(vertex: Vertex) -> @location(0) vec4f {
    let point = vertex.position.xy;
    if any(point < params.clip.xy) || any(point >= params.clip.zw) {
        return vec4f(0.0);
    }
    let uv = (point - params.source.xy) / params.source.zw;
    let half_size = (params.clip.zw - params.clip.xy) * 0.5;
    let corner = min(params.settings.z, min(half_size.x, half_size.y));
    let q = abs(point - (params.clip.xy + half_size)) - half_size + corner;
    let distance = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - corner;
    let coverage = 1.0 - smoothstep(0.0, 1.0, distance);
    let foreground = textureSampleLevel(source_texture, linear_sampler, uv, 0.0);
    let alpha = coverage * params.settings.y;
    return foreground * alpha;
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub(super) struct Parameters {
    pub(super) clip: [f32; 4],
    pub(super) source: [f32; 4],
    pub(super) settings: [f32; 4],
}

pub(super) struct Compositor {
    shader: wgpu::ShaderModule,
    sampler: wgpu::Sampler,
    bind_group_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    layer_bind_group_layout: wgpu::BindGroupLayout,
    layer_pipeline_layout: wgpu::PipelineLayout,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    layer_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    over_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
}

pub(super) struct CompositeLayer {
    pub(super) view: wgpu::TextureView,
    pub(super) rect: kurbo::Rect,
    pub(super) extent: [u32; 2],
}

impl Compositor {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler_entry = wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Parameters>() as u64),
            },
            count: None,
        };
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix Vello GPU composite bind group layout"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                sampler_entry,
                uniform_entry,
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Animatix Vello GPU composite pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let layer_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Animatix Vello GPU composite layer bind group layout"),
                entries: &[texture_entry(1), sampler_entry, uniform_entry],
            });
        let layer_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Animatix Vello GPU composite layer pipeline layout"),
                bind_group_layouts: &[Some(&layer_bind_group_layout)],
                immediate_size: 0,
            });
        let shader_source = format!(
            "{}{}{}",
            include_str!("../raster_gpu/spatial_sample.wgsl"),
            include_str!("composite.wgsl"),
            OVER_SHADER,
        );
        Self {
            shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Animatix Vello GPU composite"),
                source: wgpu::ShaderSource::Wgsl(shader_source.into()),
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            bind_group_layout,
            pipeline_layout,
            layer_bind_group_layout,
            layer_pipeline_layout,
            pipelines: HashMap::new(),
            layer_pipelines: HashMap::new(),
            over_pipelines: HashMap::new(),
        }
    }

    /// Paint premultiplied layers in order, touching only their visible rectangles.
    pub(super) fn encode_layers(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[CompositeLayer],
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        clear: wgpu::Color,
    ) {
        self.encode_layers_with_load(
            device,
            encoder,
            layers,
            destination,
            format,
            wgpu::LoadOp::Clear(clear),
        );
    }

    /// Composite premultiplied layers onto existing `destination` pixels.
    pub(super) fn encode_layers_over(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[CompositeLayer],
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        self.encode_layers_with_load(
            device,
            encoder,
            layers,
            destination,
            format,
            wgpu::LoadOp::Load,
        );
    }

    fn encode_layers_with_load(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[CompositeLayer],
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        load: wgpu::LoadOp<wgpu::Color>,
    ) {
        let pipeline = self.layer_pipelines.entry(format).or_insert_with(|| {
            pipeline(
                device,
                &self.layer_pipeline_layout,
                &self.shader,
                format,
                "fs_layer",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            )
        });
        let mut pass = begin_pass(encoder, destination, load);
        pass.set_pipeline(pipeline);
        for layer in layers {
            let rect = layer.rect;
            let Some(scissor) = PixelRect::clipped(rect, destination) else {
                continue;
            };
            let aligned = rect.x0.fract() == 0. && rect.y0.fract() == 0.;
            let [width, height] = layer.extent.map(f64::from);
            let sampling = if aligned && rect.width() == width && rect.height() == height {
                1.
            } else if aligned && rect.width() * 2. == width && rect.height() * 2. == height {
                2.
            } else {
                0.
            };
            let params = Parameters {
                clip: [
                    rect.x0 as f32,
                    rect.y0 as f32,
                    rect.x1 as f32,
                    rect.y1 as f32,
                ],
                source: [
                    rect.x0 as f32,
                    rect.y0 as f32,
                    rect.width() as f32,
                    rect.height() as f32,
                ],
                settings: [sampling, 0., layer.extent[0] as f32, layer.extent[1] as f32],
            };
            let uniform = uniform(device, &params);
            let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Animatix composite layer"),
                layout: &self.layer_bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&layer.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: uniform.as_entire_binding(),
                    },
                ],
            });
            pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
            pass.set_bind_group(0, &bindings, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Blend a premultiplied source directly onto `destination` inside `clip`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_over_in_place(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        clip: kurbo::Rect,
        params: Parameters,
    ) {
        let Some(scissor) = PixelRect::clipped(clip, destination) else {
            return;
        };
        let pipeline = self.over_pipelines.entry(format).or_insert_with(|| {
            pipeline(
                device,
                &self.layer_pipeline_layout,
                &self.shader,
                format,
                "fs_over",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            )
        });
        let uniform = uniform(device, &params);
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix Vello GPU composite over inputs"),
            layout: &self.layer_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        let mut pass = begin_pass(encoder, destination, wgpu::LoadOp::Load);
        pass.set_pipeline(pipeline);
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..3, 0..1);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        base: &wgpu::TextureView,
        source: &wgpu::TextureView,
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        params: Parameters,
    ) {
        let pipeline = self.pipelines.entry(format).or_insert_with(|| {
            pipeline(device, &self.pipeline_layout, &self.shader, format, "fs", None)
        });
        let uniform = uniform(device, &params);
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix Vello GPU composite inputs"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(base),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        let mut pass =
            begin_pass(encoder, destination, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    fragment: &str,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Animatix Vello GPU composite"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn uniform(device: &wgpu::Device, params: &Parameters) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Animatix composite parameters"),
        contents: bytemuck::bytes_of(params),
        usage: wgpu::BufferUsages::UNIFORM,
    })
}

fn begin_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    destination: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Animatix Vello GPU composite"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: destination,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}
