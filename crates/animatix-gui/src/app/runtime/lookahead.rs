//! VSync-adaptive background lookahead ring buffer for continuous GUI playback.
//!
//! Separates **continuous playback** (where future timestamps are predictable
//! via [`PlaybackController::predict_upcoming_times`]) from **random seek /
//! scrubbing** (which bypasses lookahead and evaluates synchronously on the UI
//! thread for minimum latency).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use animatix::timeline::{DebugRenderOptions, EvaluatedFrame, SceneDimensions, Timeline};
use animatix_render::frame_gpu::SceneRecorder;

/// Target number of future frames pre-evaluated ahead of the display clock.
const LOOKAHEAD_DEPTH: usize = 5;
/// Maximum buffered evaluated frames kept on the UI side.
const MAX_BUFFERED_FRAMES: usize = 8;
/// EMA smoothing factor for observed VSync frame intervals.
const VSYNC_EMA_ALPHA: f64 = 0.2;
const MIN_VSYNC_DT_S: f64 = 1.0 / 240.0;
const MAX_VSYNC_DT_S: f64 = 1.0 / 15.0;

/// Snapshot of state that invalidates pre-evaluated frames when changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LookaheadKey {
    pub(crate) content_epoch: u64,
    pub(crate) dimensions: SceneDimensions,
    pub(crate) debug_options: DebugRenderOptions,
    pub(crate) playback_speed_bits: u32,
    pub(crate) ping_pong: bool,
    pub(crate) loop_start_bits: Option<u64>,
    pub(crate) loop_end_bits: Option<u64>,
    pub(crate) presentation_mode: bool,
}

struct WorkerRequest {
    generation: u64,
    timeline: Timeline,
    times: Vec<f64>,
    dimensions: SceneDimensions,
    debug_options: DebugRenderOptions,
}

struct WorkerResponse {
    generation: u64,
    time_s: f64,
    frame: EvaluatedFrame,
}

struct BufferedEntry {
    time_s: f64,
    frame: EvaluatedFrame,
}

/// Manages a single background evaluation worker and a small ring buffer of
/// pre-evaluated frames for smooth continuous playback.
pub(crate) struct PlaybackLookahead {
    generation: Arc<AtomicU64>,
    active_key: Option<LookaheadKey>,
    ema_dt_s: f64,
    buffer: VecDeque<BufferedEntry>,
    in_flight_times: VecDeque<f64>,
    req_tx: Option<mpsc::Sender<WorkerRequest>>,
    res_rx: Option<mpsc::Receiver<WorkerResponse>>,
    worker: Option<JoinHandle<()>>,
}

impl Default for PlaybackLookahead {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PlaybackLookahead {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.req_tx.take();
        self.res_rx.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl PlaybackLookahead {
    pub(crate) fn new() -> Self {
        Self {
            generation: Arc::new(AtomicU64::new(1)),
            active_key: None,
            ema_dt_s: 1.0 / 60.0,
            buffer: VecDeque::with_capacity(MAX_BUFFERED_FRAMES),
            in_flight_times: VecDeque::with_capacity(MAX_BUFFERED_FRAMES),
            req_tx: None,
            res_rx: None,
            worker: None,
        }
    }

    fn ensure_worker(&mut self) {
        if self.worker.is_some() {
            return;
        }
        let (req_tx, req_rx) = mpsc::channel::<WorkerRequest>();
        let (res_tx, res_rx) = mpsc::channel::<WorkerResponse>();
        let gen_counter = Arc::clone(&self.generation);
        let handle = std::thread::Builder::new()
            .name("animatix-lookahead".to_string())
            .spawn(move || worker_loop(req_rx, res_tx, gen_counter))
            .ok();
        if let Some(handle) = handle {
            self.req_tx = Some(req_tx);
            self.res_rx = Some(res_rx);
            self.worker = Some(handle);
        }
    }

    /// Update the VSync interval EMA from the observed wall-clock delta.
    pub(crate) fn observe_frame_delta(&mut self, delta: Duration) {
        let dt = delta.as_secs_f64();
        if dt.is_finite() && dt > 0.001 && dt < 0.25 {
            let clamped = dt.clamp(MIN_VSYNC_DT_S, MAX_VSYNC_DT_S);
            self.ema_dt_s = VSYNC_EMA_ALPHA * clamped + (1.0 - VSYNC_EMA_ALPHA) * self.ema_dt_s;
        }
    }

    /// Current smoothed VSync step duration.
    pub(crate) fn step_duration(&self) -> Duration {
        Duration::from_secs_f64(self.ema_dt_s.clamp(MIN_VSYNC_DT_S, MAX_VSYNC_DT_S))
    }

    /// Invalidate all buffered and in-flight frames (called on pause, scrub,
    /// edit/rebuild, resize, debug toggle, or speed/loop change).
    pub(crate) fn invalidate(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.active_key = None;
        self.buffer.clear();
        self.in_flight_times.clear();
        self.drain_responses();
    }

    /// Ensure the active key matches; invalidate immediately if anything changed.
    pub(crate) fn sync_key(&mut self, key: LookaheadKey) {
        if self.active_key != Some(key) {
            self.invalidate();
            self.active_key = Some(key);
        }
    }

    fn drain_responses(&mut self) {
        let current_gen = self.generation.load(Ordering::Relaxed);
        let Some(rx) = &self.res_rx else {
            return;
        };
        while let Ok(resp) = rx.try_recv() {
            if resp.generation != current_gen {
                continue;
            }
            if let Some(pos) =
                self.in_flight_times.iter().position(|&t| (t - resp.time_s).abs() <= 1e-6)
            {
                self.in_flight_times.remove(pos);
            }
            if self.buffer.len() >= MAX_BUFFERED_FRAMES {
                self.buffer.pop_front();
            }
            self.buffer.push_back(BufferedEntry {
                time_s: resp.time_s,
                frame: resp.frame,
            });
        }
    }

    /// Attempt to pop a pre-evaluated frame matching `target_time_s` within
    /// half a VSync interval, dropping any older stale entries left behind by
    /// a frame drop.
    pub(crate) fn try_take(&mut self, target_time_s: f64) -> Option<EvaluatedFrame> {
        self.drain_responses();
        let tolerance = (self.ema_dt_s * 0.55).max(0.004);
        while let Some(front) = self.buffer.front() {
            let diff = (front.time_s - target_time_s).abs();
            if diff <= tolerance {
                return self.buffer.pop_front().map(|e| e.frame);
            }
            // Drop stale frames that are clearly behind the current clock
            // (for forward playback) without discarding upcoming frames.
            if front.time_s < target_time_s - tolerance {
                self.buffer.pop_front();
                continue;
            }
            break;
        }
        None
    }

    /// Enqueue any unbuffered upcoming timestamps (up to `LOOKAHEAD_DEPTH`
    /// frames ahead) on the background worker using a cheap `clone_for_eval()`.
    pub(crate) fn schedule_ahead(
        &mut self,
        timeline: &Timeline,
        upcoming_times: &[f64],
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) {
        self.drain_responses();
        if upcoming_times.is_empty() {
            return;
        }
        self.ensure_worker();
        let Some(tx) = &self.req_tx else {
            return;
        };

        let tolerance = (self.ema_dt_s * 0.45).max(0.002);
        let mut to_queue = Vec::new();
        for &t in upcoming_times.iter().take(LOOKAHEAD_DEPTH) {
            let already_ready = self.buffer.iter().any(|e| (e.time_s - t).abs() <= tolerance);
            let already_in_flight =
                self.in_flight_times.iter().any(|&ft| (ft - t).abs() <= tolerance);
            if !already_ready && !already_in_flight {
                to_queue.push(t);
            }
        }
        if to_queue.is_empty() {
            return;
        }

        let generation = self.generation.load(Ordering::Relaxed);
        for &t in &to_queue {
            self.in_flight_times.push_back(t);
        }
        let _ = tx.send(WorkerRequest {
            generation,
            timeline: timeline.clone_for_eval(),
            times: to_queue,
            dimensions,
            debug_options,
        });
    }
}

fn worker_loop(
    req_rx: mpsc::Receiver<WorkerRequest>,
    res_tx: mpsc::Sender<WorkerResponse>,
    generation: Arc<AtomicU64>,
) {
    while let Ok(req) = req_rx.recv() {
        if generation.load(Ordering::Relaxed) != req.generation {
            continue;
        }
        req.timeline.set_raster_scale(1.0);
        for time_s in req.times {
            if generation.load(Ordering::Relaxed) != req.generation {
                break;
            }
            let mut recorder = SceneRecorder;
            let mut backend: Option<&mut dyn animatix::timeline::effects::FilterBackend> =
                Some(&mut recorder);
            let frame = req.timeline.evaluate_frame_bundle(
                time_s,
                req.dimensions,
                req.debug_options,
                &mut backend,
            );
            if generation.load(Ordering::Relaxed) != req.generation {
                break;
            }
            if res_tx
                .send(WorkerResponse {
                    generation: req.generation,
                    time_s,
                    frame,
                })
                .is_err()
            {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::PlaybackController;

    fn sample_timeline() -> Timeline {
        let src = "r: Rect { size: (40, 20), color: red }\n#1s\nr.at = (100, 0) [1s]\n";
        let (ast, errs) = animatix_syntax::parser::parse_source(src);
        assert!(errs.is_empty(), "parse errors: {errs:?}");
        Timeline::build(&ast.expect("ast"))
    }

    #[test]
    fn predict_upcoming_times_respects_ping_pong_loop_and_pause_points() {
        let mut ctrl = PlaybackController {
            current_time_s: 0.9,
            duration_s: 2.0,
            is_playing: true,
            playback_speed: 1.0,
            fps: 60.0,
            loop_start_s: Some(0.5),
            loop_end_s: Some(1.0),
            ping_pong: true,
            ping_pong_direction: 1,
            presentation_mode: false,
            pause_points_s: vec![],
            paused_at_step: false,
        };
        let dt = Duration::from_millis(100);
        let times = ctrl.predict_upcoming_times(3, dt);
        assert_eq!(times.len(), 3);
        assert!((times[0] - 1.0).abs() < 1e-6);
        assert!((times[1] - 0.9).abs() < 1e-6);
        assert!((times[2] - 0.8).abs() < 1e-6);

        // Presentation pause point stops lookahead cleanly at the pause time.
        ctrl.loop_start_s = None;
        ctrl.loop_end_s = None;
        ctrl.ping_pong = false;
        ctrl.presentation_mode = true;
        ctrl.pause_points_s = vec![1.05];
        ctrl.current_time_s = 0.9;
        let paused_times = ctrl.predict_upcoming_times(4, dt);
        assert_eq!(paused_times.len(), 2);
        assert!((paused_times[0] - 1.0).abs() < 1e-6);
        assert!((paused_times[1] - 1.05).abs() < 1e-6);
    }

    #[test]
    fn lookahead_pre_evaluates_hits_and_flushes_on_invalidate() {
        let tl = sample_timeline();
        let dims = SceneDimensions {
            width: 320,
            height: 180,
        };
        let opts = DebugRenderOptions {
            compute_hit_regions: true,
            ..Default::default()
        };
        let key = LookaheadKey {
            content_epoch: tl.content_epoch(),
            dimensions: dims,
            debug_options: opts,
            playback_speed_bits: 1.0f32.to_bits(),
            ping_pong: false,
            loop_start_bits: None,
            loop_end_bits: None,
            presentation_mode: false,
        };

        let mut lookahead = PlaybackLookahead::new();
        lookahead.sync_key(key);
        lookahead.schedule_ahead(&tl, &[0.10, 0.116, 0.133], dims, opts);

        // Poll briefly until worker finishes evaluating the queued frames.
        let mut hit = None;
        for _ in 0..100 {
            if let Some(frame) = lookahead.try_take(0.10) {
                hit = Some(frame);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let frame = hit.expect("worker should deliver pre-evaluated frame at 0.10s");
        assert!(!frame.scene.draws().is_empty());

        // Frame drop: jumping directly to 0.133s drops stale 0.116s and hits 0.133s.
        let mut hit_after_drop = None;
        for _ in 0..100 {
            if let Some(frame) = lookahead.try_take(0.133) {
                hit_after_drop = Some(frame);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(hit_after_drop.is_some());

        // Invalidate (e.g. random seek / pause) flushes immediately.
        lookahead.schedule_ahead(&tl, &[0.20], dims, opts);
        lookahead.invalidate();
        assert!(lookahead.try_take(0.20).is_none());
    }
}
