//! Playback state entry points: duration, pause points, scrubbing, render
//! scale, and CPU frame benchmarks.

use wasm_bindgen::prelude::*;

use super::frame::raster_dims;
use super::{AmxPlayer, MAX_RENDER_SCALE, MIN_RENDER_SCALE};

#[wasm_bindgen]
impl AmxPlayer {
    /// Whether a document is currently loaded and renderable.
    pub fn has_document(&self) -> bool {
        self.target.is_some()
    }

    pub fn duration_s(&self) -> f64 {
        self.duration_s
    }

    /// Interactive pause points across the document in seconds.
    pub fn pause_points(&self) -> Vec<f64> {
        self.target.as_ref().map(|t| t.pause_points_s().collect()).unwrap_or_default()
    }

    /// Returns the next pause point strictly after `current_time_s` in seconds.
    pub fn step_next(&self, current_time_s: f64) -> Option<f64> {
        self.target.as_ref().and_then(|t| t.step_next(current_time_s))
    }

    /// Returns the previous pause point strictly before `current_time_s` in seconds.
    pub fn step_prev(&self, current_time_s: f64) -> Option<f64> {
        self.target.as_ref().and_then(|t| t.step_prev(current_time_s))
    }

    /// Presentation transport command, separate from the browser playback clock.
    pub fn presentation_step(
        &self,
        time: f64,
        playing: bool,
        backward: bool,
    ) -> Result<JsValue, JsError> {
        use animatix::composition::presentation::{self, StepDecision};
        let Some(target) = &self.target else {
            return Ok(JsValue::UNDEFINED);
        };
        let decision = if backward {
            presentation::step_back(target.pause_points_s(), time)
        } else {
            presentation::step_forward(target.pause_points_s(), time, self.duration_s, playing)
        };
        let payload = match decision {
            StepDecision::PauseAt(t) => ("pause", Some(t)),
            StepDecision::PauseAtStart => ("start", Some(0.0)),
            StepDecision::ResumeToStep => ("step", None),
            StepDecision::ResumeToEnd => ("end", None),
            StepDecision::Restart => ("restart", Some(0.0)),
        };
        serde_wasm_bindgen::to_value(&payload).map_err(|error| JsError::new(&error.to_string()))
    }

    pub fn presentation_crossed_pause(&self, old: f64, next: f64) -> Option<f64> {
        self.target.as_ref().and_then(|target| {
            animatix::composition::presentation::crossed_pause(target.pause_points_s(), old, next)
        })
    }

    /// Set raster scale, clamped to `MIN_RENDER_SCALE..=MAX_RENDER_SCALE`, and
    /// return the effective value. GPU cost tracks raster pixels; layout uses
    /// unscaled scene dimensions. The blit fits the raster to the canvas.
    /// Use `debug_bench_frames` to measure rendering cost.
    pub fn set_render_scale(&mut self, scale: f64) -> f64 {
        let scale = if scale.is_finite() { scale as f32 } else { 1.0 };
        let scale = scale.clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE);
        if self.render_scale != scale {
            self.dedup.invalidate();
            self.render_scale = scale;
        }
        self.render_scale as f64
    }

    /// Whether this document can use the independent Space3D sampling budget.
    pub fn uses_spatial_raster(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(animatix::composition::BuildTarget::uses_spatial_raster)
    }

    /// Multiply the Space3D sampling density without changing the canvas size.
    pub fn set_spatial_quality(&mut self, quality: f64) -> f64 {
        let quality = if quality.is_finite() {
            quality.clamp(0.25, 1.) as f32
        } else {
            1.
        };
        if self.spatial_quality != quality {
            self.spatial_quality = quality;
            self.dedup.invalidate();
        }
        f64::from(quality)
    }

    pub fn render_scale(&self) -> f64 {
        self.render_scale as f64
    }

    /// The offscreen raster size the next frame will render at, in pixels.
    pub fn raster_width(&self) -> u32 {
        raster_dims(self.dims, self.render_scale).0
    }

    pub fn raster_height(&self) -> u32 {
        raster_dims(self.dims, self.render_scale).1
    }

    /// Render a specific time with presentation dedup disabled for this call.
    /// Use for GPU workload benchmarks that require one submission per sample.
    pub fn debug_render_frame_uncached(&mut self, time_s: f64) -> Result<bool, JsError> {
        self.dedup.invalidate();
        self.render_frame(time_s)
    }

    /// Render `frames` times and report CPU cost as JSON:
    ///
    /// ```text
    /// { frames, scene: [w, h], raster: [w, h], scale, cpu_ms,
    ///   cpu_p50_ms, cpu_p90_ms, cpu_max_ms }
    /// ```
    ///
    /// Pair with [`crate::web::debug_gpu_drain`] to measure elapsed time per frame:
    ///
    /// ```js
    /// const t0 = performance.now();
    /// const cpu = JSON.parse(player.debug_bench_frames(60, 1 / 60));
    /// await debug_gpu_drain();
    /// const perFrameMs = (performance.now() - t0) / cpu.frames;
    /// ```
    ///
    /// `cpu_ms` times `render_frame` (evaluation, encoding and submission).
    /// `queue.submit` does not wait for the GPU; the drain includes completion.
    /// Drive frames directly because backgrounded or headless tabs may lack rAF.
    ///
    /// Warm the pipeline with `debug_bench_warmup` and drain before timing.
    pub fn debug_bench_frames(&mut self, frames: u32, step_s: f64) -> Result<JsValue, JsError> {
        let frames = frames.clamp(1, 2000);
        let step = if step_s.is_finite() && step_s > 0.0 {
            step_s
        } else {
            1.0 / 60.0
        };
        if !self.has_document() {
            return Err(JsError::new("no document loaded"));
        }

        let mut cpu = Vec::with_capacity(frames as usize);
        for i in 0..frames {
            let t0 = now_ms();
            // Force a draw even at repeated times; dedup would measure a no-op.
            self.debug_render_frame_uncached(i as f64 * step)?;
            cpu.push(now_ms() - t0);
        }
        let cpu_ms = cpu.iter().sum::<f64>() / frames as f64;
        cpu.sort_by(f64::total_cmp);
        let pick = |p: f64| -> f64 {
            let idx = ((cpu.len() - 1) as f64 * p).round() as usize;
            cpu[idx.min(cpu.len() - 1)]
        };
        let raster = raster_dims(self.dims, self.render_scale);
        Ok(JsValue::from_str(&format!(
            "{{\"frames\":{frames},\"scene\":[{},{}],\"raster\":[{},{}],\"scale\":{},\
             \"cpu_ms\":{cpu_ms:.4},\"cpu_p50_ms\":{:.4},\"cpu_p90_ms\":{:.4},\"cpu_max_ms\":{:.4}}}",
            self.dims.width,
            self.dims.height,
            raster.0,
            raster.1,
            self.render_scale,
            pick(0.5),
            pick(0.9),
            pick(1.0),
        )))
    }

    /// Submit `frames` warm-up frames. Await [`crate::web::debug_gpu_drain`]
    /// before timing to exclude first-frame pipeline compilation.
    pub fn debug_bench_warmup(&mut self, frames: u32) -> Result<(), JsError> {
        if !self.has_document() {
            return Ok(());
        }
        for i in 0..frames.max(1) {
            self.render_frame(i as f64 / 60.0)?;
        }
        Ok(())
    }

    /// Read-only counts of drawn and deduplicated frames. Keep the snake_case
    /// export used by the optional call in `web/dev/perf-probe.html`.
    pub fn debug_dedup_stats(&self) -> Result<JsValue, JsError> {
        let stats = crate::dto::DedupStatsDto {
            drawn: self.frames_drawn,
            deduped: self.frames_deduped,
        };
        serde_wasm_bindgen::to_value(&stats)
            .map_err(|e| JsError::new(&format!("failed to serialize dedup stats: {e}")))
    }

    pub fn scene_width(&self) -> u32 {
        self.dims.width
    }

    pub fn scene_height(&self) -> u32 {
        self.dims.height
    }
}

/// Monotonic milliseconds from `performance.now()`: `Instant::now()`
/// traps on wasm32-unknown-unknown.
fn now_ms() -> f64 {
    web_sys::window().and_then(|w| w.performance()).map(|p| p.now()).unwrap_or(0.0)
}
