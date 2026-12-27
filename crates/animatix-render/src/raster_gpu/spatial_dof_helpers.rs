//! Pipeline, uniform, and texture allocation helpers for `spatial_dof`.
use super::super::materials::attachment;
use super::{UNIFORM_SLOTS, UNIFORM_STRIDE};
use std::num::NonZeroU64;
use wgpu::{CompareFunction, Device, RenderPipeline, TextureView, VertexBufferLayout};

#[allow(clippy::too_many_arguments)]
pub(super) fn run_mrt_pass(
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

pub(super) fn copy_tile(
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

pub(super) fn tex_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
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

pub(super) fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

pub(super) fn uniform_entry(binding: u32, size: u64) -> wgpu::BindGroupLayoutEntry {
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

pub(super) fn create_uniform_buf(device: &Device, label: &str) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: UNIFORM_STRIDE * UNIFORM_SLOTS,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(super) fn create_fullscreen_pipeline(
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

pub(super) fn create_coc_pipeline(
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

pub(super) fn float16_attachment(
    device: &Device,
    width: u32,
    height: u32,
    label: &str,
) -> TextureView {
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

pub(super) fn ensure_coc_tile(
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

pub(super) fn ensure_float16_hwm(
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

pub(super) fn ensure_float16_exact(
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

pub(super) fn ensure_texture(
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

pub(super) fn bytes_of<T: Copy>(value: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>()) }
}
