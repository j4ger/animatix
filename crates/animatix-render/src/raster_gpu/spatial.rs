//! Rasterize depth-tested geometry in destination-aligned 2× tiles.
#[path = "spatial_analytic.rs"]
mod analytic;
#[path = "spatial_dof.rs"]
mod dof;
#[path = "spatial_materials.rs"]
mod materials;
#[path = "spatial_mesh.rs"]
mod mesh;
#[path = "near_clip.rs"]
mod near_clip;
#[path = "spatial_pipeline.rs"]
mod setup;
#[path = "spatial_shadows.rs"]
mod shadows;
use super::spatial_grid::SpatialGrid;
use animatix::scene::{SpatialLayer, SpatialPatch, SpatialShape, SpatialTexture};
use kurbo::Affine;
use materials::{
    MESH_SAMPLER_COUNT, attachment, create_crop_uniform_buffer, create_mesh_bind_group,
    create_mesh_uniform_buffer, material, mesh_sampler, mesh_sampler_index,
};
use near_clip::{ClipDepth, QUAD_WORDS, SECTION_PLANES, emit_quad_instances, mesh_section_planes};
use std::collections::HashMap;
use std::ops::Range;
use wgpu::{Device, Queue, TextureView};
pub(super) const QUAD_BYTES: u64 = (QUAD_WORDS * size_of::<f32>()) as u64;
pub(super) const CROP_BYTES: u64 = (8 * size_of::<f32>()) as u64;
const MESH_UNIFORM_WORDS: usize = 60 + 4 * SECTION_PLANES;
pub(super) const MESH_UNIFORM_BYTES: u64 = (MESH_UNIFORM_WORDS * size_of::<f32>()) as u64;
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
    Analytic(usize),
    MeshOpaque,
    MeshBlend,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveBindGroup<'a> {
    Quad(&'a wgpu::BindGroup, u32),
    Analytic(u32, u32),
    Mesh(&'a wgpu::BindGroup, u32, u32),
}

pub(super) enum Batch {
    Quads {
        range: Range<u32>,
        kind: usize,
        material: Option<wgpu::BindGroup>,
    },
    Analytic {
        dyn_offset: u32,
        kind: usize,
    },
    Mesh {
        buffer: wgpu::Buffer,
        group: Option<wgpu::BindGroup>,
        dyn_offset: u32,
        vertices: Range<u32>,
        translucent: bool,
    },
}

pub(super) struct SpatialGpu {
    quad_bgl: wgpu::BindGroupLayout,
    analytic_bgl: wgpu::BindGroupLayout,
    mesh_bgl: wgpu::BindGroupLayout,
    quads: [wgpu::RenderPipeline; 4],
    analytic: [wgpu::RenderPipeline; 3],
    mesh: wgpu::RenderPipeline,
    mesh_blend: wgpu::RenderPipeline,
    shadows: shadows::ShadowGpu,
    dof: dof::DofGpu,
    geometry: mesh::MeshCache,
    blank: wgpu::BindGroup,
    analytic_group: wgpu::BindGroup,
    mesh_blank_group: wgpu::BindGroup,
    blank_view: TextureView,
    sampler: wgpu::Sampler,
    mesh_samplers: [Option<wgpu::Sampler>; MESH_SAMPLER_COUNT],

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
    analytic_uniform_stride: u64,
    analytic_uniform_buf: wgpu::Buffer,
    analytic_uniform_cursor: usize,
    analytic_uniform_scratch: Vec<u8>,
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

impl SpatialGpu {
    pub(super) fn new(device: &Device) -> Self {
        const QUAD: [wgpu::VertexAttribute; 16] = wgpu::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x4,4=>Float32x4,5=>Float32x4,6=>Float32x4,7=>Float32x4,8=>Float32x4,9=>Float32x4,10=>Float32x4,11=>Float32x4,12=>Float32x4,13=>Float32x4,14=>Float32x4,15=>Float32x3];
        const MESH: [wgpu::VertexAttribute; 3] =
            wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x2];
        let shadows = shadows::ShadowGpu::new(device);
        let quad_bgl = setup::quad_bind_group_layout(device);
        let quad_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Animatix spatial quad pipeline layout"),
            bind_group_layouts: &[Some(&quad_bgl), Some(&shadows.sample_bgl)],
            immediate_size: 0,
        });
        let quads = [
            setup::DepthPassMode::Opaque,
            setup::DepthPassMode::BlendLess,
            setup::DepthPassMode::BlendLessEqual,
            setup::DepthPassMode::BlendGreater,
        ]
        .map(|mode| {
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
        let analytic_bgl = analytic::analytic_bind_group_layout(device);
        let analytic =
            analytic::create_analytic_pipelines(device, &analytic_bgl, &shadows.sample_bgl);
        let mesh_bgl = setup::mesh_bind_group_layout(device, MESH_UNIFORM_BYTES);
        let mesh_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Animatix spatial mesh pipeline layout"),
            bind_group_layouts: &[Some(&mesh_bgl), Some(&shadows.sample_bgl)],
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
            setup::DepthPassMode::Opaque,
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
            setup::DepthPassMode::BlendLessEqual,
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
        let analytic_uniform_stride =
            (analytic::ANALYTIC_UNIFORM_BYTES.div_ceil(align) * align).div_ceil(4) * 4;
        let analytic_uniform_buf = analytic::create_analytic_uniform_buffer(
            device,
            analytic::INITIAL_ANALYTIC_SLOTS,
            analytic_uniform_stride,
        );
        let analytic_group = analytic::create_analytic_bind_group(
            device,
            &analytic_bgl,
            &analytic_uniform_buf,
            &crop_uniform_buf,
        );
        let mesh_uniform_stride = (MESH_UNIFORM_BYTES.div_ceil(align) * align).div_ceil(4) * 4;
        let mesh_uniform_buf =
            create_mesh_uniform_buffer(device, INITIAL_MESH_SLOTS, mesh_uniform_stride);
        let dof = dof::DofGpu::new(device, &quad_bgl, &analytic_bgl, &mesh_bgl, &QUAD, &MESH);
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
            analytic_bgl,
            mesh_bgl,
            quads,
            analytic,
            mesh,
            mesh_blend,
            shadows,
            dof,
            geometry: Default::default(),
            transient_msaa: None,
            slots: Default::default(),
            resolve_outputs: Default::default(),
            blank,
            analytic_group,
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
            analytic_uniform_stride,
            analytic_uniform_buf,
            analytic_uniform_cursor: 0,
            analytic_uniform_scratch: Vec::new(),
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
        self.analytic_uniform_cursor = 0;
        self.mesh_uniform_cursor = 0;
        self.shadows.begin_frame();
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
            self.analytic_group = analytic::create_analytic_bind_group(
                device,
                &self.analytic_bgl,
                &self.analytic_uniform_buf,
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
        // Allocate point-lights/fog slot BEFORE prepare() so any buffer growth
        // rebuilds shadow bind groups before shadow_bg is cloned.
        let dof_active = layer.dof.is_active();
        let (depth_decode, ref_z, depth_near, depth_far) = if layer.fog.is_active() || dof_active {
            let mut near = f64::NEG_INFINITY;
            let mut far = f64::INFINITY;
            for patch in &layer.patches {
                if let SpatialShape::Sphere {
                    camera_center,
                    radius,
                    ..
                } = patch.shape
                {
                    let r = f64::from(radius);
                    near = near.max(camera_center[2] + r);
                    far = far.min(camera_center[2] - r);
                } else {
                    for p in patch.corners {
                        near = near.max(p[2]);
                        far = far.min(p[2]);
                    }
                }
            }
            let (dd, rz) = ClipDepth::new(layer.inverse_distance, near, far).fog_decode_params();
            (dd, rz, near, far)
        } else {
            ([0.0; 4], 0.0, 0.0, -1.0)
        };
        if dof_active {
            self.dof.write_coc_uniform(
                queue,
                slot,
                layer.dof,
                depth_decode,
                ref_z,
                depth_near,
                depth_far,
            );
        }
        let point_lights_offset = self.shadows.alloc_point_lights_offset(
            device,
            queue,
            layer.point_lights,
            layer.fog,
            depth_decode,
            ref_z,
        );
        let shadow_bg =
            self.shadows.prepare(device, queue, encoder, layer, &mut self.geometry).clone();
        let lighting_offset = self.shadows.lighting_offset(layer.lighting);
        let mut any_translucent = false;
        for tile in raster_tiles(grid.size(), max_tile) {
            let extent = tile.size;
            let crop = grid.crop(layer.bounds, tile.origin, tile.size);
            let crop_dyn_offset = self.alloc_crop_offset(device, queue, crop);
            let buffer = self.batches(device, queue, layer, faces, grid, tile);
            let has_translucent = dof_active
                && self.batches_scratch.iter().any(|b| {
                    matches!(
                        b,
                        Batch::Mesh {
                            translucent: true,
                            ..
                        } | Batch::Analytic { kind: 1.., .. }
                    )
                });
            any_translucent |= has_translucent;
            self.draw_batches(
                encoder,
                &msaa_color,
                &color,
                &depth,
                &shadow_bg,
                lighting_offset,
                point_lights_offset,
                extent,
                buffer.as_ref(),
                crop_dyn_offset,
                has_translucent,
            );
            if has_translucent {
                let depth_size = [depth.texture().width(), depth.texture().height()];
                let (trans_msaa, trans_res) = self.dof.ensure_trans_color_tile(device, depth_size);
                self.draw_translucent_batches(
                    encoder,
                    &trans_msaa,
                    &trans_res,
                    &depth,
                    &shadow_bg,
                    lighting_offset,
                    point_lights_offset,
                    extent,
                    crop_dyn_offset,
                );
                if !single {
                    self.dof.copy_trans_color_tile(
                        device,
                        encoder,
                        tile.origin,
                        extent,
                        [width, height],
                    );
                }
            }
            if dof_active {
                self.dof.draw_coc_tile(
                    device,
                    encoder,
                    &self.batches_scratch,
                    buffer.as_ref(),
                    &self.blank,
                    &self.analytic_group,
                    &self.mesh_blank_group,
                    crop_dyn_offset,
                    slot,
                    extent,
                    tile.origin,
                    !single,
                    [width, height],
                    has_translucent,
                );
            }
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
        let (resolved, resolved_extent) = match output {
            Some(output) => (output, grid.size()),
            None => (color, scratch_extent),
        };
        if dof_active {
            let dof_view = self.dof.apply_gather(
                device,
                queue,
                encoder,
                &resolved,
                resolved_extent,
                slot,
                !single,
                layer.dof.blur,
                any_translucent,
            );
            (dof_view, resolved_extent)
        } else {
            (resolved, resolved_extent)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_batches(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        msaa_color: &TextureView,
        resolve_color: &TextureView,
        depth: &TextureView,
        shadow_bg: &wgpu::BindGroup,
        lighting_offset: u32,
        point_lights_offset: u32,
        extent: [u32; 2],
        buffer: Option<&(wgpu::Buffer, u64)>,
        crop_dyn_offset: u32,
        split_translucent: bool,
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
                    store: if split_translucent {
                        wgpu::StoreOp::Store
                    } else {
                        wgpu::StoreOp::Discard
                    },
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_viewport(0., 0., extent[0] as f32, extent[1] as f32, 0., 1.);
        pass.set_scissor_rect(0, 0, extent[0], extent[1]);
        pass.set_bind_group(1, shadow_bg, &[lighting_offset, point_lights_offset]);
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
                    let Some((vbuf, base_offset)) = buffer else {
                        continue;
                    };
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
                Batch::Analytic { dyn_offset, kind } => {
                    if split_translucent && *kind > 0 {
                        continue;
                    }
                    let pipeline = ActivePipeline::Analytic(*kind);
                    if active_pipeline != Some(pipeline) {
                        pass.set_pipeline(&self.analytic[*kind]);
                        active_pipeline = Some(pipeline);
                    }
                    let bind_group = ActiveBindGroup::Analytic(*dyn_offset, crop_dyn_offset);
                    if active_bind_group != Some(bind_group) {
                        pass.set_bind_group(
                            0,
                            &self.analytic_group,
                            &[*dyn_offset, crop_dyn_offset],
                        );
                        active_bind_group = Some(bind_group);
                    }
                    pass.draw(0..6, 0..1);
                },
                Batch::Mesh {
                    buffer,
                    group,
                    dyn_offset,
                    vertices,
                    translucent,
                } => {
                    if split_translucent && *translucent {
                        continue;
                    }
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
                    pass.draw(vertices.clone(), 0..1);
                },
            }
        }
        drop(pass);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_translucent_batches(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        msaa_color: &TextureView,
        resolve_color: &TextureView,
        depth: &TextureView,
        shadow_bg: &wgpu::BindGroup,
        lighting_offset: u32,
        point_lights_offset: u32,
        extent: [u32; 2],
        crop_dyn_offset: u32,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Animatix spatial separate translucency"),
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
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_viewport(0., 0., extent[0] as f32, extent[1] as f32, 0., 1.);
        pass.set_scissor_rect(0, 0, extent[0], extent[1]);
        pass.set_bind_group(1, shadow_bg, &[lighting_offset, point_lights_offset]);
        let mut active_pipeline: Option<ActivePipeline> = None;
        let mut active_bind_group: Option<ActiveBindGroup<'_>> = None;
        let mut active_vertex_buffer: Option<(&wgpu::Buffer, u64)> = None;
        for batch in &self.batches_scratch {
            match batch {
                Batch::Analytic { dyn_offset, kind } if *kind > 0 => {
                    let pipeline = ActivePipeline::Analytic(*kind);
                    if active_pipeline != Some(pipeline) {
                        pass.set_pipeline(&self.analytic[*kind]);
                        active_pipeline = Some(pipeline);
                    }
                    let bind_group = ActiveBindGroup::Analytic(*dyn_offset, crop_dyn_offset);
                    if active_bind_group != Some(bind_group) {
                        pass.set_bind_group(
                            0,
                            &self.analytic_group,
                            &[*dyn_offset, crop_dyn_offset],
                        );
                        active_bind_group = Some(bind_group);
                    }
                    pass.draw(0..6, 0..1);
                },
                Batch::Mesh {
                    buffer,
                    group,
                    dyn_offset,
                    vertices,
                    translucent: true,
                } => {
                    let pipeline = ActivePipeline::MeshBlend;
                    if active_pipeline != Some(pipeline) {
                        pass.set_pipeline(&self.mesh_blend);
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
                    pass.draw(vertices.clone(), 0..1);
                },
                _ => {},
            }
        }
        drop(pass);
    }

    const ATTACHMENT_POOL_BUDGET_BYTES: u64 = 64 * 1024 * 1024;

    fn resolve_output(&mut self, device: &Device, [w, h]: [u32; 2], slot: usize) -> TextureView {
        let output_bytes = u64::from(w) * u64::from(h) * 4;
        let mut bytes = output_bytes;
        for (i, entry) in self.resolve_outputs.iter_mut().enumerate() {
            if i != slot
                && let Some(view) = entry
            {
                let used =
                    u64::from(view.texture().width()) * u64::from(view.texture().height()) * 4;
                if bytes + used > Self::ATTACHMENT_POOL_BUDGET_BYTES {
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

    pub(super) fn clear_attachments(&mut self) {
        self.transient_msaa = None;
        self.slots = Default::default();
        self.resolve_outputs = Default::default();
        self.dof.clear_attachments();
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
        let [w, h] = size.map(|n| (n.div_ceil(128) * 128).min(limit));
        // Grow pooled attachments monotonically (high-water mark) so orbiting 3D
        // bounds shrinking across a 64px bucket boundary do not churn TextureViews
        // and miss compositor bind-group caches. Keep MSAA, depth, and resolved
        // color attachments identically sized for WebGPU render-pass validity.
        // 4x MSAA Rgba8Unorm (16 B/px) + 4x MSAA Depth24Plus (>=16 B/px) = 32 B/px.
        const MSAA_BYTES_PER_PIXEL: u64 = 32;
        let (alloc_w, alloc_h, msaa_color, depth) = match &mut self.transient_msaa {
            Some((mc, d))
                if mc.texture().width() >= w
                    && mc.texture().height() >= h
                    && u64::from(mc.texture().width())
                        * u64::from(mc.texture().height())
                        * MSAA_BYTES_PER_PIXEL
                        <= Self::ATTACHMENT_POOL_BUDGET_BYTES =>
            {
                (mc.texture().width(), mc.texture().height(), mc.clone(), d.clone())
            },
            slot_msaa => {
                let (prev_w, prev_h) = slot_msaa
                    .as_ref()
                    .map_or((0, 0), |(mc, _)| (mc.texture().width(), mc.texture().height()));
                let mut aw = prev_w.max(w).min(limit);
                let mut ah = prev_h.max(h).min(limit);
                if u64::from(aw) * u64::from(ah) * MSAA_BYTES_PER_PIXEL
                    > Self::ATTACHMENT_POOL_BUDGET_BYTES
                {
                    aw = w;
                    ah = h;
                }
                let pair =
                    (attachment(device, aw, ah, false, 4), attachment(device, aw, ah, true, 4));
                *slot_msaa = Some(pair.clone());
                (aw, ah, pair.0, pair.1)
            },
        };
        // Keep at most 64 MiB of reusable 1x resolved color attachments (4 B/px).
        let color_bytes = u64::from(alloc_w) * u64::from(alloc_h) * 4;
        let mut bytes = color_bytes;
        for (i, entry) in self.slots.iter_mut().enumerate() {
            if i != slot
                && let Some(view) = entry
            {
                let used =
                    u64::from(view.texture().width()) * u64::from(view.texture().height()) * 4;
                if bytes + used > Self::ATTACHMENT_POOL_BUDGET_BYTES {
                    *entry = None;
                } else {
                    bytes += used;
                }
            }
        }
        let color = if let Some(entry) = self.slots.get_mut(slot) {
            let view = entry.get_or_insert_with(|| attachment(device, alloc_w, alloc_h, false, 1));
            if (view.texture().width(), view.texture().height()) != (alloc_w, alloc_h) {
                *view = attachment(device, alloc_w, alloc_h, false, 1);
            }
            view.clone()
        } else {
            attachment(device, alloc_w, alloc_h, false, 1)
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
        let mut analytic_count = 0usize;
        let mut mesh_count = 0usize;
        for patch in &layer.patches {
            match &patch.shape {
                SpatialShape::Mesh { data, .. } if !data.triangles.is_empty() => {
                    mesh_count += 1;
                },
                SpatialShape::Sphere {
                    camera_center,
                    radius,
                    ..
                } => {
                    analytic_count += 1;
                    let r = f64::from(*radius);
                    near = near.max(camera_center[2] + r);
                    far = far.min(camera_center[2] - r);
                    continue;
                },
                SpatialShape::Cylinder { .. } => {
                    analytic_count += 1;
                },
                _ => {},
            }
            for p in patch.corners {
                near = near.max(p[2]);
                far = far.min(p[2]);
            }
        }
        if analytic_count > 0 {
            let needed = self.analytic_uniform_cursor + analytic_count;
            let cap = (self.analytic_uniform_buf.size() / self.analytic_uniform_stride) as usize;
            if needed > cap {
                let new_cap = if needed > 16_384 {
                    analytic_count.max(analytic::INITIAL_ANALYTIC_SLOTS).next_power_of_two()
                } else {
                    needed.max(analytic::INITIAL_ANALYTIC_SLOTS).next_power_of_two()
                };
                self.analytic_uniform_buf = analytic::create_analytic_uniform_buffer(
                    device,
                    new_cap,
                    self.analytic_uniform_stride,
                );
                self.analytic_group = analytic::create_analytic_bind_group(
                    device,
                    &self.analytic_bgl,
                    &self.analytic_uniform_buf,
                    &self.crop_uniform_buf,
                );
                self.analytic_uniform_cursor = 0;
            }
            let staging_bytes = analytic_count * self.analytic_uniform_stride as usize;
            self.analytic_uniform_scratch.clear();
            self.analytic_uniform_scratch.resize(staging_bytes, 0);
        }
        let analytic_base_slot = self.analytic_uniform_cursor;
        let mut analytic_index = 0usize;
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
        self.quad_vertex_scratch.clear();
        self.batches_scratch.clear();
        for (patch, view) in layer.patches.iter().zip(faces) {
            if matches!(patch.shape, SpatialShape::Sphere { .. } | SpatialShape::Cylinder { .. }) {
                if let Some(words) = analytic::pack_analytic_uniform(patch, &depth, projection) {
                    let stride = self.analytic_uniform_stride as usize;
                    let dst_start = analytic_index * stride;
                    let bytes: &[u8] = bytemuck::cast_slice(&words);
                    self.analytic_uniform_scratch[dst_start..dst_start + bytes.len()]
                        .copy_from_slice(bytes);
                    let dyn_offset = ((analytic_base_slot + analytic_index) as u64
                        * self.analytic_uniform_stride) as u32;
                    let kind = patch.translucent.map_or(0, |equal| 1 + usize::from(equal));
                    self.batches_scratch.push(Batch::Analytic { dyn_offset, kind });
                    analytic_index += 1;
                }
                continue;
            }
            if let SpatialShape::Mesh { data, .. } = &patch.shape {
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
            }
            self.push_quad_patch(device, patch, view.as_ref(), &depth, projection);
        }
        if analytic_index > 0 {
            let base_byte = (analytic_base_slot as u64) * self.analytic_uniform_stride;
            let upload_len = analytic_index * self.analytic_uniform_stride as usize;
            queue.write_buffer(
                &self.analytic_uniform_buf,
                base_byte,
                &self.analytic_uniform_scratch[..upload_len],
            );
            self.analytic_uniform_cursor = analytic_base_slot + analytic_index;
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

    fn push_quad_patch(
        &mut self,
        device: &Device,
        patch: &SpatialPatch,
        view: Option<&TextureView>,
        depth: &ClipDepth,
        projection: Affine,
    ) {
        let mut light = None;
        let mut params = [0., -1., 0., 0.];
        let mut shadow_data = [[0.0f32; 4]; 3];
        let mut kind = patch.translucent.map_or(0, |equal| 1 + usize::from(equal));
        match &patch.shape {
            SpatialShape::Mesh { .. }
            | SpatialShape::Sphere { .. }
            | SpatialShape::Cylinder { .. } => return,
            SpatialShape::Plane { include_equal, .. } => {
                kind = 1 + usize::from(*include_equal);
                params[2] = 1.;
            },
            SpatialShape::Stroke { span } => {
                params[1] = *span;
                for i in 0..2 {
                    let z = patch.corners[i][2];
                    params[2 + i] =
                        (depth.z(z) / depth.w(z).max(animatix::scene::SPATIAL_NEAR_W)) as f32;
                }
            },
            SpatialShape::HiddenStroke {
                span,
                dash_on,
                dash_period,
                phase,
            } => {
                kind = 3;
                params[1] = *span;
                for i in 0..2 {
                    let z = patch.corners[i][2];
                    params[2 + i] =
                        (depth.z(z) / depth.w(z).max(animatix::scene::SPATIAL_NEAR_W)) as f32;
                }
                light = Some([*dash_on, *dash_period, *phase]);
            },
            SpatialShape::Face => {
                if let Some(fs) = patch.face_shadow
                    && let Some(shadow_rgb) = fs.shadow_rgb
                {
                    let tl = fs.world_corners[0];
                    let u = [
                        (fs.world_corners[1][0] - tl[0]) as f32,
                        (fs.world_corners[1][1] - tl[1]) as f32,
                        (fs.world_corners[1][2] - tl[2]) as f32,
                    ];
                    let v = [
                        (fs.world_corners[2][0] - tl[0]) as f32,
                        (fs.world_corners[2][1] - tl[1]) as f32,
                        (fs.world_corners[2][2] - tl[2]) as f32,
                    ];
                    let raw_n = [
                        u[1] * v[2] - u[2] * v[1],
                        u[2] * v[0] - u[0] * v[2],
                        u[0] * v[1] - u[1] * v[0],
                    ];
                    let dot_n = raw_n[0] * fs.world_normal[0]
                        + raw_n[1] * fs.world_normal[1]
                        + raw_n[2] * fs.world_normal[2];
                    let n_sign = if dot_n < 0.0 { -1.0 } else { 1.0 };
                    light = Some(shadow_rgb);
                    shadow_data[0] = [tl[0] as f32, tl[1] as f32, tl[2] as f32, 1.0];
                    shadow_data[1] = [u[0], u[1], u[2], n_sign];
                    shadow_data[2] = [v[0], v[1], v[2], 0.0];
                }
            },
        }
        let start = (self.quad_vertex_scratch.len() / QUAD_WORDS) as u32;
        let emitted = emit_quad_instances(
            &mut self.quad_vertex_scratch,
            patch,
            depth,
            projection,
            light,
            params,
            shadow_data,
        );
        if emitted == 0 {
            return;
        }
        let material = view.map(|view| self.quad_bind_group(device, view));
        if let Some(Batch::Quads {
            range,
            kind: prev_kind,
            material: prev_material,
        }) = self.batches_scratch.last_mut()
            && *prev_kind == kind
            && *prev_material == material
        {
            range.end += emitted;
        } else {
            self.batches_scratch.push(Batch::Quads {
                range: start..start + emitted,
                kind,
                material,
            });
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
            world_rows,
            light,
            view_dir,
            material: mat,
            texture,
            wireframe,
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
        uniform[25] = if data.uv.is_some() {
            0.0
        } else {
            let z_span = (data.bounds[1][2] - data.bounds[0][2]) as f32;
            if z_span > 1e-4 { 1.0 / z_span } else { 0.008 }
        };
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
        uniform[39 + 4 * SECTION_PLANES] = f32::from(mat.section_hatch);
        if let Some(wf) = wireframe {
            uniform[37 + 4 * SECTION_PLANES] = wf.width_px;
            uniform[38 + 4 * SECTION_PLANES] = wf.cells;
            uniform[40 + 4 * SECTION_PLANES..44 + 4 * SECTION_PLANES].copy_from_slice(&wf.color);
        }
        let shifted_world = shadows::shift_world_rows(*world_rows, model_origin);
        let world_base = 44 + 4 * SECTION_PLANES;
        for r in 0..3 {
            for c in 0..4 {
                uniform[world_base + r * 4 + c] = shifted_world[r][c] as f32;
            }
        }
        uniform[56 + 4 * SECTION_PLANES..60 + 4 * SECTION_PLANES]
            .copy_from_slice(&mat.section_cap_color);

        let stride = self.mesh_uniform_stride as usize;
        let dst_start = mesh_index * stride;
        let uniform_bytes: &[u8] = bytemuck::cast_slice(&uniform);
        self.mesh_uniform_scratch[dst_start..dst_start + uniform_bytes.len()]
            .copy_from_slice(uniform_bytes);
        let dyn_offset = ((mesh_base_slot + mesh_index) as u64 * self.mesh_uniform_stride) as u32;

        let effective_alpha = if patch.color[3] > 0.0 {
            patch.color[3]
        } else {
            wireframe.map_or(0.0, |wf| wf.color[3])
        };
        let translucent =
            patch.translucent.is_some() || (effective_alpha > 0.0 && effective_alpha < 1.0);
        let group = self.mesh_bind_group(device, view, texture.as_ref());
        let (buffer, vertices) = if let Some(prefix) = prefix {
            let prefix_verts = prefix.triangle_count as u32 * 3;
            self.batches_scratch.push(Batch::Mesh {
                buffer: self.geometry.buffer(device, &prefix.data),
                group: group.clone(),
                dyn_offset,
                vertices: 0..prefix_verts,
                translucent,
            });
            if data.buffer_origin == model_origin {
                (
                    self.geometry.buffer(device, data),
                    prefix_verts..(data.triangles.len() as u32 * 3),
                )
            } else {
                (
                    mesh::pack_triangles(device, data, prefix.triangle_count, model_origin),
                    0..((data.triangles.len() - prefix.triangle_count) as u32 * 3),
                )
            }
        } else {
            (self.geometry.buffer(device, data), 0..(data.triangles.len() as u32 * 3))
        };
        if !vertices.is_empty() {
            self.batches_scratch.push(Batch::Mesh {
                buffer,
                group,
                dyn_offset,
                vertices,
                translucent,
            });
        }
    }
}

#[cfg(test)]
#[path = "spatial_tests.rs"]
mod tests;
