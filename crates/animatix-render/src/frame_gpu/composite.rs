use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use super::PixelRect;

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
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    layer_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
}

pub(super) struct CompositeLayer {
    pub(super) view: wgpu::TextureView,
    pub(super) rect: kurbo::Rect,
    pub(super) extent: [u32; 2],
}

impl Compositor {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        Self {
            shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Animatix Vello GPU composite"),
                source: wgpu::ShaderSource::Wgsl(
                    concat!(
                        include_str!("../raster_gpu/spatial_sample.wgsl"),
                        include_str!("composite.wgsl")
                    )
                    .into(),
                ),
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            pipelines: HashMap::new(),
            layer_pipelines: HashMap::new(),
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
        let pipeline = self.layer_pipelines.entry(format).or_insert_with(|| {
            pipeline(
                device,
                &self.shader,
                format,
                "fs_layer",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            )
        });
        let layout = pipeline.get_bind_group_layout(0);
        let mut pass = begin_pass(encoder, destination, clear);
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
                layout: &layout,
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
        let pipeline = self
            .pipelines
            .entry(format)
            .or_insert_with(|| pipeline(device, &self.shader, format, "fs", None));
        let uniform = uniform(device, &params);
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix Vello GPU composite inputs"),
            layout: &pipeline.get_bind_group_layout(0),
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
        let mut pass = begin_pass(encoder, destination, wgpu::Color::TRANSPARENT);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    fragment: &str,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Animatix Vello GPU composite"),
        layout: None,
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
    clear: wgpu::Color,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Animatix Vello GPU composite"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: destination,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}
