//! Rasterize depth-tested geometry in destination-aligned 2× tiles.
#[path = "spatial_mesh.rs"]
mod mesh;
#[path = "spatial_pipeline.rs"]
mod setup;
use super::spatial_grid::SpatialGrid;
use animatix::scene::{
    SPATIAL_NEAR_W, SpatialLayer, SpatialPatch, SpatialShape, SpatialTexture, SpatialTextureFilter,
};
use kurbo::Affine;
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::ops::Range;
use wgpu::{Device, Queue, TextureView};

const QUAD_WORDS: usize = 56;
const SECTION_PLANES: usize = 4;
const QUAD_BYTES: u64 = (QUAD_WORDS * size_of::<f32>()) as u64;
const CROP_BYTES: u64 = (8 * size_of::<f32>()) as u64;
const MESH_UNIFORM_WORDS: usize = 40 + 4 * SECTION_PLANES;
const MESH_UNIFORM_BYTES: u64 = (MESH_UNIFORM_WORDS * size_of::<f32>()) as u64;
const INITIAL_MESH_SLOTS: usize = 64;
const INITIAL_CROP_SLOTS: usize = 64;
const MAX_BIND_GROUPS: usize = 256;
const TILE_EXTENT: u32 = 2048;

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

#[derive(Clone, PartialEq, Eq, Hash)]
struct MeshBindGroupKey {
    view: TextureView,
    sampler_index: Option<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActivePipeline {
    Quad(usize),
    MeshOpaque,
    MeshBlend,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveBindGroup<'a> {
    Quad(&'a wgpu::BindGroup, u32),
    Mesh(&'a wgpu::BindGroup, u32, u32),
}

enum Batch {
    Quads {
        range: Range<u32>,
        kind: usize,
        material: Option<wgpu::BindGroup>,
    },
    Mesh {
        buffer: wgpu::Buffer,
        group: Option<wgpu::BindGroup>,
        dyn_offset: u32,
        count: u32,
        translucent: bool,
    },
}

pub(super) struct SpatialGpu {
    quad_bgl: wgpu::BindGroupLayout,
    mesh_bgl: wgpu::BindGroupLayout,
    quads: [wgpu::RenderPipeline; 3],
    mesh: wgpu::RenderPipeline,
    mesh_blend: wgpu::RenderPipeline,
    geometry: mesh::MeshCache,
    blank: wgpu::BindGroup,
    mesh_blank_group: wgpu::BindGroup,
    blank_view: TextureView,
    sampler: wgpu::Sampler,
    mesh_samplers: [Option<wgpu::Sampler>; 36],

    // Bounded BindGroup caches keyed by texture view (+ sampler index for meshes).
    // Invalidated whenever the underlying dynamic uniform pool buffers grow.
    quad_bind_groups: HashMap<TextureView, wgpu::BindGroup>,
    mesh_bind_groups: HashMap<MeshBindGroupKey, wgpu::BindGroup>,

    // Reusable per-frame staging buffers (avoid per-draw create_buffer/create_bind_group).
    quad_vertex_buf: Option<wgpu::Buffer>,
    quad_vertex_cursor: u64,
    quad_vertex_scratch: Vec<f32>,
    crop_uniform_stride: u64,
    // Slot 0 permanently holds all-zero NO_CROP (WebGPU zero-initializes new buffers).
    crop_uniform_buf: wgpu::Buffer,
    crop_uniform_cursor: usize,
    crop_frame_slots: Vec<([u32; 8], u32)>,
    mesh_uniform_stride: u64,
    mesh_uniform_buf: wgpu::Buffer,
    mesh_uniform_cursor: usize,
    mesh_uniform_scratch: Vec<u8>,
    batches_scratch: Vec<Batch>,

    // Shared transient 4x MSAA color+depth (StoreOp::Discard after resolve) so
    // multiple spatial slots only retain their 1x resolved color (4 B/px).
    transient_msaa: Option<(TextureView, TextureView)>,
    slots: [Option<TextureView>; 4],
    resolve_outputs: [Option<TextureView>; 4],
}

fn attachment(
    device: &Device,
    width: u32,
    height: u32,
    depth: bool,
    sample_count: u32,
) -> TextureView {
    let format = if depth {
        wgpu::TextureFormat::Depth24Plus
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
    if !depth && sample_count == 1 {
        usage |= wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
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
            sample_count,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn create_mesh_uniform_buffer(device: &Device, slots: usize, stride: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Spatial mesh uniform pool"),
        size: (slots as u64) * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn create_crop_uniform_buffer(device: &Device, slots: usize, stride: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Spatial viewport clip pool"),
        size: (slots as u64) * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn create_mesh_bind_group(
    device: &Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buf: &wgpu::Buffer,
    view: &TextureView,
    sampler: &wgpu::Sampler,
    crop_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Spatial mesh view"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: uniform_buf,
                    offset: 0,
                    size: NonZeroU64::new(MESH_UNIFORM_BYTES),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: crop_buf,
                    offset: 0,
                    size: NonZeroU64::new(CROP_BYTES),
                }),
            },
        ],
    })
}

impl SpatialGpu {
    pub(super) fn new(device: &Device) -> Self {
        const QUAD: [wgpu::VertexAttribute; 15] = wgpu::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x4,4=>Float32x4,5=>Float32x4,6=>Float32x4,7=>Float32x3,8=>Float32x3,9=>Float32x3,10=>Float32x3,11=>Float32x4,12=>Float32x4,13=>Float32x4,14=>Float32x4];
        const MESH: [wgpu::VertexAttribute; 3] =
            wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x2];
        let quad_bgl = setup::quad_bind_group_layout(device);
        let quad_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Animatix spatial quad pipeline layout"),
            bind_group_layouts: &[Some(&quad_bgl)],
            immediate_size: 0,
        });
        let quads = [None, Some(false), Some(true)].map(|mode| {
            setup::pipeline(
                device,
                &quad_layout,
                concat!(include_str!("spatial_pbr.wgsl"), include_str!("spatial.wgsl")),
                wgpu::VertexBufferLayout {
                    array_stride: QUAD_BYTES,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &QUAD,
                },
                mode,
            )
        });
        let mesh_bgl = setup::mesh_bind_group_layout(device, MESH_UNIFORM_BYTES);
        let mesh_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Animatix spatial mesh pipeline layout"),
            bind_group_layouts: &[Some(&mesh_bgl)],
            immediate_size: 0,
        });
        let mesh_src = concat!(include_str!("spatial_pbr.wgsl"), include_str!("spatial_mesh.wgsl"));
        let mesh = setup::pipeline(
            device,
            &mesh_layout,
            mesh_src,
            wgpu::VertexBufferLayout {
                array_stride: 32,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &MESH,
            },
            None,
        );
        let mesh_blend = setup::pipeline(
            device,
            &mesh_layout,
            mesh_src,
            wgpu::VertexBufferLayout {
                array_stride: 32,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &MESH,
            },
            Some(true),
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let blank_view = attachment(device, 1, 1, false, 1);
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment.max(1));
        let crop_uniform_stride = (CROP_BYTES.div_ceil(align) * align).div_ceil(4) * 4;
        let crop_uniform_buf =
            create_crop_uniform_buffer(device, INITIAL_CROP_SLOTS, crop_uniform_stride);
        let blank = material(device, &quad_bgl, &sampler, &blank_view, &crop_uniform_buf);
        let mesh_uniform_stride = (MESH_UNIFORM_BYTES.div_ceil(align) * align).div_ceil(4) * 4;
        let mesh_uniform_buf =
            create_mesh_uniform_buffer(device, INITIAL_MESH_SLOTS, mesh_uniform_stride);
        let mesh_blank_group = create_mesh_bind_group(
            device,
            &mesh_bgl,
            &mesh_uniform_buf,
            &blank_view,
            &sampler,
            &crop_uniform_buf,
        );
        Self {
            quad_bgl,
            mesh_bgl,
            quads,
            mesh,
            mesh_blend,
            geometry: Default::default(),
            transient_msaa: None,
            slots: Default::default(),
            resolve_outputs: Default::default(),
            blank,
            mesh_blank_group,
            blank_view,
            sampler,
            mesh_samplers: std::array::from_fn(|_| None),
            quad_bind_groups: HashMap::new(),
            mesh_bind_groups: HashMap::new(),
            quad_vertex_buf: None,
            quad_vertex_cursor: 0,
            quad_vertex_scratch: Vec::new(),
            crop_uniform_stride,
            crop_uniform_buf,
            crop_uniform_cursor: 1,
            crop_frame_slots: Vec::new(),
            mesh_uniform_stride,
            mesh_uniform_buf,
            mesh_uniform_cursor: 0,
            mesh_uniform_scratch: Vec::new(),
            batches_scratch: Vec::new(),
        }
    }

    pub(super) fn begin_frame(&mut self) {
        self.quad_vertex_cursor = 0;
        self.crop_uniform_cursor = 1;
        self.crop_frame_slots.clear();
        self.mesh_uniform_cursor = 0;
    }

    fn alloc_crop_offset(&mut self, device: &Device, queue: &Queue, crop: Option<[f32; 8]>) -> u32 {
        let Some(rows) = crop else {
            return 0;
        };
        let bits = rows.map(f32::to_bits);
        if let Some(&(_, offset)) = self.crop_frame_slots.iter().find(|&&(b, _)| b == bits) {
            return offset;
        }
        let cap = (self.crop_uniform_buf.size() / self.crop_uniform_stride) as usize;
        if self.crop_uniform_cursor >= cap {
            let needed = self.crop_uniform_cursor + 1;
            let new_cap = if needed > 16_384 {
                INITIAL_CROP_SLOTS
            } else {
                needed.max(INITIAL_CROP_SLOTS).next_power_of_two()
            };
            self.crop_uniform_buf =
                create_crop_uniform_buffer(device, new_cap, self.crop_uniform_stride);
            self.blank = material(
                device,
                &self.quad_bgl,
                &self.sampler,
                &self.blank_view,
                &self.crop_uniform_buf,
            );
            self.mesh_blank_group = create_mesh_bind_group(
                device,
                &self.mesh_bgl,
                &self.mesh_uniform_buf,
                &self.blank_view,
                &self.sampler,
                &self.crop_uniform_buf,
            );
            self.quad_bind_groups.clear();
            self.mesh_bind_groups.clear();
            self.crop_frame_slots.clear();
            self.crop_uniform_cursor = 1;
        }
        let slot = self.crop_uniform_cursor;
        let byte_offset = (slot as u64) * self.crop_uniform_stride;
        queue.write_buffer(&self.crop_uniform_buf, byte_offset, bytemuck::cast_slice(&rows));
        self.crop_uniform_cursor = slot + 1;
        let dyn_offset = byte_offset as u32;
        self.crop_frame_slots.push((bits, dyn_offset));
        dyn_offset
    }

    fn quad_bind_group(&mut self, device: &Device, view: &TextureView) -> wgpu::BindGroup {
        if let Some(cached) = self.quad_bind_groups.get(view) {
            return cached.clone();
        }
        if self.quad_bind_groups.len() >= MAX_BIND_GROUPS {
            self.quad_bind_groups.clear();
        }
        let bg = material(device, &self.quad_bgl, &self.sampler, view, &self.crop_uniform_buf);
        self.quad_bind_groups.insert(view.clone(), bg.clone());
        bg
    }

    fn mesh_bind_group(
        &mut self,
        device: &Device,
        view: Option<&TextureView>,
        texture: Option<&SpatialTexture>,
    ) -> Option<wgpu::BindGroup> {
        if view.is_none() && texture.is_none() {
            return None;
        }
        let sampler_index = texture.map(mesh_sampler_index);
        let resolved_view = view.unwrap_or(&self.blank_view);
        let key = MeshBindGroupKey {
            view: resolved_view.clone(),
            sampler_index,
        };
        if let Some(cached) = self.mesh_bind_groups.get(&key) {
            return Some(cached.clone());
        }
        if self.mesh_bind_groups.len() >= MAX_BIND_GROUPS {
            self.mesh_bind_groups.clear();
        }
        let sampler = match texture {
            Some(texture) => mesh_sampler(device, &mut self.mesh_samplers, texture),
            None => &self.sampler,
        };
        let bg = create_mesh_bind_group(
            device,
            &self.mesh_bgl,
            &self.mesh_uniform_buf,
            resolved_view,
            sampler,
            &self.crop_uniform_buf,
        );
        self.mesh_bind_groups.insert(key, bg.clone());
        Some(bg)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut wgpu::CommandEncoder,
        layer: &SpatialLayer,
        faces: &[Option<TextureView>],
        slot: usize,
        grid: SpatialGrid,
        fuse_resolve: bool,
    ) -> (TextureView, [u32; 2]) {
        let [width, height] = grid.size();
        let max_tile = TILE_EXTENT.min(device.limits().max_texture_dimension_2d);
        let single = width <= max_tile && height <= max_tile;
        // Hardware 4x MSAA already provides 4 subpixel coverage samples per output
        // pixel, so rasterize at 1x native resolution instead of 2x SSAA + 4x MSAA
        // (16x overwork), cutting fragment invocations and MSAA VRAM by 4x and
        // letting 1080p render in a single tile.
        let scratch_extent = [max_tile.min(width), max_tile.min(height)];
        let (msaa_color, color, depth) = self.attachments(device, scratch_extent, slot);
        let exact_match = color.texture().width() == width && color.texture().height() == height;
        let output = if single && (fuse_resolve || exact_match) {
            None
        } else {
            Some(self.resolve_output(device, [width, height], slot))
        };
        for tile in raster_tiles(grid.size(), max_tile) {
            let extent = tile.size;
            let crop = grid.crop(layer.bounds, tile.origin, tile.size);
            let crop_dyn_offset = self.alloc_crop_offset(device, queue, crop);
            let buffer = self.batches(device, queue, layer, faces, grid, tile);
            self.draw_batches(
                encoder,
                &msaa_color,
                &color,
                &depth,
                extent,
                buffer,
                crop_dyn_offset,
            );
            // Release per-tile Buffer/BindGroup handles while keeping Vec capacity.
            self.batches_scratch.clear();
            if let Some(output) = &output {
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: color.texture(),
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: output.texture(),
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: tile.origin[0],
                            y: tile.origin[1],
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: tile.size[0],
                        height: tile.size[1],
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        match output {
            Some(output) => (output, grid.size()),
            None => (color, scratch_extent),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_batches(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        msaa_color: &TextureView,
        resolve_color: &TextureView,
        depth: &TextureView,
        extent: [u32; 2],
        buffer: Option<(wgpu::Buffer, u64)>,
        crop_dyn_offset: u32,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Animatix spatial depth"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: msaa_color,
                depth_slice: None,
                resolve_target: Some(resolve_color),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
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
        let mut active_pipeline: Option<ActivePipeline> = None;
        let mut active_bind_group: Option<ActiveBindGroup<'_>> = None;
        let mut active_vertex_buffer: Option<(&wgpu::Buffer, u64)> = None;
        for batch in &self.batches_scratch {
            match batch {
                Batch::Quads {
                    range,
                    kind,
                    material,
                } => {
                    let (vbuf, base_offset) = buffer.as_ref().unwrap();
                    let pipeline = ActivePipeline::Quad(*kind);
                    if active_pipeline != Some(pipeline) {
                        pass.set_pipeline(&self.quads[*kind]);
                        active_pipeline = Some(pipeline);
                    }
                    let offset = *base_offset + u64::from(range.start) * QUAD_BYTES;
                    if active_vertex_buffer != Some((vbuf, offset)) {
                        pass.set_vertex_buffer(0, vbuf.slice(offset..));
                        active_vertex_buffer = Some((vbuf, offset));
                    }
                    let bg = material.as_ref().unwrap_or(&self.blank);
                    let bind_group = ActiveBindGroup::Quad(bg, crop_dyn_offset);
                    if active_bind_group != Some(bind_group) {
                        pass.set_bind_group(0, bg, &[crop_dyn_offset]);
                        active_bind_group = Some(bind_group);
                    }
                    pass.draw(0..6, 0..range.end - range.start);
                },
                Batch::Mesh {
                    buffer,
                    group,
                    dyn_offset,
                    count,
                    translucent,
                } => {
                    let pipeline = if *translucent {
                        ActivePipeline::MeshBlend
                    } else {
                        ActivePipeline::MeshOpaque
                    };
                    if active_pipeline != Some(pipeline) {
                        pass.set_pipeline(if *translucent {
                            &self.mesh_blend
                        } else {
                            &self.mesh
                        });
                        active_pipeline = Some(pipeline);
                    }
                    if active_vertex_buffer != Some((buffer, 0)) {
                        pass.set_vertex_buffer(0, buffer.slice(..));
                        active_vertex_buffer = Some((buffer, 0));
                    }
                    let bg = group.as_ref().unwrap_or(&self.mesh_blank_group);
                    let bind_group = ActiveBindGroup::Mesh(bg, *dyn_offset, crop_dyn_offset);
                    if active_bind_group != Some(bind_group) {
                        pass.set_bind_group(0, bg, &[*dyn_offset, crop_dyn_offset]);
                        active_bind_group = Some(bind_group);
                    }
                    pass.draw(0..*count, 0..1);
                },
            }
        }
        drop(pass);
    }

    fn resolve_output(&mut self, device: &Device, [w, h]: [u32; 2], slot: usize) -> TextureView {
        let output_bytes = u64::from(w) * u64::from(h) * 4;
        let mut bytes = output_bytes;
        for (i, entry) in self.resolve_outputs.iter_mut().enumerate() {
            if i != slot
                && let Some(view) = entry
            {
                let used =
                    u64::from(view.texture().width()) * u64::from(view.texture().height()) * 4;
                if bytes + used > 64 * 1024 * 1024 {
                    *entry = None;
                } else {
                    bytes += used;
                }
            }
        }
        if let Some(entry) = self.resolve_outputs.get_mut(slot) {
            let view = entry.get_or_insert_with(|| attachment(device, w, h, false, 1));
            if (view.texture().width(), view.texture().height()) != (w, h) {
                *view = attachment(device, w, h, false, 1);
            }
            view.clone()
        } else {
            attachment(device, w, h, false, 1)
        }
    }

    fn attachments(
        &mut self,
        device: &Device,
        size: [u32; 2],
        slot: usize,
    ) -> (TextureView, TextureView, TextureView) {
        // Use the same texture coordinates in the pooled and independently
        // retained passes. Filtering at an RGBA8 rounding boundary can change
        // when otherwise identical samples use different texture extents.
        let limit = device.limits().max_texture_dimension_2d;
        let [w, h] = size.map(|n| (n.div_ceil(64) * 64).min(limit));
        let (msaa_color, depth) = match &mut self.transient_msaa {
            Some((mc, d)) if mc.texture().width() == w && mc.texture().height() == h => {
                (mc.clone(), d.clone())
            },
            slot_msaa => {
                let pair = (attachment(device, w, h, false, 4), attachment(device, w, h, true, 4));
                *slot_msaa = Some(pair.clone());
                pair
            },
        };
        // Keep at most 64 MiB of reusable 1x resolved color attachments (4 B/px).
        let color_bytes = u64::from(w) * u64::from(h) * 4;
        let mut bytes = color_bytes;
        for (i, entry) in self.slots.iter_mut().enumerate() {
            if i != slot
                && let Some(view) = entry
            {
                let used =
                    u64::from(view.texture().width()) * u64::from(view.texture().height()) * 4;
                if bytes + used > 64 * 1024 * 1024 {
                    *entry = None;
                } else {
                    bytes += used;
                }
            }
        }
        let color = if let Some(entry) = self.slots.get_mut(slot) {
            let view = entry.get_or_insert_with(|| attachment(device, w, h, false, 1));
            if (view.texture().width(), view.texture().height()) != (w, h) {
                *view = attachment(device, w, h, false, 1);
            }
            view.clone()
        } else {
            attachment(device, w, h, false, 1)
        };
        (msaa_color, color, depth)
    }

    fn batches(
        &mut self,
        device: &Device,
        queue: &Queue,
        layer: &SpatialLayer,
        faces: &[Option<TextureView>],
        grid: SpatialGrid,
        tile: RasterTile,
    ) -> Option<(wgpu::Buffer, u64)> {
        let mut near = f64::NEG_INFINITY;
        let mut far = f64::INFINITY;
        let mut mesh_count = 0usize;
        for patch in &layer.patches {
            if let SpatialShape::Mesh { data, .. } = &patch.shape
                && !data.triangles.is_empty()
            {
                mesh_count += 1;
            }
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
        if mesh_count > 0 {
            let needed = self.mesh_uniform_cursor + mesh_count;
            let cap = (self.mesh_uniform_buf.size() / self.mesh_uniform_stride) as usize;
            if needed > cap {
                let new_cap = if needed > 16_384 {
                    mesh_count.max(INITIAL_MESH_SLOTS).next_power_of_two()
                } else {
                    needed.max(INITIAL_MESH_SLOTS).next_power_of_two()
                };
                self.mesh_uniform_buf =
                    create_mesh_uniform_buffer(device, new_cap, self.mesh_uniform_stride);
                self.mesh_blank_group = create_mesh_bind_group(
                    device,
                    &self.mesh_bgl,
                    &self.mesh_uniform_buf,
                    &self.blank_view,
                    &self.sampler,
                    &self.crop_uniform_buf,
                );
                self.mesh_bind_groups.clear();
                self.mesh_uniform_cursor = 0;
            }
            let staging_bytes = mesh_count * self.mesh_uniform_stride as usize;
            self.mesh_uniform_scratch.clear();
            self.mesh_uniform_scratch.resize(staging_bytes, 0);
        }
        let mesh_base_slot = self.mesh_uniform_cursor;
        let mut mesh_index = 0usize;

        let depth = ClipDepth::new(layer.inverse_distance, near, far);
        let projection = grid.clip(tile.origin, tile.size);
        let [a, b, c, d, tx, ty] = projection.as_coeffs();
        self.quad_vertex_scratch.clear();
        self.batches_scratch.clear();
        for (patch, view) in layer.patches.iter().zip(faces) {
            let mut light = None;
            let mut params = [0., -1., 0., 0.];
            let mut kind = patch.translucent.map_or(0, |equal| 1 + usize::from(equal));
            match &patch.shape {
                SpatialShape::Mesh { data, .. } => {
                    if !data.triangles.is_empty() {
                        self.push_mesh_batch(
                            device,
                            patch,
                            view.as_ref(),
                            &depth,
                            projection,
                            mesh_base_slot,
                            mesh_index,
                        );
                        mesh_index += 1;
                    }
                    continue;
                },
                SpatialShape::Plane { include_equal } => {
                    kind = 1 + usize::from(*include_equal);
                    params[2] = 1.;
                },
                SpatialShape::Sphere {
                    radius,
                    light: illumination,
                    material: mat,
                } => {
                    params[0] = (f64::from(*radius) * depth.scale) as f32;
                    params[1] = mat.metallic;
                    params[2] = mat.roughness;
                    params[3] = mat.rim;
                    light = *illumination;
                },
                SpatialShape::Stroke { span } => {
                    params[1] = *span;
                    for i in 0..2 {
                        let z = patch.corners[i][2];
                        params[2 + i] = (depth.z(z) / depth.w(z)) as f32;
                    }
                },
                SpatialShape::Face => {},
            }
            let start = (self.quad_vertex_scratch.len() / QUAD_WORDS) as u32;
            for [x, y, z] in patch.corners {
                let w = depth.w(z);
                self.quad_vertex_scratch.extend([
                    (a * x + c * y + tx * w) as f32,
                    (b * x + d * y + ty * w) as f32,
                    depth.z(z) as f32,
                    w as f32,
                ]);
            }
            self.quad_vertex_scratch.extend(patch.color);
            self.quad_vertex_scratch.extend(light.unwrap_or_default());
            self.quad_vertex_scratch.push(f32::from(light.is_some()));
            self.quad_vertex_scratch.extend(params);
            for position in patch.clip_positions {
                self.quad_vertex_scratch.extend(position.map(|value| value as f32));
            }
            for index in 0..SECTION_PLANES {
                let plane = patch.section_planes.get(index).copied().unwrap_or([0., 0., 0., 1.]);
                self.quad_vertex_scratch.extend([
                    plane[0] as f32,
                    plane[1] as f32,
                    plane[2] as f32,
                    plane[3] as f32,
                ]);
            }
            let material = view.as_ref().map(|view| self.quad_bind_group(device, view));
            if let Some(Batch::Quads {
                range,
                kind: prev_kind,
                material: prev_material,
            }) = self.batches_scratch.last_mut()
                && *prev_kind == kind
                && *prev_material == material
            {
                range.end += 1;
            } else {
                self.batches_scratch.push(Batch::Quads {
                    range: start..start + 1,
                    kind,
                    material,
                });
            }
        }
        if mesh_index > 0 {
            let base_byte = (mesh_base_slot as u64) * self.mesh_uniform_stride;
            let upload_len = mesh_index * self.mesh_uniform_stride as usize;
            queue.write_buffer(
                &self.mesh_uniform_buf,
                base_byte,
                &self.mesh_uniform_scratch[..upload_len],
            );
            self.mesh_uniform_cursor = mesh_base_slot + mesh_index;
        }
        if self.quad_vertex_scratch.is_empty() {
            None
        } else {
            let bytes: &[u8] = bytemuck::cast_slice(&self.quad_vertex_scratch);
            let byte_len = bytes.len() as u64;
            let needs_alloc = match &self.quad_vertex_buf {
                Some(buf) => self.quad_vertex_cursor + byte_len > buf.size(),
                None => true,
            };
            if needs_alloc {
                let total = self.quad_vertex_cursor + byte_len;
                let alloc_size = if total > 16 << 20 {
                    byte_len.max(64 * QUAD_BYTES).next_power_of_two()
                } else {
                    total.max(64 * QUAD_BYTES).next_power_of_two()
                };
                self.quad_vertex_buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Spatial projected geometry pool"),
                    size: alloc_size,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
                self.quad_vertex_cursor = 0;
            }
            let buf = self.quad_vertex_buf.as_ref().unwrap();
            let base_offset = self.quad_vertex_cursor;
            queue.write_buffer(buf, base_offset, bytes);
            self.quad_vertex_cursor += byte_len;
            Some((buf.clone(), base_offset))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_mesh_batch(
        &mut self,
        device: &Device,
        patch: &SpatialPatch,
        view: Option<&TextureView>,
        depth: &ClipDepth,
        projection: Affine,
        mesh_base_slot: usize,
        mesh_index: usize,
    ) {
        let SpatialShape::Mesh {
            data,
            rows,
            light,
            view_dir,
            material: mat,
            texture,
        } = &patch.shape
        else {
            return;
        };
        let prefix = data.prefix.as_ref().filter(|prefix| {
            prefix.triangle_count > 0
                && prefix.triangle_count < data.triangles.len()
                && prefix.triangle_count <= prefix.data.triangles.len()
        });
        let model_origin = prefix.map_or(data.buffer_origin, |prefix| prefix.data.buffer_origin);
        let mut uniform = [0.0f32; MESH_UNIFORM_WORDS];
        uniform[..16].copy_from_slice(&depth.mesh_rows(*rows, model_origin, projection));
        uniform[16..20].copy_from_slice(&patch.color);
        uniform[20..23].copy_from_slice(&light.unwrap_or_default());
        uniform[23] = f32::from(light.is_some());
        uniform[24] = f32::from(texture.is_some());
        uniform[25] = f32::from(
            texture.as_ref().is_some_and(|texture| texture.filter[0] != texture.filter[1]),
        );
        uniform[26] = f32::from(data.two_sided);
        uniform[27] = mat.metallic;
        uniform[28] = mat.roughness;
        uniform[29] = mat.rim;
        uniform[30] = mat.emissive;
        uniform[31] = f32::from(mat.pattern as u8);
        uniform[32..35].copy_from_slice(view_dir);
        uniform[35] = f32::from(
            patch
                .section_planes
                .iter()
                .any(|p| p[0].is_finite() && (p[0] != 0. || p[1] != 0. || p[2] != 0.)),
        );
        mesh_section_planes(
            &mut uniform[36..36 + 4 * SECTION_PLANES],
            &patch.section_planes,
            model_origin,
        );
        uniform[36 + 4 * SECTION_PLANES] = mat.pattern_phase;

        let stride = self.mesh_uniform_stride as usize;
        let dst_start = mesh_index * stride;
        let uniform_bytes: &[u8] = bytemuck::cast_slice(&uniform);
        self.mesh_uniform_scratch[dst_start..dst_start + uniform_bytes.len()]
            .copy_from_slice(uniform_bytes);
        let dyn_offset = ((mesh_base_slot + mesh_index) as u64 * self.mesh_uniform_stride) as u32;

        let translucent =
            patch.translucent.is_some() || (patch.color[3] > 0.0 && patch.color[3] < 1.0);
        let group = self.mesh_bind_group(device, view, texture.as_ref());
        let (buffer, count) = if let Some(prefix) = prefix {
            self.batches_scratch.push(Batch::Mesh {
                buffer: self.geometry.buffer(device, &prefix.data),
                group: group.clone(),
                dyn_offset,
                count: prefix.triangle_count as u32 * 3,
                translucent,
            });
            (
                mesh::pack_triangles(device, data, prefix.triangle_count, model_origin),
                data.triangles.len() - prefix.triangle_count,
            )
        } else {
            (self.geometry.buffer(device, data), data.triangles.len())
        };
        if count > 0 {
            self.batches_scratch.push(Batch::Mesh {
                buffer,
                group,
                dyn_offset,
                count: count as u32 * 3,
                translucent,
            });
        }
    }
}

struct ClipDepth {
    inverse_distance: f64,
    near: f64,
    scale: f64,
    bias: f64,
}

impl ClipDepth {
    fn new(inverse_distance: f64, near: f64, far: f64) -> Self {
        let clip = (1. - SPATIAL_NEAR_W) / inverse_distance;
        let bias = if near >= clip { 0. } else { 0.05 };
        let near = near.min(clip);
        let scale = 0.9 / ((near - far) / (1. - inverse_distance * far)).max(1e-9);
        Self {
            inverse_distance,
            near,
            scale,
            bias,
        }
    }

    fn w(&self, z: f64) -> f64 {
        1. - self.inverse_distance * z
    }

    fn z(&self, depth: f64) -> f64 {
        (self.near - depth) * self.scale + self.bias * self.w(depth)
    }

    fn mesh_rows(&self, rows: [[f64; 4]; 3], origin: [f64; 3], projection: Affine) -> [f32; 16] {
        let [a, b, c, d, tx, ty] = projection.as_coeffs();
        let [x, y, z] = rows.map(|mut row| {
            // A mesh reveal shares the full mesh's origin before f32 conversion.
            row[3] += (0..3).map(|j| row[j] * origin[j]).sum::<f64>();
            row
        });
        let w = [
            -self.inverse_distance * z[0],
            -self.inverse_distance * z[1],
            -self.inverse_distance * z[2],
            self.w(z[3]),
        ];
        let clip = [
            std::array::from_fn(|i| a * x[i] + c * y[i] + tx * w[i]),
            std::array::from_fn(|i| b * x[i] + d * y[i] + ty * w[i]),
            [0, 1, 2, 3].map(|i| {
                if i == 3 {
                    self.z(z[i])
                } else {
                    -z[i] * self.scale + self.bias * w[i]
                }
            }),
            w,
        ];
        std::array::from_fn(|i| clip[i / 4][i % 4] as f32)
    }
}

fn mesh_section_planes(planes: &mut [f32], sections: &[[f64; 4]], origin: [f64; 3]) {
    for (index, plane) in planes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if let Some([a, b, c, d]) = sections.get(index).copied() {
            let shift = a * origin[0] + b * origin[1] + c * origin[2];
            *plane = [a as f32, b as f32, c as f32, (d + shift) as f32];
        } else {
            plane[3] = 1.;
        }
    }
}

fn mesh_sampler_index(texture: &SpatialTexture) -> u8 {
    let [x, y] = texture.wrap.map(|mode| mode as usize);
    let nearest = |filter| usize::from(filter == SpatialTextureFilter::Nearest);
    ((x * 3 + y) * 4 + nearest(texture.filter[0]) * 2 + nearest(texture.filter[1])) as u8
}

fn mesh_sampler<'a>(
    device: &Device,
    samplers: &'a mut [Option<wgpu::Sampler>; 36],
    texture: &SpatialTexture,
) -> &'a wgpu::Sampler {
    use wgpu::AddressMode;
    let [u, v] = texture.wrap.map(|mode| match mode {
        peniko::Extend::Pad => AddressMode::ClampToEdge,
        peniko::Extend::Repeat => AddressMode::Repeat,
        peniko::Extend::Reflect => AddressMode::MirrorRepeat,
    });
    let [min_filter, mag_filter] = texture.filter.map(|filter| match filter {
        SpatialTextureFilter::Linear => wgpu::FilterMode::Linear,
        SpatialTextureFilter::Nearest => wgpu::FilterMode::Nearest,
    });
    let index = usize::from(mesh_sampler_index(texture));
    samplers[index].get_or_insert_with(|| {
        device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: u,
            address_mode_v: v,
            min_filter,
            mag_filter,
            ..Default::default()
        })
    })
}

fn material(
    device: &Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    view: &TextureView,
    crop_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Spatial artwork"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: crop_buf,
                    offset: 0,
                    size: NonZeroU64::new(CROP_BYTES),
                }),
            },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Rect;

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
        use kurbo::Affine;
        #[cfg(test)]
        use kurbo::Point;
        let bounds = Rect::new(-13.25, 4.75, 2037.25, 1037.75);
        let placement = Affine::translate((13.625, -4.4375));
        let grid = SpatialGrid::new(bounds, placement, [3000, 2000], 1.).unwrap();
        assert_eq!(grid.size(), [2051, 1034]);
        for tile in raster_tiles(grid.size(), 1024) {
            let projection = grid.clip(tile.origin, tile.size);
            for x in [0.25, f64::from(tile.size[0]) - 0.25] {
                for y in [0.75, f64::from(tile.size[1]) - 0.75] {
                    let pixel =
                        Point::new(x + f64::from(tile.origin[0]), y + f64::from(tile.origin[1]));
                    let clip = projection * (placement.inverse() * pixel);
                    assert!(((clip.x + 1.) * f64::from(tile.size[0]) / 2. - x).abs() < 1e-9);
                    assert!(((1. - clip.y) * f64::from(tile.size[1]) / 2. - y).abs() < 1e-9);
                }
            }
        }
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

    #[test]
    fn crop_pool_deduplicates_within_frame_grows_and_invalidates_bind_groups() {
        let Some((device, queue)) =
            pollster::block_on(crate::test_support::create_headless_device("spatial crop pool"))
        else {
            return;
        };
        let mut spatial = SpatialGpu::new(&device);
        let stride = spatial.crop_uniform_stride as u32;
        assert_eq!(spatial.alloc_crop_offset(&device, &queue, None), 0);

        let crop_a = [1., 0., 0., 1., 0., 1., 0., 0.];
        let crop_b = [0.5, 0., 0., 1., 0., 0.5, 0., 0.];
        let off_a = spatial.alloc_crop_offset(&device, &queue, Some(crop_a));
        assert_eq!(off_a, stride);
        // Same crop in the same frame reuses the slot without advancing cursor.
        assert_eq!(spatial.alloc_crop_offset(&device, &queue, Some(crop_a)), off_a);
        assert_eq!(spatial.crop_uniform_cursor, 2);
        let off_b = spatial.alloc_crop_offset(&device, &queue, Some(crop_b));
        assert_eq!(off_b, stride * 2);
        assert_eq!(spatial.crop_uniform_cursor, 3);

        // Populate bind group caches and verify growth invalidates them.
        let view = attachment(&device, 4, 4, false, 1);
        let qbg1 = spatial.quad_bind_group(&device, &view);
        assert_eq!(spatial.quad_bind_group(&device, &view), qbg1);
        let mbg1 = spatial.mesh_bind_group(&device, Some(&view), None).unwrap();
        assert_eq!(spatial.mesh_bind_group(&device, Some(&view), None).unwrap(), mbg1);
        assert_eq!(spatial.quad_bind_groups.len(), 1);
        assert_eq!(spatial.mesh_bind_groups.len(), 1);

        // Force crop_uniform_buf growth beyond INITIAL_CROP_SLOTS.
        for i in 0..INITIAL_CROP_SLOTS {
            let rows = [i as f32 + 2.0, 0., 0., 1., 0., 1., 0., 0.];
            spatial.alloc_crop_offset(&device, &queue, Some(rows));
        }
        assert!(spatial.crop_uniform_buf.size() > (INITIAL_CROP_SLOTS as u64) * u64::from(stride));
        assert!(spatial.quad_bind_groups.is_empty());
        assert!(spatial.mesh_bind_groups.is_empty());
        assert_ne!(spatial.quad_bind_group(&device, &view), qbg1);

        // begin_frame resets crop pool cursor and per-frame dedup table.
        spatial.begin_frame();
        assert_eq!(spatial.crop_uniform_cursor, 1);
        assert!(spatial.crop_frame_slots.is_empty());
        assert_eq!(spatial.alloc_crop_offset(&device, &queue, Some(crop_a)), stride);
    }

    #[test]
    fn textured_quads_coalesce_by_bind_group_and_kind() {
        let Some((device, queue)) =
            pollster::block_on(crate::test_support::create_headless_device("spatial quad batch"))
        else {
            return;
        };
        let mut spatial = SpatialGpu::new(&device);
        let view_a = attachment(&device, 4, 4, false, 1);
        let view_b = attachment(&device, 4, 4, false, 1);
        let make_patch = |translucent: Option<bool>| SpatialPatch {
            corners: [[0., 0., 0.], [10., 0., 0.], [0., 10., 0.], [10., 10., 0.]],
            color: [1., 1., 1., 1.],
            shape: SpatialShape::Face,
            section_planes: Vec::new(),
            clip_positions: [[0.; 3]; 4],
            artwork: None,
            translucent,
        };
        let layer = SpatialLayer {
            bounds: Rect::new(0., 0., 64., 64.),
            size: [64, 64],
            quality: 1.0,
            inverse_distance: 0.0,
            patches: vec![
                make_patch(None),
                make_patch(None),
                make_patch(None),
                make_patch(Some(true)),
                make_patch(Some(true)),
            ],
        };
        let faces = vec![
            Some(view_a.clone()),
            Some(view_a.clone()),
            Some(view_b.clone()),
            Some(view_b.clone()),
            Some(view_b.clone()),
        ];
        let grid = SpatialGrid::new(layer.bounds, Affine::IDENTITY, [64, 64], 1.0).unwrap();
        let tile = RasterTile {
            origin: [0, 0],
            size: [64, 64],
        };
        let buf = spatial.batches(&device, &queue, &layer, &faces, grid, tile);
        assert!(buf.is_some());
        // Patches 0..2 share (kind=0, view_a), patch 2 is (kind=0, view_b),
        // patches 3..5 share (kind=2, view_b) => 3 coalesced batches instead of 5.
        assert_eq!(spatial.batches_scratch.len(), 3);
        match &spatial.batches_scratch[0] {
            Batch::Quads { range, kind, .. } => {
                assert_eq!(*range, 0..2);
                assert_eq!(*kind, 0);
            },
            _ => panic!("expected quad batch 0"),
        }
        match &spatial.batches_scratch[1] {
            Batch::Quads { range, kind, .. } => {
                assert_eq!(*range, 2..3);
                assert_eq!(*kind, 0);
            },
            _ => panic!("expected quad batch 1"),
        }
        match &spatial.batches_scratch[2] {
            Batch::Quads { range, kind, .. } => {
                assert_eq!(*range, 3..5);
                assert_eq!(*kind, 2);
            },
            _ => panic!("expected quad batch 2"),
        }
        assert_eq!(spatial.quad_bind_groups.len(), 2);
    }
}
