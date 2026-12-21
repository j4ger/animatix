//! Bounded parallel rendering with ordered output for export encoders.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use animatix::composition::Composition;
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use tracing::info;

use crate::encode::ExportError;
use crate::offscreen::{OffscreenRenderer, PendingFrame, RenderedFrame};

/// Single-device GPU streaming pipeline backed by [`OffscreenRenderer`]'s
/// asynchronous FIFO readback ring (default 3 slots).
///
/// Renders frames on one dedicated GPU thread keeping up to
/// `renderer.readback_ring_slots()` frames in flight, then delivers completed
/// frames in strict sequential order over a bounded channel to `process_frame`
/// so CPU encoding/writing overlaps with GPU execution and readback.
fn stream_frames_single_device<S, Q, F>(
    source: &S,
    fps: u32,
    first_frame: u32,
    total_frames: u32,
    log_brightness: bool,
    progress: Option<&AtomicU32>,
    cancel: Option<&AtomicBool>,
    queue_frame: Q,
    mut process_frame: F,
) -> Result<(), ExportError>
where
    S: Clone + Send,
    Q: Fn(&S, &mut OffscreenRenderer, usize, f64) -> Result<PendingFrame, ExportError> + Send,
    F: FnMut(usize, RenderedFrame) -> Result<(), ExportError>,
{
    let mut renderer = OffscreenRenderer::new_strict().map_err(ExportError::RendererCreation)?;
    let max_in_flight = renderer.readback_ring_slots().max(1);
    let (sender, receiver) = std::sync::mpsc::sync_channel::<(usize, RenderedFrame)>(max_in_flight);
    let source = source.clone();

    std::thread::scope(|scope| {
        let render_thread = scope.spawn(move || -> Result<(), ExportError> {
            let first_frame = first_frame as usize;
            let total = total_frames as usize;
            let mut in_flight: VecDeque<(usize, PendingFrame)> =
                VecDeque::with_capacity(max_in_flight);
            let mut cursor = 0usize;

            while cursor < total || !in_flight.is_empty() {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    in_flight.clear();
                    renderer.drain_readback_ring();
                    return Err(ExportError::Cancelled);
                }

                while in_flight.len() < max_in_flight && cursor < total {
                    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        in_flight.clear();
                        renderer.drain_readback_ring();
                        return Err(ExportError::Cancelled);
                    }
                    let time = animatix::time::frame_seconds(
                        (first_frame + cursor) as u32,
                        f64::from(fps),
                    );
                    let pending = queue_frame(&source, &mut renderer, cursor, time)?;
                    in_flight.push_back((cursor, pending));
                    cursor += 1;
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
                    if sender.send((frame, rendered)).is_err() {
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
            let Ok((frame, rendered)) = receiver.recv() else {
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

        // Drop the receiver before joining so the render thread unblocks if it
        // is waiting on a full bounded channel after cancellation or consumer error.
        drop(receiver);
        let render_res = render_thread.join().map_err(|_| ExportError::ThreadPanicked)?;

        if let Some(err) = consume_err {
            return Err(err);
        }
        render_res
    })
}

/// Render frames on a single GPU device with its asynchronous readback ring and
/// feed `process_frame` in strict sequential order.
pub fn render_frames_streaming<F>(
    timeline: &Timeline,
    width: u32,
    height: u32,
    fps: u32,
    total_frames: u32,
    _num_threads: usize,
    debug_options: DebugRenderOptions,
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

    info!("Rendering {total_frames} frames on single GPU device with readback ring...");

    let dims = SceneDimensions { width, height };
    stream_frames_single_device(
        timeline,
        fps,
        0,
        total_frames,
        true,
        progress,
        cancel,
        move |timeline, renderer, frame, time| {
            renderer
                .begin_canvas_frame(timeline, time, dims, debug_options)
                .map_err(|e| ExportError::FrameRender { frame, message: e })
        },
        process_frame,
    )
}

/// Stream a composition on its global clock, resolving local scene times
/// and compositing transitions as in the interactive preview.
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
    render_frames_streaming_composition_range(
        composition,
        width,
        height,
        fps,
        0,
        total_frames,
        num_threads,
        debug_options,
        progress,
        cancel,
        process_frame,
    )
}

/// Stream composition frames from a global frame offset. The processing
/// callback still receives clip-local frame indices, starting at zero.
pub(crate) fn render_frames_streaming_composition_range<F>(
    composition: &Composition,
    width: u32,
    height: u32,
    fps: u32,
    first_frame: u32,
    total_frames: u32,
    _num_threads: usize,
    debug_options: DebugRenderOptions,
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
        "Rendering {} scene(s) over {total_frames} frames on single GPU device with readback ring...",
        composition.scenes.len(),
    );

    let dims = SceneDimensions { width, height };
    stream_frames_single_device(
        composition,
        fps,
        first_frame,
        total_frames,
        false,
        progress,
        cancel,
        move |composition, renderer, frame, global_time| {
            let (scene_name, local_time_s, transition_blend) = composition.evaluate(global_time);
            if let Some(blend) = transition_blend {
                let from_scene = composition.scenes.get(&blend.from_scene).ok_or_else(|| {
                    ExportError::FrameRender {
                        frame,
                        message: format!(
                            "From scene '{}' not found in composition",
                            blend.from_scene
                        ),
                    }
                })?;
                let to_scene = composition.scenes.get(&blend.to_scene).ok_or_else(|| {
                    ExportError::FrameRender {
                        frame,
                        message: format!("To scene '{}' not found in composition", blend.to_scene),
                    }
                })?;
                renderer
                    .begin_canvas_transition(
                        &from_scene.timeline,
                        blend.from_local,
                        &to_scene.timeline,
                        blend.to_local,
                        blend.progress as f32,
                        blend.id.clone(),
                        blend.easing,
                        dims,
                        debug_options,
                    )
                    .map_err(|e| ExportError::FrameRender { frame, message: e })
            } else {
                let scene_timeline = composition.scenes.get(&scene_name).ok_or_else(|| {
                    ExportError::FrameRender {
                        frame,
                        message: format!("Scene '{}' not found in composition", scene_name),
                    }
                })?;

                renderer
                    .begin_canvas_frame(&scene_timeline.timeline, local_time_s, dims, debug_options)
                    .map_err(|e| ExportError::FrameRender { frame, message: e })
            }
        },
        process_frame,
    )
}
