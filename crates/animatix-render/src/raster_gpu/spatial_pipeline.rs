//! Spatial pipelines share the depth attachment and clip-space convention.
use std::num::NonZeroU64;
use wgpu::{CompareFunction, Device, RenderPipeline, VertexBufferLayout};

/// Depth test, depth write, and alpha blending mode for a spatial pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DepthPassMode {
    /// Opaque geometry: no blending, write depth, `LessEqual`.
    Opaque,
    /// Translucent geometry painted behind equal-depth opaque samples: blend, no depth write, `Less`.
    BlendLess,
    /// Translucent geometry painted over equal-depth opaque samples: blend, no depth write, `LessEqual`.
    BlendLessEqual,
    /// Hidden-stroke dashes visible only where occluded by closer opaque solids: blend, no depth write, `Greater`.
    BlendGreater,
}

pub(super) fn quad_bind_group_layout(device: &Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Animatix spatial quad layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(32),
                },
                count: None,
            },
        ],
    })
}

pub(super) fn mesh_bind_group_layout(device: &Device, uniform_bytes: u64) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Animatix spatial mesh layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(uniform_bytes),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(32),
                },
                count: None,
            },
        ],
    })
}

pub(super) fn pipeline(
    device: &Device,
    layout: &wgpu::PipelineLayout,
    source: &str,
    vertices: VertexBufferLayout<'_>,
    mode: DepthPassMode,
) -> RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Animatix spatial geometry"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let (blend, depth_write, depth_compare) = match mode {
        DepthPassMode::Opaque => (None, true, CompareFunction::LessEqual),
        DepthPassMode::BlendLess => (
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            false,
            CompareFunction::Less,
        ),
        DepthPassMode::BlendLessEqual => (
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            false,
            CompareFunction::LessEqual,
        ),
        DepthPassMode::BlendGreater => (
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            false,
            CompareFunction::Greater,
        ),
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Animatix spatial geometry"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(vertices)],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth24Plus,
            depth_write_enabled: Some(depth_write),
            depth_compare: Some(depth_compare),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: 4,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview_mask: None,
        cache: None,
    })
}
