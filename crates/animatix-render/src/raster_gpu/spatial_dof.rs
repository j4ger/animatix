//! WebGL2-safe Space3D Depth-of-Field post-pass:
//! 1x Rgba16Float CoC pre-pass (+ Separate Translucency color/CoC pass)
//! -> Half-res CoC-aware Karis prefilter
//! -> Half-res separated far/near linear Vogel bokeh gather (2-MRT: far_self + near_over)
//! -> Half-res CoC-aware 3x3 Tent post-filter
//! -> Full-res composite with Separate Translucency DoF.
use super::materials::attachment;
use super::{Batch, QUAD_BYTES};
use animatix::scene::SpatialDof;
use std::num::NonZeroU64;
use wgpu::{CompareFunction, Device, Queue, RenderPipeline, TextureView, VertexBufferLayout};

const COC_UNIFORM_BYTES: u64 = 48;
const PASS_UNIFORM_BYTES: u64 = 32;
const POST_UNIFORM_BYTES: u64 = 16;
const UNIFORM_STRIDE: u64 = 256;
const UNIFORM_SLOTS: u64 = 8;

fn uniform_slot_index(slot: usize) -> u64 {
    if slot == usize::MAX {
        UNIFORM_SLOTS - 1
    } else {
        (slot as u64) % (UNIFORM_SLOTS - 1)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CocUniform {
    depth_decode: [f32; 4],
    focus_params: [f32; 4],
    depth_norm: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PassUniform {
    a: [f32; 4],
    b: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PostFilterUniform {
    params: [f32; 4],
}

pub(super) struct DofGpu {
    coc_quad: RenderPipeline,
    coc_analytic: RenderPipeline,
    coc_analytic_blend: RenderPipeline,
    coc_mesh: RenderPipeline,
    coc_mesh_blend: RenderPipeline,
    prefilter: RenderPipeline,
    gather: RenderPipeline,
    postfilter: RenderPipeline,
    composite: RenderPipeline,

    coc_bg: wgpu::BindGroup,
    coc_buf: wgpu::Buffer,
    prefilter_bgl: wgpu::BindGroupLayout,
    prefilter_buf: wgpu::Buffer,
    gather_bgl: wgpu::BindGroupLayout,
    gather_buf: wgpu::Buffer,
    postfilter_bgl: wgpu::BindGroupLayout,
    postfilter_buf: wgpu::Buffer,
    composite_bgl: wgpu::BindGroupLayout,
    composite_buf: wgpu::Buffer,
    sampler: wgpu::Sampler,

    // 1x1 transparent fallbacks used when a frame has no translucent meshes.
    dummy_trans_color: TextureView,
    dummy_trans_coc: TextureView,

    // Lazily allocated only when a layer actually enables DoF (`dof.is_active()`).
    coc_tile: Option<(TextureView, TextureView)>,
    coc_assembled: Option<TextureView>,
    trans_color_tile: Option<(TextureView, TextureView)>,
    trans_color_assembled: Option<TextureView>,
    trans_coc_tile: Option<TextureView>,
    trans_coc_assembled: Option<TextureView>,
    half_color: Option<TextureView>,
    half_coc: Option<TextureView>,
    half_far_a: Option<TextureView>,
    half_near_a: Option<TextureView>,
    half_far_b: Option<TextureView>,
    half_near_b: Option<TextureView>,
    dof_outputs: [Option<TextureView>; 4],
}

impl DofGpu {
    pub(super) fn new(
        device: &Device,
        quad_bgl: &wgpu::BindGroupLayout,
        analytic_bgl: &wgpu::BindGroupLayout,
        mesh_bgl: &wgpu::BindGroupLayout,
        quad_attrs: &[wgpu::VertexAttribute],
        mesh_attrs: &[wgpu::VertexAttribute],
    ) -> Self {
        let coc_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix spatial DoF CoC layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(COC_UNIFORM_BYTES),
                },
                count: None,
            }],
        });
        let coc_buf = create_uniform_buf(device, "Animatix spatial DoF CoC uniform");
        let coc_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix spatial DoF CoC group"),
            layout: &coc_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &coc_buf,
                    offset: 0,
                    size: NonZeroU64::new(COC_UNIFORM_BYTES),
                }),
            }],
        });
        let coc_quad = create_coc_pipeline(
            device,
            quad_bgl,
            &coc_bgl,
            include_str!("spatial_coc_quad.wgsl"),
            Some(VertexBufferLayout {
                array_stride: QUAD_BYTES,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: quad_attrs,
            }),
            true,
            "Animatix spatial DoF CoC quad",
        );
        let coc_analytic = create_coc_pipeline(
            device,
            analytic_bgl,
            &coc_bgl,
            include_str!("spatial_coc_analytic.wgsl"),
            None,
            true,
            "Animatix spatial DoF CoC analytic",
        );
        let coc_analytic_blend = create_coc_pipeline(
            device,
            analytic_bgl,
            &coc_bgl,
            include_str!("spatial_coc_analytic.wgsl"),
            None,
            false,
            "Animatix spatial DoF CoC analytic translucent",
        );
        let coc_mesh = create_coc_pipeline(
            device,
            mesh_bgl,
            &coc_bgl,
            include_str!("spatial_coc_mesh.wgsl"),
            Some(VertexBufferLayout {
                array_stride: 32,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: mesh_attrs,
            }),
            true,
            "Animatix spatial DoF CoC mesh",
        );
        let coc_mesh_blend = create_coc_pipeline(
            device,
            mesh_bgl,
            &coc_bgl,
            include_str!("spatial_coc_mesh.wgsl"),
            Some(VertexBufferLayout {
                array_stride: 32,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: mesh_attrs,
            }),
            false,
            "Animatix spatial DoF CoC mesh translucent",
        );

        let prefilter_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix spatial DoF prefilter layout"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                uniform_entry(2, PASS_UNIFORM_BYTES),
            ],
        });
        let prefilter = create_fullscreen_pipeline(
            device,
            &prefilter_bgl,
            include_str!("spatial_dof_prefilter.wgsl"),
            &[
                wgpu::TextureFormat::Rgba16Float,
                wgpu::TextureFormat::Rgba16Float,
            ],
            "Animatix spatial DoF prefilter",
        );
        let prefilter_buf = create_uniform_buf(device, "Animatix spatial DoF prefilter uniform");

        let gather_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix spatial DoF gather layout"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                sampler_entry(2),
                uniform_entry(3, PASS_UNIFORM_BYTES),
            ],
        });
        let gather = create_fullscreen_pipeline(
            device,
            &gather_bgl,
            include_str!("spatial_dof.wgsl"),
            &[
                wgpu::TextureFormat::Rgba16Float,
                wgpu::TextureFormat::Rgba16Float,
            ],
            "Animatix spatial DoF half-res gather",
        );
        let gather_buf = create_uniform_buf(device, "Animatix spatial DoF gather uniform");

        let postfilter_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix spatial DoF postfilter layout"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                uniform_entry(3, POST_UNIFORM_BYTES),
            ],
        });
        let postfilter = create_fullscreen_pipeline(
            device,
            &postfilter_bgl,
            include_str!("spatial_dof_postfilter.wgsl"),
            &[
                wgpu::TextureFormat::Rgba16Float,
                wgpu::TextureFormat::Rgba16Float,
            ],
            "Animatix spatial DoF 3x3 tent postfilter",
        );
        let postfilter_buf = create_uniform_buf(device, "Animatix spatial DoF postfilter uniform");

        let composite_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix spatial DoF composite layout"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                tex_entry(3),
                tex_entry(4),
                tex_entry(5),
                sampler_entry(6),
                uniform_entry(7, PASS_UNIFORM_BYTES),
            ],
        });
        let composite = create_fullscreen_pipeline(
            device,
            &composite_bgl,
            include_str!("spatial_dof_composite.wgsl"),
            &[wgpu::TextureFormat::Rgba8Unorm],
            "Animatix spatial DoF full-res composite",
        );
        let composite_buf = create_uniform_buf(device, "Animatix spatial DoF composite uniform");

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Animatix spatial DoF linear sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let dummy_trans_color = attachment(device, 1, 1, false, 1);
        let dummy_trans_coc = float16_attachment(device, 1, 1, "Animatix DoF dummy trans CoC");

        Self {
            coc_quad,
            coc_analytic,
            coc_analytic_blend,
            coc_mesh,
            coc_mesh_blend,
            prefilter,
            gather,
            postfilter,
            composite,
            coc_bg,
            coc_buf,
            prefilter_bgl,
            prefilter_buf,
            gather_bgl,
            gather_buf,
            postfilter_bgl,
            postfilter_buf,
            composite_bgl,
            composite_buf,
            sampler,
            dummy_trans_color,
            dummy_trans_coc,
            coc_tile: None,
            coc_assembled: None,
            trans_color_tile: None,
            trans_color_assembled: None,
            trans_coc_tile: None,
            trans_coc_assembled: None,
            half_color: None,
            half_coc: None,
            half_far_a: None,
            half_near_a: None,
            half_far_b: None,
            half_near_b: None,
            dof_outputs: Default::default(),
        }
    }

    pub(super) fn clear_attachments(&mut self) {
        self.coc_tile = None;
        self.coc_assembled = None;
        self.trans_color_tile = None;
        self.trans_color_assembled = None;
        self.trans_coc_tile = None;
        self.trans_coc_assembled = None;
        self.half_color = None;
        self.half_coc = None;
        self.half_far_a = None;
        self.half_near_a = None;
        self.half_far_b = None;
        self.half_near_b = None;
        self.dof_outputs = Default::default();
    }

    /// Lazily ensure MSAA (4x) + resolved (1x) attachments for the Separate Translucency color pass.
    pub(super) fn ensure_trans_color_tile(
        &mut self,
        device: &Device,
        depth_extent: [u32; 2],
    ) -> (TextureView, TextureView) {
        let [w, h] = depth_extent;
        let needs = match &self.trans_color_tile {
            Some((msaa, _)) => msaa.texture().width() != w || msaa.texture().height() != h,
            None => true,
        };
        if needs {
            self.trans_color_tile =
                Some((attachment(device, w, h, false, 4), attachment(device, w, h, false, 1)));
        }
        let (msaa, res) = self.trans_color_tile.as_ref().expect("allocated trans color tile");
        (msaa.clone(), res.clone())
    }

    pub(super) fn copy_trans_color_tile(
        &mut self,
        device: &Device,
        encoder: &mut wgpu::CommandEncoder,
        tile_origin: [u32; 2],
        tile_extent: [u32; 2],
        full_size: [u32; 2],
    ) {
        let Some((_, src)) = &self.trans_color_tile else {
            return;
        };
        let dst = ensure_texture(&mut self.trans_color_assembled, device, full_size);
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: src.texture(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: dst.texture(),
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: tile_origin[0],
                    y: tile_origin[1],
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: tile_extent[0],
                height: tile_extent[1],
                depth_or_array_layers: 1,
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn write_coc_uniform(
        &self,
        queue: &Queue,
        slot: usize,
        dof: SpatialDof,
        depth_decode: [f32; 4],
        ref_z: f32,
        near_z: f64,
        far_z: f64,
    ) {
        let is_persp = depth_decode[3] > 0.0;
        let focus = if is_persp && dof.focus <= 0.0 {
            ref_z
        } else {
            dof.focus
        };
        let range = dof.range.max(0.0);
        let falloff = (range * 1.35).max(110.0);
        let span = (near_z - far_z).max(1.0);
        let uniform = CocUniform {
            depth_decode,
            focus_params: [ref_z, focus, range, 1.0 / falloff],
            depth_norm: [near_z as f32, (1.0 / span) as f32, 0.0, 0.0],
        };
        let byte_offset = uniform_slot_index(slot) * UNIFORM_STRIDE;
        queue.write_buffer(&self.coc_buf, byte_offset, bytes_of(&uniform));
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_coc_tile(
        &mut self,
        device: &Device,
        encoder: &mut wgpu::CommandEncoder,
        batches: &[Batch],
        quad_buf: Option<&(wgpu::Buffer, u64)>,
        blank_quad_bg: &wgpu::BindGroup,
        analytic_bg: &wgpu::BindGroup,
        blank_mesh_bg: &wgpu::BindGroup,
        crop_dyn_offset: u32,
        slot: usize,
        tile_extent: [u32; 2],
        tile_origin: [u32; 2],
        tiled: bool,
        full_size: [u32; 2],
        has_translucent: bool,
    ) {
        let (coc_view, coc_depth) = ensure_coc_tile(&mut self.coc_tile, device, tile_extent);
        let coc_dyn_offset = (uniform_slot_index(slot) * UNIFORM_STRIDE) as u32;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Animatix spatial DoF CoC pre-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &coc_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.0,
                        g: 1.0,
                        b: 0.0,
                        a: 0.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &coc_depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: if has_translucent {
                        wgpu::StoreOp::Store
                    } else {
                        wgpu::StoreOp::Discard
                    },
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_viewport(0.0, 0.0, tile_extent[0] as f32, tile_extent[1] as f32, 0.0, 1.0);
        pass.set_scissor_rect(0, 0, tile_extent[0], tile_extent[1]);
        pass.set_bind_group(1, &self.coc_bg, &[coc_dyn_offset]);
        for batch in batches {
            match batch {
                Batch::Quads {
                    range,
                    kind,
                    material,
                } if *kind <= 2 => {
                    let Some((vbuf, base_offset)) = quad_buf else {
                        continue;
                    };
                    pass.set_pipeline(&self.coc_quad);
                    let offset = *base_offset + u64::from(range.start) * QUAD_BYTES;
                    pass.set_vertex_buffer(0, vbuf.slice(offset..));
                    pass.set_bind_group(
                        0,
                        material.as_ref().unwrap_or(blank_quad_bg),
                        &[crop_dyn_offset],
                    );
                    pass.draw(0..6, 0..range.end - range.start);
                },
                Batch::Analytic {
                    dyn_offset,
                    kind: 0,
                } => {
                    pass.set_pipeline(&self.coc_analytic);
                    pass.set_bind_group(0, analytic_bg, &[*dyn_offset, crop_dyn_offset]);
                    pass.draw(0..6, 0..1);
                },
                Batch::Mesh {
                    buffer,
                    group,
                    dyn_offset,
                    vertices,
                    translucent: false,
                } => {
                    pass.set_pipeline(&self.coc_mesh);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.set_bind_group(
                        0,
                        group.as_ref().unwrap_or(blank_mesh_bg),
                        &[*dyn_offset, crop_dyn_offset],
                    );
                    pass.draw(vertices.clone(), 0..1);
                },
                _ => {},
            }
        }
        drop(pass);

        if has_translucent {
            let coc_depth_size = [coc_depth.texture().width(), coc_depth.texture().height()];
            let trans_coc_view = ensure_float16_exact(
                &mut self.trans_coc_tile,
                device,
                coc_depth_size,
                "Animatix DoF trans CoC tile",
            );
            let mut tpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Animatix spatial DoF translucent CoC pre-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &trans_coc_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 1.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &coc_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            tpass.set_viewport(0.0, 0.0, tile_extent[0] as f32, tile_extent[1] as f32, 0.0, 1.0);
            tpass.set_scissor_rect(0, 0, tile_extent[0], tile_extent[1]);
            tpass.set_bind_group(1, &self.coc_bg, &[coc_dyn_offset]);
            let mut active_analytic = None;
            for batch in batches {
                match batch {
                    Batch::Mesh {
                        buffer,
                        group,
                        dyn_offset,
                        vertices,
                        translucent: true,
                    } => {
                        if active_analytic != Some(false) {
                            tpass.set_pipeline(&self.coc_mesh_blend);
                            active_analytic = Some(false);
                        }
                        tpass.set_vertex_buffer(0, buffer.slice(..));
                        tpass.set_bind_group(
                            0,
                            group.as_ref().unwrap_or(blank_mesh_bg),
                            &[*dyn_offset, crop_dyn_offset],
                        );
                        tpass.draw(vertices.clone(), 0..1);
                    },
                    Batch::Analytic { dyn_offset, kind } if *kind > 0 => {
                        if active_analytic != Some(true) {
                            tpass.set_pipeline(&self.coc_analytic_blend);
                            active_analytic = Some(true);
                        }
                        tpass.set_bind_group(0, analytic_bg, &[*dyn_offset, crop_dyn_offset]);
                        tpass.draw(0..6, 0..1);
                    },
                    _ => {},
                }
            }
            drop(tpass);
            if tiled {
                let dst = ensure_float16_exact(
                    &mut self.trans_coc_assembled,
                    device,
                    full_size,
                    "Animatix DoF trans CoC assembled",
                );
                copy_tile(encoder, &trans_coc_view, &dst, tile_origin, tile_extent);
            }
        }

        if tiled {
            let dst = ensure_float16_exact(
                &mut self.coc_assembled,
                device,
                full_size,
                "Animatix DoF CoC assembled",
            );
            copy_tile(encoder, &coc_view, &dst, tile_origin, tile_extent);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_gather(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &TextureView,
        active_size: [u32; 2],
        slot: usize,
        tiled: bool,
        max_radius_px: f32,
        has_translucent: bool,
    ) -> TextureView {
        let coc_view = if tiled {
            self.coc_assembled
                .as_ref()
                .expect("assembled CoC texture for tiled DoF")
                .clone()
        } else {
            self.coc_tile.as_ref().expect("tile CoC texture for single-tile DoF").0.clone()
        };
        let (trans_color_view, trans_coc_view) = self.resolve_trans_views(tiled, has_translucent);
        let clamped_r = max_radius_px.clamp(0.0, 32.0);
        let half_size = [
            active_size[0].div_ceil(2).max(1),
            active_size[1].div_ceil(2).max(1),
        ];
        let byte_offset = uniform_slot_index(slot) * UNIFORM_STRIDE;
        let dyn_offset = byte_offset as u32;

        let half_color =
            ensure_float16_hwm(&mut self.half_color, device, half_size, "Animatix DoF half color");
        let half_coc =
            ensure_float16_hwm(&mut self.half_coc, device, half_size, "Animatix DoF half CoC");
        let half_far_a =
            ensure_float16_hwm(&mut self.half_far_a, device, half_size, "Animatix DoF half far A");
        let half_near_a = ensure_float16_hwm(
            &mut self.half_near_a,
            device,
            half_size,
            "Animatix DoF half near A",
        );
        let half_far_b =
            ensure_float16_hwm(&mut self.half_far_b, device, half_size, "Animatix DoF half far B");
        let half_near_b = ensure_float16_hwm(
            &mut self.half_near_b,
            device,
            half_size,
            "Animatix DoF half near B",
        );

        self.run_prefilter(
            device,
            queue,
            encoder,
            color_view,
            &coc_view,
            &half_color,
            &half_coc,
            active_size,
            half_size,
            clamped_r,
            byte_offset,
            dyn_offset,
        );
        let half_r = clamped_r * 0.5;
        self.run_half_gather(
            device,
            queue,
            encoder,
            &half_color,
            &half_coc,
            &half_far_a,
            &half_near_a,
            half_size,
            half_r,
            byte_offset,
            dyn_offset,
        );
        self.run_postfilter(
            device,
            queue,
            encoder,
            &half_far_a,
            &half_near_a,
            &half_coc,
            &half_far_b,
            &half_near_b,
            half_size,
            half_r,
            byte_offset,
            dyn_offset,
        );
        self.run_composite(
            device,
            queue,
            encoder,
            color_view,
            &coc_view,
            &half_far_b,
            &half_near_b,
            &trans_color_view,
            &trans_coc_view,
            active_size,
            half_size,
            slot,
            clamped_r,
            has_translucent,
            byte_offset,
            dyn_offset,
        )
    }

    fn resolve_trans_views(
        &self,
        tiled: bool,
        has_translucent: bool,
    ) -> (TextureView, TextureView) {
        if !has_translucent {
            return (self.dummy_trans_color.clone(), self.dummy_trans_coc.clone());
        }
        let color = if tiled {
            self.trans_color_assembled.as_ref().unwrap_or(&self.dummy_trans_color).clone()
        } else {
            self.trans_color_tile
                .as_ref()
                .map(|(_, res)| res.clone())
                .unwrap_or_else(|| self.dummy_trans_color.clone())
        };
        let coc = if tiled {
            self.trans_coc_assembled.as_ref().unwrap_or(&self.dummy_trans_coc).clone()
        } else {
            self.trans_coc_tile
                .as_ref()
                .cloned()
                .unwrap_or_else(|| self.dummy_trans_coc.clone())
        };
        (color, coc)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_prefilter(
        &self,
        device: &Device,
        queue: &Queue,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &TextureView,
        coc_view: &TextureView,
        half_color: &TextureView,
        half_coc: &TextureView,
        active_size: [u32; 2],
        half_size: [u32; 2],
        clamped_r: f32,
        byte_offset: u64,
        dyn_offset: u32,
    ) {
        let pf_uniform = PassUniform {
            a: [
                active_size[0] as f32,
                active_size[1] as f32,
                half_size[0] as f32,
                half_size[1] as f32,
            ],
            b: [clamped_r, 0.0, 0.0, 0.0],
        };
        queue.write_buffer(&self.prefilter_buf, byte_offset, bytes_of(&pf_uniform));
        let pf_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix spatial DoF prefilter group"),
            layout: &self.prefilter_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(coc_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.prefilter_buf,
                        offset: 0,
                        size: NonZeroU64::new(PASS_UNIFORM_BYTES),
                    }),
                },
            ],
        });
        run_mrt_pass(
            encoder,
            "Animatix spatial DoF prefilter",
            &self.prefilter,
            &pf_bg,
            dyn_offset,
            half_color,
            half_coc,
            half_size,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn run_half_gather(
        &self,
        device: &Device,
        queue: &Queue,
        encoder: &mut wgpu::CommandEncoder,
        half_color: &TextureView,
        half_coc: &TextureView,
        half_far_a: &TextureView,
        half_near_a: &TextureView,
        half_size: [u32; 2],
        half_r: f32,
        byte_offset: u64,
        dyn_offset: u32,
    ) {
        let gather_uniform = PassUniform {
            a: [
                1.0 / half_color.texture().width().max(1) as f32,
                1.0 / half_color.texture().height().max(1) as f32,
                half_size[0] as f32,
                half_size[1] as f32,
            ],
            b: [half_size[0] as f32, half_size[1] as f32, half_r, 0.0],
        };
        queue.write_buffer(&self.gather_buf, byte_offset, bytes_of(&gather_uniform));
        let gather_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix spatial DoF gather group"),
            layout: &self.gather_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(half_color),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(half_coc),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.gather_buf,
                        offset: 0,
                        size: NonZeroU64::new(PASS_UNIFORM_BYTES),
                    }),
                },
            ],
        });
        run_mrt_pass(
            encoder,
            "Animatix spatial DoF half-res gather",
            &self.gather,
            &gather_bg,
            dyn_offset,
            half_far_a,
            half_near_a,
            half_size,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn run_postfilter(
        &self,
        device: &Device,
        queue: &Queue,
        encoder: &mut wgpu::CommandEncoder,
        half_far_a: &TextureView,
        half_near_a: &TextureView,
        half_coc: &TextureView,
        half_far_b: &TextureView,
        half_near_b: &TextureView,
        half_size: [u32; 2],
        half_r: f32,
        byte_offset: u64,
        dyn_offset: u32,
    ) {
        let post_uniform = PostFilterUniform {
            params: [half_size[0] as f32, half_size[1] as f32, half_r, 0.0],
        };
        queue.write_buffer(&self.postfilter_buf, byte_offset, bytes_of(&post_uniform));
        let post_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix spatial DoF postfilter group"),
            layout: &self.postfilter_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(half_far_a),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(half_near_a),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(half_coc),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.postfilter_buf,
                        offset: 0,
                        size: NonZeroU64::new(POST_UNIFORM_BYTES),
                    }),
                },
            ],
        });
        run_mrt_pass(
            encoder,
            "Animatix spatial DoF 3x3 tent postfilter",
            &self.postfilter,
            &post_bg,
            dyn_offset,
            half_far_b,
            half_near_b,
            half_size,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn run_composite(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &TextureView,
        coc_view: &TextureView,
        half_far_b: &TextureView,
        half_near_b: &TextureView,
        trans_color_view: &TextureView,
        trans_coc_view: &TextureView,
        active_size: [u32; 2],
        _half_size: [u32; 2],
        slot: usize,
        clamped_r: f32,
        has_translucent: bool,
        byte_offset: u64,
        dyn_offset: u32,
    ) -> TextureView {
        let dst = if let Some(entry) = self.dof_outputs.get_mut(slot) {
            ensure_texture(entry, device, active_size)
        } else {
            attachment(device, active_size[0], active_size[1], false, 1)
        };
        let comp_uniform = PassUniform {
            a: [
                1.0 / color_view.texture().width().max(1) as f32,
                1.0 / color_view.texture().height().max(1) as f32,
                1.0 / half_far_b.texture().width().max(1) as f32,
                1.0 / half_far_b.texture().height().max(1) as f32,
            ],
            b: [
                active_size[0] as f32,
                active_size[1] as f32,
                clamped_r,
                if has_translucent { 1.0 } else { 0.0 },
            ],
        };
        queue.write_buffer(&self.composite_buf, byte_offset, bytes_of(&comp_uniform));
        let comp_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix spatial DoF composite group"),
            layout: &self.composite_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(coc_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(half_far_b),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(half_near_b),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(trans_color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(trans_coc_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.composite_buf,
                        offset: 0,
                        size: NonZeroU64::new(PASS_UNIFORM_BYTES),
                    }),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Animatix spatial DoF full-res composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &dst,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });
        pass.set_viewport(0.0, 0.0, active_size[0] as f32, active_size[1] as f32, 0.0, 1.0);
        pass.set_scissor_rect(0, 0, active_size[0], active_size[1]);
        pass.set_pipeline(&self.composite);
        pass.set_bind_group(0, &comp_bg, &[dyn_offset]);
        pass.draw(0..3, 0..1);
        drop(pass);
        dst
    }
}

#[allow(clippy::too_many_arguments)]
fn run_mrt_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    pipeline: &RenderPipeline,
    bind_group: &wgpu::BindGroup,
    dyn_offset: u32,
    dst0: &TextureView,
    dst1: &TextureView,
    size: [u32; 2],
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[
            Some(wgpu::RenderPassColorAttachment {
                view: dst0,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            }),
            Some(wgpu::RenderPassColorAttachment {
                view: dst1,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            }),
        ],
        depth_stencil_attachment: None,
        ..Default::default()
    });
    pass.set_viewport(0.0, 0.0, size[0] as f32, size[1] as f32, 0.0, 1.0);
    pass.set_scissor_rect(0, 0, size[0], size[1]);
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[dyn_offset]);
    pass.draw(0..3, 0..1);
}

fn copy_tile(
    encoder: &mut wgpu::CommandEncoder,
    src: &TextureView,
    dst: &TextureView,
    tile_origin: [u32; 2],
    tile_extent: [u32; 2],
) {
    encoder.copy_texture_to_texture(
        wgpu::TexelCopyTextureInfo {
            texture: src.texture(),
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyTextureInfo {
            texture: dst.texture(),
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: tile_origin[0],
                y: tile_origin[1],
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d {
            width: tile_extent[0],
            height: tile_extent[1],
            depth_or_array_layers: 1,
        },
    );
}

fn tex_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn uniform_entry(binding: u32, size: u64) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: NonZeroU64::new(size),
        },
        count: None,
    }
}

fn create_uniform_buf(device: &Device, label: &str) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: UNIFORM_STRIDE * UNIFORM_SLOTS,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn create_fullscreen_pipeline(
    device: &Device,
    bgl: &wgpu::BindGroupLayout,
    source: &str,
    formats: &[wgpu::TextureFormat],
    label: &str,
) -> RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let targets: Vec<Option<wgpu::ColorTargetState>> = formats
        .iter()
        .map(|&format| {
            Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })
        })
        .collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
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
            targets: &targets,
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn create_coc_pipeline(
    device: &Device,
    group0_bgl: &wgpu::BindGroupLayout,
    coc_bgl: &wgpu::BindGroupLayout,
    source: &str,
    vertices: Option<VertexBufferLayout<'_>>,
    depth_write: bool,
    label: &str,
) -> RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(group0_bgl), Some(coc_bgl)],
        immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let vertex_buffers = [vertices];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: if vertex_buffers[0].is_some() {
                &vertex_buffers
            } else {
                &[]
            },
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth24Plus,
            depth_write_enabled: Some(depth_write),
            depth_compare: Some(CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn float16_attachment(device: &Device, width: u32, height: u32, label: &str) -> TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn ensure_coc_tile(
    slot: &mut Option<(TextureView, TextureView)>,
    device: &Device,
    [w, h]: [u32; 2],
) -> (TextureView, TextureView) {
    let needs = match slot {
        Some((c, _)) => c.texture().width() < w || c.texture().height() < h,
        None => true,
    };
    if needs {
        let limit = device.limits().max_texture_dimension_2d;
        let aw = (w.div_ceil(128) * 128).min(limit);
        let ah = (h.div_ceil(128) * 128).min(limit);
        *slot = Some((
            float16_attachment(device, aw, ah, "Animatix spatial DoF CoC tile"),
            attachment(device, aw, ah, true, 1),
        ));
    }
    let (c, d) = slot.as_ref().expect("allocated CoC tile");
    (c.clone(), d.clone())
}

fn ensure_float16_hwm(
    slot: &mut Option<TextureView>,
    device: &Device,
    size: [u32; 2],
    label: &str,
) -> TextureView {
    let need_w = size[0].max(1);
    let need_h = size[1].max(1);
    let reuse = slot.as_ref().is_some_and(|v| {
        let tex = v.texture();
        tex.width() >= need_w && tex.height() >= need_h
    });
    if !reuse {
        let alloc_w = need_w.div_ceil(64) * 64;
        let alloc_h = need_h.div_ceil(64) * 64;
        *slot = Some(float16_attachment(device, alloc_w, alloc_h, label));
    }
    slot.as_ref().expect("half-res DoF HWM target").clone()
}

fn ensure_float16_exact(
    slot: &mut Option<TextureView>,
    device: &Device,
    [w, h]: [u32; 2],
    label: &str,
) -> TextureView {
    let needs = match slot {
        Some(v) => v.texture().width() != w || v.texture().height() != h,
        None => true,
    };
    if needs {
        *slot = Some(float16_attachment(device, w, h, label));
    }
    slot.as_ref().expect("allocated DoF float16 texture").clone()
}

fn ensure_texture(
    slot: &mut Option<TextureView>,
    device: &Device,
    [w, h]: [u32; 2],
) -> TextureView {
    let needs = match slot {
        Some(v) => v.texture().width() != w || v.texture().height() != h,
        None => true,
    };
    if needs {
        *slot = Some(attachment(device, w, h, false, 1));
    }
    slot.as_ref().expect("allocated DoF texture").clone()
}

fn bytes_of<T: Copy>(value: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>()) }
}
