//! Offscreen soft-feather and alpha/luminance matte evaluation for [`MaskDraw`]
//! and masked [`PendingBackdrop`] scopes.

use animatix::scene::{MaskDraw, MaskMode, MaskSpec};
use animatix::timeline::effects::{
    EffectChain, EffectId, EffectInstance, EffectParamValue, EffectParams,
};
use kurbo::{Affine, Rect};

use super::{
    FORMAT, FrameCommands, FrameGpu, PaintTarget, Parameters, PixelRect, dimensions, encode_copy,
    raster_scale,
};

fn blur_chain(radius: f32) -> EffectChain {
    EffectChain {
        instances: vec![EffectInstance {
            id: EffectId::new("Blur"),
            enabled: true,
            params: EffectParams {
                values: vec![EffectParamValue::F32(radius)],
            },
        }],
        time_ms: 0.0,
        ..Default::default()
    }
}

fn mask_settings(spec: &MaskSpec, normalize_to_white_alpha: bool) -> [f32; 4] {
    let is_luma = if spec.mode == MaskMode::Luminance {
        1.0
    } else {
        0.0
    };
    let is_invert = if spec.invert { 1.0 } else { 0.0 };
    let norm = if normalize_to_white_alpha { 1.0 } else { 0.0 };
    [is_luma, is_invert, 1.0, norm]
}

impl FrameGpu {
    /// Render a [`MaskDraw`] (`content` modulated by `mask`) into a reusable
    /// scratch texture covering its clipped raster ROI.
    pub(super) fn masked_scene(
        &mut self,
        mask_draw: &MaskDraw,
        target: PaintTarget<'_>,
        commands: &mut FrameCommands,
    ) -> Result<Option<(wgpu::TextureView, Rect)>, String> {
        if mask_draw.content.draws().is_empty() {
            return Ok(None);
        }
        let area_px = match mask_draw.mask.bounds {
            Some(scene_rect) => {
                let raster_rect = target.raster.transform_rect_bbox(scene_rect);
                let Some(clipped) = PixelRect::clipped(raster_rect, target.view) else {
                    return Ok(None);
                };
                clipped
            },
            None => PixelRect::full(target.view),
        };
        if area_px.width == 0 || area_px.height == 0 {
            return Ok(None);
        }

        let result = self.scratch(area_px.width, area_px.height);
        let checkpoint = self.used;

        let content_view = self.scratch(area_px.width, area_px.height);
        let shifted =
            Affine::translate((-f64::from(area_px.x), -f64::from(area_px.y))) * target.raster;
        self.paint(
            &mask_draw.content,
            PaintTarget {
                view: &content_view,
                raster: shifted,
                canvas: target.canvas,
                allow_retained: false,
            },
            peniko::Color::TRANSPARENT,
            commands,
        )?;

        let matte_view =
            self.evaluate_mask_matte(&mask_draw.mask, area_px, target, false, commands)?;
        let settings = mask_settings(&mask_draw.mask, false);
        let encoder = commands.encoder(&self.device);
        self.compositor.encode_mask_apply(
            &self.device,
            &self.queue,
            encoder,
            &content_view,
            &matte_view,
            &result,
            FORMAT,
            settings,
        );

        self.used = checkpoint;
        Ok(Some((result, area_px.rect())))
    }

    /// Evaluate one [`MaskSpec`] over `area` in destination pixel space.
    ///
    /// When `normalize_alpha` is `true`, the returned texture's `.a` channel is
    /// guaranteed to hold the final `[0, 1]` mask weight (applying luminance
    /// conversion and `invert` when required).
    pub(super) fn evaluate_mask_matte(
        &mut self,
        spec: &MaskSpec,
        area: PixelRect,
        target: PaintTarget<'_>,
        normalize_alpha: bool,
        commands: &mut FrameCommands,
    ) -> Result<wgpu::TextureView, String> {
        let matte_out = self.scratch(area.width, area.height);
        let checkpoint = self.used;

        let scale = raster_scale(target.raster);
        let feather_px = if spec.feather.is_finite() && spec.feather > 0.0 {
            spec.feather * scale
        } else {
            0.0
        };
        let needs_norm = normalize_alpha && (spec.mode == MaskMode::Luminance || spec.invert);

        if feather_px < 0.5 {
            let shifted =
                Affine::translate((-f64::from(area.x), -f64::from(area.y))) * target.raster;
            if needs_norm {
                let raw = self.scratch(area.width, area.height);
                self.paint(
                    &spec.matte,
                    PaintTarget {
                        view: &raw,
                        raster: shifted,
                        canvas: target.canvas,
                        allow_retained: false,
                    },
                    peniko::Color::TRANSPARENT,
                    commands,
                )?;
                let settings = mask_settings(spec, true);
                let encoder = commands.encoder(&self.device);
                self.compositor.encode_mask_apply(
                    &self.device,
                    &self.queue,
                    encoder,
                    &raw,
                    &raw,
                    &matte_out,
                    FORMAT,
                    settings,
                );
            } else {
                self.paint(
                    &spec.matte,
                    PaintTarget {
                        view: &matte_out,
                        raster: shifted,
                        canvas: target.canvas,
                        allow_retained: false,
                    },
                    peniko::Color::TRANSPARENT,
                    commands,
                )?;
            }
            self.used = checkpoint;
            return Ok(matte_out);
        }

        let max_dim = self.device.limits().max_texture_dimension_2d.min(u32::from(u16::MAX));
        let max_pad_x = max_dim.saturating_sub(area.width) / 2;
        let max_pad_y = max_dim.saturating_sub(area.height) / 2;
        let pad = (feather_px.ceil() as u32)
            .clamp(1, 256)
            .min(max_pad_x)
            .min(max_pad_y);
        let pw = area.width + 2 * pad;
        let ph = area.height + 2 * pad;
        let padded = self.scratch(pw, ph);
        let shifted = Affine::translate((
            -f64::from(area.x) + f64::from(pad),
            -f64::from(area.y) + f64::from(pad),
        )) * target.raster;
        self.paint(
            &spec.matte,
            PaintTarget {
                view: &padded,
                raster: shifted,
                canvas: target.canvas,
                allow_retained: false,
            },
            peniko::Color::TRANSPARENT,
            commands,
        )?;

        let chain = blur_chain(spec.feather);
        let blurred = self.run_effects(
            &padded,
            [area.x as f32 - pad as f32, area.y as f32 - pad as f32],
            &chain,
            target.raster,
            commands,
        )?;
        let crop_rect = PixelRect {
            x: pad,
            y: pad,
            width: area.width,
            height: area.height,
        };

        if needs_norm {
            let cropped = self.scratch(area.width, area.height);
            encode_copy(commands.encoder(&self.device), &blurred, crop_rect, &cropped);
            let settings = mask_settings(spec, true);
            let encoder = commands.encoder(&self.device);
            self.compositor.encode_mask_apply(
                &self.device,
                &self.queue,
                encoder,
                &cropped,
                &cropped,
                &matte_out,
                FORMAT,
                settings,
            );
        } else {
            encode_copy(commands.encoder(&self.device), &blurred, crop_rect, &matte_out);
        }

        self.used = checkpoint;
        Ok(matte_out)
    }

    /// Evaluate and intersect one or more enclosing [`MaskSpec`]s over `scissor`,
    /// returning a single RGBA8 view whose `.a` holds the combined mask weight.
    pub(super) fn combine_backdrop_masks(
        &mut self,
        masks: &[MaskSpec],
        scissor: PixelRect,
        target: PaintTarget<'_>,
        commands: &mut FrameCommands,
    ) -> Result<wgpu::TextureView, String> {
        debug_assert!(!masks.is_empty());
        let mut combined = self.evaluate_mask_matte(&masks[0], scissor, target, true, commands)?;
        for spec in &masks[1..] {
            let next_out = self.scratch(scissor.width, scissor.height);
            let checkpoint = self.used;
            let next_matte = self.evaluate_mask_matte(spec, scissor, target, false, commands)?;
            let settings = mask_settings(spec, false);
            let encoder = commands.encoder(&self.device);
            self.compositor.encode_mask_apply(
                &self.device,
                &self.queue,
                encoder,
                &combined,
                &next_matte,
                &next_out,
                FORMAT,
                settings,
            );
            self.used = checkpoint;
            let _ = dimensions(&combined);
            combined = next_out;
        }
        Ok(combined)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn composite_masked_backdrop(
        &mut self,
        target: PaintTarget<'_>,
        masks: &[MaskSpec],
        filtered: &wgpu::TextureView,
        filtered_size: (u32, u32),
        source_area: Rect,
        clip_rect: Rect,
        scissor: PixelRect,
        settings: [f32; 4],
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        let mask_checkpoint = self.used;
        let saved_filtered = self.scratch(filtered_size.0, filtered_size.1);
        encode_copy(
            commands.encoder(&self.device),
            filtered,
            PixelRect::full(&saved_filtered),
            &saved_filtered,
        );
        let matte_view = self.combine_backdrop_masks(masks, scissor, target, commands)?;
        let params = Parameters {
            clip: [
                clip_rect.x0 as f32,
                clip_rect.y0 as f32,
                clip_rect.x1 as f32,
                clip_rect.y1 as f32,
            ],
            source: [
                source_area.x0 as f32,
                source_area.y0 as f32,
                source_area.width() as f32,
                source_area.height() as f32,
            ],
            settings,
        };
        let encoder = commands.encoder(&self.device);
        self.compositor.encode_masked_over_in_place(
            &self.device,
            &self.queue,
            encoder,
            &matte_view,
            &saved_filtered,
            target.view,
            FORMAT,
            clip_rect,
            params,
        );
        self.used = mask_checkpoint;
        Ok(())
    }
}
