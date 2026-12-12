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
        let view = upload_image(device, queue, image, opaque)?;
        self.insert(id, view.clone(), image.data.data().len());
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

fn upload_image(
    device: &Device,
    queue: &Queue,
    image: &peniko::ImageData,
    opaque: bool,
) -> Result<TextureView, RenderError> {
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

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Animatix Vello GPU image"),
        size: wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(image.width * 4),
            rows_per_image: Some(image.height),
        },
        wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        },
    );
    Ok(texture.create_view(&wgpu::TextureViewDescriptor::default()))
}
