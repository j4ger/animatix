//! Sampler, bind-group, attachment, and uniform-buffer helpers for [`super::SpatialGpu`].

use animatix::scene::{SpatialTexture, SpatialTextureFilter};
use std::num::NonZeroU64;
use wgpu::{Device, TextureView};

use super::{CROP_BYTES, MESH_UNIFORM_BYTES};

/// Maximum anisotropic filtering tap count requested for trilinear 3D mesh samplers.
///
/// WebGPU requires `anisotropy_clamp > 1` only when `min_filter`, `mag_filter`,
/// and `mipmap_filter` are all [`wgpu::FilterMode::Linear`] / [`wgpu::MipmapFilterMode::Linear`].
const MESH_ANISOTROPY_CLAMP: u16 = 16;

pub(super) fn attachment(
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

pub(super) fn create_mesh_uniform_buffer(
    device: &Device,
    slots: usize,
    stride: u64,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Spatial mesh uniform pool"),
        size: (slots as u64) * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(super) fn create_crop_uniform_buffer(
    device: &Device,
    slots: usize,
    stride: u64,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Spatial viewport clip pool"),
        size: (slots as u64) * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(super) fn create_mesh_bind_group(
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

pub(super) fn material(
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

pub(super) const MESH_SAMPLER_COUNT: usize = 45;

fn supports_anisotropy(texture: &SpatialTexture) -> bool {
    texture.filter == [SpatialTextureFilter::Linear; 2]
        && texture.image.width > 1
        && texture.image.height > 1
}

pub(super) fn mesh_sampler_index(texture: &SpatialTexture) -> u8 {
    let [x, y] = texture.wrap.map(|mode| mode as usize);
    if supports_anisotropy(texture) {
        return (36 + x * 3 + y) as u8;
    }
    let nearest = |filter| usize::from(filter == SpatialTextureFilter::Nearest);
    ((x * 3 + y) * 4 + nearest(texture.filter[0]) * 2 + nearest(texture.filter[1])) as u8
}

pub(super) fn mesh_sampler_descriptor(
    texture: &SpatialTexture,
) -> wgpu::SamplerDescriptor<'static> {
    use wgpu::AddressMode;
    let [address_mode_u, address_mode_v] = texture.wrap.map(|mode| match mode {
        peniko::Extend::Pad => AddressMode::ClampToEdge,
        peniko::Extend::Repeat => AddressMode::Repeat,
        peniko::Extend::Reflect => AddressMode::MirrorRepeat,
    });
    let [min_filter, mag_filter] = texture.filter.map(|filter| match filter {
        SpatialTextureFilter::Linear => wgpu::FilterMode::Linear,
        SpatialTextureFilter::Nearest => wgpu::FilterMode::Nearest,
    });
    let (mipmap_filter, lod_max_clamp, anisotropy_clamp) = match (min_filter, mag_filter) {
        (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear) => {
            let aniso = if supports_anisotropy(texture) {
                MESH_ANISOTROPY_CLAMP
            } else {
                1
            };
            (wgpu::MipmapFilterMode::Linear, 32.0, aniso)
        },
        (wgpu::FilterMode::Linear, wgpu::FilterMode::Nearest) => {
            (wgpu::MipmapFilterMode::Linear, 32.0, 1)
        },
        // Clamp Nearest minification to mip 0 so point-sampled pixel textures
        // never blur into pre-filtered lower mip levels.
        (wgpu::FilterMode::Nearest, _) => (wgpu::MipmapFilterMode::Nearest, 0.0, 1),
    };
    wgpu::SamplerDescriptor {
        address_mode_u,
        address_mode_v,
        min_filter,
        mag_filter,
        mipmap_filter,
        lod_min_clamp: 0.0,
        lod_max_clamp,
        anisotropy_clamp,
        ..Default::default()
    }
}

pub(super) fn mesh_sampler<'a>(
    device: &Device,
    samplers: &'a mut [Option<wgpu::Sampler>; MESH_SAMPLER_COUNT],
    texture: &SpatialTexture,
) -> &'a wgpu::Sampler {
    let index = usize::from(mesh_sampler_index(texture));
    samplers[index].get_or_insert_with(|| device.create_sampler(&mesh_sampler_descriptor(texture)))
}
