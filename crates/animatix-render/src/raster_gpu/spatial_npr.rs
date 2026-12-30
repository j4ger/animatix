//! Pre-DoF WebGL2-safe single `Rgba16Float` opaque-only G-buffer NPR contour pass.
//!
//! G-buffer channels:
//! - `rg`: octahedral-encoded unit normal in `[-1, 1]`
//! - `b`:  NDC depth in `[0, 1]`
//! - `a`:  object ID (`>= 1.0` for foreground, `0.0` for background)

use std::num::NonZeroU64;

use animatix::scene::SpatialNpr;
use wgpu::{
    BlendState, Buffer, BufferUsages, CommandEncoder, CompareFunction, Device, LoadOp, Queue,
    RenderPipeline, StoreOp, TextureFormat, TextureUsages, TextureView,
};

use super::{Batch, MESH_INSTANCE_ATTRS, MESH_INSTANCE_BYTES, QUAD_BYTES};

const INITIAL_OBJ_SLOTS: usize = 64;

const GBUF_MESH_WGSL: &str = r#"
struct NprObj { id: vec4f }
struct MeshParams {
    material: vec4f,
    surface: vec4f,
    sections: array<vec4f, 4>,
    extra: vec4f,
    wireframe_color: vec4f,
    section_cap_color: vec4f,
}
@group(0) @binding(0) var<uniform> mesh_params: MeshParams;
@group(0) @binding(1) var<uniform> mesh_obj: NprObj;

fn oct_encode(n_in: vec3f) -> vec2f {
    let n = normalize(select(vec3f(0.0, 0.0, 1.0), n_in, dot(n_in, n_in) > 1e-12));
    let inv_l1 = 1.0 / max(abs(n.x) + abs(n.y) + abs(n.z), 1e-6);
    var p = n.xy * inv_l1;
    if n.z < 0.0 {
        let sx = select(-1.0, 1.0, p.x >= 0.0);
        let sy = select(-1.0, 1.0, p.y >= 0.0);
        p = (1.0 - abs(p.yx)) * vec2f(sx, sy);
    }
    return p;
}

struct MeshVert {
    @builtin(position) position: vec4f,
    @location(0) world_normal: vec3f,
    @location(1) section_distance: vec4f,
    @location(2) @interpolate(flat) instance_idx: u32,
}

@vertex fn vs(
    @builtin(instance_index) inst: u32,
    @location(0) pos: vec3f,
    @location(1) normal: vec3f,
    @location(2) _uv: vec2f,
    @location(3) row_x: vec4f,
    @location(4) row_y: vec4f,
    @location(5) row_z: vec4f,
    @location(6) row_w: vec4f,
    @location(7) world_x: vec4f,
    @location(8) world_y: vec4f,
    @location(9) world_z: vec4f,
) -> MeshVert {
    let p = vec4f(pos, 1.0);
    let wn = vec3f(
        dot(world_x.xyz, normal),
        dot(world_y.xyz, normal),
        dot(world_z.xyz, normal),
    );
    let sec = vec4f(
        dot(mesh_params.sections[0], p),
        dot(mesh_params.sections[1], p),
        dot(mesh_params.sections[2], p),
        dot(mesh_params.sections[3], p),
    );
    return MeshVert(
        vec4f(dot(row_x, p), dot(row_y, p), dot(row_z, p), dot(row_w, p)),
        wn,
        sec,
        inst,
    );
}

@fragment fn fs(v: MeshVert) -> @location(0) vec4f {
    if any(v.section_distance < vec4f(-1e-5)) { discard; }
    return vec4f(oct_encode(v.world_normal), v.position.z, mesh_obj.id.x + f32(v.instance_idx));
}
"#;

const GBUF_QUAD_WGSL: &str = r#"
struct NprObj { id: vec4f }
@group(0) @binding(0) var<uniform> quad_obj: NprObj;

fn oct_encode(n_in: vec3f) -> vec2f {
    let n = normalize(select(vec3f(0.0, 0.0, 1.0), n_in, dot(n_in, n_in) > 1e-12));
    let inv_l1 = 1.0 / max(abs(n.x) + abs(n.y) + abs(n.z), 1e-6);
    var p = n.xy * inv_l1;
    if n.z < 0.0 {
        let sx = select(-1.0, 1.0, p.x >= 0.0);
        let sy = select(-1.0, 1.0, p.y >= 0.0);
        p = (1.0 - abs(p.yx)) * vec2f(sx, sy);
    }
    return p;
}

struct QuadVert {
    @builtin(position) position: vec4f,
    @location(0) section_distance: vec4f,
    @location(1) view_pos: vec3f,
}

@vertex fn vs(
    @builtin(vertex_index) vertex: u32,
    @location(0) tl: vec4f, @location(1) tr: vec4f,
    @location(2) bl: vec4f, @location(3) br: vec4f,
    @location(4) _color: vec4f, @location(5) _light: vec4f,
    @location(6) _params: vec4f,
    @location(7) _uv_top: vec4f, @location(8) _uv_bot: vec4f,
    @location(9) sec_tl: vec4f, @location(10) sec_tr: vec4f,
    @location(11) sec_bl: vec4f, @location(12) sec_br: vec4f,
    @location(13) _shadow_origin: vec4f,
    @location(14) _shadow_u: vec4f,
    @location(15) _shadow_v: vec3f,
) -> QuadVert {
    let corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[vertex];
    let position = array<vec4f, 4>(tl, tr, bl, br)[corner];
    let sec = array<vec4f, 4>(sec_tl, sec_tr, sec_bl, sec_br)[corner];
    let inv_w = 1.0 / max(abs(position.w), 1e-6);
    return QuadVert(position, sec, position.xyz * inv_w);
}

@fragment fn fs(v: QuadVert) -> @location(0) vec4f {
    if any(v.section_distance < vec4f(-1e-5)) { discard; }
    let n = cross(dpdx(v.view_pos), dpdy(v.view_pos));
    return vec4f(oct_encode(n), v.position.z, quad_obj.id.x);
}
"#;

/// 64-byte uniform uploaded to the NPR contour composite shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct NprUniform {
    pub stroke: [f32; 4],
    pub params: [f32; 4],
    pub depth_decode: [f32; 4],
    pub depth_range: [f32; 4],
}

impl NprUniform {
    fn as_bytes(&self) -> &[u8] {
        let ptr = self as *const Self as *const u8;
        unsafe { std::slice::from_raw_parts(ptr, std::mem::size_of::<Self>()) }
    }
}

const _: () = assert!(std::mem::size_of::<NprUniform>() == 64);

fn align_up(v: u64, align: u64) -> u64 {
    let mask = align.saturating_sub(1);
    (v + mask) & !mask
}

pub(super) struct NprGpu {
    mesh_bgl: wgpu::BindGroupLayout,
    quad_bgl: wgpu::BindGroupLayout,
    contour_bgl: wgpu::BindGroupLayout,
    over_bgl: wgpu::BindGroupLayout,
    mesh_pipe: RenderPipeline,
    quad_pipe: RenderPipeline,
    contour_pipe: RenderPipeline,
    over_pipe: RenderPipeline,
    mesh_uniform_bytes: u64,
    obj_stride: u64,
    obj_buf: Buffer,
    obj_cap: usize,
    uniform_buf: Buffer,
    gbuf_tex: Option<(TextureView, TextureView, [u32; 2])>,
}

impl NprGpu {
    pub(super) fn new(device: &Device, mesh_uniform_bytes: u64) -> Self {
        let align = device.limits().min_uniform_buffer_offset_alignment as u64;
        let obj_stride = align_up(16, align);
        let obj_buf = create_obj_buf(device, INITIAL_OBJ_SLOTS, obj_stride);
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Animatix NPR uniform"),
            size: std::mem::size_of::<NprUniform>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mesh_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix NPR mesh BGL"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: NonZeroU64::new(mesh_uniform_bytes),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: NonZeroU64::new(16),
                    },
                    count: None,
                },
            ],
        });

        let quad_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix NPR quad BGL"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(16),
                },
                count: None,
            }],
        });

        let contour_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix NPR contour BGL"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(std::mem::size_of::<NprUniform>() as u64),
                    },
                    count: None,
                },
            ],
        });

        let over_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix NPR over BGL"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });

        let mesh_pipe = build_mesh_pipe(device, &mesh_bgl);
        let quad_pipe = build_quad_pipe(device, &quad_bgl);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Animatix NPR contour shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("spatial_npr.wgsl").into()),
        });
        let contour_pipe =
            build_full_pipe(device, "Animatix NPR contour", &contour_bgl, &shader, "fs_contour");
        let over_pipe = build_full_pipe(device, "Animatix NPR over", &over_bgl, &shader, "fs_over");

        Self {
            mesh_bgl,
            quad_bgl,
            contour_bgl,
            over_bgl,
            mesh_pipe,
            quad_pipe,
            contour_pipe,
            over_pipe,
            mesh_uniform_bytes,
            obj_stride,
            obj_buf,
            obj_cap: INITIAL_OBJ_SLOTS,
            uniform_buf,
            gbuf_tex: None,
        }
    }

    fn ensure_obj_capacity(&mut self, device: &Device, needed: usize) {
        if needed <= self.obj_cap {
            return;
        }
        let new_cap = needed.next_power_of_two().max(INITIAL_OBJ_SLOTS);
        self.obj_buf = create_obj_buf(device, new_cap, self.obj_stride);
        self.obj_cap = new_cap;
    }

    fn ensure_gbuf(&mut self, device: &Device, extent: [u32; 2]) -> (TextureView, TextureView) {
        if let Some((ref msaa, ref res, size)) = self.gbuf_tex
            && size == extent
        {
            return (msaa.clone(), res.clone());
        }
        let size = wgpu::Extent3d {
            width: extent[0].max(1),
            height: extent[1].max(1),
            depth_or_array_layers: 1,
        };
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Animatix NPR depth"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Depth24Plus,
            usage: TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let gbuf = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Animatix NPR G-buffer"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Rgba16Float,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&Default::default());
        let gbuf_view = gbuf.create_view(&Default::default());
        self.gbuf_tex = Some((depth_view.clone(), gbuf_view.clone(), extent));
        (depth_view, gbuf_view)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_contours(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut CommandEncoder,
        color_target: &TextureView,
        batches: &[Batch],
        quad_buf: Option<&(Buffer, u64)>,
        mesh_uniform_buf: &Buffer,
        mesh_instance_buf: Option<&Buffer>,
        npr: SpatialNpr,
        extent: [u32; 2],
        depth_decode: [f32; 4],
        ref_z: f32,
        depth_span: f32,
    ) {
        let opaque_count = batches
            .iter()
            .filter(|b| {
                matches!(
                    b,
                    Batch::Mesh {
                        translucent: false,
                        ..
                    } | Batch::Quads {
                        translucent: false,
                        ..
                    }
                )
            })
            .count();
        if opaque_count == 0 {
            return;
        }

        // Hoist object-ID uniform writes BEFORE begin_render_pass with dynamic growth.
        self.ensure_obj_capacity(device, opaque_count);
        let mut obj_staging = vec![0u8; opaque_count * self.obj_stride as usize];
        let mut slot_idx = 0usize;
        let mut next_id = 1u32;
        for batch in batches {
            match batch {
                Batch::Mesh {
                    instance_count,
                    translucent: false,
                    ..
                } => {
                    let id_f32 = next_id as f32;
                    let base = slot_idx * self.obj_stride as usize;
                    obj_staging[base..base + 4].copy_from_slice(&id_f32.to_le_bytes());
                    slot_idx += 1;
                    next_id = next_id.saturating_add(*instance_count);
                },
                Batch::Quads {
                    translucent: false, ..
                } => {
                    let id_f32 = next_id as f32;
                    let base = slot_idx * self.obj_stride as usize;
                    obj_staging[base..base + 4].copy_from_slice(&id_f32.to_le_bytes());
                    slot_idx += 1;
                    next_id = next_id.saturating_add(1);
                },
                _ => {},
            }
        }
        queue.write_buffer(&self.obj_buf, 0, &obj_staging);

        let cos_crease = npr.crease_deg.to_radians().cos();
        let uniform = NprUniform {
            stroke: npr.stroke,
            params: [npr.width, cos_crease, extent[0] as f32, extent[1] as f32],
            depth_decode,
            depth_range: [ref_z, depth_span.max(1e-3), 0.0, 0.0],
        };
        queue.write_buffer(&self.uniform_buf, 0, uniform.as_bytes());

        let (depth_view, gbuf_view) = self.ensure_gbuf(device, extent);
        let mesh_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix NPR mesh BG"),
            layout: &self.mesh_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: mesh_uniform_buf,
                        offset: 0,
                        size: NonZeroU64::new(self.mesh_uniform_bytes),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.obj_buf,
                        offset: 0,
                        size: NonZeroU64::new(16),
                    }),
                },
            ],
        });
        let quad_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix NPR quad BG"),
            layout: &self.quad_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.obj_buf,
                    offset: 0,
                    size: NonZeroU64::new(16),
                }),
            }],
        });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Animatix NPR G-buffer"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &gbuf_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: LoadOp::Clear(1.0),
                        store: StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut obj_idx = 0u32;
            for batch in batches {
                match batch {
                    Batch::Mesh {
                        buffer,
                        dyn_offset,
                        vertices,
                        instance_offset,
                        instance_count,
                        translucent: false,
                        ..
                    } => {
                        let obj_off = obj_idx * self.obj_stride as u32;
                        obj_idx += 1;
                        let Some(inst_buf) = mesh_instance_buf else {
                            continue;
                        };
                        pass.set_pipeline(&self.mesh_pipe);
                        pass.set_bind_group(0, &mesh_bg, &[*dyn_offset, obj_off]);
                        pass.set_vertex_buffer(0, buffer.slice(..));
                        pass.set_vertex_buffer(1, inst_buf.slice(*instance_offset..));
                        pass.draw(vertices.clone(), 0..*instance_count);
                    },
                    Batch::Quads {
                        range,
                        translucent: false,
                        ..
                    } => {
                        let Some((qbuf, qoff)) = quad_buf else {
                            continue;
                        };
                        let obj_off = obj_idx * self.obj_stride as u32;
                        obj_idx += 1;
                        pass.set_pipeline(&self.quad_pipe);
                        pass.set_bind_group(0, &quad_bg, &[obj_off]);
                        pass.set_vertex_buffer(0, qbuf.slice(*qoff..));
                        pass.draw(0..6, range.clone());
                    },
                    Batch::Analytic { .. }
                    | Batch::Mesh {
                        translucent: true, ..
                    }
                    | Batch::Quads {
                        translucent: true, ..
                    } => {},
                }
            }
        }

        let contour_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix NPR contour BG"),
            layout: &self.contour_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&gbuf_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.uniform_buf.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Animatix NPR contour composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.contour_pipe);
        pass.set_bind_group(0, &contour_bg, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(super) fn composite_translucent_over(
        &self,
        device: &Device,
        encoder: &mut CommandEncoder,
        color_target: &TextureView,
        trans_res: &TextureView,
    ) {
        let over_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix NPR over BG"),
            layout: &self.over_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(trans_res),
            }],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Animatix NPR translucent over"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.over_pipe);
        pass.set_bind_group(0, &over_bg, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn create_obj_buf(device: &Device, slots: usize, stride: u64) -> Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix NPR obj pool"),
        size: (slots.max(1) as u64) * stride,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn build_mesh_pipe(device: &Device, bgl: &wgpu::BindGroupLayout) -> RenderPipeline {
    const ATTRS: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![0=>Float32x3, 1=>Float32x3, 2=>Float32x2];
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Animatix NPR G-buffer mesh shader"),
        source: wgpu::ShaderSource::Wgsl(GBUF_MESH_WGSL.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Animatix NPR mesh PL"),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Animatix NPR mesh pipe"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: 32,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &ATTRS,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: MESH_INSTANCE_BYTES,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &MESH_INSTANCE_ATTRS,
                }),
            ],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: TextureFormat::Depth24Plus,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn build_quad_pipe(device: &Device, bgl: &wgpu::BindGroupLayout) -> RenderPipeline {
    const ATTRS: [wgpu::VertexAttribute; 16] = wgpu::vertex_attr_array![
        0=>Float32x4, 1=>Float32x4, 2=>Float32x4, 3=>Float32x4,
        4=>Float32x4, 5=>Float32x4, 6=>Float32x4, 7=>Float32x4,
        8=>Float32x4, 9=>Float32x4, 10=>Float32x4, 11=>Float32x4,
        12=>Float32x4, 13=>Float32x4, 14=>Float32x4, 15=>Float32x3
    ];
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Animatix NPR G-buffer quad shader"),
        source: wgpu::ShaderSource::Wgsl(GBUF_QUAD_WGSL.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Animatix NPR quad PL"),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Animatix NPR quad pipe"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: QUAD_BYTES,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &ATTRS,
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: TextureFormat::Depth24Plus,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn build_full_pipe(
    device: &Device,
    label: &str,
    bgl: &wgpu::BindGroupLayout,
    shader: &wgpu::ShaderModule,
    fs_entry: &str,
) -> RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_full"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs_entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: TextureFormat::Rgba8Unorm,
                blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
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

#[cfg(test)]
mod tests {
    use super::super::near_clip::ClipDepth;
    use super::*;

    fn decode_linear_depth_cpu(ndc_d: f32, depth_decode: [f32; 4], ref_z: f32) -> f32 {
        let [clip_near, inv_scale, bias, inv_d] = depth_decode;
        let u = (ndc_d - bias) * inv_scale;
        if inv_d > 0.0 {
            let z_cam = (clip_near - u) / (1.0 - u * inv_d).max(1e-4);
            ref_z - z_cam
        } else {
            u
        }
    }

    #[test]
    fn npr_shaders_compile_under_webgl2_capabilities() {
        let instance = wgpu::Instance::default();
        let adapter = match pollster::block_on(instance.request_adapter(&Default::default())) {
            Ok(a) => a,
            Err(_) => return,
        };
        let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
        let (device, _queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("WebGL2 NPR test device"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                ..Default::default()
            }))
            .expect("create WebGL2-constrained device");

        let _npr = NprGpu::new(&device, super::super::MESH_UNIFORM_BYTES);
    }

    #[test]
    fn clip_depth_linear_decode_is_scale_consistent_near_and_far() {
        // Perspective camera: near/far pair near the camera vs far from the camera
        let clip = ClipDepth::new(1.0 / 600.0, 200.0, -400.0);
        let (dd, ref_z) = clip.fog_decode_params();

        let z0 = 150.0_f64;
        let z1 = 100.0_f64;
        let d0 = (clip.z(z0) / clip.w(z0)) as f32;
        let d1 = (clip.z(z1) / clip.w(z1)) as f32;
        let diff_near =
            (decode_linear_depth_cpu(d1, dd, ref_z) - decode_linear_depth_cpu(d0, dd, ref_z)).abs();

        let z2 = -300.0_f64;
        let z3 = -350.0_f64;
        let d2 = (clip.z(z2) / clip.w(z2)) as f32;
        let d3 = (clip.z(z3) / clip.w(z3)) as f32;
        let diff_far =
            (decode_linear_depth_cpu(d3, dd, ref_z) - decode_linear_depth_cpu(d2, dd, ref_z)).abs();

        assert!(
            (diff_near - 50.0).abs() < 0.5,
            "near decoded delta should be ~50, got {diff_near}"
        );
        assert!((diff_far - 50.0).abs() < 0.5, "far decoded delta should be ~50, got {diff_far}");

        // Orthographic camera
        let ortho = ClipDepth::new(0.0, 200.0, -400.0);
        let (odd, oref) = ortho.fog_decode_params();
        let od0 = (ortho.z(100.0) / ortho.w(100.0)) as f32;
        let od1 = (ortho.z(-100.0) / ortho.w(-100.0)) as f32;
        let odiff = (decode_linear_depth_cpu(od1, odd, oref)
            - decode_linear_depth_cpu(od0, odd, oref))
        .abs();
        assert!((odiff - 200.0).abs() < 0.5, "ortho decoded delta should be ~200, got {odiff}");
    }

    #[test]
    fn npr_without_dof_composites_translucent_over_opaque_contours() {
        let script = r##"
config { canvas_size: (400, 300), duration: 1s }
#0s
stage: Space3D, at: (200, 150), size: (400, 300), view: iso,
    silhouette_stroke: #00ff00, silhouette_width: 2, crease_deg: 35 {
    cube: Box3D, xyz: (0, -40, 0), size: (100, 100, 100), color: #204080
    glass: Box3D, xyz: (35, 50, 0), size: (70, 6, 140), color: #ff0000, opacity: 0.5
}
"##;
        let (ast, parse_errors) = animatix_syntax::parser::parse_source(script);
        assert!(parse_errors.is_empty(), "parse errors: {parse_errors:?}");
        let report = animatix::timeline::Timeline::build_with_diagnostics(
            &ast.expect("parsed AST"),
            &std::collections::HashMap::new(),
        );
        let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
        assert!(errors.is_empty(), "unexpected build errors: {errors:?}");
        let timeline = report.output;

        let mut renderer = match crate::offscreen::OffscreenRenderer::new() {
            Ok(r) => r,
            Err(_) => return, // Skip when no headless GPU adapter is available.
        };
        let dims = animatix::timeline::SceneDimensions {
            width: 400,
            height: 300,
        };
        let opts = animatix::timeline::DebugRenderOptions {
            spatial_depth: animatix::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        };
        let (frame, _) = renderer
            .render_canvas_observable(&timeline, 0.0, dims, opts)
            .expect("render scene with NPR and translucent glass");
        // Verify we got both opaque green contour pixels (outside glass) and red-tinted
        // translucent glass pixels composited over the opaque cube.
        let mut has_red_glass = false;
        let mut has_green_contour = false;
        for px in frame.rgba.as_chunks::<4>().0 {
            let [r, g, b, a] = [px[0], px[1], px[2], px[3]];
            if a > 200 && r > 120 && r > g + 30 && r > b + 30 {
                has_red_glass = true;
            }
            if a > 200 && g > 140 && g > r + 40 && g > b + 40 {
                has_green_contour = true;
            }
        }
        assert!(has_green_contour, "expected green NPR contour pixels on opaque cube");
        assert!(
            has_red_glass,
            "expected translucent red glass composited over opaque NPR contours without DoF"
        );
    }
}
