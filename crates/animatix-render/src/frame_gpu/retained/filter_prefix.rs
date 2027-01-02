//! Retain the post-effect raster of a leading static inline `Draw::Filter`
//! (such as a `Backdrop` with `Pattern`, static `Grain`, or `Vignette`) across
//! frames so animated foreground draws only pay a texture copy instead of
//! re-running the backdrop Vello + WGSL passes every frame.

use super::*;
use animatix::scene::FilterDraw;

struct CachedFilterPrefix {
    filter: Box<FilterDraw>,
    raster: Affine,
    color: peniko::Color,
    view: wgpu::TextureView,
}

#[derive(Default)]
pub(in crate::frame_gpu) struct RetainedFilterPrefix {
    previous: Option<Box<FilterDraw>>,
    cached: Option<CachedFilterPrefix>,
}

impl RetainedFilterPrefix {
    pub(super) fn clear(&mut self) {
        self.previous = None;
        self.cached = None;
    }
}

fn rest_has_only_plain_and_deferred(rest: &[Draw]) -> Option<Option<usize>> {
    let first_effect = rest
        .iter()
        .position(|draw| matches!(draw, Draw::Filter(_) | Draw::Backdrop(_) | Draw::Mask(_)));
    let Some(idx) = first_effect else {
        return Some(None);
    };
    let trailing_deferred_only = rest[idx..].iter().all(|draw| {
        matches!(draw, Draw::Filter(filter) if filter.placement != CompositePlacement::Inline)
            || matches!(draw, Draw::Backdrop(_))
    });
    trailing_deferred_only.then_some(Some(idx))
}

impl FrameGpu {
    /// Attempt to paint `draws` using a cached leading static inline `Draw::Filter`
    /// prefix. Returns `Ok(true)` when handled, `Ok(false)` to fall back to the
    /// general `paint` path.
    pub(in crate::frame_gpu) fn try_paint_static_filter_prefix(
        &mut self,
        draws: &[Draw],
        target: PaintTarget<'_>,
        color: peniko::Color,
        commands: &mut FrameCommands,
    ) -> Result<bool, String> {
        if !target.allow_retained {
            return Ok(false);
        }
        let Some(Draw::Filter(filter)) = draws.first() else {
            self.filter_prefix.clear();
            return Ok(false);
        };
        if filter.placement != CompositePlacement::Inline || filter.chain.uses_time_ms() {
            self.filter_prefix.clear();
            return Ok(false);
        }
        let (w, h) = dimensions(target.view);
        if u64::from(w) * u64::from(h) > MAX_RETAINED_PIXELS {
            self.filter_prefix.clear();
            return Ok(false);
        }
        let rest = &draws[1..];
        let Some(first_rest_effect) = rest_has_only_plain_and_deferred(rest) else {
            return Ok(false);
        };

        let cache_hit = self.filter_prefix.cached.as_ref().is_some_and(|cached| {
            cached.raster == target.raster
                && cached.color == color
                && dimensions(&cached.view) == (w, h)
                && *cached.filter == **filter
        });

        let cached_view = if cache_hit {
            self.counters.retained_prefix_hit = true;
            self.filter_prefix.cached.as_ref().expect("checked hit").view.clone()
        } else {
            let matches_prev = self.filter_prefix.previous.as_deref() == Some(filter.as_ref());
            if !matches_prev {
                self.filter_prefix.previous = Some(filter.clone());
                self.filter_prefix.cached = None;
                return Ok(false);
            }
            let view = match self.filter_prefix.cached.take() {
                Some(prev) if dimensions(&prev.view) == (w, h) => prev.view,
                _ => {
                    self.counters.transient_gpu_objects += 1;
                    super::target(&self.device, w, h)
                },
            };
            self.render_leading_filter_into(filter, &view, target, color, commands)?;
            self.filter_prefix.cached = Some(CachedFilterPrefix {
                filter: filter.clone(),
                raster: target.raster,
                color,
                view: view.clone(),
            });
            view
        };

        self.composite_cached_filter_prefix(
            &cached_view,
            rest,
            first_rest_effect,
            target,
            commands,
        )?;
        Ok(true)
    }

    fn render_leading_filter_into(
        &mut self,
        filter: &FilterDraw,
        cache_view: &wgpu::TextureView,
        target: PaintTarget<'_>,
        color: peniko::Color,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        let checkpoint = self.used;
        let filtered = self.filtered_scene(
            &filter.scene,
            filter.region,
            &filter.chain,
            PaintTarget {
                view: cache_view,
                allow_retained: false,
                ..target
            },
            commands,
        )?;
        let [r, g, b, a] = color.components.map(f64::from);
        let clear_color = wgpu::Color {
            r: r * a,
            g: g * a,
            b: b * a,
            a,
        };
        if let Some((view, area)) = filtered {
            if (filter.opacity - 1.0).abs() < 1e-6 {
                let (fw, fh) = dimensions(&view);
                self.compositor.encode_layers(
                    &self.device,
                    &self.queue,
                    commands.encoder(&self.device),
                    &[CompositeLayer {
                        view,
                        rect: area,
                        extent: [fw, fh],
                    }],
                    cache_view,
                    FORMAT,
                    clear_color,
                );
            } else {
                self.compositor.encode_layers(
                    &self.device,
                    &self.queue,
                    commands.encoder(&self.device),
                    &[],
                    cache_view,
                    FORMAT,
                    clear_color,
                );
                self.composite(
                    cache_view,
                    &view,
                    area,
                    area,
                    [3.0, filter.opacity, 0.0, 0.0],
                    commands,
                );
            }
        } else {
            self.compositor.encode_layers(
                &self.device,
                &self.queue,
                commands.encoder(&self.device),
                &[],
                cache_view,
                FORMAT,
                clear_color,
            );
        }
        self.used = checkpoint;
        Ok(())
    }

    fn composite_cached_filter_prefix(
        &mut self,
        cached_view: &wgpu::TextureView,
        rest: &[Draw],
        first_rest_effect: Option<usize>,
        target: PaintTarget<'_>,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        let plain_end = first_rest_effect.unwrap_or(rest.len());
        let plain_rest = &rest[..plain_end];
        if plain_rest.is_empty() {
            encode_copy(
                commands.encoder(&self.device),
                cached_view,
                PixelRect::full(cached_view),
                target.view,
            );
        } else {
            let encoder = commands.raster(&self.device, &self.queue, self.effects.as_mut());
            encode_copy(encoder, cached_view, PixelRect::full(cached_view), target.view);
            self.raster
                .encode_draws_with_flags(
                    plain_rest,
                    SceneFlags::from_draws(plain_rest),
                    target.view,
                    target.raster,
                    None,
                    TargetInit::SrcOver,
                    encoder,
                )
                .map_err(|error| error.to_string())?;
        }
        if let Some(idx) = first_rest_effect {
            self.paint_deferred_draws(&rest[idx..], target, commands)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::offscreen::OffscreenRenderer;
    use animatix::scene::{CompositePlacement, Scene};
    use animatix::timeline::SceneDimensions;
    use animatix::timeline::effects::{EffectChain, EffectInstance};
    use animatix_core::effect::{EffectId, EffectParamValue, EffectParams};
    use kurbo::{Affine, Rect};

    fn pattern_backdrop_scene(fg_x: f64) -> Scene {
        let mut bg = Scene::new();
        bg.fill(
            peniko::Fill::NonZero,
            Affine::IDENTITY,
            peniko::Color::from_rgba8(30, 40, 50, 255),
            None,
            &Rect::new(0.0, 0.0, 128.0, 128.0),
        );
        let chain = EffectChain {
            instances: vec![EffectInstance {
                id: EffectId::new("Pattern"),
                enabled: true,
                params: EffectParams {
                    values: vec![
                        EffectParamValue::U32(0),
                        EffectParamValue::F32(24.0),
                        EffectParamValue::F32(1.5),
                        EffectParamValue::F32(0.35),
                        EffectParamValue::Vec4([0.8, 0.9, 1.0, 1.0]),
                        EffectParamValue::F32(4.0),
                    ],
                },
            }],
            time_ms: 0.0,
            point_centers: Vec::new(),
        };
        let mut scene = Scene::new();
        scene.push_filter(bg, None, chain, 1.0, CompositePlacement::Inline);
        scene.fill(
            peniko::Fill::NonZero,
            Affine::IDENTITY,
            peniko::Color::from_rgba8(240, 120, 60, 255),
            None,
            &Rect::new(fg_x, 20.0, fg_x + 32.0, 52.0),
        );
        scene
    }

    #[test]
    fn pattern_premul_runs_in_single_pass_and_static_filter_prefix_hits_zero_effect_passes() {
        let dims = SceneDimensions {
            width: 128,
            height: 128,
        };
        let mut renderer = OffscreenRenderer::new_noop(dims.width, dims.height).expect("noop");

        // Frame 0: cold — Pattern runs directly in premultiplied RGBA8 (1 effect pass, not 3).
        let c0 = renderer.dry_run_scene(&pattern_backdrop_scene(10.0), dims).expect("frame 0");
        assert_eq!(c0.effect_passes, 1, "premul Pattern must take 1 effect pass, got {c0:?}");

        // Frame 1: proves backdrop is static across 2 frames and populates filter_prefix cache.
        let c1 = renderer.dry_run_scene(&pattern_backdrop_scene(20.0), dims).expect("frame 1");
        assert_eq!(c1.effect_passes, 1, "warmup frame runs Pattern once, got {c1:?}");

        // Frame 2: steady-state animated foreground over static Backdrop hits cached texture!
        let c2 = renderer.dry_run_scene(&pattern_backdrop_scene(30.0), dims).expect("frame 2");
        assert!(c2.retained_prefix_hit, "frame 2 should hit retained filter prefix: {c2:?}");
        assert_eq!(c2.effect_passes, 0, "cached static Backdrop must run 0 effect passes: {c2:?}");
        assert_eq!(c2.vello_passes, 1, "only animated foreground needs Vello: {c2:?}");
    }
}
