//! WGPU pipeline, bind-group, and buffer setup helpers for [`super::ShadowGpu`].

use animatix::scene::SpatialLightingPreset;
use std::num::NonZeroU64;
use wgpu::{Device, TextureView};

use super::{
    LIGHTING_PROFILE_BYTES, POINT_LIGHTS_BYTES, SHADOW_INSTANCE_BYTES, SHADOW_INSTANCE_WORDS,
    SHADOW_MAP_SIZE, SHADOW_SAMPLE_UNIFORM_BYTES, ShadowSlot,
};

pub(super) type ShadowMeshGroupKey = (wgpu::Buffer, u32, u32, bool);

pub(super) enum ShadowCasterDraw {
    Mesh {
        buffer: wgpu::Buffer,
        vertices: std::ops::Range<u32>,
        instance_offset: u64,
        instances: u32,
        sectioned: bool,
    },
    Sphere {
        instance_offset: u64,
        instances: u32,
    },
    Cylinder {
        instance_offset: u64,
        instances: u32,
    },
    Faces {
        vertices: std::ops::Range<u32>,
        instance_offset: u64,
        sectioned: bool,
    },
}

pub(super) fn append_instanced_caster_draws(
    scratch: &mut Vec<f32>,
    mesh_groups: Vec<(ShadowMeshGroupKey, Vec<[f32; SHADOW_INSTANCE_WORDS]>)>,
    sphere_instances: &[[f32; SHADOW_INSTANCE_WORDS]],
    cylinder_instances: &[[f32; SHADOW_INSTANCE_WORDS]],
    draws: &mut Vec<ShadowCasterDraw>,
) {
    let mut push_slice = |items: &[[f32; SHADOW_INSTANCE_WORDS]]| -> u64 {
        let offset = (scratch.len() * size_of::<f32>()) as u64;
        for words in items {
            scratch.extend_from_slice(words);
        }
        offset
    };
    for ((buffer, start, end, sectioned), items) in mesh_groups {
        if items.is_empty() {
            continue;
        }
        let instance_offset = push_slice(&items);
        draws.push(ShadowCasterDraw::Mesh {
            buffer,
            vertices: start..end,
            instance_offset,
            instances: items.len() as u32,
            sectioned,
        });
    }
    if !sphere_instances.is_empty() {
        let instance_offset = push_slice(sphere_instances);
        draws.push(ShadowCasterDraw::Sphere {
            instance_offset,
            instances: sphere_instances.len() as u32,
        });
    }
    if !cylinder_instances.is_empty() {
        let instance_offset = push_slice(cylinder_instances);
        draws.push(ShadowCasterDraw::Cylinder {
            instance_offset,
            instances: cylinder_instances.len() as u32,
        });
    }
}

pub(super) fn create_sample_bgl(device: &Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Animatix spatial shadow sample layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(SHADOW_SAMPLE_UNIFORM_BYTES),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(LIGHTING_PROFILE_BYTES),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(POINT_LIGHTS_BYTES),
                },
                count: None,
            },
        ],
    })
}

pub(super) fn create_shadow_pipeline_layout(device: &Device) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Animatix spatial shadow pipeline layout"),
        bind_group_layouts: &[],
        immediate_size: 0,
    })
}

pub(super) fn create_shadow_shader(device: &Device) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Animatix spatial shadow shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("spatial_shadow.wgsl").into()),
    })
}

pub(super) fn create_shadow_pipeline(
    device: &Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    with_fragment: bool,
) -> wgpu::RenderPipeline {
    const VERTEX_ATTR: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
    const INSTANCE_ATTR: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
        2 => Float32x4,
        3 => Float32x4,
        4 => Float32x4,
        5 => Float32x4,
        6 => Float32x4,
        7 => Float32x4,
        8 => Float32x4,
        9 => Float32x4
    ];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if with_fragment {
            "Animatix spatial shadow sectioned"
        } else {
            "Animatix spatial shadow fast"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: 32,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &VERTEX_ATTR,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: SHADOW_INSTANCE_BYTES,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &INSTANCE_ATTR,
                }),
            ],
        },
        fragment: with_fragment.then(|| wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 2.0,
                clamp: 0.0,
            },
        }),
        multisample: wgpu::MultisampleState {
            count: 1,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview_mask: None,
        cache: None,
    })
}

pub(super) fn create_depth_texture(device: &Device, width: u32, height: u32) -> TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("Animatix spatial shadow map"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

pub(super) fn create_lighting_profiles_buffer(device: &Device, stride: u64) -> wgpu::Buffer {
    let size = (SpatialLightingPreset::ALL.len() as u64) * stride;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix spatial lighting profiles"),
        size,
        usage: wgpu::BufferUsages::UNIFORM,
        mapped_at_creation: true,
    });
    {
        let mut staging = vec![0u8; size as usize];
        for preset in SpatialLightingPreset::ALL {
            let offset = (preset.index() as u64 * stride) as usize;
            let data = preset.profile().to_f32_array();
            let bytes: &[u8] = bytemuck::cast_slice(&data);
            staging[offset..offset + bytes.len()].copy_from_slice(bytes);
        }
        buf.slice(..)
            .get_mapped_range_mut()
            .expect("mapped lighting profiles buffer")
            .copy_from_slice(&staging);
    }
    buf.unmap();
    buf
}

pub(super) fn create_point_lights_buffer(
    device: &Device,
    slots: usize,
    stride: u64,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix spatial point lights pool"),
        size: (slots.max(1) as u64) * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(super) fn create_shadow_slot(
    device: &Device,
    sample_bgl: &wgpu::BindGroupLayout,
    compare_sampler: &wgpu::Sampler,
    lighting_profiles_buf: &wgpu::Buffer,
    point_lights_buf: &wgpu::Buffer,
) -> ShadowSlot {
    let shadow_map_view = create_depth_texture(device, SHADOW_MAP_SIZE, SHADOW_MAP_SIZE);
    let shadow_sample_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix spatial shadow sample uniform"),
        size: SHADOW_SAMPLE_UNIFORM_BYTES,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let active_bg = create_sample_bg(
        device,
        sample_bgl,
        &shadow_sample_buf,
        &shadow_map_view,
        compare_sampler,
        lighting_profiles_buf,
        point_lights_buf,
    );
    ShadowSlot {
        shadow_map_view,
        shadow_sample_buf,
        active_bg,
        cache_key: None,
        last_used_epoch: 0,
    }
}

pub(super) fn create_sample_bg(
    device: &Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buf: &wgpu::Buffer,
    depth_view: &TextureView,
    sampler: &wgpu::Sampler,
    lighting_profiles_buf: &wgpu::Buffer,
    point_lights_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Animatix spatial shadow sample bind group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: uniform_buf,
                    offset: 0,
                    size: NonZeroU64::new(SHADOW_SAMPLE_UNIFORM_BYTES),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(depth_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: lighting_profiles_buf,
                    offset: 0,
                    size: NonZeroU64::new(LIGHTING_PROFILE_BYTES),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: point_lights_buf,
                    offset: 0,
                    size: NonZeroU64::new(POINT_LIGHTS_BYTES),
                }),
            },
        ],
    })
}

pub(super) fn create_instance_buffer(device: &Device, capacity_bytes: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix spatial shadow instance pool"),
        size: capacity_bytes,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(super) fn create_unit_sphere_buffer(device: &Device) -> (wgpu::Buffer, u32) {
    use std::f32::consts::{PI, TAU};
    const STACKS: usize = 12;
    const SLICES: usize = 18;
    let mut verts: Vec<f32> = Vec::with_capacity(STACKS * SLICES * 6 * 8);
    let mut push = |p: [f32; 3]| {
        verts.extend_from_slice(&[p[0], p[1], p[2], 0.0, 0.0, 0.0, 0.0, 0.0]);
    };
    let pt = |i: usize, j: usize| -> [f32; 3] {
        let theta = (i as f32 / STACKS as f32) * PI;
        let phi = (j as f32 / SLICES as f32) * TAU;
        let (st, ct) = theta.sin_cos();
        let (sp, cp) = phi.sin_cos();
        [st * cp, st * sp, ct]
    };
    for i in 0..STACKS {
        for j in 0..SLICES {
            let p00 = pt(i, j);
            let p10 = pt(i + 1, j);
            let p01 = pt(i, j + 1);
            let p11 = pt(i + 1, j + 1);
            if i > 0 {
                push(p00);
                push(p10);
                push(p01);
            }
            if i + 1 < STACKS {
                push(p01);
                push(p10);
                push(p11);
            }
        }
    }
    let vert_count = (verts.len() / 8) as u32;
    let bytes: &[u8] = bytemuck::cast_slice(&verts);
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix spatial shadow unit sphere"),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::VERTEX,
        mapped_at_creation: true,
    });
    buf.slice(..)
        .get_mapped_range_mut()
        .expect("mapped unit sphere buffer")
        .copy_from_slice(bytes);
    buf.unmap();
    (buf, vert_count)
}

pub(super) fn create_unit_cylinder_buffer(device: &Device) -> (wgpu::Buffer, u32) {
    use std::f32::consts::TAU;
    const SIDES: usize = 36;
    let mut verts: Vec<f32> = Vec::with_capacity(SIDES * 12 * 8);
    let mut push = |p: [f32; 3]| {
        verts.extend_from_slice(&[p[0], p[1], p[2], 0.0, 0.0, 0.0, 0.0, 0.0]);
    };
    for side in 0..SIDES {
        let next = (side + 1) % SIDES;
        let (s0, c0) = (side as f32 / SIDES as f32 * TAU).sin_cos();
        let (s1, c1) = (next as f32 / SIDES as f32 * TAU).sin_cos();
        let b0 = [c0, s0, -1.0];
        let t0 = [c0, s0, 1.0];
        let b1 = [c1, s1, -1.0];
        let t1 = [c1, s1, 1.0];
        push(b0);
        push(b1);
        push(t1);
        push(b0);
        push(t1);
        push(t0);
        push([0.0, 0.0, -1.0]);
        push(b1);
        push(b0);
        push([0.0, 0.0, 1.0]);
        push(t0);
        push(t1);
    }
    let vert_count = (verts.len() / 8) as u32;
    let bytes: &[u8] = bytemuck::cast_slice(&verts);
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix spatial shadow unit cylinder"),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::VERTEX,
        mapped_at_creation: true,
    });
    buf.slice(..)
        .get_mapped_range_mut()
        .expect("mapped unit cylinder buffer")
        .copy_from_slice(bytes);
    buf.unmap();
    (buf, vert_count)
}
