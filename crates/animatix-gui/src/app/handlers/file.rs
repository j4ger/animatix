use crate::app::preview::actor_selection::ActorSelection;
#[cfg(test)]
use std::collections::HashSet;
use std::path::PathBuf;

use crate::app::commands::Effect;
use crate::app::document::DocumentSession;
use crate::app::document::rebuild::{RebuildResponse, RebuildWorker};
use crate::app::document::timeline_diff::{
    KeyframeId, TimelineDiff, TimelineFingerprint, preserved_time_s,
};
use crate::app::document::version::SourceEpoch;
use crate::app::file_tree::expand_file_ancestors;
use crate::app::i18n::StatusText;
use crate::app::persistence::save_app_state;
use crate::app::stores::{DocumentStore, PreviewStore, UiStore, WorkspaceStore};
use crate::app::utils::has_source_load_failure;
use eparts::widget::toast::{Toast, ToastLevel};

mod status;

#[cfg(test)]
mod save_as_tests;
#[cfg(test)]
mod tests;

use status::append_diagnostics;
pub(crate) use status::opened_status;

/// Sync preview playback state from document metadata.
pub(crate) fn sync_preview_from_document(
    document_store: &DocumentStore,
    preview_store: &mut PreviewStore,
    mut status: StatusText,
    reset_time: bool,
    stop_playback: bool,
) {
    preview_store.preview.playback.duration_s = document_store.source.document.duration_s.max(0.1);
    preview_store.preview.playback.pause_points_s = document_store.source.document.pause_points_s();
    let dimensions = document_store.source.document.scene_dimensions;
    let canvas_changed = preview_store.preview.dimensions.width != dimensions.width
        || preview_store.preview.dimensions.height != dimensions.height;
    preview_store.preview.dimensions = dimensions;
    // Keep the view on ordinary edits; refit when the canvas dimensions change.
    if canvas_changed {
        preview_store.preview.viewport.preview_pan =
            egui::Vec2::new(dimensions.width as f32 / 2.0, dimensions.height as f32 / 2.0);
        preview_store.preview.fit_zoom_requested = true;
    }
    if reset_time {
        preview_store.preview.playback.loop_start_s = None;
        preview_store.preview.playback.loop_end_s = None;
        preview_store.preview.playback.scrub_to(0.0);
        preview_store.preview.viewport.preview_zoom = 1.0;
        preview_store.preview.viewport.preview_pan = egui::Vec2::new(
            document_store.source.document.scene_dimensions.width as f32 / 2.0,
            document_store.source.document.scene_dimensions.height as f32 / 2.0,
        );
    } else {
        preview_store.preview.playback.clamp_time();
    }
    if preview_store.preview.playback.validate_review_loop() {
        status.append(" • ", StatusText::message("gui-file-loop-cleared", []));
    }
    if stop_playback {
        preview_store.preview.playback.is_playing = false;
    }
    preview_store.preview.error = None;
    preview_store.preview.status = status;
    preview_store.preview_dirty = true;
}

pub(crate) fn apply_loaded_document(
    document_store: &mut DocumentStore,
    workspace_store: &mut WorkspaceStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
    document: DocumentSession,
    entry_observation: animatix_syntax::module::DiskSource,
) {
    preview_store.pending_rebuild_at = None;
    preview_store.quiet_rebuild = None;
    preview_store.in_flight_rebuild = None;
    let path = document.file_path.clone();
    // Only recompute workspace root if the file is outside the current workspace
    if !path.starts_with(&workspace_store.workspace_root) {
        let new_workspace_root = crate::app::file_tree::workspace_root_for(&path);
        if new_workspace_root != workspace_store.workspace_root {
            workspace_store.set_root(new_workspace_root);
        }
    }
    reveal_workspace_file(workspace_store, &path, false);
    document_store.source.source_epoch = SourceEpoch::initial();
    document_store.source.document = document;
    document_store.source.media_changed = false;
    document_store.source.mark_saved();
    ui_store.selection = crate::app::stores::ui_store::SelectionStore::new();
    ui_store.find_last_match = None;
    ui_store.recovery_prompt.close();
    document_store.source.editor.set_document(
        &document_store.source.document.file_path,
        document_store.source.document.source_text.clone(),
    );
    document_store.history.undo_stack.clear();
    document_store.history.redo_stack.clear();
    workspace_store.watch_document(&path, Some(entry_observation));
    document_store.clear_snapshots();
    document_store
        .publish_rebuild_result(document_store.source.document.last_rebuild_error.is_none());
    let status = opened_status(&document_store.source.document);
    let error = document_store.source.document.last_rebuild_error.clone();
    let has_build_error =
        error.is_some() || has_source_load_failure(&document_store.source.document.diagnostics);
    sync_preview_from_document(document_store, preview_store, status, true, true);
    preview_store.preview.error = error;
    if has_build_error {
        crate::app::handlers::ui::fallback_to_write_mode_on_build_error(ui_store);
    }
    ui_store.toasts.push(Toast::info(
        StatusText::message("gui-file-opened", [("path", path.display().to_string())])
            .display(ui_store.view.language)
            .into_owned(),
    ));
    ui_store.view.welcome_open = false;
    ui_store.view.preserve_app_state_on_exit = false;
    save_app_state(&path);
    ui_store.recent_files = crate::app::persistence::load_recent_files();
}

pub fn handle_switch_workspace(
    workspace_store: &mut WorkspaceStore,
    document_store: &DocumentStore,
    path: PathBuf,
) -> Vec<Effect> {
    if path.is_dir() {
        workspace_store.set_root(path.clone());
        reveal_workspace_file(workspace_store, document_store.source.file_path(), true);
        vec![Effect::Status(StatusText::message(
            "gui-file-workspace",
            [("path", path.display().to_string())],
        ))]
    } else {
        vec![Effect::Notice(
            ToastLevel::Error,
            StatusText::message("gui-file-invalid-folder", [("path", path.display().to_string())]),
        )]
    }
}

pub fn handle_toggle_expand_dir(
    workspace_store: &mut WorkspaceStore,
    document_store: &DocumentStore,
    path: PathBuf,
) -> Vec<Effect> {
    if workspace_store.expanded_dirs.contains(&path) {
        workspace_store.expanded_dirs.remove(&path);
    } else {
        workspace_store.expanded_dirs.insert(path.clone());
    }
    workspace_store.request_file_tree(document_store.source.file_path(), false);
    vec![]
}

/// Save atomically and clear the recovery sidecar only on success. Shared by
/// Save, Save As and the unsaved-changes dialog.
pub(crate) fn save_document(document_store: &mut DocumentStore) -> Result<(), String> {
    document_store.source.document.save_to_disk().map_err(|err| err.to_string())?;
    document_store.source.mark_saved();
    crate::app::document::clear_recovery(document_store.source.file_path());
    Ok(())
}

pub fn handle_save(
    document_store: &mut DocumentStore,
    _preview_store: &mut PreviewStore,
) -> Vec<Effect> {
    let path = document_store.source.file_path().to_path_buf();
    match save_document(document_store) {
        Ok(()) => vec![
            Effect::Status(StatusText::message(
                "gui-file-saved",
                [("path", path.display().to_string())],
            )),
            Effect::Notice(
                ToastLevel::Success,
                StatusText::message("gui-file-saved", [("path", path.display().to_string())]),
            ),
        ],
        Err(err) => {
            tracing::warn!("Save failed: {}", err);
            vec![Effect::Notice(
                ToastLevel::Error,
                StatusText::message("gui-status-save-failed", [("detail", err)]),
            )]
        },
    }
}

/// Rebind the document and editor analyzer for Save As. If `save_to_disk`
/// fails, restore every in-memory binding to its original path.
pub fn handle_save_as(
    document_store: &mut DocumentStore,
    workspace_store: &mut WorkspaceStore,
    preview_store: &mut PreviewStore,
    path: PathBuf,
) -> Vec<Effect> {
    let previous_path = document_store.source.file_path().to_path_buf();
    let text = document_store.source.editor.text().to_string();
    let narration =
        match crate::app::narration_takes::SaveAsNarration::prepare(&previous_path, &path, &text) {
            Ok(narration) => narration,
            Err(error) => {
                return vec![Effect::Notice(
                    ToastLevel::Error,
                    StatusText::message("gui-file-save-as-failed", [("detail", error.to_string())]),
                )];
            },
        };
    document_store.source.document.file_path = path.clone();
    document_store.source.document.source_text = text.clone();
    match save_document(document_store) {
        Ok(()) => {
            narration.commit();
            document_store.source.editor.set_document(&path, text);
            rebind_workspace_to_saved_document(document_store, workspace_store, &path);
            if previous_path != path {
                // The new file owns these edits; the old path's sidecar is now stale.
                crate::app::document::clear_recovery(&previous_path);
                document_store.invalidate_relocated_build();
                preview_store.pending_rebuild_at = Some(std::time::Instant::now());
                preview_store.quiet_rebuild = Some(document_store.source.epoch());
            }
            vec![
                Effect::Status(StatusText::message(
                    "gui-file-saved",
                    [("path", path.display().to_string())],
                )),
                Effect::Notice(
                    ToastLevel::Success,
                    StatusText::message("gui-file-saved", [("path", path.display().to_string())]),
                ),
            ]
        },
        Err(err) => {
            // Failed Save As must leave the document and editor on the old path.
            document_store.source.document.file_path = previous_path;
            tracing::warn!("Save As failed: {}", err);
            vec![Effect::Notice(
                ToastLevel::Error,
                StatusText::message("gui-file-save-as-failed", [("detail", err.to_string())]),
            )]
        },
    }
}

/// Rebind the workspace tree, hot reloader, and workspace root after a
/// successful Save As.
fn rebind_workspace_to_saved_document(
    document_store: &mut DocumentStore,
    workspace_store: &mut WorkspaceStore,
    path: &std::path::Path,
) {
    if !path.starts_with(&workspace_store.workspace_root) {
        let new_workspace_root = crate::app::file_tree::workspace_root_for(path);
        if new_workspace_root != workspace_store.workspace_root {
            workspace_store.set_root(new_workspace_root);
        }
    }

    reveal_workspace_file(workspace_store, path, true);

    workspace_store.watch_document(path, None);

    document_store.source.document.workspace_root =
        Some(crate::app::file_tree::workspace_root_for(path));
}

fn reveal_workspace_file(
    workspace_store: &mut WorkspaceStore,
    path: &std::path::Path,
    refresh: bool,
) {
    expand_file_ancestors(
        &workspace_store.workspace_root,
        path,
        &mut workspace_store.expanded_dirs,
    );
    workspace_store.request_file_tree(path, refresh);
}

pub fn handle_reload(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
    workspace_store: &mut WorkspaceStore,
) -> Vec<Effect> {
    let path = document_store.source.file_path().to_path_buf();
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            document_store.replace_text(text);
            document_store.source.mark_saved();
            // A deliberate reload from disk supersedes any recovery copy.
            crate::app::document::clear_recovery(&path);
            preview_store.pending_rebuild_at = Some(
                std::time::Instant::now()
                    + std::time::Duration::from_millis(ui_store.rebuild_debounce_ms),
            );
            workspace_store.request_file_tree(document_store.source.file_path(), true);
            vec![Effect::Status(StatusText::message(
                "gui-file-reloaded",
                [("path", path.display().to_string())],
            ))]
        },
        Err(e) => {
            tracing::warn!("Reload failed: {}", e);
            vec![Effect::Notice(
                ToastLevel::Error,
                StatusText::message("gui-file-reload-failed", [("detail", e.to_string())]),
            )]
        },
    }
}

/// Rebuild success path with a structural change summary and state-preservation notice.
fn rebuild_succeeded_with_diff(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
    removed_selected_actors: &[String],
    removed_active_scene: Option<String>,
) -> Vec<Effect> {
    document_store.publish_rebuild_result(true);
    document_store.source.media_changed = false;
    let duration = format!("{:.2}", document_store.source.document.duration_s.max(0.1));
    let mut status =
        StatusText::message("gui-file-built-duration", [("duration", duration.clone())]);
    append_diagnostics(&mut status, &document_store.source.document.diagnostics);
    if let Some(scene) = removed_active_scene {
        status.append(" • ", StatusText::message("gui-file-scene-removed", [("scene", scene)]));
    }
    if !removed_selected_actors.is_empty() {
        status.append(
            " • ",
            StatusText::message(
                "gui-file-actors-removed",
                [("actors", removed_selected_actors.join(", "))],
            ),
        );
    }
    sync_preview_from_document(document_store, preview_store, status, false, false);
    if preview_store.quiet_rebuild.take() != Some(document_store.source.epoch()) {
        ui_store.toasts.push(Toast::success(
            StatusText::message("gui-file-built", [("duration", duration)])
                .display(ui_store.view.language)
                .into_owned(),
        ));
    }
    vec![]
}

/// Compiled-target and view state captured before a rebuild so surviving
/// selection, active scene, and playhead position can be restored afterward.
pub(crate) struct RebuildViewState {
    pub(crate) previous_fingerprint: TimelineFingerprint,
    pub(crate) previous_time_s: f64,
    pub(crate) previous_selected_actors: ActorSelection,
    pub(crate) previous_selected_keyframes: Vec<KeyframeId>,
    pub(crate) previous_active_scene: Option<String>,
}

/// Capture the compiled-target and view state that should survive a rebuild.
pub(crate) fn capture_rebuild_view_state(
    document_store: &DocumentStore,
    preview_store: &PreviewStore,
    ui_store: &UiStore,
) -> RebuildViewState {
    RebuildViewState {
        previous_fingerprint: TimelineFingerprint::from_document(&document_store.source.document),
        previous_time_s: preview_store.preview.playback.current_time_s(),
        previous_selected_actors: ui_store.selection.selected_actors.clone(),
        previous_selected_keyframes: ui_store.selection.selected_keyframes.clone(),
        previous_active_scene: document_store.source.document.active_scene.clone(),
    }
}

/// Restore surviving scene/selection and playhead state after rebuild. An
/// out-of-range playhead moves to a surviving keyframe. Return the removed
/// selected actors and active scene, if any.
pub(crate) fn preserve_rebuild_view_state(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
    fingerprint: &TimelineFingerprint,
    mut previous: RebuildViewState,
    diff: &TimelineDiff,
) -> (Vec<String>, Option<String>) {
    let preserved_time =
        preserved_time_s(previous.previous_time_s, &document_store.source.document);
    preview_store.preview.playback.current_time_s = preserved_time;

    let mut removed_selected_actors = Vec::new();
    previous.previous_selected_actors.retain(|target| {
        let keep = fingerprint.has_actor(target.scene.as_deref(), &target.label);
        if !keep {
            removed_selected_actors.push(target.display_name());
        }
        keep
    });
    ui_store.selection.selected_actors = previous.previous_selected_actors;

    ui_store.selection.selected_keyframes =
        fingerprint.surviving_keyframes(previous.previous_selected_keyframes);

    let removed_active_scene = previous
        .previous_active_scene
        .filter(|scene| diff.removed_scenes.iter().any(|removed| removed == scene));

    (removed_selected_actors, removed_active_scene)
}

/// Shared Err body for rebuild: last-good fallback, publish failed snapshot, status, error.
pub(crate) fn rebuild_failed(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
    error: &str,
) -> Vec<Effect> {
    document_store.publish_rebuild_result(false);

    preview_store.preview.playback.duration_s = document_store.source.document.duration_s.max(0.1);
    preview_store.preview.playback.pause_points_s = document_store.source.document.pause_points_s();
    preview_store.preview.dimensions = document_store.source.document.scene_dimensions;

    // Last-good fallback for duration/dimensions/pause_points
    if let Some(last_good) = document_store.last_good_snapshot() {
        preview_store.preview.playback.duration_s = last_good.duration_s.max(0.1);
        preview_store.preview.dimensions = last_good.scene_dimensions;
        preview_store.preview.playback.pause_points_s = last_good.pause_points_s();
    }

    // Live rebuild failures are persistent document state: workbench_status_ui
    // and the diagnostics chip/list already report them without spamming toasts
    // or duplicating status-bar copy.
    preview_store.preview.playback.clamp_time();
    preview_store.preview.set_status_info(StatusText::default());
    preview_store.preview.error = Some(error.to_string());
    preview_store.preview_dirty = true;
    crate::app::handlers::ui::fallback_to_write_mode_on_build_error(ui_store);
    vec![]
}

pub(crate) fn handle_rebuild_submit(
    worker: &mut RebuildWorker,
    document_store: &DocumentStore,
    preview_store: &mut PreviewStore,
) {
    preview_store.pending_rebuild_at = None;
    preview_store.preview.error = None;
    preview_store.preview_dirty = true;
    preview_store.in_flight_rebuild = match worker.submit(&document_store.source) {
        Ok(token) => {
            preview_store.preview.status = StatusText::message("gui-status-building-timeline", []);
            Some(token)
        },
        Err(err) => {
            preview_store.preview.set_status_error(StatusText::message(
                "gui-file-rebuild-start",
                [("detail", err.to_string())],
            ));
            None
        },
    };
}

/// Handle a completed background rebuild response.
pub fn handle_rebuild_response(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
    response: RebuildResponse,
) -> Vec<Effect> {
    // Epochs can repeat after opening another document, so match the worker token first.
    if preview_store.in_flight_rebuild != Some(response.token) {
        return vec![];
    }
    preview_store.in_flight_rebuild = None;
    preview_store.performance_metrics.record_rebuild(response.elapsed_ms as f64);
    if response.source_epoch != document_store.source.epoch() {
        return vec![];
    }

    // A partial output with errors cannot replace the last-good document.
    let result = match response.result {
        Ok(output) => {
            if let Some(error) = output.diagnostics.iter().find(|diagnostic| {
                diagnostic.severity == animatix_syntax::diagnostics::DiagnosticSeverity::Error
            }) {
                Err(crate::app::document::rebuild_output::RebuildFailure {
                    error: error.message.clone(),
                    diagnostics: output.diagnostics,
                    partial_source_index: Some(output.source_index),
                })
            } else {
                Ok(output)
            }
        },
        Err(error) => Err(error),
    };
    if let Some(inputs) = response.build_sources {
        let stale = inputs.iter().any(|(path, observation)| observation.changed(path));
        let document = &mut document_store.source.document;
        document.record_build_sources(inputs, result.is_ok() && !stale);
        if stale {
            document.refresh_build_sources();
            document_store.source.media_changed = true;
            preview_store.pending_rebuild_at = Some(
                std::time::Instant::now()
                    + std::time::Duration::from_millis(ui_store.rebuild_debounce_ms),
            );
            return vec![];
        }
    }
    match result {
        Ok(output) => {
            let previous_view = capture_rebuild_view_state(document_store, preview_store, ui_store);
            document_store
                .source
                .document
                .apply_rebuild_output(output, response.source_hash.0);
            let custom_themes: Vec<_> = document_store
                .source
                .document
                .theme_catalog
                .custom_themes()
                .map(|t| (t.name.clone(), t.origin))
                .collect();
            document_store.source.editor.set_custom_themes(custom_themes);
            let current = TimelineFingerprint::from_document(&document_store.source.document);
            let diff = TimelineDiff::between(&previous_view.previous_fingerprint, &current);
            let (removed_selected, removed_active_scene) = preserve_rebuild_view_state(
                document_store,
                preview_store,
                ui_store,
                &current,
                previous_view,
                &diff,
            );
            rebuild_succeeded_with_diff(
                document_store,
                preview_store,
                ui_store,
                &removed_selected,
                removed_active_scene,
            )
        },
        Err(failure) => {
            document_store.source.document.apply_rebuild_failure(&failure);
            rebuild_failed(document_store, preview_store, ui_store, &failure.error)
        },
    }
}
