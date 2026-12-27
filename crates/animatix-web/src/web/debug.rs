//! Diagnostic probes for the player: SVG state and flat canvas fills.

use animatix::composition::BuildTarget;
use animatix::scene::{Draw, Scene};
use animatix::timeline::DebugRenderOptions;
use wasm_bindgen::prelude::*;
use wgpu::CurrentSurfaceTexture;

use super::AmxPlayer;
use super::context::try_with_engine;

/// One asset-cache entry of [`AmxPlayer::debug_svg_stats`].
#[derive(serde::Serialize)]
struct SvgCacheEntry {
    url: String,
    paths: usize,
}

/// One track row of [`AmxPlayer::debug_svg_stats`].
#[derive(serde::Serialize)]
struct SvgTrackEntry {
    label: String,
    paths: usize,
    /// Paths the track evaluates to at the probe time.
    paths_at_t: Option<usize>,
    /// The track's authored opacity at the probe time.
    opacity_at_t: f32,
}

/// The payload of [`AmxPlayer::debug_svg_stats`].
#[derive(serde::Serialize)]
struct SvgStats {
    cache: Vec<SvgCacheEntry>,
    tracks: Vec<SvgTrackEntry>,
    vello: VelloStats,
}

/// Draw/path counts of the probed frame's vello encoding.
#[derive(serde::Serialize)]
struct VelloStats {
    draws: usize,
    paths: u32,
}

#[wasm_bindgen]
impl AmxPlayer {
    /// Report cached SVG path counts by URL and each track's static and
    /// evaluated path counts and opacity at `time_s`. Sample at or after
    /// entrance: hidden actors can look empty before reveal.
    /// Returns `null` when no document is loaded.
    pub fn debug_svg_stats(&self, time_ms: f64) -> Result<JsValue, JsError> {
        if !time_ms.is_finite() || time_ms < 0.0 || time_ms > u64::MAX as f64 {
            return Err(JsError::new(
                "debug_svg_stats: time_ms must be a finite non-negative number",
            ));
        }
        let time_ms = time_ms as u64;
        let Some(target) = &self.target else {
            return serde_wasm_bindgen::to_value(&Option::<()>::None)
                .map_err(|e| JsError::new(&format!("failed to serialize: {e}")));
        };
        let timeline = match target {
            BuildTarget::SingleScene(timeline) => timeline,
            BuildTarget::MultiScene(composition) => match composition.scenes.values().next() {
                Some(scene) => &scene.timeline,
                None => {
                    return Err(JsError::new("composition has no scenes"));
                },
            },
        };
        let mut cache: Vec<SvgCacheEntry> = timeline
            .asset_cache()
            .svg_paths()
            .map(|(url, paths)| SvgCacheEntry {
                url: url.clone(),
                paths: paths.len(),
            })
            .collect();
        cache.sort_by(|a, b| a.url.cmp(&b.url));
        let mut tracks: Vec<SvgTrackEntry> = timeline
            .tracks()
            .iter()
            .map(|(label, id)| {
                let world = timeline.world();
                SvgTrackEntry {
                    label: label.to_string(),
                    paths: world.svg_paths(id).len(),
                    paths_at_t: world.svg_paths_at(id, time_ms).map(|paths| paths.len()),
                    opacity_at_t: animatix::timeline::TrackAccessor::get(
                        &world.style(id).opacity,
                        time_ms,
                        1.0,
                    ),
                }
            })
            .collect();
        tracks.sort_by(|a, b| a.label.cmp(&b.label));
        // Missing draws here implicate evaluation; encoded draws that vanish
        // on screen implicate the GPU path.
        let mut no_filters: Option<&mut dyn animatix::timeline::effects::FilterBackend> = None;
        let scene = timeline.evaluate_with_debug(
            time_ms as f64 / 1000.0,
            self.dims,
            DebugRenderOptions::default(),
            &mut no_filters,
        );
        let vello = VelloStats {
            draws: scene.draws().len(),
            paths: scene_path_count(&scene),
        };
        serde_wasm_bindgen::to_value(&SvgStats {
            cache,
            tracks,
            vello,
        })
        .map_err(|e| JsError::new(&format!("failed to serialize svg stats: {e}")))
    }

    /// Diagnostic: clear the canvas with a solid color through raw wgpu,
    /// bypassing vello entirely. Bisects "scene content" vs "present chain".
    pub fn debug_fill(&mut self, r: f32, g: f32, b: f32) -> Result<(), JsError> {
        if let Some(webgl) = self.webgl.clone() {
            return self.debug_fill_inner(&webgl.device, &webgl.queue, r, g, b);
        }
        try_with_engine(|ctx| {
            let ctx = ctx.map_err(|e| JsError::new(&e))?;
            if self.device_generation != ctx.generation {
                return Err(JsError::new("WebGPU context generation changed"));
            }
            self.debug_fill_inner(&ctx.device, &ctx.queue, r, g, b)
        })
    }

    fn debug_fill_inner(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        r: f32,
        g: f32,
        b: f32,
    ) -> Result<(), JsError> {
        let frame = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            },
            _ => return Ok(()),
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("animatix-web debug fill"),
        });
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("animatix-web debug fill pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: r as f64,
                            g: g as f64,
                            b: b as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        queue.submit(std::iter::once(encoder.finish()));
        queue.present(frame);
        // A flat fill no longer matches the saved signature; redraw next frame.
        self.dedup.invalidate();
        Ok(())
    }
}

fn scene_path_count(scene: &Scene) -> u32 {
    scene.draws().iter().fold(0_u32, |count, draw| {
        count.saturating_add(match draw {
            Draw::Fill { .. }
            | Draw::FillRect { .. }
            | Draw::Stroke { .. }
            | Draw::StrokeRect(_)
            | Draw::Push { .. }
            | Draw::BlurredRect { .. } => 1,
            Draw::Filter(filter) => scene_path_count(&filter.scene),
            Draw::Sampled(sampled) => scene_path_count(&sampled.scene).saturating_add(
                sampled.alternative.as_ref().map_or(0, |(scene, _)| scene_path_count(scene)),
            ),
            Draw::Backdrop(backdrop) => scene_path_count(&backdrop.children),
            Draw::Mask(mask) => {
                scene_path_count(&mask.content).saturating_add(scene_path_count(&mask.mask.matte))
            },
            Draw::Pop | Draw::Glyphs(_) | Draw::Texture { .. } | Draw::Spatial { .. } => 0,
        })
    })
}
