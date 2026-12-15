//! Bounded parallel rendering with ordered output for export encoders.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use animatix::composition::Composition;
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use tracing::info;

use crate::encode::ExportError;
use crate::offscreen::{OffscreenRenderer, PendingFrame, RenderedFrame};

/// Fill an `AVFrame` with a borrowed RGBA buffer.
///
/// # Safety
///
/// `rgba` must remain alive and unchanged for the lifetime of `frame`.
/// `fill_arrays` does not take ownership; it only stores the pointer.
#[cfg(feature = "video")]
pub fn fill_rgba_frame(
    frame: &mut rsmpeg::avutil::AVFrame,
    rgba: &[u8],
    width: i32,
    height: i32,
) -> Result<(), rsmpeg::error::RsmpegError> {
    let data_ptr = rgba.as_ptr() as *mut u8;
    // SAFETY: `data_ptr` points to `rgba`, which outlives this call.
    // `fill_arrays` only stores the pointer; the caller must keep `rgba` alive.
    // The RGBA buffer is valid for the lifetime of `frame` as ensured by the caller.
    unsafe { frame.fill_arrays(data_ptr, rsmpeg::ffi::AV_PIX_FMT_RGBA, width, height) }
}

/// Compute `(chunk_size, num_chunks)` for splitting `total_frames` across up to
/// `num_threads` workers.
fn chunk_layout(total_frames: u32, num_threads: usize) -> (usize, usize) {
    let num_threads = num_threads.max(1);
    let chunk_size = (total_frames as usize).div_ceil(num_threads).max(1);
    let num_chunks = (total_frames as usize).div_ceil(chunk_size);
    (chunk_size, num_chunks)
}

/// Shared bounded multi-threaded GPU frame streaming loop.
///
/// Spawns one worker per contiguous frame chunk (each owning an
/// [`OffscreenRenderer`] and double-buffering frame N+1 while reading frame N),
/// then delivers rendered frames to `process_frame` in strict sequential order.
fn stream_frames_parallel<S, Q, F>(
    source: &S,
    fps: u32,
    first_frame: u32,
    total_frames: u32,
    chunk_size: usize,
    num_chunks: usize,
    log_brightness: bool,
    progress: Option<&AtomicU32>,
    cancel: Option<&AtomicBool>,
    queue_frame: Q,
    mut process_frame: F,
) -> Result<(), ExportError>
where
    S: Clone + Send + 'static,
    Q: Fn(&S, &mut OffscreenRenderer, usize, f64) -> Result<PendingFrame, ExportError>
        + Copy
        + Send
        + 'static,
    F: FnMut(usize, RenderedFrame) -> Result<(), ExportError>,
{
    let renderers: Vec<OffscreenRenderer> = (0..num_chunks)
        .map(|_| OffscreenRenderer::new_strict().map_err(ExportError::RendererCreation))
        .collect::<Result<Vec<_>, _>>()?;

    const CHANNEL_CAPACITY: usize = 2;
    let mut senders = Vec::with_capacity(num_chunks);
    let mut receivers = Vec::with_capacity(num_chunks);
    for _ in 0..num_chunks {
        let (tx, rx) = std::sync::mpsc::sync_channel(CHANNEL_CAPACITY);
        senders.push(tx);
        receivers.push(rx);
    }

    let mut handles = Vec::with_capacity(num_chunks);
    for (chunk_idx, (mut renderer, sender)) in renderers.into_iter().zip(senders).enumerate() {
        let start = chunk_idx * chunk_size;
        let end = ((chunk_idx + 1) * chunk_size).min(total_frames as usize);
        let source = source.clone();

        let worker = std::thread::spawn(move || -> Result<(), ExportError> {
            let first_frame = first_frame as usize;
            // Queue N+1 before reading N so GPU rendering overlaps CPU work.
            let times: Vec<f64> = (first_frame + start..first_frame + end)
                .map(|frame| animatix::time::frame_seconds(frame as u32, f64::from(fps)))
                .collect();
            let mut pending = Some(queue_frame(&source, &mut renderer, start, times[0])?);
            for (offset, &time) in times.iter().enumerate().skip(1) {
                let frame = start + offset;
                let next = queue_frame(&source, &mut renderer, frame, time)?;
                let rendered = renderer
                    .wait_frame(pending.take().expect("pending consumed exactly once"))
                    .map_err(|e| ExportError::FrameRender { frame, message: e })?;
                if log_brightness && std::env::var_os("ANIMATIX_DUMP_FRAMES").is_some() {
                    let data = rendered.rgba.clone();
                    let (pixels, _) = data.as_chunks::<4>();
                    let bright = pixels.iter().step_by(37).filter(|px| px[0] > 60).count();
                    tracing::debug!("[frames] {frame} bright={bright}");
                }
                sender.send(rendered).map_err(|_| ExportError::ThreadPanicked)?;
                pending = Some(next);
            }
            let rendered = renderer
                .wait_frame(pending.take().expect("pending consumed exactly once"))
                .map_err(|e| ExportError::FrameRender {
                    frame: end,
                    message: e,
                })?;
            sender.send(rendered).map_err(|_| ExportError::ThreadPanicked)?;
            Ok(())
        });
        handles.push(Some(worker));
    }

    // Consume chunks in strict order so the encoder receives frames sequentially.
    for (chunk_idx, receiver) in receivers.into_iter().enumerate() {
        let start = chunk_idx * chunk_size;
        let end = ((chunk_idx + 1) * chunk_size).min(total_frames as usize);
        for frame in start..end {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(ExportError::Cancelled);
            }
            let rendered = receiver
                .recv()
                .map_err(|_| disconnected_worker_error(handles[chunk_idx].take()))?;
            process_frame(frame, rendered)?;
            if let Some(p) = progress {
                p.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    // Joining drained workers propagates rendering errors and panics.
    for handle in handles.into_iter().flatten() {
        handle.join().map_err(|_| ExportError::ThreadPanicked)??;
    }

    Ok(())
}

/// Render on up to `num_threads` workers and feed `process_frame` in order.
/// Bounded channels keep frame memory at O(num_threads × frame_size).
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
    if total_frames == 0 {
        return Ok(());
    }

    let (chunk_size, num_chunks) = chunk_layout(total_frames, num_threads);
    info!(
        "Rendering {} frames using {} thread(s) ({} frame(s) per chunk)...",
        total_frames, num_chunks, chunk_size
    );

    let dims = SceneDimensions { width, height };
    stream_frames_parallel(
        timeline,
        fps,
        0,
        total_frames,
        chunk_size,
        num_chunks,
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

/// The worker has dropped its sender, so joining it cannot block on this
/// channel. Prefer its specific frame error over a generic disconnect.
fn disconnected_worker_error(
    worker: Option<std::thread::JoinHandle<Result<(), ExportError>>>,
) -> ExportError {
    match worker.map(std::thread::JoinHandle::join) {
        Some(Ok(Err(error))) => error,
        _ => ExportError::ThreadPanicked,
    }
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
    num_threads: usize,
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

    let (chunk_size, num_chunks) = chunk_layout(total_frames, num_threads);
    info!(
        "Rendering {} scene(s) over {} frames using {} thread(s) ({} frame(s) per chunk)...",
        composition.scenes.len(),
        total_frames,
        num_chunks,
        chunk_size
    );

    let dims = SceneDimensions { width, height };
    stream_frames_parallel(
        composition,
        fps,
        first_frame,
        total_frames,
        chunk_size,
        num_chunks,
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
