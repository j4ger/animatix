//! Bounded 3-stage streaming pipeline (`CPU eval -> GPU render/readback -> encoder`)
//! with ordered output for export encoders.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;

use animatix::composition::Composition;
use animatix::scene::Scene;
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use tracing::info;

use crate::encode::ExportError;
use crate::offscreen::{OffscreenRenderer, PendingFrame, RenderedFrame};

/// Bounded lookahead depth between the CPU scene evaluator and GPU renderer.
const EVAL_QUEUE_CAPACITY: usize = 4;

/// A frame prepared by the CPU producer stage for the GPU render thread.
enum PreparedExportFrame {
    /// Pre-evaluated single-scene frame ready for `begin_canvas_scene`.
    Scene {
        scene: Scene,
        logical: SceneDimensions,
    },
    /// Composition transition frame handed to `begin_canvas_transition`.
    Transition {
        from_scene: String,
        from_local: f64,
        to_scene: String,
        to_local: f64,
        progress: f32,
        transition_id: String,
        easing: animatix::easing::Easing,
    },
}

/// 3-stage single-device streaming pipeline:
///
/// 1. **CPU producer thread** evaluates frames sequentially (preserving
///    intra-timeline caches like static subtrees and `env_pool`) and pushes
///    prepared scenes into a bounded `sync_channel(4)`.
/// 2. **GPU render thread** drains prepared frames up to
///    `renderer.readback_ring_slots()` in flight, encodes & submits GPU work,
///    and delivers completed RGBA frames in strict sequential order.
/// 3. **Caller thread** runs `process_frame` (FFmpeg/encoder pipe) overlapped
///    with both CPU evaluation and GPU execution/readback.
#[allow(clippy::too_many_arguments)]
fn stream_frames_pipelined<S, E, Q, F>(
    eval_source: S,
    render_source: S,
    fps: u32,
    first_frame: u32,
    total_frames: u32,
    log_brightness: bool,
    progress: Option<&AtomicU32>,
    cancel: Option<&AtomicBool>,
    prepare_frame: E,
    queue_prepared: Q,
    mut process_frame: F,
) -> Result<(), ExportError>
where
    S: Send,
    E: Fn(&S, usize, f64, bool) -> Result<PreparedExportFrame, ExportError> + Send,
    Q: Fn(
            &S,
            &mut OffscreenRenderer,
            usize,
            PreparedExportFrame,
        ) -> Result<PendingFrame, ExportError>
        + Send,
    F: FnMut(usize, RenderedFrame) -> Result<(), ExportError>,
{
    let mut renderer = OffscreenRenderer::new_strict().map_err(ExportError::RendererCreation)?;
    let max_in_flight = renderer.readback_ring_slots().max(1);
    let strict_frame_errors = renderer.strict_frame_errors();
    let (eval_tx, eval_rx) =
        mpsc::sync_channel::<(usize, PreparedExportFrame)>(EVAL_QUEUE_CAPACITY);
    let (frame_tx, frame_rx) = mpsc::sync_channel::<(usize, RenderedFrame)>(max_in_flight);

    std::thread::scope(|scope| {
        let eval_thread = scope.spawn(move || -> Result<(), ExportError> {
            let first = first_frame as usize;
            let total = total_frames as usize;
            for cursor in 0..total {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return Err(ExportError::Cancelled);
                }
                let time = animatix::time::frame_seconds((first + cursor) as u32, f64::from(fps));
                let prepared = prepare_frame(&eval_source, cursor, time, strict_frame_errors)?;
                if eval_tx.send((cursor, prepared)).is_err() {
                    return Ok(());
                }
            }
            Ok(())
        });

        let render_thread = scope.spawn(move || -> Result<(), ExportError> {
            let mut in_flight: VecDeque<(usize, PendingFrame)> =
                VecDeque::with_capacity(max_in_flight);
            let mut eval_exhausted = false;

            while !eval_exhausted || !in_flight.is_empty() {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    in_flight.clear();
                    renderer.drain_readback_ring();
                    return Err(ExportError::Cancelled);
                }

                while !eval_exhausted && in_flight.len() < max_in_flight {
                    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        in_flight.clear();
                        renderer.drain_readback_ring();
                        return Err(ExportError::Cancelled);
                    }
                    // When frames are already in flight on the GPU, pull newly
                    // prepared scenes without blocking if none is ready yet so
                    // we can immediately retire the oldest completed readback.
                    let next = if in_flight.is_empty() {
                        eval_rx.recv().ok()
                    } else {
                        match eval_rx.try_recv() {
                            Ok(item) => Some(item),
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(mpsc::TryRecvError::Disconnected) => {
                                eval_exhausted = true;
                                break;
                            },
                        }
                    };
                    let Some((frame, prepared)) = next else {
                        eval_exhausted = true;
                        break;
                    };
                    let pending = queue_prepared(&render_source, &mut renderer, frame, prepared)?;
                    in_flight.push_back((frame, pending));
                }

                if let Some((frame, pending)) = in_flight.pop_front() {
                    let rendered = renderer
                        .wait_frame(pending)
                        .map_err(|e| ExportError::FrameRender { frame, message: e })?;
                    if log_brightness && std::env::var_os("ANIMATIX_DUMP_FRAMES").is_some() {
                        let (pixels, _) = rendered.rgba.as_chunks::<4>();
                        let bright = pixels.iter().step_by(37).filter(|px| px[0] > 60).count();
                        tracing::debug!("[frames] {frame} bright={bright}");
                    }
                    if frame_tx.send((frame, rendered)).is_err() {
                        in_flight.clear();
                        renderer.drain_readback_ring();
                        return Ok(());
                    }
                }
            }

            Ok(())
        });

        let mut consume_err: Option<ExportError> = None;
        for expected_frame in 0..total_frames as usize {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                consume_err = Some(ExportError::Cancelled);
                break;
            }
            let Ok((frame, rendered)) = frame_rx.recv() else {
                break;
            };
            debug_assert_eq!(frame, expected_frame);
            if let Err(err) = process_frame(frame, rendered) {
                consume_err = Some(err);
                break;
            }
            if let Some(p) = progress {
                p.fetch_add(1, Ordering::Relaxed);
            }
        }

        // Drop the downstream receiver before joining so upstream threads
        // unblock immediately if waiting on a full bounded channel.
        drop(frame_rx);
        let render_res = render_thread.join().map_err(|_| ExportError::ThreadPanicked)?;
        let eval_res = eval_thread.join().map_err(|_| ExportError::ThreadPanicked)?;

        if let Some(err) = consume_err {
            return Err(err);
        }
        eval_res?;
        render_res
    })
}

/// Render frames on a single GPU device with a 3-stage `CPU eval -> GPU -> encoder`
/// streaming pipeline and feed `process_frame` in strict sequential order.
#[allow(clippy::too_many_arguments)]
pub fn render_frames_streaming<F>(
    timeline: &Timeline,
    width: u32,
    height: u32,
    fps: u32,
    total_frames: u32,
    num_threads: usize,
    debug_options: DebugRenderOptions,
    progress: Option<&AtomicU32>,
    cancel: Option<&AtomicBool>,
    process_frame: F,
) -> Result<(), ExportError>
where
    F: FnMut(usize, RenderedFrame) -> Result<(), ExportError>,
{
    render_frames_streaming_with_transparency(
        timeline,
        width,
        height,
        fps,
        total_frames,
        num_threads,
        debug_options,
        false,
        progress,
        cancel,
        process_frame,
    )
}

/// Like [`render_frames_streaming`], optionally suppressing the background fill
/// and reading back straight-alpha pixels when `transparent` is true.
#[allow(clippy::too_many_arguments)]
pub fn render_frames_streaming_with_transparency<F>(
    timeline: &Timeline,
    width: u32,
    height: u32,
    fps: u32,
    total_frames: u32,
    _num_threads: usize,
    debug_options: DebugRenderOptions,
    transparent: bool,
    progress: Option<&AtomicU32>,
    cancel: Option<&AtomicBool>,
    process_frame: F,
) -> Result<(), ExportError>
where
    F: FnMut(usize, RenderedFrame) -> Result<(), ExportError>,
{
    if total_frames == 0 {
        return Ok(());
    }

    info!("Rendering {total_frames} frames with 3-stage CPU/GPU/encoder pipeline...");

    let dims = SceneDimensions { width, height };
    let eval_timeline = timeline.clone_for_eval();
    eval_timeline.set_transparent_background(transparent);
    let render_timeline = timeline.clone_for_eval();
    render_timeline.set_transparent_background(transparent);

    stream_frames_pipelined(
        eval_timeline,
        render_timeline,
        fps,
        0,
        total_frames,
        true,
        progress,
        cancel,
        move |timeline, frame, time, strict_frame_errors| {
            let (scene, logical) = OffscreenRenderer::evaluate_canvas_scene(
                timeline,
                time,
                dims,
                debug_options,
                strict_frame_errors,
            )
            .map_err(|e| ExportError::FrameRender { frame, message: e })?;
            Ok(PreparedExportFrame::Scene { scene, logical })
        },
        move |_timeline, renderer, frame, prepared| match prepared {
            PreparedExportFrame::Scene { scene, logical } => renderer
                .begin_canvas_scene_with_transparency(&scene, logical, dims, transparent)
                .map_err(|e| ExportError::FrameRender { frame, message: e }),
            PreparedExportFrame::Transition { .. } => unreachable!("single-timeline export"),
        },
        process_frame,
    )
}

/// Stream a composition on its global clock, resolving local scene times
/// and compositing transitions as in the interactive preview.
#[allow(clippy::too_many_arguments)]
pub fn render_frames_streaming_composition<F>(
    composition: &Composition,
    width: u32,
    height: u32,
    fps: u32,
    total_frames: u32,
    num_threads: usize,
    debug_options: DebugRenderOptions,
    progress: Option<&AtomicU32>,
    cancel: Option<&AtomicBool>,
    process_frame: F,
) -> Result<(), ExportError>
where
    F: FnMut(usize, RenderedFrame) -> Result<(), ExportError>,
{
    render_frames_streaming_composition_range_with_transparency(
        composition,
        width,
        height,
        fps,
        0,
        total_frames,
        num_threads,
        debug_options,
        false,
        progress,
        cancel,
        process_frame,
    )
}

/// Like [`render_frames_streaming_composition`], optionally suppressing every
/// scene background fill and reading back straight-alpha pixels.
#[allow(clippy::too_many_arguments)]
pub fn render_frames_streaming_composition_with_transparency<F>(
    composition: &Composition,
    width: u32,
    height: u32,
    fps: u32,
    total_frames: u32,
    num_threads: usize,
    debug_options: DebugRenderOptions,
    transparent: bool,
    progress: Option<&AtomicU32>,
    cancel: Option<&AtomicBool>,
    process_frame: F,
) -> Result<(), ExportError>
where
    F: FnMut(usize, RenderedFrame) -> Result<(), ExportError>,
{
    render_frames_streaming_composition_range_with_transparency(
        composition,
        width,
        height,
        fps,
        0,
        total_frames,
        num_threads,
        debug_options,
        transparent,
        progress,
        cancel,
        process_frame,
    )
}

/// Stream composition frames from a global frame offset with opaque background.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_frames_streaming_composition_range<F>(
    composition: &Composition,
    width: u32,
    height: u32,
    fps: u32,
    first_frame: u32,
    total_frames: u32,
    num_threads: usize,
    debug_options: DebugRenderOptions,
    progress: Option<&AtomicU32>,
    cancel: Option<&AtomicBool>,
    process_frame: F,
) -> Result<(), ExportError>
where
    F: FnMut(usize, RenderedFrame) -> Result<(), ExportError>,
{
    render_frames_streaming_composition_range_with_transparency(
        composition,
        width,
        height,
        fps,
        first_frame,
        total_frames,
        num_threads,
        debug_options,
        false,
        progress,
        cancel,
        process_frame,
    )
}

/// Stream composition frames from a global frame offset. The processing
/// callback still receives clip-local frame indices, starting at zero.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_frames_streaming_composition_range_with_transparency<F>(
    composition: &Composition,
    width: u32,
    height: u32,
    fps: u32,
    first_frame: u32,
    total_frames: u32,
    _num_threads: usize,
    debug_options: DebugRenderOptions,
    transparent: bool,
    progress: Option<&AtomicU32>,
    cancel: Option<&AtomicBool>,
    process_frame: F,
) -> Result<(), ExportError>
where
    F: FnMut(usize, RenderedFrame) -> Result<(), ExportError>,
{
    if total_frames == 0 {
        return Ok(());
    }
    if !composition.has_scenes() {
        return Err(ExportError::FrameRender {
            frame: 0,
            message: "Composition has no scenes to render".into(),
        });
    }

    info!(
        "Rendering {} scene(s) over {total_frames} frames with 3-stage CPU/GPU/encoder pipeline...",
        composition.scenes.len(),
    );

    let dims = SceneDimensions { width, height };
    let eval_composition = composition.clone();
    let render_composition = composition.clone();
    for scene in eval_composition.scenes.values() {
        scene.timeline.set_transparent_background(transparent);
    }
    for scene in render_composition.scenes.values() {
        scene.timeline.set_transparent_background(transparent);
    }

    stream_frames_pipelined(
        eval_composition,
        render_composition,
        fps,
        first_frame,
        total_frames,
        false,
        progress,
        cancel,
        move |composition, frame, global_time, strict_frame_errors| {
            let (scene_name, local_time_s, transition_blend) = composition.evaluate(global_time);
            if let Some(blend) = transition_blend {
                Ok(PreparedExportFrame::Transition {
                    from_scene: blend.from_scene,
                    from_local: blend.from_local,
                    to_scene: blend.to_scene,
                    to_local: blend.to_local,
                    progress: blend.progress as f32,
                    transition_id: blend.id,
                    easing: blend.easing,
                })
            } else {
                let scene_timeline = composition.scenes.get(&scene_name).ok_or_else(|| {
                    ExportError::FrameRender {
                        frame,
                        message: format!("Scene '{}' not found in composition", scene_name),
                    }
                })?;
                let (scene, logical) = OffscreenRenderer::evaluate_canvas_scene(
                    &scene_timeline.timeline,
                    local_time_s,
                    dims,
                    debug_options,
                    strict_frame_errors,
                )
                .map_err(|e| ExportError::FrameRender { frame, message: e })?;
                Ok(PreparedExportFrame::Scene { scene, logical })
            }
        },
        move |composition, renderer, frame, prepared| match prepared {
            PreparedExportFrame::Scene { scene, logical } => renderer
                .begin_canvas_scene_with_transparency(&scene, logical, dims, transparent)
                .map_err(|e| ExportError::FrameRender { frame, message: e }),
            PreparedExportFrame::Transition {
                from_scene,
                from_local,
                to_scene,
                to_local,
                progress,
                transition_id,
                easing,
            } => {
                let from_scene_tl = composition.scenes.get(&from_scene).ok_or_else(|| {
                    ExportError::FrameRender {
                        frame,
                        message: format!("From scene '{from_scene}' not found in composition"),
                    }
                })?;
                let to_scene_tl =
                    composition.scenes.get(&to_scene).ok_or_else(|| ExportError::FrameRender {
                        frame,
                        message: format!("To scene '{to_scene}' not found in composition"),
                    })?;
                renderer
                    .begin_canvas_transition(
                        &from_scene_tl.timeline,
                        from_local,
                        &to_scene_tl.timeline,
                        to_local,
                        progress,
                        transition_id,
                        easing,
                        dims,
                        debug_options,
                    )
                    .map_err(|e| ExportError::FrameRender { frame, message: e })
            },
        },
        process_frame,
    )
}
