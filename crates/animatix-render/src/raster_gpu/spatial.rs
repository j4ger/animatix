//! Opaque orthographic geometry. The supersampled color attachment stays on
//! the device; sampling it linearly resolves the four subpixel centers.
use animatix::scene::SpatialLayer;
use wgpu::{Device, TextureView, util::DeviceExt};

pub(super) struct SpatialGpu {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    empty: TextureView,
    slots: [Option<(TextureView, TextureView)>; 4],
}

fn attachment(device: &Device, width: u32, height: u32, depth: bool) -> TextureView {
    let format = if depth {
        wgpu::TextureFormat::Depth24Plus
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
    if !depth {
        usage |= wgpu::TextureUsages::TEXTURE_BINDING;
    }
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("Animatix spatial attachment"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

impl SpatialGpu {
    pub(super) fn new(device: &Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Animatix orthographic geometry"),
            source: wgpu::ShaderSource::Wgsl(include_str!("spatial.wgsl").into()),
        });
        const ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Float32x4,3=>Float32x4,4=>Float32];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Animatix spatial depth"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 56,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &ATTRS,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24Plus,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            empty: attachment(device, 1, 1, false),
            slots: Default::default(),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                min_filter: wgpu::FilterMode::Linear,
                mag_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
        }
    }

    pub(super) fn encode(
        &mut self,
        device: &Device,
        encoder: &mut wgpu::CommandEncoder,
        layer: &SpatialLayer,
        faces: &[Option<TextureView>],
        slot: usize,
    ) -> TextureView {
        let [w, h] = layer.size.map(|v| v * 2);
        let alloc = || (attachment(device, w, h, false), attachment(device, w, h, true));
        // Keep at most 32 MiB of reusable color/depth attachments. Evicting
        // a slot leaves any already encoded use alive through its own handles.
        let pair_bytes = u64::from(w) * u64::from(h) * 8;
        let mut bytes = pair_bytes;
        for (i, entry) in self.slots.iter_mut().enumerate() {
            if i != slot
                && let Some((view, _)) = entry
            {
                let used =
                    u64::from(view.texture().width()) * u64::from(view.texture().height()) * 8;
                if bytes + used > 32 * 1024 * 1024 {
                    *entry = None;
                } else {
                    bytes += used;
                }
            }
        }
        let (color, depth) = if let Some(entry) = self.slots.get_mut(slot) {
            let pair = entry.get_or_insert_with(alloc);
            if (pair.0.texture().width(), pair.0.texture().height()) != (w, h) {
                *pair = alloc();
            }
            pair.clone()
        } else {
            alloc()
        };
        let mut near = f64::NEG_INFINITY;
        let mut far = f64::INFINITY;
        for patch in &layer.patches {
            for p in patch.corners {
                near = near.max(p[2] + f64::from(patch.radius));
                far = far.min(p[2]);
            }
        }
        let scale = 0.9 / (near - far).max(1e-9);
        let mut vertices = Vec::<f32>::with_capacity(layer.patches.len() * 56);
        let bounds = layer.bounds;
        for patch in &layer.patches {
            for (i, [x, y, z]) in patch.corners.into_iter().enumerate() {
                vertices.extend([
                    (2. * (x - bounds.x0) / bounds.width() - 1.) as f32,
                    (1. - 2. * (y - bounds.y0) / bounds.height()) as f32,
                    ((near - z) * scale + 0.05) as f32,
                    (i % 2) as f32,
                    (i / 2) as f32,
                ]);
                vertices.extend(patch.color);
                vertices.extend(patch.light.unwrap_or_default());
                vertices.extend([
                    f32::from(patch.light.is_some()),
                    (f64::from(patch.radius) * scale) as f32,
                ]);
            }
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Spatial quads"),
            contents: bytemuck::cast_slice(&vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let layout = self.pipeline.get_bind_group_layout(0);
        let groups = faces
            .iter()
            .map(|face| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Spatial material"),
                    layout: &layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(
                                face.as_ref().unwrap_or(&self.empty),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                })
            })
            .collect::<Vec<_>>();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Animatix spatial depth"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, buffer.slice(..));
        for (i, group) in groups.iter().enumerate() {
            pass.set_bind_group(0, group, &[]);
            pass.draw(i as u32 * 4..i as u32 * 4 + 4, 0..1);
        }
        drop(pass);
        color
    }
}
