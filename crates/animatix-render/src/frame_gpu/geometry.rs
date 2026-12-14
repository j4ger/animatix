//! Pixel rectangles, target texture allocation, texture copies, and draw transforms.

use animatix::scene::Draw;
use animatix::timeline::SceneDimensions;
use animatix::timeline::effects::EffectRegion;
use kurbo::{Affine, Rect};

use super::{FORMAT, TARGET_USAGES};

#[derive(Clone, Copy)]
pub(super) struct PixelRect {
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) width: u32,
    pub(super) height: u32,
}

impl PixelRect {
    pub(super) fn full(view: &wgpu::TextureView) -> Self {
        let (width, height) = dimensions(view);
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    pub(super) fn rasterized(
        region: EffectRegion,
        raster: Affine,
        view: &wgpu::TextureView,
    ) -> Option<Self> {
        Self::clipped(raster_bounds(region, raster), view)
    }

    pub(super) fn clipped(rect: Rect, view: &wgpu::TextureView) -> Option<Self> {
        let (width, height) = dimensions(view);
        let x = rect.x0.floor().clamp(0.0, f64::from(width)) as u32;
        let y = rect.y0.floor().clamp(0.0, f64::from(height)) as u32;
        let right = rect.x1.ceil().clamp(0.0, f64::from(width)) as u32;
        let bottom = rect.y1.ceil().clamp(0.0, f64::from(height)) as u32;
        (right > x && bottom > y).then(|| Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }

    pub(super) fn rect(self) -> Rect {
        Rect::new(
            self.x.into(),
            self.y.into(),
            (self.x + self.width).into(),
            (self.y + self.height).into(),
        )
    }

    pub(super) fn size(self) -> SceneDimensions {
        SceneDimensions {
            width: self.width,
            height: self.height,
        }
    }
}

pub(super) fn dimensions(view: &wgpu::TextureView) -> (u32, u32) {
    (view.texture().width(), view.texture().height())
}

pub(super) fn raster_bounds(region: EffectRegion, raster: Affine) -> Rect {
    let [x, y] = region.origin.map(f64::from);
    raster.transform_rect_bbox(Rect::from_origin_size(
        (x, y),
        (f64::from(region.size.width), f64::from(region.size.height)),
    ))
}

pub(super) fn raster_scale(raster: Affine) -> f32 {
    let [a, b, ..] = raster.as_coeffs();
    a.hypot(b) as f32
}

pub(super) fn scaled_extent(extent: u32, scale: f32) -> u32 {
    ((extent as f32 * scale).round() as u32).max(1)
}

pub(crate) fn target(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("Animatix Vello GPU frame target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: TARGET_USAGES,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

pub(super) fn encode_copy(
    encoder: &mut wgpu::CommandEncoder,
    source: &wgpu::TextureView,
    rect: PixelRect,
    destination: &wgpu::TextureView,
) {
    encoder.copy_texture_to_texture(
        wgpu::TexelCopyTextureInfo {
            origin: wgpu::Origin3d {
                x: rect.x,
                y: rect.y,
                z: 0,
            },
            ..source.texture().as_image_copy()
        },
        destination.texture().as_image_copy(),
        wgpu::Extent3d {
            width: rect.width,
            height: rect.height,
            depth_or_array_layers: 1,
        },
    );
}

pub(super) fn transform_draw(mut draw: Draw, raster: Affine) -> Draw {
    match &mut draw {
        Draw::Fill { transform, .. }
        | Draw::FillRect { transform, .. }
        | Draw::Stroke { transform, .. }
        | Draw::Push { transform, .. }
        | Draw::BlurredRect { transform, .. }
        | Draw::Spatial { transform, .. }
        | Draw::Texture { transform, .. } => *transform = raster * *transform,
        Draw::StrokeRect(stroke_rect) => stroke_rect.transform = raster * stroke_rect.transform,
        Draw::Glyphs(run) => run.transform = raster * run.transform,
        Draw::Sampled(sampled) => sampled.transform = raster * sampled.transform,
        Draw::Filter(_) | Draw::Backdrop(_) | Draw::Pop => {},
    }
    draw
}
