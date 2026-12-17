//! Pipelined FIFO frame-sequence export backed by [`OffscreenRenderer`]'s
//! async staging readback ring and static-frame deduplication cache.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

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
    export_pipelined(renderer, config, cancel, |renderer, entry| {
        renderer
            .begin_canvas_frame(timeline, entry.time_s, dims, debug_options)
            .map_err(|msg| ExportError::FrameRender {
                frame: entry.index,
                message: format!("t={:.3}s: {msg}", entry.time_s),
            })
    })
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
    export_pipelined(renderer, config, cancel, |renderer, entry| {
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
            renderer.begin_canvas_frame(&scene.timeline, local_time_s, dims, debug_options)
        };
        pending.map_err(|msg| ExportError::FrameRender {
            frame: entry.index,
            message: format!("t={:.3}s: {msg}", entry.time_s),
        })
    })
}

struct InFlightEntry {
    work_index: usize,
    entry: FrameScheduleEntry,
    dest_path: PathBuf,
    pending: PendingFrame,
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

    let mut rendered_frames = 0usize;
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
    let mut encoded_cache = EncodedFrameCache::default();
    let mut cursor = 0usize;

    while cursor < work_items.len() || !in_flight.is_empty() {
        if let Err(err) = check_cancelled(cancel) {
            abort_pipeline(renderer, &mut in_flight);
            return Err(err);
        }

        let mut queue_failure: Option<(usize, ExportError)> = None;
        while in_flight.len() < max_in_flight && cursor < work_items.len() {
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
            match wait_and_write(
                renderer,
                item.pending,
                item.entry,
                &item.dest_path,
                config,
                cancel,
                &mut encoded_cache,
            ) {
                Ok(()) => {
                    rendered_frames += 1;
                },
                Err(ExportError::Cancelled) => {
                    abort_pipeline(renderer, &mut in_flight);
                    return Err(ExportError::Cancelled);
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
                        &mut encoded_cache,
                        err,
                    )?;
                    rendered_frames += 1;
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
                &mut encoded_cache,
                err,
            )?;
            rendered_frames += 1;
            cursor = failed_idx + 1;
        }
    }

    finalize_export_report(
        config,
        total,
        rendered_frames,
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
