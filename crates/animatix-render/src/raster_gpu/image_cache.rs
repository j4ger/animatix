//! LRU texture view cache for decoded `peniko::ImageData` uploads in [`super::RasterGpu`].

use std::collections::HashMap;

use animatix_core::error::RenderError;
use peniko::{ImageAlphaType, ImageFormat};
use vello_gpu::{Image, ImageSource, TextureBindings, TextureId, TextureRegion};
use wgpu::{Device, Queue, TextureFormat, TextureView};

const MAX_CACHED_IMAGE_BYTES: usize = 128 * 1024 * 1024;
const MAX_CACHED_IMAGE_COUNT: usize = 256;

#[derive(Default)]
pub(super) struct ImageViewCache {
    entries: HashMap<(u64, bool), ImageViewEntry>,
    bytes: usize,
    clock: u64,
}

struct ImageViewEntry {
    view: TextureView,
    bytes: usize,
    last_used: u64,
}

impl ImageViewCache {
    /// Upload (or retrieve from LRU cache) a texture view for `image`.
    ///
    /// When `opaque` is `true` (used by 3D `SpatialMesh` textures), the image is
    /// uploaded without premultiplying alpha and with a complete CPU-generated
    /// box-filter mipmap chain so trilinear and anisotropic sampling work
    /// cleanly at oblique or minified angles.
    pub(super) fn upload(
        &mut self,
        device: &Device,
        queue: &Queue,
        image: &peniko::ImageData,
        opaque: bool,
    ) -> Result<TextureView, RenderError> {
        let id = (image.data.id(), opaque);
        if let Some(view) = self.get(id) {
            return Ok(view);
        }
        let (view, resident_bytes) = upload_image(device, queue, image, opaque)?;
        self.insert(id, view.clone(), resident_bytes);
        Ok(view)
    }

    fn get(&mut self, id: (u64, bool)) -> Option<TextureView> {
        self.clock = self.clock.wrapping_add(1);
        let entry = self.entries.get_mut(&id)?;
        entry.last_used = self.clock;
        Some(entry.view.clone())
    }

    fn insert(&mut self, id: (u64, bool), view: TextureView, bytes: usize) {
        if bytes > MAX_CACHED_IMAGE_BYTES {
            // The current render bindings keep this view alive through the
            // submission; don't pin an oversized image across source reloads.
            return;
        }
        if let Some(previous) = self.entries.remove(&id) {
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        while self.entries.len() >= MAX_CACHED_IMAGE_COUNT
            || self.bytes.saturating_add(bytes) > MAX_CACHED_IMAGE_BYTES
        {
            let Some((&oldest_id, _)) =
                self.entries.iter().min_by_key(|(_, entry)| entry.last_used)
            else {
                break;
            };
            if let Some(oldest) = self.entries.remove(&oldest_id) {
                self.bytes = self.bytes.saturating_sub(oldest.bytes);
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.insert(
            id,
            ImageViewEntry {
                view,
                bytes,
                last_used: self.clock,
            },
        );
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.clock = 0;
    }
}

pub(super) fn bind_image(
    device: &Device,
    queue: &Queue,
    brush: &peniko::ImageBrush,
    bindings: &mut TextureBindings,
    bound_ids: &mut Vec<TextureId>,
    image_views: &mut ImageViewCache,
) -> Result<Image, RenderError> {
    let id = brush.image.data.id() | (1u64 << 63);
    let view = image_views.upload(device, queue, &brush.image, false)?;
    let texture_id = TextureId(id);
    bindings.insert(texture_id, view);
    if bound_ids.last() != Some(&texture_id) {
        bound_ids.push(texture_id);
    }
    Ok(Image {
        image: ImageSource::external_texture(texture_id, TextureRegion::Full, true),
        sampler: brush.sampler,
    })
}

fn mip_level_count(width: u32, height: u32) -> u32 {
    let max_dim = width.max(height);
    if max_dim <= 1 { 1 } else { max_dim.ilog2() + 1 }
}

/// Downsample an RGBA8 image by 2x along each axis using a 2x2 box filter.
fn downsample_mip_level(src: &[u8], width: u32, height: u32) -> (Vec<u8>, u32, u32) {
    let dst_w = (width / 2).max(1);
    let dst_h = (height / 2).max(1);
    let mut dst = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    let src_w = width as usize;
    let src_h = height as usize;
    for y in 0..dst_h as usize {
        let sy0 = (y * 2).min(src_h - 1);
        let sy1 = (sy0 + 1).min(src_h - 1);
        let row0 = sy0 * src_w * 4;
        let row1 = sy1 * src_w * 4;
        let dst_row = y * (dst_w as usize) * 4;
        for x in 0..dst_w as usize {
            let sx0 = (x * 2).min(src_w - 1) * 4;
            let sx1 = ((x * 2) + 1).min(src_w - 1) * 4;
            let out = dst_row + x * 4;
            for c in 0..4 {
                let sum = u16::from(src[row0 + sx0 + c])
                    + u16::from(src[row0 + sx1 + c])
                    + u16::from(src[row1 + sx0 + c])
                    + u16::from(src[row1 + sx1 + c]);
                dst[out + c] = ((sum + 2) >> 2) as u8;
            }
        }
    }
    (dst, dst_w, dst_h)
}

fn upload_image(
    device: &Device,
    queue: &Queue,
    image: &peniko::ImageData,
    opaque: bool,
) -> Result<(TextureView, usize), RenderError> {
    let max_dimension = device.limits().max_texture_dimension_2d.min(u32::from(u16::MAX));
    if image.width == 0 || image.height == 0 || image.width.max(image.height) > max_dimension {
        return Err(RenderError::FrameRender(format!(
            "image dimensions {}x{} exceed Vello GPU texture limits",
            image.width, image.height
        )));
    }
    let mut bytes = std::borrow::Cow::Borrowed(image.data.data());
    if image.format != ImageFormat::Rgba8 && image.format != ImageFormat::Bgra8 {
        return Err(RenderError::FrameRender(format!(
            "Vello GPU image upload does not support {:?}",
            image.format
        )));
    }
    if Some(bytes.len()) != image.format.size_in_bytes(image.width, image.height) {
        return Err(RenderError::FrameRender(
            "image data byte count does not match its dimensions".into(),
        ));
    }
    let premultiply = !opaque && image.alpha_type == ImageAlphaType::Alpha;
    if image.format == ImageFormat::Bgra8 || premultiply {
        for pixel in bytes.to_mut().as_chunks_mut::<4>().0 {
            if image.format == ImageFormat::Bgra8 {
                pixel.swap(0, 2);
            }
            if premultiply {
                let alpha = u16::from(pixel[3]);
                for channel in &mut pixel[..3] {
                    *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
                }
            }
        }
    }

    let mip_levels = if opaque {
        mip_level_count(image.width, image.height)
    } else {
        1
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Animatix Vello GPU image"),
        size: wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: mip_levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let write_mip = |level: u32, data: &[u8], w: u32, h: u32| {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    };

    write_mip(0, &bytes, image.width, image.height);
    let mut resident_bytes = bytes.len();
    if mip_levels > 1 {
        let mut level_w = image.width;
        let mut level_h = image.height;
        let mut prev_owned: Option<Vec<u8>> = None;
        for level in 1..mip_levels {
            let src = prev_owned.as_deref().unwrap_or(bytes.as_ref());
            let (next, next_w, next_h) = downsample_mip_level(src, level_w, level_h);
            write_mip(level, &next, next_w, next_h);
            resident_bytes = resident_bytes.saturating_add(next.len());
            level_w = next_w;
            level_h = next_h;
            prev_owned = Some(next);
        }
    }

    Ok((texture.create_view(&wgpu::TextureViewDescriptor::default()), resident_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_level_count_matches_largest_dimension() {
        assert_eq!(mip_level_count(1, 1), 1);
        assert_eq!(mip_level_count(2, 1), 2);
        assert_eq!(mip_level_count(4, 4), 3);
        assert_eq!(mip_level_count(5, 3), 3);
        assert_eq!(mip_level_count(512, 256), 10);
        assert_eq!(mip_level_count(2048, 2048), 12);
    }

    #[test]
    fn downsample_averages_checkerboard_and_handles_odd_extents() {
        // 4x4 high-contrast black/white checkerboard -> 2x2 uniform mid-gray (128).
        let mut checker = Vec::with_capacity(4 * 4 * 4);
        for y in 0..4 {
            for x in 0..4 {
                let v = if (x + y) % 2 == 0 { 0u8 } else { 255u8 };
                checker.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let (mip1, w1, h1) = downsample_mip_level(&checker, 4, 4);
        assert_eq!((w1, h1), (2, 2));
        for px in mip1.as_chunks::<4>().0 {
            assert_eq!(px, &[128, 128, 128, 255]);
        }

        // Odd 3x1 strip reduces cleanly to 1x1 without out-of-bounds indexing.
        let strip = [10u8, 20, 30, 255, 50, 60, 70, 255, 90, 100, 110, 255];
        let (mip_odd, wo, ho) = downsample_mip_level(&strip, 3, 1);
        assert_eq!((wo, ho), (1, 1));
        assert_eq!(mip_odd, vec![30, 40, 50, 255]);
    }
}
