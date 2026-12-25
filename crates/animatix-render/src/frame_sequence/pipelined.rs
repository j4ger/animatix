//! Pipelined FIFO frame-sequence export backed by [`OffscreenRenderer`]'s
//! async staging readback ring and static-frame deduplication cache.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};

use animatix::composition::Composition;
use animatix::timeline::{SceneDimensions, Timeline};

use super::{
    FrameFormat, FrameScheduleEntry, FrameSequenceConfig, FrameSequenceReport, ManifestFrameEntry,
    OverwritePolicy, check_cancelled, encode_frame_bytes, finalize_export_report,
    is_valid_existing_frame, prepare_export_plan, write_atomic_bytes,
};
use crate::encode::ExportError;
use crate::offscreen::{OffscreenRenderer, PendingFrame, RenderedFrame};

/// Caches the most recently encoded PNG/WebP byte payload keyed by the exact
/// `Arc<Vec<u8>>` identity so consecutive static-frame dedup hits skip image
/// re-encoding as well as GPU rasterization.
#[derive(Default)]
struct EncodedFrameCache {
    last_rgba: Option<Arc<Vec<u8>>>,
    encoded_bytes: Vec<u8>,
}

impl EncodedFrameCache {
    fn encode_or_reuse(
        &mut self,
        frame: &RenderedFrame,
        width: u32,
        height: u32,
        format: FrameFormat,
        grayscale: bool,
    ) -> Result<&[u8], ExportError> {
        if self.last_rgba.as_ref().is_some_and(|cached| Arc::ptr_eq(cached, &frame.rgba)) {
            return Ok(&self.encoded_bytes);
        }
        let bytes = encode_frame_bytes(width, height, &frame.rgba, format, grayscale)?;
        self.last_rgba = Some(Arc::clone(&frame.rgba));
        self.encoded_bytes = bytes;
        Ok(&self.encoded_bytes)
    }
}

/// Export a single-scene [`Timeline`] using an existing [`OffscreenRenderer`],
/// pipelining up to `renderer.readback_ring_slots()` frames in strict FIFO order.
pub(crate) fn export_timeline_with_renderer(
    renderer: &mut OffscreenRenderer,
    timeline: &Timeline,
    config: &FrameSequenceConfig,
    cancel: Option<&AtomicBool>,
) -> Result<FrameSequenceReport, ExportError> {
    let dims = SceneDimensions {
        width: config.width,
        height: config.height,
    };
    let debug_options = config.debug_options;
    let prev = timeline.transparent_background();
    if config.transparent {
        timeline.set_transparent_background(true);
    }
    let result = export_pipelined(renderer, config, cancel, |renderer, entry| {
        let pending = if config.transparent {
            let (scene, logical) = OffscreenRenderer::evaluate_canvas_scene(
                timeline,
                entry.time_s,
                dims,
                debug_options,
                true,
            )
            .map_err(|msg| ExportError::FrameRender {
                frame: entry.index,
                message: format!("t={:.3}s: {msg}", entry.time_s),
            })?;
            renderer.begin_canvas_scene_with_transparency(&scene, logical, dims, true)
        } else {
            renderer.begin_canvas_frame(timeline, entry.time_s, dims, debug_options)
        };
        pending.map_err(|msg| ExportError::FrameRender {
            frame: entry.index,
            message: format!("t={:.3}s: {msg}", entry.time_s),
        })
    });
    if config.transparent {
        timeline.set_transparent_background(prev);
    }
    result
}

/// Export a multi-scene [`Composition`] using an existing [`OffscreenRenderer`],
/// pipelining up to `renderer.readback_ring_slots()` frames in strict FIFO order.
pub(crate) fn export_composition_with_renderer(
    renderer: &mut OffscreenRenderer,
    composition: &Composition,
    config: &FrameSequenceConfig,
    cancel: Option<&AtomicBool>,
) -> Result<FrameSequenceReport, ExportError> {
    let dims = SceneDimensions {
        width: config.width,
        height: config.height,
    };
    let debug_options = config.debug_options;
    let prev_flags: Vec<_> = composition
        .scenes
        .values()
        .map(|s| s.timeline.transparent_background())
        .collect();
    if config.transparent {
        for scene in composition.scenes.values() {
            scene.timeline.set_transparent_background(true);
        }
    }
    let result = export_pipelined(renderer, config, cancel, |renderer, entry| {
        let (scene_name, local_time_s, transition_blend) = composition.evaluate(entry.time_s);
        let pending = if let Some(blend) = transition_blend {
            let from = composition.scenes.get(&blend.from_scene).ok_or_else(|| {
                ExportError::FrameRender {
                    frame: entry.index,
                    message: format!("From scene '{}' not found", blend.from_scene),
                }
            })?;
            let to = composition.scenes.get(&blend.to_scene).ok_or_else(|| {
                ExportError::FrameRender {
                    frame: entry.index,
                    message: format!("To scene '{}' not found", blend.to_scene),
                }
            })?;
            renderer.begin_canvas_transition(
                &from.timeline,
                blend.from_local,
                &to.timeline,
                blend.to_local,
                blend.progress as f32,
                blend.id.clone(),
                blend.easing,
                dims,
                debug_options,
            )
        } else {
            let scene =
                composition.scenes.get(&scene_name).ok_or_else(|| ExportError::FrameRender {
                    frame: entry.index,
                    message: format!("Scene '{}' not found", scene_name),
                })?;
            if config.transparent {
                let (evaluated, logical) = OffscreenRenderer::evaluate_canvas_scene(
                    &scene.timeline,
                    local_time_s,
                    dims,
                    debug_options,
                    true,
                )
                .map_err(|msg| ExportError::FrameRender {
                    frame: entry.index,
                    message: format!("t={:.3}s: {msg}", entry.time_s),
                })?;
                renderer.begin_canvas_scene_with_transparency(&evaluated, logical, dims, true)
            } else {
                renderer.begin_canvas_frame(&scene.timeline, local_time_s, dims, debug_options)
            }
        };
        pending.map_err(|msg| ExportError::FrameRender {
            frame: entry.index,
            message: format!("t={:.3}s: {msg}", entry.time_s),
        })
    });
    if config.transparent {
        for (scene, prev) in composition.scenes.values().zip(prev_flags) {
            scene.timeline.set_transparent_background(prev);
        }
    }
    result
}

struct InFlightEntry {
    work_index: usize,
    entry: FrameScheduleEntry,
    dest_path: PathBuf,
    pending: PendingFrame,
}

/// Coordinates static-frame encoding across concurrent CPU encoder workers so
/// consecutive identical `Arc<Vec<u8>>` frames are encoded only once.
struct SharedEncodedBytes {
    state: Mutex<Option<Option<Arc<Vec<u8>>>>>,
    ready: Condvar,
}

impl SharedEncodedBytes {
    fn new() -> Self {
        Self {
            state: Mutex::new(None),
            ready: Condvar::new(),
        }
    }

    fn publish(&self, bytes: Option<Arc<Vec<u8>>>) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(bytes);
        self.ready.notify_all();
    }

    fn wait(&self) -> Option<Arc<Vec<u8>>> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(ref resolved) = *guard {
                return resolved.clone();
            }
            guard = self.ready.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }
}

struct EncodeJob {
    frame: RenderedFrame,
    entry: FrameScheduleEntry,
    dest_path: PathBuf,
    encoded_slot: Arc<SharedEncodedBytes>,
    is_owner: bool,
}

fn run_encode_job(
    job: EncodeJob,
    config: &FrameSequenceConfig,
    cancel: Option<&AtomicBool>,
) -> Result<(), ExportError> {
    if let Err(err) = check_cancelled(cancel) {
        if job.is_owner {
            job.encoded_slot.publish(None);
        }
        return Err(err);
    }

    let bytes = if job.is_owner {
        match encode_frame_bytes(
            config.width,
            config.height,
            &job.frame.rgba,
            config.format,
            config.grayscale,
        ) {
            Ok(encoded) => {
                let shared = Arc::new(encoded);
                job.encoded_slot.publish(Some(Arc::clone(&shared)));
                shared
            },
            Err(err) => {
                job.encoded_slot.publish(None);
                return Err(ExportError::FrameRender {
                    frame: job.entry.index,
                    message: format!("t={:.3}s: {err}", job.entry.time_s),
                });
            },
        }
    } else {
        match job.encoded_slot.wait() {
            Some(shared) => shared,
            None => {
                return Ok(());
            },
        }
    };

    write_atomic_bytes(&job.dest_path, &bytes, cancel)
}

fn run_with_encode_pool<F>(
    config: &FrameSequenceConfig,
    cancel: Option<&AtomicBool>,
    body: F,
) -> Result<usize, ExportError>
where
    F: FnOnce(&mpsc::SyncSender<EncodeJob>, &AtomicBool) -> Result<(), ExportError>,
{
    let worker_count = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let (tx, rx) = mpsc::sync_channel::<EncodeJob>(worker_count);
    let shared_rx = Arc::new(Mutex::new(rx));
    let worker_failed = AtomicBool::new(false);
    let first_error: Mutex<Option<ExportError>> = Mutex::new(None);
    let completed_count = std::sync::atomic::AtomicUsize::new(0);

    let producer_res = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let rx = Arc::clone(&shared_rx);
            let failed = &worker_failed;
            let err_slot = &first_error;
            let done = &completed_count;
            handles.push(scope.spawn(move || {
                loop {
                    let next_job = {
                        let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                        guard.recv()
                    };
                    let Ok(job) = next_job else {
                        break;
                    };
                    if failed.load(Ordering::Acquire) {
                        if job.is_owner {
                            job.encoded_slot.publish(None);
                        }
                        continue;
                    }
                    match run_encode_job(job, config, cancel) {
                        Ok(()) => {
                            done.fetch_add(1, Ordering::Relaxed);
                        },
                        Err(err) => {
                            failed.store(true, Ordering::Release);
                            let mut guard = err_slot.lock().unwrap_or_else(|e| e.into_inner());
                            if guard.is_none() {
                                *guard = Some(err);
                            }
                        },
                    }
                }
            }));
        }

        let res = body(&tx, &worker_failed);
        drop(tx);
        for handle in handles {
            let _ = handle.join();
        }
        res
    });

    if let Some(err) = first_error.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(err);
    }
    producer_res?;
    Ok(completed_count.load(Ordering::Relaxed))
}

fn export_pipelined<Q>(
    renderer: &mut OffscreenRenderer,
    config: &FrameSequenceConfig,
    cancel: Option<&AtomicBool>,
    mut queue_frame: Q,
) -> Result<FrameSequenceReport, ExportError>
where
    Q: FnMut(&mut OffscreenRenderer, FrameScheduleEntry) -> Result<PendingFrame, ExportError>,
{
    let planned = prepare_export_plan(config, cancel)?;
    let total = planned.len();

    let mut skipped_frames = 0usize;
    let mut manifest_entries = Vec::with_capacity(total);
    let mut files = Vec::with_capacity(total);
    let mut work_items: Vec<(FrameScheduleEntry, PathBuf)> = Vec::with_capacity(total);

    for (entry, file_name, dest_path) in planned {
        check_cancelled(cancel)?;
        manifest_entries.push(ManifestFrameEntry {
            index: entry.index,
            time_s: entry.time_s,
            file: file_name,
        });
        if config.overwrite == OverwritePolicy::SkipExisting
            && is_valid_existing_frame(&dest_path, config.width, config.height, config.format)
        {
            skipped_frames += 1;
        } else {
            work_items.push((entry, dest_path.clone()));
        }
        files.push(dest_path);
    }

    let max_in_flight = renderer.readback_ring_slots().max(1);
    let mut in_flight: VecDeque<InFlightEntry> = VecDeque::with_capacity(max_in_flight);
    let mut retry_cache = EncodedFrameCache::default();
    let mut last_rgba: Option<Arc<Vec<u8>>> = None;
    let mut last_slot: Option<Arc<SharedEncodedBytes>> = None;
    let mut cursor = 0usize;
    let mut retried_frames = 0usize;

    let pool_rendered = run_with_encode_pool(config, cancel, |tx, worker_failed| {
        while cursor < work_items.len() || !in_flight.is_empty() {
            if worker_failed.load(Ordering::Acquire) {
                abort_pipeline(renderer, &mut in_flight);
                return Ok(());
            }
            if let Err(err) = check_cancelled(cancel) {
                abort_pipeline(renderer, &mut in_flight);
                return Err(err);
            }

            let mut queue_failure: Option<(usize, ExportError)> = None;
            while in_flight.len() < max_in_flight && cursor < work_items.len() {
                if worker_failed.load(Ordering::Acquire) {
                    abort_pipeline(renderer, &mut in_flight);
                    return Ok(());
                }
                if let Err(err) = check_cancelled(cancel) {
                    abort_pipeline(renderer, &mut in_flight);
                    return Err(err);
                }
                let (entry, ref dest_path) = work_items[cursor];
                match queue_frame(renderer, entry) {
                    Ok(pending) => {
                        in_flight.push_back(InFlightEntry {
                            work_index: cursor,
                            entry,
                            dest_path: dest_path.clone(),
                            pending,
                        });
                        cursor += 1;
                    },
                    Err(ExportError::Cancelled) => {
                        abort_pipeline(renderer, &mut in_flight);
                        return Err(ExportError::Cancelled);
                    },
                    Err(err) => {
                        queue_failure = Some((cursor, err));
                        break;
                    },
                }
            }

            if let Some(item) = in_flight.pop_front() {
                match renderer.wait_frame(item.pending).map_err(|msg| ExportError::FrameRender {
                    frame: item.entry.index,
                    message: format!("t={:.3}s: {msg}", item.entry.time_s),
                }) {
                    Ok(frame) => {
                        let (encoded_slot, is_owner) = match (&last_rgba, &last_slot) {
                            (Some(prev), Some(slot)) if Arc::ptr_eq(prev, &frame.rgba) => {
                                (Arc::clone(slot), false)
                            },
                            _ => {
                                let slot = Arc::new(SharedEncodedBytes::new());
                                last_rgba = Some(Arc::clone(&frame.rgba));
                                last_slot = Some(Arc::clone(&slot));
                                (slot, true)
                            },
                        };
                        let job = EncodeJob {
                            frame,
                            entry: item.entry,
                            dest_path: item.dest_path,
                            encoded_slot,
                            is_owner,
                        };
                        if tx.send(job).is_err() {
                            abort_pipeline(renderer, &mut in_flight);
                            return Ok(());
                        }
                    },
                    Err(err) => {
                        abort_pipeline(renderer, &mut in_flight);
                        if config.max_retries == 0 {
                            return Err(err);
                        }
                        retry_single_frame(
                            renderer,
                            item.entry,
                            &item.dest_path,
                            config,
                            cancel,
                            &mut queue_frame,
                            &mut retry_cache,
                            err,
                        )?;
                        retried_frames += 1;
                        // Re-queue any frames that were rolled back after `item.work_index`.
                        cursor = item.work_index + 1;
                    },
                }
                continue;
            }

            if let Some((failed_idx, err)) = queue_failure {
                abort_pipeline(renderer, &mut in_flight);
                if config.max_retries == 0 {
                    return Err(err);
                }
                let (entry, ref dest_path) = work_items[failed_idx];
                retry_single_frame(
                    renderer,
                    entry,
                    dest_path,
                    config,
                    cancel,
                    &mut queue_frame,
                    &mut retry_cache,
                    err,
                )?;
                retried_frames += 1;
                cursor = failed_idx + 1;
            }
        }
        Ok(())
    })?;

    finalize_export_report(
        config,
        total,
        pool_rendered + retried_frames,
        skipped_frames,
        manifest_entries,
        files,
        cancel,
    )
}

fn abort_pipeline(renderer: &mut OffscreenRenderer, in_flight: &mut VecDeque<InFlightEntry>) {
    in_flight.clear();
    renderer.drain_readback_ring();
    renderer.reset_static_frame_dedup();
}

fn wait_and_write(
    renderer: &mut OffscreenRenderer,
    pending: PendingFrame,
    entry: FrameScheduleEntry,
    dest_path: &Path,
    config: &FrameSequenceConfig,
    cancel: Option<&AtomicBool>,
    encoded_cache: &mut EncodedFrameCache,
) -> Result<(), ExportError> {
    check_cancelled(cancel)?;
    let frame = renderer.wait_frame(pending).map_err(|msg| ExportError::FrameRender {
        frame: entry.index,
        message: format!("t={:.3}s: {msg}", entry.time_s),
    })?;
    check_cancelled(cancel)?;
    let bytes = encoded_cache.encode_or_reuse(
        &frame,
        config.width,
        config.height,
        config.format,
        config.grayscale,
    )?;
    write_atomic_bytes(dest_path, bytes, cancel)
}

#[allow(clippy::too_many_arguments)]
fn retry_single_frame<Q>(
    renderer: &mut OffscreenRenderer,
    entry: FrameScheduleEntry,
    dest_path: &Path,
    config: &FrameSequenceConfig,
    cancel: Option<&AtomicBool>,
    queue_frame: &mut Q,
    encoded_cache: &mut EncodedFrameCache,
    initial_err: ExportError,
) -> Result<(), ExportError>
where
    Q: FnMut(&mut OffscreenRenderer, FrameScheduleEntry) -> Result<PendingFrame, ExportError>,
{
    let total_attempts = config.max_retries.saturating_add(1);
    let mut last_err = initial_err;
    for _ in 0..config.max_retries {
        check_cancelled(cancel)?;
        let attempt = queue_frame(renderer, entry).and_then(|pending| {
            wait_and_write(renderer, pending, entry, dest_path, config, cancel, encoded_cache)
        });
        match attempt {
            Ok(()) => return Ok(()),
            Err(ExportError::Cancelled) => {
                renderer.drain_readback_ring();
                renderer.reset_static_frame_dedup();
                return Err(ExportError::Cancelled);
            },
            Err(err) => {
                renderer.drain_readback_ring();
                renderer.reset_static_frame_dedup();
                last_err = err;
            },
        }
    }
    Err(ExportError::FrameRender {
        frame: entry.index,
        message: format!(
            "failed after {total_attempts} attempt(s) at t={:.3}s: {last_err}",
            entry.time_s
        ),
    })
}
