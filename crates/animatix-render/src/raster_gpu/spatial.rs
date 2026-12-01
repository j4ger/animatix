//! Opaque orthographic geometry. The supersampled color attachment stays on
//! the device; sampling it linearly resolves the four subpixel centers.
#[path = "spatial_mesh.rs"]
mod mesh;
#[path = "spatial_pipeline.rs"]
mod setup;
use animatix::scene::{SpatialLayer, SpatialShape};
use std::ops::Range;
use wgpu::{Device, TextureView, util::DeviceExt};

const QUAD_WORDS: usize = 24;
const QUAD_BYTES: u64 = (QUAD_WORDS * size_of::<f32>()) as u64;

enum Batch {
    Quads {
        range: Range<u32>,
        kind: usize,
        material: Option<wgpu::BindGroup>,
    },
    Mesh {
        buffer: wgpu::Buffer,
        group: wgpu::BindGroup,
        count: u32,
    },
}

pub(super) struct SpatialGpu {
    quads: [wgpu::RenderPipeline; 3],
    mesh: wgpu::RenderPipeline,
    geometry: mesh::MeshCache,
    blank: wgpu::BindGroup,
    blank_view: TextureView,
    sampler: wgpu::Sampler,
    mesh_samplers: [Option<wgpu::Sampler>; 9],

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
        const QUAD: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x3,3=>Float32x3,4=>Float32x4,5=>Float32x4,6=>Float32x4];
        const MESH: [wgpu::VertexAttribute; 3] =
            wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x2];
        let quads = [None, Some(false), Some(true)].map(|mode| {
            setup::pipeline(
                device,
                include_str!("spatial.wgsl"),
                wgpu::VertexBufferLayout {
                    array_stride: QUAD_BYTES,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &QUAD,
                },
                mode,
            )
        });
        let mesh = setup::pipeline(
            device,
            include_str!("spatial_mesh.wgsl"),
            wgpu::VertexBufferLayout {
                array_stride: 32,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &MESH,
            },
            None,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let blank_view = attachment(device, 1, 1, false);
        let blank = material(device, &quads[0], &sampler, &blank_view);
        Self {
            quads,
            mesh,
            geometry: Default::default(),
            slots: Default::default(),
            blank,
            blank_view,
            sampler,
            mesh_samplers: Default::default(),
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
        let [width, height] = layer.size.map(|n| n * 2);
        let (color, depth) = self.attachments(device, [width, height], slot);
        let (buffer, batches) = self.batches(device, layer, faces);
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
        pass.set_viewport(0., 0., width as f32, height as f32, 0., 1.);
        pass.set_scissor_rect(0, 0, width, height);
        for batch in &batches {
            match batch {
                Batch::Quads {
                    range,
                    kind,
                    material,
                } => {
                    pass.set_pipeline(&self.quads[*kind]);
                    let offset = u64::from(range.start) * QUAD_BYTES;
                    pass.set_vertex_buffer(0, buffer.as_ref().unwrap().slice(offset..));
                    pass.set_bind_group(0, material.as_ref().unwrap_or(&self.blank), &[]);
                    pass.draw(0..6, 0..range.end - range.start);
                },
                Batch::Mesh {
                    buffer,
                    group,
                    count,
                } => {
                    pass.set_pipeline(&self.mesh);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.set_bind_group(0, group, &[]);
                    pass.draw(0..*count, 0..1);
                },
            }
        }
        drop(pass);
        color
    }
    fn attachments(
        &mut self,
        device: &Device,
        size: [u32; 2],
        slot: usize,
    ) -> (TextureView, TextureView) {
        // Bucket transient attachment capacity while retaining the exact
        // viewport and sampling region. Cached finished layers use exact size.
        let [w, h] = if slot < self.slots.len() {
            let limit = device.limits().max_texture_dimension_2d;
            size.map(|n| (n.div_ceil(64) * 64).min(limit))
        } else {
            size
        };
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
        if let Some(entry) = self.slots.get_mut(slot) {
            let pair = entry.get_or_insert_with(alloc);
            if (pair.0.texture().width(), pair.0.texture().height()) != (w, h) {
                *pair = alloc();
            }
            pair.clone()
        } else {
            alloc()
        }
    }

    fn batches(
        &mut self,
        device: &Device,
        layer: &SpatialLayer,
        faces: &[Option<TextureView>],
    ) -> (Option<wgpu::Buffer>, Vec<Batch>) {
        let mut near = f64::NEG_INFINITY;
        let mut far = f64::INFINITY;
        for patch in &layer.patches {
            for p in patch.corners {
                near = near.max(
                    p[2] + match patch.shape {
                        SpatialShape::Sphere { radius, .. } => f64::from(radius),
                        _ => 0.,
                    },
                );
                far = far.min(p[2]);
            }
        }
        let scale = 0.9 / (near - far).max(1e-9);
        let bounds = layer.bounds;
        let scales = [2. / bounds.width(), -2. / bounds.height(), -scale];
        let origin = [bounds.x0, bounds.y0, near];
        let clip_offset = [-1., 1., 0.05];
        let clip = |axis: usize, v: f64| (v - origin[axis]) * scales[axis] + clip_offset[axis];
        let mut vertices = Vec::new();
        let mut batches = Vec::new();
        for (patch, view) in layer.patches.iter().zip(faces) {
            let mut light = None;
            let mut params = [0., -1., 0., 0.];
            let mut kind = 0;
            match &patch.shape {
                SpatialShape::Mesh {
                    data,
                    rows,
                    light,
                    texture,
                } => {
                    let prefix = data.prefix.as_ref().filter(|prefix| {
                        prefix.triangle_count > 0
                            && prefix.triangle_count < data.triangles.len()
                            && prefix.triangle_count <= prefix.data.triangles.len()
                    });
                    let model_origin =
                        prefix.map_or(data.buffer_origin, |prefix| prefix.data.buffer_origin);
                    let mut uniform = [0.; 24];
                    for i in 0..3 {
                        let mut row = rows[i].map(|v| v * scales[i]);
                        // Place f32 vertices near their model origin. A sweep
                        // shares that origin across all reveal positions.
                        let at_origin =
                            rows[i][3] + (0..3).map(|j| rows[i][j] * model_origin[j]).sum::<f64>();
                        row[3] = clip(i, at_origin);
                        uniform[4 * i..4 * i + 4].copy_from_slice(&row.map(|v| v as f32));
                    }
                    uniform[12..16].copy_from_slice(&patch.color);
                    uniform[16..19].copy_from_slice(&light.unwrap_or_default());
                    uniform[19] = f32::from(light.is_some());
                    uniform[20] = f32::from(texture.is_some());
                    let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("Spatial mesh view"),
                        contents: bytemuck::cast_slice(&uniform),
                        usage: wgpu::BufferUsages::UNIFORM,
                    });
                    let sampler = texture.as_ref().map_or(&self.sampler, |texture| {
                        mesh_sampler(device, &mut self.mesh_samplers, texture.wrap)
                    });
                    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("Spatial mesh view"),
                        layout: &self.mesh.get_bind_group_layout(0),
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: params.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(
                                    view.as_ref().unwrap_or(&self.blank_view),
                                ),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::Sampler(sampler),
                            },
                        ],
                    });
                    let (buffer, count) = if let Some(prefix) = prefix {
                        batches.push(Batch::Mesh {
                            buffer: self.geometry.buffer(device, &prefix.data),
                            group: group.clone(),
                            count: prefix.triangle_count as u32 * 3,
                        });
                        (
                            mesh::pack_triangles(device, data, prefix.triangle_count, model_origin),
                            data.triangles.len() - prefix.triangle_count,
                        )
                    } else {
                        (self.geometry.buffer(device, data), data.triangles.len())
                    };
                    batches.push(Batch::Mesh {
                        buffer,
                        group,
                        count: count as u32 * 3,
                    });
                    continue;
                },
                SpatialShape::Plane { include_equal } => kind = 1 + usize::from(*include_equal),
                SpatialShape::Sphere {
                    radius,
                    light: illumination,
                } => {
                    params[0] = (f64::from(*radius) * scale) as f32;
                    light = *illumination;
                },
                SpatialShape::Stroke { span } => {
                    params[1] = *span;
                    for i in 0..2 {
                        params[2 + i] = clip(2, patch.corners[i][2]) as f32;
                    }
                },
                SpatialShape::Face => {},
            }
            let start = (vertices.len() / QUAD_WORDS) as u32;
            for point in patch.corners {
                vertices.extend([0, 1, 2].map(|axis| clip(axis, point[axis]) as f32));
            }
            vertices.extend(patch.color);
            vertices.extend(light.unwrap_or_default());
            vertices.push(f32::from(light.is_some()));
            vertices.extend(params);
            if view.is_none()
                && kind == 0
                && let Some(Batch::Quads {
                    range,
                    kind: 0,
                    material: None,
                }) = batches.last_mut()
            {
                range.end += 1;
            } else {
                let material =
                    view.as_ref().map(|v| material(device, &self.quads[kind], &self.sampler, v));
                batches.push(Batch::Quads {
                    range: start..start + 1,
                    kind,
                    material,
                });
            }
        }
        let buffer = (!vertices.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Spatial projected geometry"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        (buffer, batches)
    }
}

fn mesh_sampler<'a>(
    device: &Device,
    samplers: &'a mut [Option<wgpu::Sampler>; 9],
    wrap: [peniko::Extend; 2],
) -> &'a wgpu::Sampler {
    use wgpu::AddressMode;
    let [u, v] = wrap.map(|mode| match mode {
        peniko::Extend::Pad => AddressMode::ClampToEdge,
        peniko::Extend::Repeat => AddressMode::Repeat,
        peniko::Extend::Reflect => AddressMode::MirrorRepeat,
    });
    samplers[wrap[0] as usize * 3 + wrap[1] as usize].get_or_insert_with(|| {
        device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: u,
            address_mode_v: v,
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        })
    })
}

fn material(
    device: &Device,
    pipeline: &wgpu::RenderPipeline,
    sampler: &wgpu::Sampler,
    view: &TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Spatial artwork"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}
