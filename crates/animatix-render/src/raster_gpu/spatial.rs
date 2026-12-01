//! Opaque orthographic geometry. Small layers retain a full 2× attachment;
//! larger layers resolve bounded 2× tiles to one full-density image.
#[path = "spatial_mesh.rs"]
mod mesh;
#[path = "spatial_pipeline.rs"]
mod setup;
use animatix::scene::{SpatialLayer, SpatialShape};
use std::ops::Range;
use wgpu::{Device, TextureView, util::DeviceExt};

const QUAD_WORDS: usize = 52;
const SECTION_PLANES: usize = 4;
const QUAD_BYTES: u64 = (QUAD_WORDS * size_of::<f32>()) as u64;
pub(super) const MAX_UNTILED_EXTENT: u32 = 1024;
const TILE_EXTENT: u32 = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RasterTile {
    origin: [u32; 2],
    size: [u32; 2],
}

fn raster_tiles(size: [u32; 2], max_extent: u32) -> Vec<RasterTile> {
    if size.contains(&0) || max_extent == 0 {
        return Vec::new();
    }
    let mut tiles = Vec::new();
    for y in (0..size[1]).step_by(max_extent as usize) {
        for x in (0..size[0]).step_by(max_extent as usize) {
            tiles.push(RasterTile {
                origin: [x, y],
                size: [max_extent.min(size[0] - x), max_extent.min(size[1] - y)],
            });
        }
    }
    tiles
}

fn tile_clip_transform(
    layer: &SpatialLayer,
    tile_origin: [u32; 2],
    tile_size: [u32; 2],
) -> ([f64; 2], [f64; 2]) {
    if tile_origin == [0, 0] && tile_size == layer.size {
        return ([2. / layer.bounds.width(), -2. / layer.bounds.height()], [-1., 1.]);
    }
    (
        [
            2. * f64::from(layer.size[0]) / (layer.bounds.width() * f64::from(tile_size[0])),
            -2. * f64::from(layer.size[1]) / (layer.bounds.height() * f64::from(tile_size[1])),
        ],
        [
            -1. - 2. * f64::from(tile_origin[0]) / f64::from(tile_size[0]),
            1. + 2. * f64::from(tile_origin[1]) / f64::from(tile_size[1]),
        ],
    )
}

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
    resolve: Option<wgpu::RenderPipeline>,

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
        const QUAD: [wgpu::VertexAttribute; 15] = wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x3,3=>Float32x3,4=>Float32x4,5=>Float32x4,6=>Float32x4,7=>Float32x3,8=>Float32x3,9=>Float32x3,10=>Float32x3,11=>Float32x4,12=>Float32x4,13=>Float32x4,14=>Float32x4];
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
            resolve: None,
        }
    }

    pub(super) fn encode(
        &mut self,
        device: &Device,
        encoder: &mut wgpu::CommandEncoder,
        layer: &SpatialLayer,
        faces: &[Option<TextureView>],
        slot: usize,
        tiled: bool,
    ) -> (TextureView, [u32; 2]) {
        if tiled {
            return self.encode_tiled(device, encoder, layer, faces, slot);
        }
        let extent = layer.size.map(|n| n * 2);
        let (color, depth) = self.attachments(device, extent, slot);
        let (buffer, batches) = self.batches(device, layer, faces, [0, 0], layer.size);
        self.draw_batches(encoder, &color, &depth, extent, buffer, &batches);
        (color, extent)
    }

    fn draw_batches(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: &TextureView,
        depth: &TextureView,
        extent: [u32; 2],
        buffer: Option<wgpu::Buffer>,
        batches: &[Batch],
    ) {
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
        pass.set_viewport(0., 0., extent[0] as f32, extent[1] as f32, 0., 1.);
        pass.set_scissor_rect(0, 0, extent[0], extent[1]);
        for batch in batches {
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
    }

    fn encode_tiled(
        &mut self,
        device: &Device,
        encoder: &mut wgpu::CommandEncoder,
        layer: &SpatialLayer,
        faces: &[Option<TextureView>],
        slot: usize,
    ) -> (TextureView, [u32; 2]) {
        let output = attachment(device, layer.size[0], layer.size[1], false);
        let (width, height) = (layer.size[0], layer.size[1]);
        if self.resolve.is_none() {
            self.resolve = Some(resolve_pipeline(device));
        }

        let limit = device.limits().max_texture_dimension_2d;
        let max_tile = TILE_EXTENT.min(limit / 2).max(1);
        let scratch_output = [max_tile.min(width), max_tile.min(height)];
        let scratch_extent = scratch_output.map(|n| n * 2);
        let (color, depth) = self.attachments(device, scratch_extent, slot);

        for (index, tile) in raster_tiles([width, height], max_tile).into_iter().enumerate() {
            let extent = [tile.size[0] * 2, tile.size[1] * 2];
            let (buffer, batches) = self.batches(device, layer, faces, tile.origin, tile.size);
            self.draw_batches(encoder, &color, &depth, extent, buffer, &batches);
            self.resolve_tile(
                device,
                encoder,
                &color,
                &output,
                [tile.origin[0], tile.origin[1], tile.size[0], tile.size[1]],
                [width, height],
                index == 0,
            );
        }
        (output, layer.size)
    }

    fn resolve_tile(
        &self,
        device: &Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &TextureView,
        destination: &TextureView,
        tile: [u32; 4],
        output_extent: [u32; 2],
        clear: bool,
    ) {
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Animatix spatial tile resolve parameters"),
            contents: bytemuck::cast_slice(&[
                tile[0] as f32,
                tile[1] as f32,
                tile[2] as f32,
                tile[3] as f32,
            ]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let pipeline = self.resolve.as_ref().expect("created before tile resolve");
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix spatial tile resolve"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        let load = if clear {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Animatix spatial tile resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: destination,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_viewport(0., 0., output_extent[0] as f32, output_extent[1] as f32, 0., 1.);
        pass.set_scissor_rect(tile[0], tile[1], tile[2], tile[3]);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..3, 0..1);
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
        tile_origin: [u32; 2],
        tile_size: [u32; 2],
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
        let (xy_scales, xy_offsets) = tile_clip_transform(layer, tile_origin, tile_size);
        let scales = [xy_scales[0], xy_scales[1], -scale];
        let origin = [bounds.x0, bounds.y0, near];
        let clip_offset = [xy_offsets[0], xy_offsets[1], 0.05];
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
                    let mut uniform = [0.; 24 + 4 * SECTION_PLANES];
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
                    for (index, plane) in
                        patch.section_planes.iter().take(SECTION_PLANES).enumerate()
                    {
                        let base = 24 + index * 4;
                        let shift = plane[0] * model_origin[0]
                            + plane[1] * model_origin[1]
                            + plane[2] * model_origin[2];
                        uniform[base..base + 4].copy_from_slice(&[
                            plane[0] as f32,
                            plane[1] as f32,
                            plane[2] as f32,
                            (plane[3] + shift) as f32,
                        ]);
                    }
                    for index in patch.section_planes.len().min(SECTION_PLANES)..SECTION_PLANES {
                        uniform[24 + index * 4 + 3] = 1.;
                    }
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
            for position in patch.clip_positions {
                vertices.extend(position.map(|value| value as f32));
            }
            for index in 0..SECTION_PLANES {
                let plane = patch.section_planes.get(index).copied().unwrap_or([0., 0., 0., 1.]);
                vertices.extend([
                    plane[0] as f32,
                    plane[1] as f32,
                    plane[2] as f32,
                    plane[3] as f32,
                ]);
            }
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

fn resolve_pipeline(device: &Device) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Animatix spatial tile resolve"),
        source: wgpu::ShaderSource::Wgsl(include_str!("spatial_resolve.wgsl").into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Animatix spatial tile resolve"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Rect;

    fn test_layer(size: [u32; 2]) -> SpatialLayer {
        SpatialLayer {
            bounds: Rect::new(-13.25, 4.75, 2037.25, 1037.75),
            size,
            patches: Vec::new(),
        }
    }

    #[test]
    fn tiles_partition_odd_spatial_extents_without_gaps_or_overlap() {
        let size = [2051, 1033];
        let tiles = raster_tiles(size, 1024);
        assert_eq!(tiles.len(), 6);
        assert_eq!(
            tiles.iter().map(|tile| tile.size[0] * tile.size[1]).sum::<u32>(),
            size[0] * size[1]
        );
        for tile in &tiles {
            assert!(tile.size[0] > 0 && tile.size[1] > 0);
            assert!(tile.origin[0] + tile.size[0] <= size[0]);
            assert!(tile.origin[1] + tile.size[1] <= size[1]);
        }
        for (index, a) in tiles.iter().enumerate() {
            for b in &tiles[index + 1..] {
                let overlaps_x =
                    a.origin[0] < b.origin[0] + b.size[0] && b.origin[0] < a.origin[0] + a.size[0];
                let overlaps_y =
                    a.origin[1] < b.origin[1] + b.size[1] && b.origin[1] < a.origin[1] + a.size[1];
                assert!(!(overlaps_x && overlaps_y), "overlapping tiles: {a:?}, {b:?}");
            }
        }
    }

    #[test]
    fn tile_projection_keeps_global_sample_positions_at_shared_edges() {
        let layer = test_layer([2051, 1033]);
        let world_x =
            |pixel: f64| layer.bounds.x0 + layer.bounds.width() * pixel / f64::from(layer.size[0]);
        let world_y =
            |pixel: f64| layer.bounds.y0 + layer.bounds.height() * pixel / f64::from(layer.size[1]);
        let pixel_x = |tile_origin: u32, tile_size: u32, world: f64| {
            let (scale, offset) = tile_clip_transform(&layer, [tile_origin, 0], [tile_size, 1024]);
            let clip = (world - layer.bounds.x0) * scale[0] + offset[0];
            f64::from(tile_origin) + (clip + 1.) * f64::from(tile_size) * 0.5
        };
        let pixel_y = |tile_origin: u32, tile_size: u32, world: f64| {
            let (scale, offset) = tile_clip_transform(&layer, [0, tile_origin], [1024, tile_size]);
            let clip = (world - layer.bounds.y0) * scale[1] + offset[1];
            f64::from(tile_origin) + (1. - clip) * f64::from(tile_size) * 0.5
        };

        for sample in [1023.25_f64, 1023.75, 1024., 1024.25, 2048.75] {
            let tile_origin = ((sample.floor() as u32) / 1024) * 1024;
            let tile_size = 1024.min(layer.size[0] - tile_origin);
            let restored = pixel_x(tile_origin, tile_size, world_x(sample));
            assert!((restored - sample).abs() < 1e-9, "x sample {sample}: {restored}");
        }
        for sample in [1023.25, 1023.75, 1024., 1024.25] {
            let tile_origin = if sample < 1024. { 0 } else { 1024 };
            let tile_size = 1024.min(layer.size[1] - tile_origin);
            let restored = pixel_y(tile_origin, tile_size, world_y(sample));
            assert!((restored - sample).abs() < 1e-9, "y sample {sample}: {restored}");
        }

        let boundary_x = world_x(1024.);
        let left = tile_clip_transform(&layer, [0, 0], [1024, 1024]);
        let right = tile_clip_transform(&layer, [1024, 0], [1024, 1024]);
        let left_edge = (boundary_x - layer.bounds.x0) * left.0[0] + left.1[0];
        let right_edge = (boundary_x - layer.bounds.x0) * right.0[0] + right.1[0];
        assert!((left_edge - 1.).abs() < 1e-9);
        assert!((right_edge + 1.).abs() < 1e-9);

        let boundary_y = world_y(1024.);
        let top = tile_clip_transform(&layer, [0, 0], [1024, 1024]);
        let bottom = tile_clip_transform(&layer, [0, 1024], [1024, 9]);
        let top_edge = (boundary_y - layer.bounds.y0) * top.0[1] + top.1[1];
        let bottom_edge = (boundary_y - layer.bounds.y0) * bottom.0[1] + bottom.1[1];
        assert!((top_edge + 1.).abs() < 1e-9);
        assert!((bottom_edge - 1.).abs() < 1e-9);
    }

    #[test]
    fn tile_resolve_samples_the_two_by_two_pixel_centres() {
        let source_texel =
            |tile_origin: f64, output_pixel_center: f64| (output_pixel_center - tile_origin) * 2.;
        assert_eq!(source_texel(0., 0.5), 1.);
        assert_eq!(source_texel(0., 1023.5), 2047.);
        assert_eq!(source_texel(1024., 1024.5), 1.);
        // Texture sampling subtracts half a texel, so coordinates 1 and
        // 2047 average the two interior subpixels of the output pixel.
        assert_eq!(source_texel(0., 0.5) - 0.5, 0.5);
        assert_eq!(source_texel(1024., 1024.5) - 0.5, 0.5);
    }
}
