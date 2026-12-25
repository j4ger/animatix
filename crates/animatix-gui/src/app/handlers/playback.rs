use std::time::{Duration, Instant};

use crate::app::commands::Effect;
use crate::app::document::timeline_keyframe_times_s;
use crate::app::stores::{DocumentStore, PreviewStore, UiStore};

pub fn handle_scrub_to(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
    next_time: f64,
) -> Vec<Effect> {
    preview_store.preview.playback.scrub_to(next_time);
    preview_store.preview_dirty = true;
    sync_active_scene_from_time(document_store, preview_store, ui_store);
    editor_sync_effects(document_store, ui_store, preview_store.preview.playback.current_time_s())
}

pub fn handle_toggle_playback(preview_store: &mut PreviewStore) -> Vec<Effect> {
    preview_store.preview.playback.toggle_playback();
    preview_store.preview_dirty = true;
    vec![Effect::Repaint]
}

pub fn handle_set_playing(preview_store: &mut PreviewStore, playing: bool) -> Vec<Effect> {
    if preview_store.preview.playback.is_playing != playing {
        preview_store.preview.playback.set_playing(playing);
        preview_store.preview_dirty = true;
        vec![Effect::Repaint]
    } else {
        vec![]
    }
}

pub fn handle_toggle_editor_sync(ui_store: &mut UiStore) -> Vec<Effect> {
    ui_store.editor_sync_enabled = !ui_store.editor_sync_enabled;
    vec![if ui_store.editor_sync_enabled {
        Effect::Status(crate::app::i18n::StatusText::message("gui-playback-editor-sync-on", []))
    } else {
        Effect::Status(crate::app::i18n::StatusText::message("gui-playback-editor-sync-off", []))
    }]
}

pub fn handle_editor_changed(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &UiStore,
) -> Vec<Effect> {
    document_store.sync_from_editor();
    preview_store.pending_rebuild_at =
        Some(Instant::now() + Duration::from_millis(ui_store.rebuild_debounce_ms));
    preview_store.preview.error = None;
    vec![Effect::Status(crate::app::i18n::StatusText::message(
        "gui-playback-rebuild-scheduled",
        [],
    ))]
}

fn keyframe_effects(
    document_store: &DocumentStore,
    preview_store: &PreviewStore,
    ui_store: &UiStore,
    message: &'static str,
) -> Vec<Effect> {
    let status = crate::app::i18n::StatusText::message(
        message,
        [
            ("time", format!("{:.2}", preview_store.preview.playback.current_time_s)),
            ("duration", format!("{:.2}", preview_store.preview.playback.duration_s)),
        ],
    );
    let mut effects = vec![Effect::Status(status)];
    effects.extend(editor_sync_effects(
        document_store,
        ui_store,
        preview_store.preview.playback.current_time_s,
    ));
    effects
}

pub fn handle_keyframe_step(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
    forward: bool,
) -> Vec<Effect> {
    let document = &document_store.source.document;
    let keyframes =
        timeline_keyframe_times_s(document.timeline.as_ref(), document.composition.as_ref());
    let playback = &mut preview_store.preview.playback;
    let message = if forward {
        playback.go_to_next_keyframe(&keyframes);
        "gui-playback-keyframe-next"
    } else {
        playback.go_to_previous_keyframe(&keyframes);
        "gui-playback-keyframe-previous"
    };
    let landed = playback.current_time_s();
    preview_store.preview.keyframe_landing =
        keyframes.contains(&landed).then(|| (landed, Instant::now()));
    preview_store.preview_dirty = true;
    sync_active_scene_from_time(document_store, preview_store, ui_store);
    keyframe_effects(document_store, preview_store, ui_store, message)
}

pub fn handle_frame_step(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
    forward: bool,
) -> Vec<Effect> {
    let fps = ui_store.snap_fps.max(1.0);
    let playback = &mut preview_store.preview.playback;
    let message = if forward {
        playback.frame_step_forward(fps);
        "gui-playback-frame-forward"
    } else {
        playback.frame_step_backward(fps);
        "gui-playback-frame-backward"
    };
    let time = playback.current_time_s();
    preview_store.preview_dirty = true;
    sync_active_scene_from_time(document_store, preview_store, ui_store);
    let mut effects = vec![Effect::Status(crate::app::i18n::StatusText::message(
        message,
        [("time", format!("{time:.2}"))],
    ))];
    effects.extend(editor_sync_effects(document_store, ui_store, time));
    effects
}

pub(crate) fn sync_active_scene_from_time(
    document_store: &mut DocumentStore,
    preview_store: &PreviewStore,
    ui_store: &mut UiStore,
) {
    let document = &mut document_store.source.document;
    if let Some(composition) = &document.composition {
        let scene = crate::app::document::review_scene_at_time(
            composition,
            preview_store.preview.playback.current_time_s(),
        );
        if scene != document.active_scene {
            ui_store.selection.selected_keyframes.clear();
            document.active_scene = scene;
        }
    }
}

fn editor_sync_effects(
    document_store: &DocumentStore,
    ui_store: &UiStore,
    time_s: f64,
) -> Vec<Effect> {
    let mut effects = vec![];
    if ui_store.editor_sync_enabled
        && let Some(line) = document_store.source.document.find_keyframe_line_at(time_s)
    {
        effects.push(Effect::EditorScroll(line));
        effects.push(Effect::EditorHighlight(line));
    }
    effects
}

pub fn handle_presentation_step(
    document_store: &mut DocumentStore,
    preview_store: &mut PreviewStore,
    ui_store: &mut UiStore,
    forward: bool,
) -> Vec<Effect> {
    let playback = &mut preview_store.preview.playback;
    let message = if forward {
        playback.presentation_step_next();
        "gui-playback-step-next"
    } else {
        playback.presentation_step_prev();
        "gui-playback-step-prev"
    };
    preview_store.preview_dirty = true;
    sync_active_scene_from_time(document_store, preview_store, ui_store);
    let mut effects = keyframe_effects(document_store, preview_store, ui_store, message);
    effects.insert(0, Effect::Repaint);
    effects
}

pub fn handle_toggle_presentation_mode(preview_store: &mut PreviewStore) -> Vec<Effect> {
    preview_store.preview.playback.toggle_presentation_mode();
    preview_store.preview_dirty = true;
    if preview_store.preview.playback.presentation_mode {
        preview_store.preview.fit_zoom_requested = true;
    }
    let status = if preview_store.preview.playback.presentation_mode {
        crate::app::i18n::StatusText::message("gui-playback-presentation-on", [])
    } else {
        crate::app::i18n::StatusText::message("gui-playback-presentation-off", [])
    };
    vec![Effect::Repaint, Effect::Status(status)]
}
